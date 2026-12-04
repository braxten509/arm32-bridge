//! Unit tests for `IOS_TAPS` parsing, trigger sequencing, holds, jumps, and settled retries.
//!
//! Used by `cargo test` via `super::test_taps_tests`. Uses `super::test_taps` and
//! `graphics::geometry::Point`.
//!
//! Main parts, in order: shared lock for tests mutating the global tap list, parser tests,
//! live-hook trigger tests, and pure queue/hold/jump/every step tests.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

use super::test_taps::{
    arm_test_taps, disarm_test_taps, lifted, line_logged, next_test_tap, parse_test_taps, screen_settled_with,
    tap_can_lift, taps_lock_available, TestTap, Trigger,
};
use crate::apple::graphics::geometry::Point;

/// Serializes tests that arm the shared global `IOS_TAPS` list.
static ARMED_TAPS: Mutex<()> = Mutex::new(());

#[test]
fn test_taps_name_the_line_they_tap_on() {
    let taps = parse_test_taps(
        "on=screen shown: IntroViewController=>505,29;after=Mainmenu.jpg=>283,211;on=-[TileMapLayer init]=>389,297>400,300",
    );
    let at = |x: f64, y: f64| Point { x, y };
    assert_eq!(taps.len(), 3, "three steps: {taps:?}");
    assert_eq!(
        taps[0].on,
        Trigger::Line("screen shown: IntroViewController".to_string())
    );
    assert_eq!((taps[0].from, taps[0].to), (at(505.0, 29.0), at(505.0, 29.0)));
    assert_eq!(
        taps[1].on,
        Trigger::Line("Mainmenu.jpg".to_string()),
        "after= still means the same"
    );
    assert_eq!(taps[2].on, Trigger::Line("-[TileMapLayer init]".to_string()));
    assert_eq!(
        (taps[2].from, taps[2].to),
        (at(389.0, 297.0), at(400.0, 300.0)),
        "a swipe still goes from one place to another"
    );
}

#[test]
fn test_tap_steps_that_make_no_sense_are_left_out() {
    let taps = parse_test_taps("after=a line with no place;soon:1,2;30:3,4;on=ready=>;on=go=>3,4");
    assert_eq!(taps.len(), 1, "only the last step is whole: {taps:?}");
    assert_eq!(taps[0].on, Trigger::Line("go".to_string()));
}

/// Ensures `screen_settled_with` drops the tap-queue lock before calling game hit-testing code.
#[test]
fn settling_hit_tests_without_holding_the_test_taps() {
    let _turn = ARMED_TAPS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    static SENT: Mutex<Vec<f64>> = Mutex::new(Vec::new());
    static FREE: AtomicBool = AtomicBool::new(false);
    fn record(tap: TestTap) {
        SENT.lock().unwrap().push(tap.from.x);
    }
    arm_test_taps(parse_test_taps("ready=>3,4"), record);
    screen_settled_with(|_| {
        FREE.store(taps_lock_available(), Ordering::SeqCst);
        true
    });
    disarm_test_taps();
    assert!(FREE.load(Ordering::SeqCst), "the test taps were held while hit-testing");
    assert_eq!(*SENT.lock().unwrap(), [3.0]);
}

#[test]
fn ready_tap_goes_once_the_drawn_screen_has_something_there_to_take_it() {
    let _turn = ARMED_TAPS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let taps = parse_test_taps("ready=>505,29;on=after=>1,2");
    assert_eq!(taps.len(), 2, "{taps:?}");
    assert_eq!(taps[0].on, Trigger::Ready);
    static SENT: Mutex<Vec<(f64, f64)>> = Mutex::new(Vec::new());
    fn record(tap: TestTap) {
        SENT.lock().unwrap().push((tap.from.x, tap.from.y));
    }
    let sent = || SENT.lock().unwrap().clone();
    arm_test_taps(taps, record);
    crate::log!("after (a line step waits its turn behind the ready step)");
    assert_eq!(sent(), []);
    screen_settled_with(|_| false);
    assert_eq!(sent(), [], "nothing at 505,29 takes a tap yet");
    screen_settled_with(|at| at.x == 505.0 && at.y == 29.0);
    assert_eq!(
        sent(),
        [(505.0, 29.0)],
        "sent at the first drawn screen with a taker there"
    );
}

#[test]
fn test_tap_is_sent_the_moment_its_line_is_logged() {
    let _turn = ARMED_TAPS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    static SENT: Mutex<Vec<(f64, f64)>> = Mutex::new(Vec::new());
    fn record(tap: TestTap) {
        SENT.lock().unwrap().push((tap.from.x, tap.from.y));
    }
    let sent = || SENT.lock().unwrap().clone();
    arm_test_taps(
        parse_test_taps("on=tap test: screen one=>10,20;on=tap test: screen two=>30,40"),
        record,
    );
    crate::log!("tap test: screen two (too early: the first step comes first)");
    assert_eq!(sent(), [], "steps go in order");
    crate::log!("tap test: screen one");
    assert_eq!(
        sent(),
        [(10.0, 20.0)],
        "the tap went out inside the log call, nothing waited"
    );
    crate::log!("tap test: screen two");
    assert_eq!(sent(), [(10.0, 20.0), (30.0, 40.0)]);
}

#[test]
fn test_tap_stays_down_for_drawn_frame() {
    assert!(!tap_can_lift(41, 41), "no frame drawn since the press");
    assert!(tap_can_lift(41, 42));
    assert!(tap_can_lift(0, 0), "no GL frames at all");
}

#[test]
fn held_finger_lifts_when_its_line_is_logged() {
    let taps = parse_test_taps("on=egg shown=>290,200 until frame 660 shown;on=next=>1,2");
    assert_eq!(taps.len(), 2, "{taps:?}");
    assert_eq!(taps[0].until.as_deref(), Some("frame 660 shown"));
    assert_eq!(
        (taps[0].from, taps[0].to),
        (Point { x: 290.0, y: 200.0 }, Point { x: 290.0, y: 200.0 })
    );
    assert_eq!(taps[1].until, None);
    let mut held = vec![("frame 660 shown".to_string(), 7, Point { x: 290.0, y: 200.0 })];
    assert_eq!(lifted(&mut held, "graphics: frame 630 shown"), [], "still held");
    assert_eq!(
        lifted(&mut held, "graphics: frame 660 shown (640x1136)"),
        [(7, Point { x: 290.0, y: 200.0 })]
    );
    assert!(held.is_empty());
}

#[test]
fn jump_step_skips_the_steps_still_waiting_before_it() {
    let mut taps: VecDeque<TestTap> =
        parse_test_taps("on=saved=>1,1;on=saved=>2,2;on=saved=>3,3;jump=fight shown=>9,9;on=next=>5,5").into();
    let from = |tap: Option<TestTap>| tap.map(|step| step.from.x);
    assert_eq!(from(next_test_tap(&mut taps, "frame saved")), Some(1.0));
    assert_eq!(
        from(next_test_tap(&mut taps, "next")),
        None,
        "a plain step still waits its turn"
    );
    assert_eq!(
        from(next_test_tap(&mut taps, "fight shown")),
        Some(9.0),
        "the jump step goes now"
    );
    assert_eq!(
        from(next_test_tap(&mut taps, "frame saved")),
        None,
        "the walking steps before it are dropped"
    );
    assert_eq!(from(next_test_tap(&mut taps, "next")), Some(5.0));
    assert!(taps.is_empty());
}

#[test]
fn every_step_answers_its_line_whenever_it_comes() {
    let mut taps: VecDeque<TestTap> = parse_test_taps("every=help shown=>7,7;on=round=>1,1;on=round=>2,2").into();
    let from = |tap: Option<TestTap>| tap.map(|step| step.from.x);
    assert_eq!(from(next_test_tap(&mut taps, "help shown")), Some(7.0));
    assert_eq!(
        from(next_test_tap(&mut taps, "help shown")),
        None,
        "not again before its own tap's screen is drawn"
    );
    assert_eq!(
        from(next_test_tap(&mut taps, "round")),
        Some(1.0),
        "the ordered steps go on"
    );
    assert_eq!(from(next_test_tap(&mut taps, "screen drawn after tap at 7,7")), None);
    assert_eq!(
        from(next_test_tap(&mut taps, "help shown")),
        Some(7.0),
        "again after that"
    );
    assert_eq!(from(next_test_tap(&mut taps, "round")), Some(2.0));
    assert_eq!(taps.len(), 1, "the every step stays");
}

#[test]
fn settled_every_step_waits_for_the_screen_to_settle() {
    let _turn = ARMED_TAPS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    static SENT: Mutex<Vec<f64>> = Mutex::new(Vec::new());
    fn sender(tap: TestTap) {
        SENT.lock().unwrap().push(tap.from.x);
    }
    let sent = || std::mem::take(&mut *SENT.lock().unwrap());
    arm_test_taps(parse_test_taps("every=box shown=>settled 7,7"), sender);
    screen_settled_with(|_| true);
    assert_eq!(sent(), [] as [f64; 0], "nothing before its line");
    line_logged("box shown");
    assert_eq!(sent(), [] as [f64; 0], "not on the line itself");
    screen_settled_with(|_| false);
    assert_eq!(sent(), [] as [f64; 0], "not while nothing there takes touches");
    screen_settled_with(|_| true);
    assert_eq!(sent(), [7.0]);
    screen_settled_with(|_| true);
    line_logged("box shown");
    screen_settled_with(|_| true);
    assert_eq!(sent(), [] as [f64; 0], "not again before its own tap's screen is drawn");
    line_logged("screen drawn after tap at 7,7");
    screen_settled_with(|_| true);
    assert_eq!(sent(), [7.0], "then for the box that opened meanwhile");
    disarm_test_taps();
}
