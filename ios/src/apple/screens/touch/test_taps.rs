//! Scripted PC tap, swipe, hold, and screen-turn automation driven by `IOS_TAPS` and log/screen hooks.
//!
//! Steps use `<trigger>=><place>` separated by `;`. Triggers are `on=`, `after=`, `jump=`, `every=`,
//! and `ready`. Places are `x,y`, `x,y>x2,y2`, `x,y until <text>`, `lift x,y>x2,y2`, `pinch x,y 40>160`,
//! `settled x,y` (with `every=`), or `turn=<1..4>` (a `UIInterfaceOrientation`: 1 upright, 2 upside-down,
//! 3 landscape-right, 4 landscape-left).
//!
//! Used by `loader::run` (`schedule_test_taps`), `loader::report` (`line_logged`),
//! `graphics::pictures` (`screen_settled`), sibling `delivery` (`taps_armed`), and
//! `test_taps_tests`.
//!
//! Uses `super::{delivery, hit_test, objects, test_pinches}`, `screens::{scene_windows, views}`,
//! `core_data::run_loop`, `graphics::{eagl, geometry, pictures}`, and `apple_objects::runtime`.
//!
//! Main parts, in order: timing constants and shared tap queues, `Trigger`/`TestTap` types,
//! public hooks (`schedule_test_taps`, `line_logged`, `screen_settled`), and private parsers/runners.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use super::super::scene_windows;
use super::super::views::{
    display, keeps_start_way, key_window, modal_transition_running, screen_points, view_state, window_turn,
};
use super::delivery::{deliver_from, deliver_now};
use super::geometry::screen_to_window_with;
use super::hit_test::hit_test;
use super::objects::{now, Phase};
use super::test_pinches::send_pinch;
use crate::apple::core_data::{run_loop, string};
use crate::apple::graphics::geometry::{Point, Transform};
use crate::apple::graphics::{eagl, pictures};
use crate::apple::shared::properties::property_get;
use crate::apple_objects::runtime::{self, Id};

const SWIPE_STEPS: usize = 6;
const SWIPE_STEP_MILLIS: u64 = 25;
const TAP_HOLD_MILLIS: u64 = 80;
/// Longer than a long press takes.
const LIFT_MILLIS: u64 = 800;
const FRAME_POLL_MILLIS: u64 = 20;
const MAX_FRAME_POLL_ATTEMPTS: usize = 1500;
/// How often a tap looks again while a screen is coming or going, and how many times at most.
const OPEN_POLL_SECONDS: f64 = 0.05;
const MAX_OPEN_POLLS: usize = 200;

static TEST_TAPS: Mutex<VecDeque<TestTap>> = Mutex::new(VecDeque::new());
static TEST_TAP_SENDER: Mutex<fn(TestTap)> = Mutex::new(send_test_tap);
static TAPS_ARMED: AtomicBool = AtomicBool::new(false);
static TEST_FINGER: AtomicI32 = AtomicI32::new(0);
/// Fingers held down via `until`: `(lift_line, finger_id, location)`.
static TEST_HOLDS: Mutex<Vec<(String, i32, Point)>> = Mutex::new(Vec::new());

/// Condition that fires one scripted test tap step.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Trigger {
    /// Fires when any logged line contains this plain substring.
    Line(String),
    /// Fires on the first settled screen where a touchable view sits at the target point.
    Ready,
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct TestTap {
    pub(super) on: Trigger,
    pub(super) from: Point,
    pub(super) to: Point,
    /// `jump=`: triggers immediately when its line arrives, dropping earlier queued steps.
    pub(super) jump: bool,
    /// `x,y until <text>`: holds the finger down until a logged line contains `<text>`.
    pub(super) until: Option<String>,
    /// `every=`: fires out-of-order each time its line arrives after its previous screen draws.
    pub(super) every: bool,
    pub(super) armed: bool,
    /// `settled x,y` (with `every=`): waits after its line for the next settled touchable screen.
    pub(super) settled: bool,
    /// `lift x,y>x2,y2`: rests long enough to pick something up, carries it over and rests again.
    pub(super) lifts: bool,
    /// `pinch x,y 40>160`: two fingers side by side around the point go from 40 points apart to 160.
    pub(super) apart: Option<(f64, f64)>,
    /// `turn=<1..4>`: rotates the simulated phone screen to this `UIInterfaceOrientation`.
    pub(super) turn: Option<isize>,
    pub(super) due: bool,
}

/// Arms scripted PC test taps from the `IOS_TAPS` environment variable when present.
pub fn schedule_test_taps() {
    let Ok(text) = std::env::var("IOS_TAPS") else { return };
    let taps = parse_test_taps(&text);
    crate::log!(
        "test taps: {} steps, each sent the moment its line is logged",
        taps.len()
    );
    arm_test_taps(taps, send_test_tap);
}

/// Observes each logged line and immediately fires matching `IOS_TAPS` steps or hold releases.
pub fn line_logged(text: &str) {
    if !TAPS_ARMED.load(Ordering::Relaxed)
        || text.starts_with("test tap")
        || text.starts_with("test swipe")
        || text.starts_with("test hold")
        || text.starts_with("test turn")
    {
        return;
    }
    for (finger, location) in lifted(
        &mut TEST_HOLDS.lock().unwrap_or_else(|poisoned| poisoned.into_inner()),
        text,
    ) {
        run_loop::post(run_loop::Work::Native(Box::new(move || {
            deliver_now(finger, Phase::Ended, location);
            pictures::on_next_draw(format!(
                "screen drawn after hold at {:.0},{:.0}",
                location.x, location.y
            ));
        })));
    }
    let tap = next_test_tap(
        &mut TEST_TAPS.lock().unwrap_or_else(|poisoned| poisoned.into_inner()),
        text,
    );
    if let Some(tap) = tap {
        let sender = *TEST_TAP_SENDER.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        sender(tap);
    }
}

/// Fires the next `ready` or due `settled` test tap when the settled screen accepts touches there.
pub fn screen_settled() {
    screen_settled_with(|location| settled_target(key_window(), window_turn(), location) != 0);
}

/// Returns the nearest touch-handling view under screen-space `location` after applying `turn`.
pub(super) fn settled_target(window: Id, turn: Option<Transform>, location: Point) -> Id {
    let mut handler = if window == 0 {
        0
    } else {
        hit_test(window, screen_to_window_with(turn, location))
    };
    while handler != 0 && !runtime::responds(handler, "touchesBegan:withEvent:") {
        handler = view_state(handler).superview;
    }
    handler
}

pub(super) fn taps_armed() -> bool {
    TAPS_ARMED.load(Ordering::Relaxed)
}

#[cfg(feature = "own_tests")]
pub(super) fn disarm_test_taps() {
    TAPS_ARMED.store(false, Ordering::SeqCst);
}

/// Parses an `IOS_TAPS` specification string into ordered and repeating `TestTap` steps.
///
/// Steps are separated by `;` and formatted as `<trigger>=><place>`. Triggers support `on=`,
/// `after=`, `jump=`, `every=`, and `ready`; places support swipes (`x,y>x2,y2`), holds
/// (`x,y until <text>`), carrying (`lift x,y>x2,y2`), two fingers (`pinch x,y 40>160`),
/// screen turns (`turn=<1..4>`), and `settled x,y` with `every=`. Malformed steps are skipped.
pub(super) fn parse_test_taps(text: &str) -> Vec<TestTap> {
    let parse_point = |coords: &str| -> Option<Point> {
        let (x, y) = coords.split_once(',')?;
        Some(Point {
            x: x.trim().parse().ok()?,
            y: y.trim().parse().ok()?,
        })
    };
    text.split(';')
        .filter_map(|step| {
            let (when, place) = step.split_once("=>")?;
            let when = when.trim();
            let jump = when.starts_with("jump=");
            let every = when.starts_with("every=");
            let on = match when {
                "ready" => Trigger::Ready,
                _ => Trigger::Line(
                    ["on=", "after=", "jump=", "every="]
                        .iter()
                        .find_map(|prefix| when.strip_prefix(prefix))
                        .filter(|line| !line.is_empty())?
                        .to_string(),
                ),
            };
            let (place, until) = match place.split_once(" until ") {
                Some((place, line)) => (place, Some(line.trim().to_string()).filter(|line| !line.is_empty())),
                None => (place, None),
            };
            let place = place.trim();
            let (settled, place) = match place.strip_prefix("settled ") {
                Some(rest) if every => (true, rest.trim()),
                _ => (false, place),
            };
            if let Some(rest) = place.strip_prefix("turn=") {
                if until.is_some() {
                    return None;
                }
                let way: isize = rest.trim().parse().ok()?;
                if !(1..=4).contains(&way) {
                    return None;
                }
                return Some(TestTap {
                    on,
                    from: Point::default(),
                    to: Point::default(),
                    jump,
                    until: None,
                    every,
                    armed: true,
                    settled,
                    lifts: false,
                    apart: None,
                    turn: Some(way),
                    due: false,
                });
            }
            let (lifts, place) = match place.strip_prefix("lift ") {
                Some(rest) => (true, rest.trim()),
                None => (false, place),
            };
            let (apart, place) = match place.strip_prefix("pinch ") {
                Some(rest) => {
                    let (middle, way) = rest.trim().split_once(' ')?;
                    let (near, far) = way.split_once('>')?;
                    (Some((near.trim().parse().ok()?, far.trim().parse().ok()?)), middle)
                }
                None => (None, place),
            };
            let (from, to) = match place.split_once('>') {
                Some((from, to)) => (parse_point(from)?, parse_point(to)?),
                None => (parse_point(place)?, parse_point(place)?),
            };
            Some(TestTap {
                on,
                from,
                to,
                jump,
                until,
                every,
                armed: true,
                settled,
                lifts,
                apart,
                turn: None,
                due: false,
            })
        })
        .collect()
}

pub(super) fn arm_test_taps(taps: Vec<TestTap>, sender: fn(TestTap)) {
    *TEST_TAP_SENDER.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = sender;
    *TEST_TAPS.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = taps.into();
    TAPS_ARMED.store(true, Ordering::SeqCst);
}

/// Removes and returns every held finger whose release substring appears in `text`.
pub(super) fn lifted(held: &mut Vec<(String, i32, Point)>, text: &str) -> Vec<(i32, Point)> {
    let mut released = Vec::new();
    held.retain(|(line, finger, location)| {
        let lifts = text.contains(line.as_str());
        if lifts {
            released.push((*finger, *location));
        }
        !lifts
    });
    released
}

/// Picks the next tap triggered by `text`: an armed `every=`, the front ordered step, or a `jump=`.
pub(super) fn next_test_tap(taps: &mut VecDeque<TestTap>, text: &str) -> Option<TestTap> {
    let holds = |tap: &TestTap| matches!(&tap.on, Trigger::Line(line) if text.contains(line.as_str()));
    for tap in taps.iter_mut().filter(|tap| tap.every && !tap.armed) {
        let drawn = match tap.turn {
            Some(way) => drawn_after_turn(way),
            None => drawn_after(tap.to),
        };
        tap.armed = text.contains(&drawn);
    }
    // Mark due settled steps even before re-arming so a second dialog opening meanwhile still queues.
    for tap in taps.iter_mut().filter(|tap| tap.every && tap.settled && holds(tap)) {
        tap.due = true;
    }
    if let Some(tap) = taps
        .iter_mut()
        .find(|tap| tap.every && !tap.settled && tap.armed && holds(tap))
    {
        tap.armed = false;
        return Some(tap.clone());
    }
    let ordered: Vec<usize> = (0..taps.len()).filter(|&i| !taps[i].every).collect();
    let position = ordered
        .iter()
        .enumerate()
        .position(|(index, &i)| (index == 0 || taps[i].jump) && holds(&taps[i]))?;
    let chosen = taps[ordered[position]].clone();
    for &i in ordered[..=position].iter().rev() {
        taps.remove(i);
    }
    Some(chosen)
}

pub(super) fn screen_settled_with(takes_touches: impl Fn(Point) -> bool) {
    if !TAPS_ARMED.load(Ordering::Relaxed) {
        return;
    }
    // Copy candidate points and drop the queue lock before hit-testing, which may log re-entrantly.
    let (due, next) = {
        let taps = TEST_TAPS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let due: Vec<(Point, Option<isize>)> = taps
            .iter()
            .filter(|tap| tap.due && tap.armed)
            .map(|tap| (tap.from, tap.turn))
            .collect();
        let next = taps
            .iter()
            .find(|tap| !tap.every)
            .filter(|tap| tap.on == Trigger::Ready)
            .map(|tap| (tap.from, tap.turn));
        (due, next)
    };
    let accepts = |(location, turn): &(Point, Option<isize>)| turn.is_some() || takes_touches(*location);
    let due_target = due.into_iter().find(accepts);
    let ready_target = if due_target.is_none() {
        next.filter(accepts)
    } else {
        None
    };
    let tap = {
        let mut taps = TEST_TAPS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some((location, turn)) = due_target {
            taps.iter_mut()
                .find(|tap| tap.due && tap.armed && tap.from == location && tap.turn == turn)
                .map(|tap| {
                    (tap.due, tap.armed) = (false, false);
                    tap.clone()
                })
        } else if let Some((location, turn)) = ready_target {
            match taps.iter().position(|tap| !tap.every) {
                Some(next)
                    if taps[next].on == Trigger::Ready && taps[next].from == location && taps[next].turn == turn =>
                {
                    taps.remove(next)
                }
                _ => None,
            }
        } else {
            None
        }
    };
    if let Some(tap) = tap {
        let sender = *TEST_TAP_SENDER.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        sender(tap);
    }
}

/// Reports whether a test finger pressed at GL frame `pressed` may lift at current frame `now`.
pub(super) fn tap_can_lift(pressed: usize, now: usize) -> bool {
    now == 0 || now > pressed
}

/// Reports whether tapping `view` should wait for a new OpenGL frame before lifting the finger.
///
/// UIKit controls, lists, alerts, and action sheets respond immediately on the main run loop even when
/// a game's OpenGL render loop is paused behind them, so waiting for a new GL frame stalls 30 s.
pub(super) fn view_needs_frame_wait(view: Id) -> bool {
    let control = runtime::class_named("UIControl");
    let alert = runtime::class_named("UIAlertView");
    let sheet = runtime::class_named("UIActionSheet");
    let list = runtime::class_named("UIScrollView");
    let mut current = view;
    let mut steps = 0usize;
    while current != 0 && steps < 64 {
        for class in [control, alert, sheet, list] {
            if class != 0 && runtime::send(current, "isKindOfClass:", &[class]) & 0xFF != 0 {
                return false;
            }
        }
        current = view_state(current).superview;
        steps += 1;
    }
    true
}

/// Reports whether a test tap may lift given its frame-wait requirement and GL frame counters.
pub(super) fn tap_should_lift(needs_frame_wait: bool, pressed: usize, now: usize) -> bool {
    !needs_frame_wait || tap_can_lift(pressed, now)
}

fn drawn_after(to: Point) -> String {
    format!("screen drawn after tap at {:.0},{:.0}", to.x, to.y)
}

fn drawn_after_turn(way: isize) -> String {
    format!("screen drawn after turn to {way}")
}

/// Simulates a physical phone rotation on the PC, matching `nativeDisplayTurned` on Android.
fn send_test_turn(way: isize) {
    let (raw_width, raw_height) = display().unwrap_or_else(|| {
        let (wide, high, scale) = screen_points();
        (wide * scale, high * scale)
    });
    let (short, long) = (
        raw_width.min(raw_height).round().max(1.0) as i32,
        raw_width.max(raw_height).round().max(1.0) as i32,
    );
    let (width, height) = if matches!(way, 3 | 4) {
        (long, short)
    } else {
        (short, long)
    };
    crate::log!("test turn: way {way}, {width}x{height}");
    scene_windows::screen_shows(width, height, way);
    if keeps_start_way(way) {
        return;
    }
    run_loop::post(run_loop::Work::Native(Box::new(move || {
        scene_windows::screen_resized(width, height, way);
        pictures::on_next_draw(drawn_after_turn(way));
    })));
}

/// The class of a view that was hit, and how far the list it is in has been scrolled.
fn described(hit: Id) -> String {
    let class = string::describe_class_of(hit);
    let mut list = hit;
    while list != 0 && property_get(list, "contentSize.h").is_none_or(|height| height == 0) {
        list = view_state(list).superview;
    }
    if list == 0 {
        return class;
    }
    let long = property_get(list, "contentSize.h").map_or(0.0, f64::from_bits);
    let state = view_state(list);
    let (at, high) = (state.bounds_origin.y, state.frame.size.height);
    format!("{class}, in a list at {at:.0} of {long:.0}, {high:.0} high")
}

/// Puts the test finger down once no screen is coming or going any more, as a person would.
///
/// A screen that never stops coming is named in the log, and the finger goes down anyway.
fn press_when_open(press: Box<dyn FnOnce() + Send>, polls: usize) {
    let window = key_window();
    if window != 0 && modal_transition_running(window) {
        if polls < MAX_OPEN_POLLS {
            let again = Box::new(move || press_when_open(press, polls + 1));
            return run_loop::post_after(OPEN_POLL_SECONDS, again);
        }
        crate::log!("test finger: a screen has been coming or going for too long");
    }
    press();
}

/// Synthesizes a finger tap, swipe, held press, or screen turn on the run loop.
fn send_test_tap(tap: TestTap) {
    if let Some(way) = tap.turn {
        return send_test_turn(way);
    }
    let (from, to) = (tap.from, tap.to);
    let swipe = from.x != to.x || from.y != to.y;
    let reason = match &tap.on {
        Trigger::Line(line) => format!("on the line \"{line}\""),
        Trigger::Ready => "something there takes it now".to_string(),
    };
    let finger = TEST_FINGER.fetch_add(1, Ordering::Relaxed);
    let send = move |phase: Phase, location: Point| {
        let stamp = now();
        run_loop::post(run_loop::Work::Native(Box::new(move || {
            deliver_from(finger, phase, location, stamp)
        })));
    };
    if let Some(apart) = tap.apart {
        let other = TEST_FINGER.fetch_add(1, Ordering::Relaxed);
        return send_pinch(from, apart, [finger, other], drawn_after(to));
    }
    if let Some(line) = tap.until {
        crate::log!("test hold at {:.0},{:.0} ({reason}) until \"{line}\"", from.x, from.y);
        TEST_HOLDS
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .push((line, finger, from));
        send(Phase::Began, from);
        return;
    }
    let window = key_window();
    let hit = match window {
        0 => 0,
        _ => hit_test(window, screen_to_window_with(window_turn(), from)),
    };
    crate::log!(
        "test {} at {:.0},{:.0} on {} ({reason})",
        if swipe { "swipe" } else { "tap" },
        from.x,
        from.y,
        described(hit)
    );
    let ended = move || {
        let stamp = now();
        run_loop::post(run_loop::Work::Native(Box::new(move || {
            deliver_from(finger, Phase::Ended, to, stamp);
            pictures::on_next_draw(drawn_after(to));
        })));
    };
    // Track the GL frame count when the finger went down (`usize::MAX` until pressed).
    let pressed = Arc::new(AtomicUsize::new(usize::MAX));
    let pressed_at = pressed.clone();
    let wait_for_frame = Arc::new(AtomicBool::new(true));
    let wait_flag = wait_for_frame.clone();
    let press = Box::new(move || {
        let window = key_window();
        let target = if window == 0 {
            0
        } else {
            hit_test(window, screen_to_window_with(window_turn(), from))
        };
        wait_for_frame.store(view_needs_frame_wait(target), Ordering::SeqCst);
        deliver_now(finger, Phase::Began, from);
        pressed_at.store(eagl::frames_shown(), Ordering::SeqCst);
    });
    run_loop::post(run_loop::Work::Native(Box::new(move || press_when_open(press, 0))));
    std::thread::spawn(move || {
        // Moving and lifting only count from when the finger is down.
        for _ in 0..MAX_FRAME_POLL_ATTEMPTS {
            if pressed.load(Ordering::SeqCst) != usize::MAX {
                break;
            }
            std::thread::sleep(Duration::from_millis(FRAME_POLL_MILLIS));
        }
        let steps = if tap.lifts { SWIPE_STEPS * 6 } else { SWIPE_STEPS };
        let rest = Duration::from_millis(if tap.lifts { LIFT_MILLIS } else { SWIPE_STEP_MILLIS });
        if tap.lifts {
            std::thread::sleep(rest);
        }
        if swipe {
            for step in 1..=steps {
                std::thread::sleep(Duration::from_millis(SWIPE_STEP_MILLIS));
                let fraction = step as f64 / steps as f64;
                send(
                    Phase::Moved,
                    Point {
                        x: from.x + (to.x - from.x) * fraction,
                        y: from.y + (to.y - from.y) * fraction,
                    },
                );
            }
            std::thread::sleep(rest);
        } else {
            std::thread::sleep(Duration::from_millis(TAP_HOLD_MILLIS));
        }
        // Wait for at least one rendered GL frame (up to 30 s) only for non-UIKit frame-polled views.
        for _ in 0..MAX_FRAME_POLL_ATTEMPTS {
            let pressed_frame = pressed.load(Ordering::SeqCst);
            if pressed_frame != usize::MAX
                && tap_should_lift(wait_flag.load(Ordering::SeqCst), pressed_frame, eagl::frames_shown())
            {
                break;
            }
            std::thread::sleep(Duration::from_millis(FRAME_POLL_MILLIS));
        }
        ended();
    });
}
