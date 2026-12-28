//! Unit tests for gesture recognition rules, failure dependencies, view transforms, and selectors.
//!
//! Used by `cargo test` via `super::gestures_tests`. Uses `super::{dispatch, methods, rules,
//! state}`, `screens::{touch, views}`, `core_data::run_loop`, `graphics::geometry`,
//! `shared::object`, `apple_objects::runtime`, `loader::run`, and 32-bit selector metadata.
//!
//! Main parts, in order: shared test event logs and callbacks, integration tests on live `UIView`
//! hierarchies, pure state-machine rule tests, and the 32-bit selector coverage check.

use std::sync::{Mutex, Once};

use super::super::touch::Phase;
use super::super::views::send_rect;
use super::dispatch::{tap_gap_passed, touch_changed, Verdict};
use super::methods::{
    init_with_target, location_in_view, recognizers_of, require_to_fail, scale, set_enabled, set_spread_value,
    set_translation, state, translation_in_view, view, view_add, view_remove,
};
use super::rules::step;
use super::state::{kind_of, set_taps_required_for_test, Kind, Recognizer, Settings, BEGAN, CHANGED, ENDED, POSSIBLE};
use crate::apple::core_data::run_loop;
use crate::apple::graphics::geometry::{Point, Rect, Transform, IDENTITY};
use crate::apple::shared::object::{define_class, methods};
use crate::apple_objects::runtime::{self, lock, Id, Sel};
use crate::loader::run;

static HEARD: Mutex<Vec<(Id, isize, Point)>> = Mutex::new(Vec::new());
/// Dedicated log for the waiting test so parallel tests do not interfere.
static WAIT_HEARD: Mutex<Vec<(Id, isize)>> = Mutex::new(Vec::new());
/// Dedicated log and partner pairs for the mutually-disabling waiter test.
static CROSS_HEARD: Mutex<Vec<Id>> = Mutex::new(Vec::new());
static PARTNERS: Mutex<Vec<(Id, Id)>> = Mutex::new(Vec::new());
static OWN_TOUCHES_HEARD: Mutex<Vec<String>> = Mutex::new(Vec::new());
static REFUSE_HEARD: Mutex<Vec<Id>> = Mutex::new(Vec::new());

extern "C" fn handle(_this: Id, _: Sel, recognizer: Id) {
    let location = if kind_of(recognizer) == Kind::Pan {
        translation_in_view(recognizer, 0, 0)
    } else {
        location_in_view(recognizer, 0, 0)
    };
    HEARD.lock().unwrap().push((recognizer, state(recognizer, 0), location));
}

fn take() -> Vec<(Id, isize, Point)> {
    std::mem::take(&mut *HEARD.lock().unwrap())
}

extern "C" fn handle_wait(_this: Id, _: Sel, recognizer: Id) {
    WAIT_HEARD.lock().unwrap().push((recognizer, state(recognizer, 0)));
}

fn point(x: f64, y: f64) -> Point {
    Point { x, y }
}

extern "C" fn handle_cross(_this: Id, _: Sel, recognizer: Id) {
    CROSS_HEARD.lock().unwrap().push(recognizer);
    let partner = PARTNERS
        .lock()
        .unwrap()
        .iter()
        .find(|pair| pair.0 == recognizer)
        .map(|pair| pair.1);
    if let Some(partner) = partner {
        set_enabled(partner, 0, 0);
    }
}

extern "C" fn handle_refused(_this: Id, _: Sel, recognizer: Id) {
    REFUSE_HEARD.lock().unwrap().push(recognizer);
}

/// Ensures a waiter disabled by an earlier waiter's action is never fired.
#[own_test]
fn waiter_that_stopped_waiting_is_not_told() {
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    let target_class = define_class("GestureTestCrossTarget", "NSObject", 8);
    methods(target_class, &[("handle:", handle_cross as usize)]);
    let target = runtime::send(runtime::send(target_class, "alloc", &[]), "init", &[]);
    let target_view = runtime::send(runtime::class_named("UIView"), "alloc", &[]);
    send_rect(target_view, "initWithFrame:", Rect::new(0.0, 0.0, 300.0, 300.0));
    let make = |class: &str| {
        init_with_target(
            runtime::alloc_instance(runtime::class_named(class)),
            0,
            target,
            runtime::sel("handle:"),
        )
    };
    let (first, second, double) = (
        make("UITapGestureRecognizer"),
        make("UITapGestureRecognizer"),
        make("UITapGestureRecognizer"),
    );
    set_taps_required_for_test(double, 2);
    for single in [first, second] {
        require_to_fail(single, 0, double);
        view_add(target_view, 0, single);
    }
    view_add(target_view, 0, double);
    PARTNERS.lock().unwrap().extend([(first, second), (second, first)]);
    let heard = run_loop::as_main(|| {
        touch_changed(target_view, 0, 811, Phase::Began, point(50.0, 50.0));
        touch_changed(target_view, 0, 811, Phase::Ended, point(50.0, 50.0));
        assert!(CROSS_HEARD.lock().unwrap().is_empty(), "both wait for the double tap");
        tap_gap_passed(double);
        std::mem::take(&mut *CROSS_HEARD.lock().unwrap())
    });
    assert_eq!(heard.len(), 1, "only the one decided first: {heard:?}");
    for recognizer in [first, second, double] {
        view_remove(target_view, 0, recognizer);
    }
}

/// Verifies tap and pan recognition, touch cancellation, and ancestor view delivery.
///
/// A stationary press and release triggers the tap, whereas dragging past 10 points starts the
/// pan, fails the tap, removes startup hysteresis, and cancels the view's touch.
#[own_test]
fn taps_and_pans_are_recognized_and_take_the_touch() {
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    run_loop::as_main(taps_and_pans);
}

fn taps_and_pans() {
    let target_class = define_class("GestureTestTarget", "NSObject", 8);
    methods(target_class, &[("handle:", handle as usize)]);
    let target = runtime::send(runtime::send(target_class, "alloc", &[]), "init", &[]);
    let outer = runtime::send(runtime::class_named("UIView"), "alloc", &[]);
    send_rect(outer, "initWithFrame:", Rect::new(0.0, 0.0, 300.0, 300.0));
    let inner = runtime::send(runtime::class_named("UIView"), "alloc", &[]);
    send_rect(inner, "initWithFrame:", Rect::new(10.0, 10.0, 100.0, 100.0));
    runtime::send(outer, "addSubview:", &[inner]);
    let make = |class: &str| {
        init_with_target(
            runtime::alloc_instance(runtime::class_named(class)),
            0,
            target,
            runtime::sel("handle:"),
        )
    };
    let (tap, pan) = (make("UITapGestureRecognizer"), make("UIPanGestureRecognizer"));
    view_add(outer, 0, tap);
    view_add(outer, 0, pan);
    assert_eq!(view(tap, 0), outer);

    // A tap on the inner view.
    assert_eq!(
        touch_changed(inner, 0, 1, Phase::Began, point(50.0, 50.0)),
        Verdict::Pass
    );
    assert_eq!(
        touch_changed(inner, 0, 1, Phase::Ended, point(51.0, 50.0)),
        Verdict::Took,
        "the tap takes the touch"
    );
    assert_eq!(take(), [(tap, ENDED, point(51.0, 50.0))]);
    assert_eq!((state(tap, 0), state(pan, 0)), (POSSIBLE, POSSIBLE), "both ready again");

    // A drag.
    touch_changed(inner, 0, 2, Phase::Began, point(50.0, 50.0));
    assert_eq!(
        touch_changed(inner, 0, 2, Phase::Moved, point(55.0, 50.0)),
        Verdict::Pass,
        "not yet 10 points"
    );
    assert!(take().is_empty());
    assert_eq!(
        touch_changed(inner, 0, 2, Phase::Moved, point(70.0, 50.0)),
        Verdict::Took,
        "the pan takes the touch"
    );
    touch_changed(inner, 0, 2, Phase::Moved, point(80.0, 60.0));
    touch_changed(inner, 0, 2, Phase::Ended, point(90.0, 60.0));
    // UIKit subtracts the 10-point startup hysteresis per axis so drags do not jump.
    assert_eq!(
        take(),
        [
            (pan, BEGAN, point(10.0, 0.0)),
            (pan, CHANGED, point(20.0, 10.0)),
            (pan, ENDED, point(30.0, 10.0))
        ]
    );
    assert_eq!(state(tap, 0), POSSIBLE, "the failed tap is ready again");

    // Disabled recognizers ignore touches.
    set_enabled(pan, 0, 0);
    set_enabled(tap, 0, 0);
    assert_eq!(touch_changed(inner, 0, 3, Phase::Began, point(1.0, 1.0)), Verdict::Pass);
    touch_changed(inner, 0, 3, Phase::Ended, point(1.0, 1.0));
    assert!(take().is_empty());
    view_remove(outer, 0, tap);
    assert_eq!(recognizers_of(outer), [pan]);
}

/// Ensures recognizer subclasses receive `touchesBegan:withEvent:` and related callbacks.
#[own_test]
fn recognizers_hear_the_touch_methods() {
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    extern "C" fn note(_this: Id, selector: Sel, touches: Id, _event: Id) {
        let count = runtime::send(touches, "count", &[]);
        OWN_TOUCHES_HEARD.lock().unwrap().push(format!(
            "{} {count}",
            lock().sel_name(selector).trim_end_matches(":withEvent:")
        ));
    }
    let class = define_class("GestureTestOwnTouches", "UITapGestureRecognizer", 8);
    methods(
        class,
        &[
            ("touchesBegan:withEvent:", note as usize),
            ("touchesEnded:withEvent:", note as usize),
        ],
    );
    let target_view = runtime::send(runtime::class_named("UIView"), "alloc", &[]);
    send_rect(target_view, "initWithFrame:", Rect::new(0.0, 0.0, 300.0, 300.0));
    let recognizer = runtime::send(runtime::send(class, "alloc", &[]), "init", &[]);
    view_add(target_view, 0, recognizer);
    let active_touch = runtime::alloc_instance(runtime::class_named("UITouch"));
    run_loop::as_main(|| {
        touch_changed(target_view, active_touch, 831, Phase::Began, point(50.0, 50.0));
        touch_changed(target_view, active_touch, 831, Phase::Ended, point(50.0, 50.0));
    });
    assert_eq!(
        std::mem::take(&mut *OWN_TOUCHES_HEARD.lock().unwrap()),
        ["touchesBegan 1", "touchesEnded 1"]
    );
    view_remove(target_view, 0, recognizer);
}

/// Checks that `-[UIView gestureRecognizerShouldBegin:]` can veto recognition on a touched view.
#[own_test]
fn touched_view_may_refuse_recognizer() {
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    run_loop::as_main(|| {
        extern "C" fn refuse(_this: Id, _: Sel, _recognizer: Id) -> bool {
            false
        }
        let refusing = define_class("GestureTestRefusingView", "UIView", 8);
        methods(refusing, &[("gestureRecognizerShouldBegin:", refuse as usize)]);
        let target_class = define_class("GestureTestRefuseTarget", "NSObject", 8);
        methods(target_class, &[("handle:", handle_refused as usize)]);
        let target = runtime::send(runtime::send(target_class, "alloc", &[]), "init", &[]);
        let outer = runtime::send(runtime::class_named("UIView"), "alloc", &[]);
        send_rect(outer, "initWithFrame:", Rect::new(0.0, 0.0, 300.0, 300.0));
        let inner = runtime::send(refusing, "alloc", &[]);
        send_rect(inner, "initWithFrame:", Rect::new(10.0, 10.0, 100.0, 100.0));
        runtime::send(outer, "addSubview:", &[inner]);
        let tap = init_with_target(
            runtime::alloc_instance(runtime::class_named("UITapGestureRecognizer")),
            0,
            target,
            runtime::sel("handle:"),
        );
        view_add(outer, 0, tap);
        let heard = || std::mem::take(&mut *REFUSE_HEARD.lock().unwrap());

        touch_changed(inner, 0, 821, Phase::Began, point(50.0, 50.0));
        assert_eq!(
            touch_changed(inner, 0, 821, Phase::Ended, point(50.0, 50.0)),
            Verdict::Pass,
            "refused: the view keeps its touch"
        );
        assert!(heard().is_empty(), "the touched view said NO");
        touch_changed(outer, 0, 822, Phase::Began, point(200.0, 200.0));
        touch_changed(outer, 0, 822, Phase::Ended, point(200.0, 200.0));
        assert_eq!(heard(), [tap], "a plain view lets it begin");
        assert!(
            runtime::send(outer, "gestureRecognizerShouldBegin:", &[tap]) & 0xFF != 0,
            "UIView's own answer is YES"
        );
        view_remove(outer, 0, tap);
    });
}

/// Checks failure requirements, mid-touch disabling, and scaled-view pan translation coordinates.
#[own_test]
fn recognizers_wait_for_failure_stay_off_and_measure_in_their_view() {
    let _still = run_loop::hold_media_time();
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    run_loop::as_main(wait_for_failure_stay_off_and_measure);
}

fn wait_for_failure_stay_off_and_measure() {
    let target_class = define_class("GestureTestWaitTarget", "NSObject", 8);
    methods(target_class, &[("handle:", handle_wait as usize)]);
    let target = runtime::send(runtime::send(target_class, "alloc", &[]), "init", &[]);
    let take_wait = || std::mem::take(&mut *WAIT_HEARD.lock().unwrap());
    let new_view = |frame: Rect| {
        let created = runtime::send(runtime::class_named("UIView"), "alloc", &[]);
        send_rect(created, "initWithFrame:", frame);
        created
    };
    let window = new_view(Rect::new(0.0, 0.0, 400.0, 400.0));
    let target_view = new_view(Rect::new(0.0, 0.0, 300.0, 300.0));
    runtime::send(window, "addSubview:", &[target_view]);
    let make = |class: &str| {
        init_with_target(
            runtime::alloc_instance(runtime::class_named(class)),
            0,
            target,
            runtime::sel("handle:"),
        )
    };
    let (single, double) = (make("UITapGestureRecognizer"), make("UITapGestureRecognizer"));
    set_taps_required_for_test(double, 2);
    require_to_fail(single, 0, double);
    view_add(target_view, 0, single);
    view_add(target_view, 0, double);
    let touch = |finger: i32, phase: Phase, location: Point| touch_changed(target_view, 0, finger, phase, location);
    let tap = |finger: i32| {
        touch(finger, Phase::Began, point(50.0, 50.0));
        touch(finger, Phase::Ended, point(50.0, 50.0));
    };
    tap(801);
    assert!(take_wait().is_empty(), "the single tap waits for the double tap");
    tap_gap_passed(double);
    assert_eq!(
        take_wait(),
        [(single, ENDED)],
        "the double tap failed: the single one is told"
    );
    tap(802);
    tap(803);
    assert_eq!(take_wait(), [(double, ENDED)], "the double tap won");
    tap_gap_passed(double);
    assert!(take_wait().is_empty(), "the single tap failed with it");
    view_remove(target_view, 0, single);
    view_remove(target_view, 0, double);

    // Turned off mid-drag, then on again: nothing from that drag.
    let pan = make("UIPanGestureRecognizer");
    view_add(target_view, 0, pan);
    touch(804, Phase::Began, point(50.0, 50.0));
    set_enabled(pan, 0, 0);
    touch(804, Phase::Moved, point(90.0, 50.0));
    set_enabled(pan, 0, 1);
    touch(804, Phase::Moved, point(120.0, 50.0));
    touch(804, Phase::Ended, point(120.0, 50.0));
    assert!(take_wait().iter().all(|entry| entry.0 != pan), "off during the touch");

    // Scaled 2x: 30 window points are 15 in the view, minus the 10-point hysteresis.
    let selector = runtime::sel("setTransform:");
    let set_transform: extern "C" fn(Id, Sel, Transform) =
        unsafe { std::mem::transmute(runtime::imp_for(target_view, selector).unwrap()) };
    set_transform(
        target_view,
        selector,
        Transform {
            a: 2.0,
            b: 0.0,
            c: 0.0,
            d: 2.0,
            tx: 0.0,
            ty: 0.0,
        },
    );
    touch(805, Phase::Began, point(50.0, 50.0));
    touch(805, Phase::Moved, point(80.0, 50.0));
    assert_eq!(translation_in_view(pan, 0, target_view), point(5.0, 0.0));
    assert_eq!(translation_in_view(pan, 0, 0), point(10.0, 0.0), "the window's points");
    set_translation(pan, 0, point(0.0, 0.0), target_view);
    touch(805, Phase::Moved, point(90.0, 50.0));
    assert_eq!(translation_in_view(pan, 0, target_view), point(5.0, 0.0));
    touch(805, Phase::Ended, point(90.0, 50.0));
    view_remove(target_view, 0, pan);
    take_wait();
}

/// Checks swipe direction evaluation under a rotated view transform.
#[own_test]
fn swipes_go_the_way_their_view_sees() {
    // LandscapeRight: window points mapped to an upright controller view.
    let turned = Transform {
        a: 0.0,
        b: -1.0,
        c: 1.0,
        d: 0.0,
        tx: 0.0,
        ty: 0.0,
    };
    let settings = |direction| Settings {
        taps_before: 0,
        taps: 1,
        touches: 1,
        min_touches: 1,
        max_touches: isize::MAX,
        direction,
        press: 0.5,
        movement: 10.0,
        view_from_window: turned,
    };
    let mut right = Recognizer::new(Kind::Swipe);
    step(&mut right, &settings(1), Phase::Began, &[(1, point(100.0, 100.0))], 0.0);
    assert!(
        step(&mut right, &settings(1), Phase::Moved, &[(1, point(100.0, 160.0))], 0.1).recognized,
        "right on screen"
    );
    let mut down = Recognizer::new(Kind::Swipe);
    step(&mut down, &settings(8), Phase::Began, &[(1, point(100.0, 100.0))], 0.0);
    assert!(
        !step(&mut down, &settings(8), Phase::Moved, &[(1, point(100.0, 160.0))], 0.1).recognized,
        "not down on screen"
    );
}

/// Checks multi-tap gap timing, swipe distance thresholds, and pinch scaling.
#[own_test]
fn multi_taps_count_their_taps() {
    let settings = |taps| Settings {
        taps_before: 0,
        taps,
        touches: 1,
        min_touches: 1,
        max_touches: isize::MAX,
        direction: 1,
        press: 0.5,
        movement: 10.0,
        view_from_window: IDENTITY,
    };
    let mut double = Recognizer::new(Kind::Tap);
    let location = point(5.0, 5.0);
    step(&mut double, &settings(2), Phase::Began, &[(1, location)], 0.0);
    let first = step(&mut double, &settings(2), Phase::Ended, &[(1, location)], 0.1);
    assert!(!first.tell && first.tap_gap, "waits for the next tap");
    step(&mut double, &settings(2), Phase::Began, &[(1, location)], 0.2);
    assert!(step(&mut double, &settings(2), Phase::Ended, &[(1, location)], 0.3).recognized);
    let mut slow = Recognizer::new(Kind::Tap);
    step(&mut slow, &settings(2), Phase::Began, &[(1, location)], 0.0);
    step(&mut slow, &settings(2), Phase::Ended, &[(1, location)], 0.1);
    step(&mut slow, &settings(2), Phase::Began, &[(1, location)], 1.0);
    assert!(
        !step(&mut slow, &settings(2), Phase::Ended, &[(1, location)], 1.1).recognized,
        "too slow"
    );
    // A swipe right: 50 points mostly across, quickly.
    let mut swipe = Recognizer::new(Kind::Swipe);
    step(&mut swipe, &settings(1), Phase::Began, &[(1, point(0.0, 0.0))], 0.0);
    assert!(!step(&mut swipe, &settings(1), Phase::Moved, &[(1, point(30.0, 2.0))], 0.1).recognized);
    assert!(step(&mut swipe, &settings(1), Phase::Moved, &[(1, point(60.0, 5.0))], 0.2).recognized);
    // A pinch: two fingers spreading to twice as far apart.
    let mut pinch = Recognizer::new(Kind::Pinch);
    step(&mut pinch, &settings(1), Phase::Began, &[(1, point(0.0, 0.0))], 0.0);
    step(&mut pinch, &settings(1), Phase::Began, &[(2, point(20.0, 0.0))], 0.0);
    assert!(step(&mut pinch, &settings(1), Phase::Moved, &[(2, point(40.0, 0.0))], 0.1).recognized);
    assert!((pinch.scale - 2.0).abs() < 1e-9);
}

/// Checks incremental pinch and rotation rebasing after games reset scale or rotation.
#[own_test]
fn pinch_and_rotation_count_from_scale_the_game_set() {
    let settings = Settings {
        taps_before: 0,
        taps: 1,
        touches: 1,
        min_touches: 1,
        max_touches: isize::MAX,
        direction: 1,
        press: 0.5,
        movement: 10.0,
        view_from_window: IDENTITY,
    };
    let mut pinch = Recognizer::new(Kind::Pinch);
    step(&mut pinch, &settings, Phase::Began, &[(1, point(0.0, 0.0))], 0.0);
    step(&mut pinch, &settings, Phase::Began, &[(2, point(20.0, 0.0))], 0.0);
    step(&mut pinch, &settings, Phase::Moved, &[(2, point(40.0, 0.0))], 0.1);
    assert!((pinch.scale - 2.0).abs() < 1e-9);
    set_spread_value(&mut pinch, 1.0);
    step(&mut pinch, &settings, Phase::Moved, &[(2, point(60.0, 0.0))], 0.2);
    assert!(
        (pinch.scale - 1.5).abs() < 1e-9,
        "40 to 60 points apart since it was set: {}",
        pinch.scale
    );
    step(&mut pinch, &settings, Phase::Began, &[(3, point(100.0, 100.0))], 0.3);
    step(&mut pinch, &settings, Phase::Moved, &[(2, point(60.0, 0.0))], 0.35);
    assert!((pinch.scale - 1.5).abs() < 1e-9, "a third finger: {}", pinch.scale);
    step(&mut pinch, &settings, Phase::Ended, &[(2, point(60.0, 0.0))], 0.8);
    assert_eq!(pinch.state, ENDED);
    assert_eq!(pinch.velocity.x, 0.0, "held still before lifting");

    let mut turn = Recognizer::new(Kind::Rotation);
    step(&mut turn, &settings, Phase::Began, &[(1, point(0.0, 0.0))], 0.0);
    step(&mut turn, &settings, Phase::Began, &[(2, point(10.0, 0.0))], 0.0);
    step(&mut turn, &settings, Phase::Moved, &[(2, point(0.0, 10.0))], 0.1);
    assert!((turn.rotation - std::f64::consts::FRAC_PI_2).abs() < 1e-9);
    set_spread_value(&mut turn, 0.0);
    step(&mut turn, &settings, Phase::Moved, &[(2, point(-10.0, 0.0))], 0.2);
    assert!(
        (turn.rotation - std::f64::consts::FRAC_PI_2).abs() < 1e-9,
        "a quarter turn since it was set: {}",
        turn.rotation
    );
}

/// Verifies that a second pinch on the same recognizer resets and starts from scale `1.0`.
#[own_test]
fn new_pinch_starts_from_scale_one() {
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    run_loop::as_main(run_new_pinch_from_scale_one);
}

fn run_new_pinch_from_scale_one() {
    let target_view = runtime::send(runtime::class_named("UIView"), "alloc", &[]);
    send_rect(target_view, "initWithFrame:", Rect::new(0.0, 0.0, 300.0, 300.0));
    let pinch = runtime::send(
        runtime::alloc_instance(runtime::class_named("UIPinchGestureRecognizer")),
        "init",
        &[],
    );
    view_add(target_view, 0, pinch);
    let touch = |finger: i32, phase: Phase, location: Point| touch_changed(target_view, 0, finger, phase, location);
    // First pinch: fingers 100 points apart, spreading to 300.
    touch(901, Phase::Began, point(100.0, 100.0));
    touch(902, Phase::Began, point(200.0, 100.0));
    touch(902, Phase::Moved, point(300.0, 100.0));
    assert!(
        (scale(pinch, 0) - 2.0).abs() < 1e-9,
        "100 to 200 points: {}",
        scale(pinch, 0)
    );
    touch(902, Phase::Moved, point(400.0, 100.0));
    assert!(
        (scale(pinch, 0) - 3.0).abs() < 1e-9,
        "100 to 300 points: {}",
        scale(pinch, 0)
    );
    touch(901, Phase::Ended, point(100.0, 100.0));
    touch(902, Phase::Ended, point(400.0, 100.0));
    assert_eq!(state(pinch, 0), POSSIBLE, "ready for the next pinch");
    // Second pinch: again 100 points apart, then 50 more.
    touch(903, Phase::Began, point(100.0, 100.0));
    touch(904, Phase::Began, point(200.0, 100.0));
    touch(904, Phase::Moved, point(250.0, 100.0));
    assert!(
        (scale(pinch, 0) - 1.5).abs() < 1e-9,
        "100 to 150 points since this pinch began: {}",
        scale(pinch, 0)
    );
    touch(903, Phase::Ended, point(100.0, 100.0));
    touch(904, Phase::Ended, point(250.0, 100.0));
    view_remove(target_view, 0, pinch);
}

/// Checks that every gesture method has a 32-bit signature row in `framework_selectors.tsv`.
#[own_test]
fn every_gesture_method_has_32_bit_row() {
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    let table = crate::iphone_32bit::objects::selectors::FrameworkSelectors::builtin();
    let classes = [
        "UIGestureRecognizer",
        "UITapGestureRecognizer",
        "UIPanGestureRecognizer",
        "UISwipeGestureRecognizer",
        "UILongPressGestureRecognizer",
        "UIPinchGestureRecognizer",
        "UIRotationGestureRecognizer",
    ];
    let mut missing = Vec::new();
    let runtime_state = lock();
    for name in classes {
        let class = runtime_state.by_name[name];
        for &selector_id in runtime_state.classes[&class].methods.keys() {
            let selector = runtime_state.sel_name(selector_id);
            if table.get(&selector).is_none() {
                missing.push(format!("-[{name} {selector}]"));
            }
        }
    }
    for selector in [
        "addGestureRecognizer:",
        "removeGestureRecognizer:",
        "gestureRecognizers",
        "setGestureRecognizers:",
    ] {
        if table.get(selector).is_none() {
            missing.push(format!("-[UIView {selector}]"));
        }
    }
    missing.sort();
    assert!(missing.is_empty(), "no framework_selectors.tsv row for {missing:?}");
}
