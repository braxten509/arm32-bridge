//! Unit tests for touch delivery, gesture holds, control tracking, multi-touch, and coalescing.
//!
//! Used by `cargo test` via `super::delivery_tests`. Uses `super::{delivery, objects}`,
//! `screens::{gestures, typing, views}`, `core_data::{run_loop, string}`, `graphics::geometry`,
//! `shared::object`, `apple_objects::runtime`, and `loader::run`.
//!
//! Main parts, in order: shared test event logs, recognizer hold/cancel test, `UIControl`
//! tracking test, tap-count/single-touch/coalescing tests, and view-controller responder test.

use crate::apple::screens::views::count_as_shown;
use std::sync::{Mutex, Once};

use super::super::gestures;
use super::super::typing::TEST_LOCK;
use super::super::views::send_rect;
use super::delivery::{active_touch_object, deliver_in};
use super::moves::tell_of_moves;
use super::objects::{current_event, Phase};
use super::samples::{close_batch, join_batch, Batch, Move, Sample};
use crate::apple::core_data::{run_loop, string};
use crate::apple::graphics::geometry::{Point, Rect};
use crate::apple::shared::object::{define_class, methods};
use crate::apple_objects::runtime::{self, lock, Class, Id, Sel};
use crate::loader::run;

/// What the control-tracking test's views and targets heard, in order.
static HEARD: Mutex<Vec<String>> = Mutex::new(Vec::new());
/// What the gesture-hold test's view heard, in order.
static GESTURE_HEARD: Mutex<Vec<String>> = Mutex::new(Vec::new());

fn heard() -> Vec<String> {
    std::mem::take(&mut *HEARD.lock().unwrap())
}

/// Verifies view touch cancellation and delaying around gesture recognizers.
///
/// Tests long-press timer cancellation, `delaysTouchesBegan` buffering on pan failure vs.
/// recognition, and default `delaysTouchesEnded` waiting for a possible double tap.
#[own_test]
fn recognizers_hold_back_and_cancel_the_views_touches() {
    let _turn = TEST_LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    run_loop::as_main(hold_back_and_cancel);
}

fn hold_back_and_cancel() {
    extern "C" fn note(_this: Id, selector: Sel, _: Id, _: Id) {
        GESTURE_HEARD
            .lock()
            .unwrap()
            .push(lock().sel_name(selector).trim_end_matches(":withEvent:").to_string());
    }
    let take_heard = || std::mem::take(&mut *GESTURE_HEARD.lock().unwrap());
    let class = define_class("TouchTestGestureView", "UIView", 8);
    let touches = [
        "touchesBegan:withEvent:",
        "touchesMoved:withEvent:",
        "touchesEnded:withEvent:",
        "touchesCancelled:withEvent:",
    ];
    methods(class, &touches.map(|name| (name, note as usize)));
    let new_view = |class_name: &str, frame: Rect| {
        let object = runtime::send(runtime::class_named(class_name), "alloc", &[]);
        send_rect(object, "initWithFrame:", frame);
        object
    };
    let window = new_view("UIWindow", Rect::new(0.0, 0.0, 568.0, 320.0));
    count_as_shown(window);
    let view = new_view("TouchTestGestureView", Rect::new(0.0, 0.0, 568.0, 320.0));
    runtime::send(window, "addSubview:", &[view]);
    let finger = 710;
    let touch = |phase: Phase, x: f64| deliver_in(window, finger, phase, Point { x, y: 100.0 });
    let recognizer = |class_name: &str| {
        let object = runtime::send(
            runtime::send(runtime::class_named(class_name), "alloc", &[]),
            "init",
            &[],
        );
        runtime::send(view, "addGestureRecognizer:", &[object]);
        object
    };

    let press = recognizer("UILongPressGestureRecognizer");
    touch(Phase::Began, 100.0);
    gestures::held(press, finger);
    touch(Phase::Ended, 100.0);
    assert_eq!(
        take_heard(),
        ["touchesBegan", "touchesCancelled"],
        "the long press took the touch"
    );
    runtime::send(view, "removeGestureRecognizer:", &[press]);

    let pan = recognizer("UIPanGestureRecognizer");
    runtime::send(pan, "setDelaysTouchesBegan:", &[1]);
    touch(Phase::Began, 100.0);
    touch(Phase::Moved, 103.0);
    assert!(take_heard().is_empty(), "held while the pan could still begin");
    touch(Phase::Ended, 103.0);
    assert_eq!(
        take_heard(),
        ["touchesBegan", "touchesMoved", "touchesEnded"],
        "the pan failed: all of it, in order"
    );
    touch(Phase::Began, 100.0);
    touch(Phase::Moved, 150.0);
    touch(Phase::Ended, 150.0);
    assert!(
        take_heard().is_empty(),
        "the pan took it before the view heard anything"
    );
    runtime::send(view, "removeGestureRecognizer:", &[pan]);

    let pinch = recognizer("UIPinchGestureRecognizer");
    runtime::send(view, "setMultipleTouchEnabled:", &[1]);
    let other = |phase, x| deliver_in(window, finger + 10, phase, Point { x, y: 100.0 });
    touch(Phase::Began, 100.0);
    other(Phase::Began, 130.0);
    assert_eq!(take_heard(), ["touchesBegan", "touchesBegan"]);
    other(Phase::Moved, 180.0);
    touch(Phase::Ended, 100.0);
    other(Phase::Ended, 180.0);
    assert_eq!(take_heard(), ["touchesCancelled"]);

    runtime::send(pinch, "setDelaysTouchesBegan:", &[1]);
    touch(Phase::Began, 100.0);
    other(Phase::Began, 130.0);
    other(Phase::Moved, 180.0);
    touch(Phase::Ended, 100.0);
    other(Phase::Ended, 180.0);
    assert!(take_heard().is_empty(), "neither delayed begin reached the view");
    runtime::send(view, "removeGestureRecognizer:", &[pinch]);

    let double = recognizer("UITapGestureRecognizer");
    runtime::send(double, "setNumberOfTapsRequired:", &[2]);
    touch(Phase::Began, 100.0);
    touch(Phase::Ended, 100.0);
    assert_eq!(take_heard(), ["touchesBegan"], "the end waits for a second tap");
    gestures::tap_gap_passed(double);
    assert_eq!(take_heard(), ["touchesEnded"], "no second tap: the end comes");
    runtime::send(view, "removeGestureRecognizer:", &[double]);
}

/// Verifies `UIControl` highlight state, target actions, custom tracking overrides, and pass-through.
///
/// Covers `TouchDown`, `TouchUpInside` (with the 70-point margin and 0.12 s quick-tap highlight),
/// `TouchUpOutside`, `TouchCancel`, disabled/hidden/untouchable pass-through, and custom
/// `begin`/`continue`/`endTrackingWithTouch:withEvent:` subclasses.
#[own_test]
fn controls_track_the_finger_and_send_their_actions() {
    let _still = run_loop::hold_media_time();
    let _turn = TEST_LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    extern "C" fn note(this: Id, selector: Sel, _: Id, event: Id) {
        let name = lock().sel_name(selector);
        let class = string::describe_class_of(this);
        assert!(event != 0 || name.starts_with("touches"), "{name}: no event");
        HEARD.lock().unwrap().push(format!("{class} {name}"));
    }
    extern "C" fn tracking(this: Id, selector: Sel, _: Id, _: Id) -> bool {
        HEARD.lock().unwrap().push(format!(
            "{} {}",
            string::describe_class_of(this),
            lock().sel_name(selector)
        ));
        true
    }
    let game_view = define_class("TouchTestGameView", "UIView", 8);
    let touches = [
        "touchesBegan:withEvent:",
        "touchesMoved:withEvent:",
        "touchesEnded:withEvent:",
        "touchesCancelled:withEvent:",
    ];
    methods(game_view, &touches.map(|name| (name, note as usize)));
    extern "C" fn up_inside(this: Id, selector: Sel, sender: Id, event: Id) {
        note(this, selector, sender, event);
        if runtime::send(sender, "isHighlighted", &[]) & 0xFF == 0 {
            HEARD
                .lock()
                .unwrap()
                .push("not pressed during TouchUpInside".to_string());
        }
    }
    let target = define_class("TouchTestTarget", "NSObject", 8);
    methods(
        target,
        &[
            ("down:event:", note as usize),
            ("upInside:event:", up_inside as usize),
            ("upOutside:event:", note as usize),
            ("cancelled:event:", note as usize),
        ],
    );
    let behind_view = define_class("TouchTestBehindView", "UIView", 8);
    methods(behind_view, &touches.map(|name| (name, note as usize)));
    let game_control = define_class("TouchTestControl", "UIControl", 8);
    methods(
        game_control,
        &[
            ("beginTrackingWithTouch:withEvent:", tracking as usize),
            ("continueTrackingWithTouch:withEvent:", tracking as usize),
            ("endTrackingWithTouch:withEvent:", note as usize),
        ],
    );
    let new_view = |class_name: &str, frame: Rect| {
        let object = runtime::send(runtime::class_named(class_name), "alloc", &[]);
        let selector = runtime::sel("initWithFrame:");
        let init: extern "C" fn(Id, Sel, Rect) -> Id =
            unsafe { std::mem::transmute(runtime::imp_for(object, selector).unwrap()) };
        init(object, selector, frame)
    };
    let window = new_view("UIWindow", Rect::new(0.0, 0.0, 568.0, 320.0));
    count_as_shown(window);
    let game = new_view("TouchTestGameView", Rect::new(0.0, 0.0, 568.0, 320.0));
    runtime::send(window, "addSubview:", &[game]);
    let button = runtime::send(runtime::class_named("UIButton"), "buttonWithType:", &[0]);
    runtime::send(game, "addSubview:", &[button]);
    let selector = runtime::sel("setFrame:");
    let set_frame: extern "C" fn(Id, Sel, Rect) =
        unsafe { std::mem::transmute(runtime::imp_for(button, selector).unwrap()) };
    set_frame(button, selector, Rect::new(100.0, 100.0, 80.0, 40.0));
    let listener = runtime::send(runtime::send(target, "alloc", &[]), "init", &[]);
    for (name, events) in [
        ("down:event:", 1usize),
        ("upInside:event:", 1 << 6),
        ("upOutside:event:", 1 << 7),
        ("cancelled:event:", 1 << 8),
    ] {
        runtime::send(
            button,
            "addTarget:action:forControlEvents:",
            &[listener, runtime::sel(name), events],
        );
    }
    let finger = 700;
    let touch = |phase: Phase, x: f64, y: f64| deliver_in(window, finger, phase, Point { x, y });
    let highlighted = || runtime::send(button, "isHighlighted", &[]) & 0xFF != 0;
    let tap = |x: f64, y: f64| {
        touch(Phase::Began, x, y);
        touch(Phase::Ended, x, y);
    };
    let expected_up_inside = vec![
        "TouchTestTarget down:event:".to_string(),
        "TouchTestTarget upInside:event:".to_string(),
    ];

    touch(Phase::Began, 120.0, 110.0);
    assert!(highlighted(), "pressed while the finger is on it");
    touch(Phase::Ended, 120.0, 110.0);
    assert_eq!(heard(), expected_up_inside);
    assert!(highlighted(), "a quick tap still shows pressed");
    assert!(
        run_loop::perform_pending(button, runtime::sel("_unhighlight")),
        "let go of 0.12 s after the press"
    );
    runtime::send(button, "_unhighlight", &[]);
    assert!(!highlighted());

    // Inside UIKit's 70-point margin still counts as inside.
    touch(Phase::Began, 120.0, 110.0);
    touch(Phase::Moved, 200.0, 120.0);
    assert!(highlighted());
    touch(Phase::Ended, 200.0, 120.0);
    assert_eq!(heard(), expected_up_inside);

    // Far away: no longer highlighted, and release sends TouchUpOutside.
    touch(Phase::Began, 120.0, 110.0);
    touch(Phase::Moved, 450.0, 300.0);
    assert!(!highlighted(), "not pressed once the finger left");
    touch(Phase::Ended, 450.0, 300.0);
    assert_eq!(
        heard(),
        ["TouchTestTarget down:event:", "TouchTestTarget upOutside:event:"]
    );
    touch(Phase::Began, 120.0, 110.0);
    touch(Phase::Cancelled, 120.0, 110.0);
    assert_eq!(
        heard(),
        ["TouchTestTarget down:event:", "TouchTestTarget cancelled:event:"]
    );
    assert!(!highlighted());

    tap(20.0, 20.0);
    assert_eq!(
        heard(),
        [
            "TouchTestGameView touchesBegan:withEvent:",
            "TouchTestGameView touchesEnded:withEvent:"
        ]
    );

    // Disabled controls let hits pass through to views behind them.
    let behind = new_view("TouchTestBehindView", Rect::new(100.0, 100.0, 80.0, 40.0));
    runtime::send(game, "insertSubview:belowSubview:", &[behind, button]);
    runtime::send(button, "setEnabled:", &[0]);
    tap(120.0, 110.0);
    assert!(!highlighted());
    assert_eq!(
        heard(),
        [
            "TouchTestBehindView touchesBegan:withEvent:",
            "TouchTestBehindView touchesEnded:withEvent:"
        ]
    );
    runtime::send(button, "setEnabled:", &[1]);
    runtime::send(behind, "removeFromSuperview", &[]);

    for (setter, value) in [("setHidden:", 1), ("setUserInteractionEnabled:", 0)] {
        runtime::send(button, setter, &[value]);
        tap(120.0, 110.0);
        assert_eq!(
            heard(),
            [
                "TouchTestGameView touchesBegan:withEvent:",
                "TouchTestGameView touchesEnded:withEvent:"
            ],
            "{setter}"
        );
        runtime::send(button, setter, &[1 - value]);
    }
    tap(120.0, 110.0);
    assert_eq!(heard(), expected_up_inside, "back to normal");

    let own = new_view("TouchTestControl", Rect::new(300.0, 100.0, 50.0, 50.0));
    runtime::send(game, "addSubview:", &[own]);
    touch(Phase::Began, 310.0, 110.0);
    touch(Phase::Moved, 312.0, 112.0);
    touch(Phase::Ended, 312.0, 112.0);
    assert_eq!(
        heard(),
        [
            "TouchTestControl beginTrackingWithTouch:withEvent:",
            "TouchTestControl continueTrackingWithTouch:withEvent:",
            "TouchTestControl endTrackingWithTouch:withEvent:"
        ]
    );

    extern "C" fn refuse(this: Id, selector: Sel, active_touch: Id, event: Id) -> bool {
        tracking(this, selector, active_touch, event);
        false
    }
    let refusing = define_class("TouchTestRefusingControl", "UIControl", 8);
    methods(
        refusing,
        &[
            ("beginTrackingWithTouch:withEvent:", refuse as usize),
            ("endTrackingWithTouch:withEvent:", note as usize),
        ],
    );
    let stopping = define_class("TouchTestStoppingControl", "UIControl", 8);
    methods(
        stopping,
        &[
            ("beginTrackingWithTouch:withEvent:", tracking as usize),
            ("continueTrackingWithTouch:withEvent:", refuse as usize),
            ("endTrackingWithTouch:withEvent:", note as usize),
        ],
    );
    for (class_name, x) in [("TouchTestRefusingControl", 400.0), ("TouchTestStoppingControl", 470.0)] {
        let control = new_view(class_name, Rect::new(x, 100.0, 50.0, 50.0));
        runtime::send(game, "addSubview:", &[control]);
        for (name, events) in [
            ("down:event:", 1usize),
            ("upInside:event:", 1 << 6),
            ("upOutside:event:", 1 << 7),
        ] {
            runtime::send(
                control,
                "addTarget:action:forControlEvents:",
                &[listener, runtime::sel(name), events],
            );
        }
        touch(Phase::Began, x + 10.0, 110.0);
        if class_name == "TouchTestRefusingControl" {
            assert!(
                runtime::send(control, "isHighlighted", &[]) & 0xFF == 0,
                "not pressed when tracking is refused"
            );
        }
        touch(Phase::Moved, x + 12.0, 112.0);
        touch(Phase::Ended, x + 12.0, 112.0);
    }
    assert_eq!(
        heard(),
        [
            "TouchTestRefusingControl beginTrackingWithTouch:withEvent:",
            "TouchTestGameView touchesMoved:withEvent:",
            "TouchTestGameView touchesEnded:withEvent:",
            "TouchTestStoppingControl beginTrackingWithTouch:withEvent:",
            "TouchTestTarget down:event:",
            "TouchTestStoppingControl continueTrackingWithTouch:withEvent:",
            "TouchTestGameView touchesEnded:withEvent:",
        ]
    );
}

/// Checks consecutive tap counting and `-[UITouch window]` ownership.
#[own_test]
fn touches_count_their_taps_and_know_their_window() {
    let _turn = TEST_LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    static COUNTS: Mutex<Vec<(usize, Id)>> = Mutex::new(Vec::new());
    extern "C" fn began(_this: Id, _: Sel, touches: Id, _event: Id) {
        let active_touch = runtime::send(touches, "anyObject", &[]);
        COUNTS.lock().unwrap().push((
            runtime::send(active_touch, "tapCount", &[]),
            runtime::send(active_touch, "window", &[]),
        ));
    }
    let class = define_class("TouchTestTapCountView", "UIView", 8);
    methods(class, &[("touchesBegan:withEvent:", began as usize)]);
    let window = runtime::send(runtime::class_named("UIWindow"), "alloc", &[]);
    count_as_shown(window);
    send_rect(window, "initWithFrame:", Rect::new(0.0, 0.0, 568.0, 320.0));
    let view = runtime::send(class, "alloc", &[]);
    send_rect(view, "initWithFrame:", Rect::new(0.0, 0.0, 568.0, 320.0));
    runtime::send(window, "addSubview:", &[view]);
    run_loop::as_main(|| {
        for (finger, x) in [(730, 337.0), (731, 339.0), (732, 537.0)] {
            deliver_in(window, finger, Phase::Began, Point { x, y: 187.0 });
            deliver_in(window, finger, Phase::Ended, Point { x, y: 187.0 });
        }
    });
    assert_eq!(
        std::mem::take(&mut *COUNTS.lock().unwrap()),
        [(1, window), (2, window), (1, window)]
    );
}

/// Verifies single-touch views ignore a second finger while still recording it in `UIEvent`.
#[own_test]
fn single_touch_view_hears_only_its_first_finger() {
    let _turn = TEST_LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    static FINGERS: Mutex<Vec<&'static str>> = Mutex::new(Vec::new());
    extern "C" fn note(_this: Id, selector: Sel, _touches: Id, _event: Id) {
        FINGERS
            .lock()
            .unwrap()
            .push(if lock().sel_name(selector).starts_with("touchesBegan") {
                "began"
            } else {
                "ended"
            });
    }
    let class = define_class("TouchTestSingleTouchView", "UIView", 8);
    methods(
        class,
        &[
            ("touchesBegan:withEvent:", note as usize),
            ("touchesEnded:withEvent:", note as usize),
        ],
    );
    let window = runtime::send(runtime::class_named("UIWindow"), "alloc", &[]);
    count_as_shown(window);
    send_rect(window, "initWithFrame:", Rect::new(0.0, 0.0, 568.0, 320.0));
    let view = runtime::send(class, "alloc", &[]);
    send_rect(view, "initWithFrame:", Rect::new(0.0, 0.0, 568.0, 320.0));
    runtime::send(window, "addSubview:", &[view]);
    let two_fingers = |first: i32, second: i32| {
        run_loop::as_main(|| {
            deliver_in(window, first, Phase::Began, Point { x: 50.0, y: 50.0 });
            deliver_in(window, second, Phase::Began, Point { x: 300.0, y: 50.0 });
            deliver_in(window, second, Phase::Ended, Point { x: 300.0, y: 50.0 });
            deliver_in(window, first, Phase::Ended, Point { x: 50.0, y: 50.0 });
        });
        std::mem::take(&mut *FINGERS.lock().unwrap())
    };
    assert_eq!(
        two_fingers(740, 741),
        ["began", "ended"],
        "the second finger isn't delivered"
    );
    // Second finger's touch has nil view, yet both touches are present in `allTouches`.
    let (second_view, in_event) = run_loop::as_main(|| {
        deliver_in(window, 744, Phase::Began, Point { x: 50.0, y: 50.0 });
        deliver_in(window, 745, Phase::Began, Point { x: 300.0, y: 50.0 });
        let second = active_touch_object(745).unwrap();
        let event = current_event();
        let found = (
            runtime::send(second, "view", &[]),
            runtime::send(runtime::send(event, "allTouches", &[]), "count", &[]),
        );
        deliver_in(window, 745, Phase::Ended, Point { x: 300.0, y: 50.0 });
        deliver_in(window, 744, Phase::Ended, Point { x: 50.0, y: 50.0 });
        found
    });
    assert_eq!(second_view, 0, "the second finger's touch has no view");
    assert_eq!(in_event, 2, "both fingers are in the event");
    FINGERS.lock().unwrap().clear();
    runtime::send(view, "setMultipleTouchEnabled:", &[1]);
    assert_eq!(two_fingers(742, 743), ["began", "began", "ended", "ended"]);
}

/// Queued moves are joined, all fingers' together, without dropping a sample or passing a finger that goes down.
#[own_test]
fn newer_moves_join_those_that_wait() {
    let _turn = TEST_LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let sample = |time: u32| Sample {
        point: Point::default(),
        stamp: f64::from(time),
    };
    let moved = |finger: i32, times: &[u32]| {
        let (last, history) = times.split_last().unwrap();
        Move {
            finger,
            sample: sample(*last),
            history: history.iter().copied().map(sample).collect(),
        }
    };
    let taken = |batch: &Batch| -> Vec<(i32, Vec<u32>)> {
        let times = |moved: Move| {
            let samples = moved.history.into_iter().chain([moved.sample]);
            (moved.finger, samples.map(|sample| sample.stamp as u32).collect())
        };
        batch.take().into_iter().map(times).collect()
    };
    close_batch();
    assert!(
        join_batch(moved(950, &[3, 4]), false).is_none(),
        "another finger follows"
    );
    let first = join_batch(moved(951, &[5]), true).expect("a new batch");
    assert!(
        join_batch(moved(950, &[6, 7]), true).is_none(),
        "joins the one that waits"
    );
    close_batch();
    let second = join_batch(moved(951, &[10]), true).expect("a finger came or went between");
    assert_eq!(taken(&first), [(950, vec![3, 4, 6, 7]), (951, vec![5])]);
    assert_eq!(taken(&second), [(951, vec![10])]);
    let third = join_batch(moved(951, &[11]), true).expect("nothing joins what was told");
    assert_eq!(taken(&third), [(951, vec![11])]);
}

/// Games read a pinch from the touches of one message: two fingers that move at once must come together.
#[own_test]
fn fingers_that_move_at_once_are_told_at_once() {
    let _turn = TEST_LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    static HEARD: Mutex<Vec<usize>> = Mutex::new(Vec::new());
    extern "C" fn note(_this: Id, _: Sel, touches: Id, _event: Id) {
        HEARD.lock().unwrap().push(runtime::send(touches, "count", &[]));
    }
    let class = define_class("MovesTogetherTestView", "UIView", 8);
    methods(class, &[("touchesMoved:withEvent:", note as usize)]);
    let new_view = |class: Class| {
        let object = runtime::send(class, "alloc", &[]);
        send_rect(object, "initWithFrame:", Rect::new(0.0, 0.0, 300.0, 300.0));
        object
    };
    let window = new_view(runtime::class_named("UIWindow"));
    count_as_shown(window);
    let view = new_view(class);
    runtime::send(view, "setMultipleTouchEnabled:", &[1]);
    runtime::send(window, "addSubview:", &[view]);
    let place = |x: f64| Point { x, y: 50.0 };
    let moved = |finger: i32, x: f64| Move {
        finger,
        sample: Sample {
            point: place(x),
            stamp: 1.0,
        },
        history: Vec::new(),
    };
    deliver_in(window, 960, Phase::Began, place(50.0));
    deliver_in(window, 961, Phase::Began, place(150.0));
    tell_of_moves(vec![moved(960, 40.0), moved(961, 160.0)]);
    tell_of_moves(vec![moved(960, 40.0), moved(961, 170.0)]);
    deliver_in(window, 960, Phase::Ended, place(40.0));
    deliver_in(window, 961, Phase::Ended, place(170.0));
    let heard = std::mem::take(&mut *HEARD.lock().unwrap());
    assert_eq!(heard, [2, 1], "both fingers, then only the one that still moves");
}

/// Checks that unhandled touches bubble from a view up the responder chain to its controller.
#[own_test]
fn touches_reach_view_controllers_touches_began() {
    let _turn = TEST_LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    static RESPONDER_HEARD: Mutex<Vec<String>> = Mutex::new(Vec::new());
    extern "C" fn note(_this: Id, selector: Sel, _touches: Id, _event: Id) {
        let name = lock().sel_name(selector);
        RESPONDER_HEARD
            .lock()
            .unwrap()
            .push(name.trim_end_matches(":withEvent:").to_string());
    }
    let controller_class = define_class("TouchTestResponderController", "UIViewController", 8);
    methods(
        controller_class,
        &[
            ("touchesBegan:withEvent:", note as usize),
            ("touchesEnded:withEvent:", note as usize),
        ],
    );
    let new_view = |class: Class, frame: Rect| {
        let object = runtime::send(class, "alloc", &[]);
        send_rect(object, "initWithFrame:", frame);
        object
    };
    let controller = runtime::send(runtime::send(controller_class, "alloc", &[]), "init", &[]);
    let view = runtime::send(controller, "view", &[]);
    send_rect(view, "setFrame:", Rect::new(0.0, 0.0, 568.0, 320.0));
    let window = new_view(runtime::class_named("UIWindow"), Rect::new(0.0, 0.0, 568.0, 320.0));
    count_as_shown(window);
    let child = new_view(runtime::class_named("UIView"), Rect::new(10.0, 10.0, 100.0, 50.0));
    runtime::send(window, "addSubview:", &[view]);
    runtime::send(view, "addSubview:", &[child]);
    let finger = 720;
    deliver_in(window, finger, Phase::Began, Point { x: 20.0, y: 20.0 });
    deliver_in(window, finger, Phase::Ended, Point { x: 20.0, y: 20.0 });
    assert_eq!(
        std::mem::take(&mut *RESPONDER_HEARD.lock().unwrap()),
        ["touchesBegan", "touchesEnded"],
        "once each, through the chain"
    );
}
