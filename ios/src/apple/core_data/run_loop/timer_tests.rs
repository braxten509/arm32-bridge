//! Unit tests for `NSTimer` and `CADisplayLink` retention, ordering, modes, and tracking.
//!
//! Run under `cargo test` for `crate::apple::core_data::run_loop`. Uses `super::{clock, loop_core,
//! perform, timer}`, `crate::apple::core_data::string`, `crate::apple::shared::object`,
//! `crate::apple_objects::runtime`, `crate::apple::screens::controls`, and `crate::loader::run`.
//!
//! Main parts, in order: retain-count and timer callback fixtures, target retention tests,
//! due-date/slow-frame ordering tests, and mode/scroll-tracking tests.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, Once};

use super::clock::now;
use super::loop_core::{run_loop_add_timer, run_loop_object, run_loop_until, Loop, ALREADY_OVER};
use super::perform::perform_after_delay;
use super::timer::{
    asked_at_once_here, display_link_add_to_run_loop, display_link_remove, display_link_with_target, timer,
    timer_unscheduled,
};
use super::{COMMON_MODES, DEFAULT_MODE};
use crate::apple::core_data::string;
use crate::apple::shared::object::{define_class, methods};
use crate::apple_objects::runtime::{self, Id, Sel};
use crate::loader::run;

static COUNTS: Mutex<Vec<(Id, isize)>> = Mutex::new(Vec::new());
static COUNTS_AFTER_STOP: Mutex<Vec<isize>> = Mutex::new(Vec::new());
static FIRED: Mutex<Vec<Id>> = Mutex::new(Vec::new());
/// The slow frame timer's period, far longer than any test run.
const SLOW_FRAME_SECONDS: f64 = 1000.0;
static SLOW_LOOP: Loop = Loop::new();
static SLOW_HEARD: Mutex<Vec<&'static str>> = Mutex::new(Vec::new());
static MODE_FIRED: AtomicUsize = AtomicUsize::new(0);
static OTHER_LOOP_FIRED: AtomicUsize = AtomicUsize::new(0);
static TRACKING_FIRED: AtomicUsize = AtomicUsize::new(0);
static DEFAULT_FIRED: AtomicUsize = AtomicUsize::new(0);

fn count_of(object: Id) -> isize {
    COUNTS
        .lock()
        .unwrap()
        .iter()
        .find(|(entry, _)| *entry == object)
        .map_or(0, |entry| entry.1)
}

fn change(object: Id, delta: isize) {
    let mut counts = COUNTS.lock().unwrap();
    match counts.iter_mut().find(|(entry, _)| *entry == object) {
        Some(entry) => entry.1 += delta,
        None => counts.push((object, delta)),
    }
}

extern "C" fn counted_retain(this: Id, _: Sel) -> Id {
    change(this, 1);
    this
}

extern "C" fn counted_release(this: Id, _: Sel) {
    change(this, -1);
}

extern "C" fn noop_check(_this: Id, _: Sel, _argument: Id) {}

extern "C" fn stop_and_check(this: Id, _: Sel, timer_object: Id) {
    runtime::send(timer_object, "invalidate", &[]);
    COUNTS_AFTER_STOP.lock().unwrap().push(count_of(this));
}

extern "C" fn fired(_this: Id, _: Sel, timer_object: Id) {
    FIRED.lock().unwrap().push(timer_object);
}

/// Stands for a game frame that outlasts its repeating timer and queues an at-once timer.
extern "C" fn slow_frame(this: Id, _: Sel, _timer: Id) {
    let first = SLOW_HEARD.lock().unwrap().is_empty();
    SLOW_HEARD.lock().unwrap().push("frame");
    if first {
        // Running the loop nested inside the timer callback must not re-fire this timer.
        run_loop_until(&SLOW_LOOP, Some(ALREADY_OVER), true, DEFAULT_MODE);
        let at_once = timer_unscheduled(
            runtime::class_named("NSTimer"),
            0,
            0.0,
            this,
            runtime::sel("slowDone:"),
            0,
            0,
        );
        // Due already, rather than 0.1 ms from now.
        timer(at_once).fire_at = now() - 0.001;
        run_loop_add_timer(run_loop_object(&SLOW_LOOP), 0, at_once, 0);
    }
}

extern "C" fn slow_done(_this: Id, _: Sel, _timer: Id) {
    SLOW_HEARD.lock().unwrap().push("done");
}

extern "C" fn mode_fired(_this: Id, _: Sel, _timer: Id) {
    MODE_FIRED.fetch_add(1, Ordering::SeqCst);
}

extern "C" fn other_loop_fired(_this: Id, _: Sel, _timer: Id) {
    OTHER_LOOP_FIRED.fetch_add(1, Ordering::SeqCst);
}

extern "C" fn tracking_fired(_this: Id, _: Sel, _timer: Id) {
    TRACKING_FIRED.fetch_add(1, Ordering::SeqCst);
}

extern "C" fn default_fired(_this: Id, _: Sel, _timer: Id) {
    DEFAULT_FIRED.fetch_add(1, Ordering::SeqCst);
}

/// Timers, display links, and delayed performs retain target/userInfo until invalidated or cancelled.
#[own_test]
fn timers_hold_their_target_until_invalidated() {
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    let class = define_class("TimerCountedTarget", "NSObject", 8);
    methods(
        class,
        &[
            ("retain", counted_retain as usize),
            ("release", counted_release as usize),
            ("check:", noop_check as usize),
        ],
    );
    let make = || {
        let object = runtime::send(runtime::send(class, "alloc", &[]), "init", &[]);
        change(object, 1);
        object
    };
    let (target, info) = (make(), make());
    let timer_class = runtime::class_named("NSTimer");
    let timer_object = timer_unscheduled(timer_class, 0, 30.0, target, runtime::sel("check:"), info, 0);
    assert_eq!(
        (count_of(target), count_of(info)),
        (2, 2),
        "a timer holds its target and user info"
    );
    runtime::send(timer_object, "invalidate", &[]);
    runtime::send(timer_object, "invalidate", &[]);
    assert_eq!(
        (count_of(target), count_of(info)),
        (1, 1),
        "let go of once, when invalidated"
    );
    let link = display_link_with_target(runtime::class_named("CADisplayLink"), 0, target, runtime::sel("check:"));
    assert_eq!(count_of(target), 2, "a display link holds its target");
    runtime::send(link, "invalidate", &[]);
    assert_eq!(count_of(target), 1);
    perform_after_delay(target, 0, runtime::sel("check:"), info, 30.0);
    assert_eq!(
        (count_of(target), count_of(info)),
        (2, 2),
        "a delayed perform holds its target and argument"
    );
    runtime::send(
        runtime::class_named("NSObject"),
        "cancelPreviousPerformRequestsWithTarget:",
        &[target],
    );
    assert_eq!((count_of(target), count_of(info)), (1, 1), "let go of when cancelled");
}

/// A timer retains its target across its callback even if the callback invalidates the timer.
#[own_test]
fn timer_holds_its_target_through_its_call() {
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    static STOP_LOOP: Loop = Loop::new();
    let class = define_class("TimerStopTarget", "NSObject", 8);
    methods(
        class,
        &[
            ("retain", counted_retain as usize),
            ("release", counted_release as usize),
            ("stop:", stop_and_check as usize),
        ],
    );
    let timer_class = runtime::class_named("NSTimer");
    let make = || {
        let target = runtime::send(runtime::send(class, "alloc", &[]), "init", &[]);
        change(target, 1);
        let made = timer_unscheduled(timer_class, 0, 30.0, target, runtime::sel("stop:"), 0, 1);
        runtime::send(target, "release", &[]);
        (target, made)
    };
    let (scheduled, made) = make();
    run_loop_add_timer(run_loop_object(&STOP_LOOP), 0, made, 0);
    timer(made).fire_at = now() - 0.01;
    run_loop_until(&STOP_LOOP, Some(ALREADY_OVER), true, DEFAULT_MODE);
    let (fired_by_hand, made) = make();
    runtime::send(made, "fire", &[]);
    assert_eq!(
        *COUNTS_AFTER_STOP.lock().unwrap(),
        [1, 1],
        "the target was let go of during its own call"
    );
    assert_eq!(
        (count_of(scheduled), count_of(fired_by_hand)),
        (0, 0),
        "let go of after it"
    );
}

/// Due timers fire earliest fire date first, and a 0-second timer starts 0.1 ms in the future.
#[own_test]
fn due_timers_fire_earliest_first() {
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    static ORDER_LOOP: Loop = Loop::new();
    let class = define_class("TimerOrderTarget", "NSObject", 8);
    methods(class, &[("fired:", fired as usize)]);
    let target = runtime::send(runtime::send(class, "alloc", &[]), "init", &[]);
    let timer_class = runtime::class_named("NSTimer");
    let later = timer_unscheduled(timer_class, 0, 0.0, target, runtime::sel("fired:"), 0, 0);
    let sooner = timer_unscheduled(timer_class, 0, 0.0, target, runtime::sel("fired:"), 0, 0);
    let base = now();
    timer(later).fire_at = base - 0.01;
    timer(sooner).fire_at = base - 0.02;
    let run_loop = run_loop_object(&ORDER_LOOP);
    for item in [later, sooner] {
        run_loop_add_timer(run_loop, 0, item, 0);
    }
    run_loop_until(&ORDER_LOOP, Some(ALREADY_OVER), true, DEFAULT_MODE);
    assert_eq!(*FIRED.lock().unwrap(), [sooner, later]);
    let before = now();
    let zero = timer_unscheduled(timer_class, 0, 0.0, target, runtime::sel("fired:"), 0, 0);
    assert!(
        timer(zero).fire_at >= before + 0.0001 - 1e-9,
        "a 0 s timer waits 0.1 ms"
    );
}

/// A repeating timer computes its next firing after its callback returns, letting at-once work go first.
#[own_test]
fn at_once_call_in_long_timer_comes_before_next_call() {
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    let class = define_class("TimerSlowFrameTarget", "NSObject", 8);
    methods(
        class,
        &[("slowFrame:", slow_frame as usize), ("slowDone:", slow_done as usize)],
    );
    let target = runtime::send(runtime::send(class, "alloc", &[]), "init", &[]);
    let frames = timer_unscheduled(
        runtime::class_named("NSTimer"),
        0,
        SLOW_FRAME_SECONDS,
        target,
        runtime::sel("slowFrame:"),
        0,
        1,
    );
    run_loop_add_timer(run_loop_object(&SLOW_LOOP), 0, frames, 0);
    // Overdue by a period and a half: a next call counted from before the frame would be due already.
    timer(frames).fire_at = now() - 1.5 * SLOW_FRAME_SECONDS;
    // One turn for the frame, one for what it asked for.
    for _ in 0..2 {
        run_loop_until(&SLOW_LOOP, Some(ALREADY_OVER), true, DEFAULT_MODE);
    }
    runtime::send(frames, "invalidate", &[]);
    let heard = SLOW_HEARD.lock().unwrap().clone();
    assert_eq!(heard.get(..2), Some(&["frame", "done"][..]), "heard {heard:?}");
}

/// Zero-delay delayed performs increment `asked_at_once()`, while positive delays do not.
#[own_test]
fn zero_delay_perform_counts_as_asked_at_once() {
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    let class = define_class("AtOnceTarget", "NSObject", 8);
    methods(class, &[("slowDone:", slow_done as usize)]);
    let target = runtime::send(runtime::send(class, "alloc", &[]), "init", &[]);
    let done = runtime::sel("slowDone:");
    let before = asked_at_once_here();
    perform_after_delay(target, 0, done, 0, 30.0);
    assert_eq!(asked_at_once_here(), before, "a perform for later");
    perform_after_delay(target, 0, done, 0, 0.0);
    assert!(asked_at_once_here() > before, "a perform for no delay");
    runtime::send(
        runtime::class_named("NSObject"),
        "cancelPreviousPerformRequestsWithTarget:",
        &[target],
    );
}

/// Timers fire only in modes they were added to (common modes include the default mode).
#[own_test]
fn timers_fire_only_in_their_modes() {
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    static MODES_LOOP: Loop = Loop::new();
    let class = define_class("TimerModeTarget", "NSObject", 8);
    methods(class, &[("modeFired:", mode_fired as usize)]);
    let target = runtime::send(runtime::send(class, "alloc", &[]), "init", &[]);
    let timer_class = runtime::class_named("NSTimer");
    let run_loop = run_loop_object(&MODES_LOOP);
    let only_mine = timer_unscheduled(timer_class, 0, 0.0, target, runtime::sel("modeFired:"), 0, 0);
    run_loop_add_timer(run_loop, 0, only_mine, string::make("TestTimerMode"));
    timer(only_mine).fire_at = now() - 0.01;
    let turn = |mode: &str| run_loop_until(&MODES_LOOP, Some(ALREADY_OVER), true, mode);
    turn(DEFAULT_MODE);
    assert_eq!(MODE_FIRED.load(Ordering::SeqCst), 0, "not in the default mode");
    turn("TestTimerMode");
    assert_eq!(MODE_FIRED.load(Ordering::SeqCst), 1, "in its own mode");
    let common = timer_unscheduled(timer_class, 0, 0.0, target, runtime::sel("modeFired:"), 0, 0);
    run_loop_add_timer(run_loop, 0, common, string::make(COMMON_MODES));
    timer(common).fire_at = now() - 0.01;
    turn(DEFAULT_MODE);
    assert_eq!(
        MODE_FIRED.load(Ordering::SeqCst),
        2,
        "the common modes take in the default mode"
    );
}

/// Adding a timer already scheduled on one loop to a second loop is ignored.
#[own_test]
fn timer_added_to_second_loop_stays_on_first() {
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    static FIRST: Loop = Loop::new();
    static SECOND: Loop = Loop::new();
    let class = define_class("TimerTwoLoopsTarget", "NSObject", 8);
    methods(class, &[("otherLoopFired:", other_loop_fired as usize)]);
    let target = runtime::send(runtime::send(class, "alloc", &[]), "init", &[]);
    let timer_object = timer_unscheduled(
        runtime::class_named("NSTimer"),
        0,
        0.0,
        target,
        runtime::sel("otherLoopFired:"),
        0,
        0,
    );
    run_loop_add_timer(run_loop_object(&FIRST), 0, timer_object, 0);
    run_loop_add_timer(
        run_loop_object(&SECOND),
        0,
        timer_object,
        string::make("TestSecondLoopMode"),
    );
    timer(timer_object).fire_at = now() - 0.01;
    run_loop_until(&FIRST, Some(ALREADY_OVER), true, "TestSecondLoopMode");
    assert_eq!(
        OTHER_LOOP_FIRED.load(Ordering::SeqCst),
        0,
        "the first loop took on the second's mode"
    );
    run_loop_until(&FIRST, Some(ALREADY_OVER), true, DEFAULT_MODE);
    assert_eq!(
        OTHER_LOOP_FIRED.load(Ordering::SeqCst),
        1,
        "still fires on its first loop"
    );
}

/// Removing a `CADisplayLink` from a loop it is not on leaves its actual loop untouched.
#[own_test]
fn removing_display_link_from_another_loop_leaves_it_on_own() {
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    static OWN: Loop = Loop::new();
    static OTHER: Loop = Loop::new();
    let class = define_class("LinkRemoveTarget", "NSObject", 8);
    methods(class, &[("fired:", fired as usize)]);
    let target = runtime::send(runtime::send(class, "alloc", &[]), "init", &[]);
    let link = display_link_with_target(runtime::class_named("CADisplayLink"), 0, target, runtime::sel("fired:"));
    display_link_add_to_run_loop(link, 0, run_loop_object(&OWN), 0);
    display_link_remove(link, 0, run_loop_object(&OTHER), 0);
    assert!(OWN.timers.lock().unwrap().contains(&link), "taken off its own loop");
    assert_eq!(timer(link).modes, [DEFAULT_MODE]);
    display_link_remove(link, 0, run_loop_object(&OWN), 0);
    assert!(
        !OWN.timers.lock().unwrap().contains(&link),
        "removing from its own loop still works"
    );
}

/// While a scroll view tracks, default-mode timers pause and tracking-mode timers fire.
#[own_test]
fn scroll_tracking_puts_main_loop_in_tracking_mode() {
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    static SCROLL_LOOP: Loop = Loop::new();
    SCROLL_LOOP.mark_main_for_test();
    let class = define_class("TimerTrackingTarget", "NSObject", 8);
    methods(
        class,
        &[
            ("trackingFired:", tracking_fired as usize),
            ("defaultFired:", default_fired as usize),
        ],
    );
    let target = runtime::send(runtime::send(class, "alloc", &[]), "init", &[]);
    let make_due_timer = |selector: &str| {
        let timer_object = timer_unscheduled(
            runtime::class_named("NSTimer"),
            0,
            0.0,
            target,
            runtime::sel(selector),
            0,
            0,
        );
        timer(timer_object).fire_at = now() - 0.01;
        timer_object
    };
    let plain = make_due_timer("defaultFired:");
    run_loop_add_timer(run_loop_object(&SCROLL_LOOP), 0, plain, 0);
    let tracking = make_due_timer("trackingFired:");
    run_loop_add_timer(
        run_loop_object(&SCROLL_LOOP),
        0,
        tracking,
        string::make("UITrackingRunLoopMode"),
    );
    let turn = || run_loop_until(&SCROLL_LOOP, Some(ALREADY_OVER), true, DEFAULT_MODE);
    crate::apple::screens::controls::set_test_tracking(Some(true));
    turn();
    assert_eq!(
        DEFAULT_FIRED.load(Ordering::SeqCst),
        0,
        "a default-mode timer waits while the loop tracks a scroll"
    );
    assert_eq!(
        TRACKING_FIRED.load(Ordering::SeqCst),
        1,
        "a tracking-mode timer fires then"
    );
    crate::apple::screens::controls::set_test_tracking(Some(false));
    turn();
    assert_eq!(
        DEFAULT_FIRED.load(Ordering::SeqCst),
        1,
        "and fires again when the scroll ends"
    );
    crate::apple::screens::controls::set_test_tracking(None);
}
