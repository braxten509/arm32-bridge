//! Unit tests for `performSelector` on threads, run-loop modes, cancellation, and thread exit.
//!
//! Run under `cargo test` for `crate::apple::core_data::run_loop`. Uses `super::{clock, loop_core,
//! perform, thread, timer}`, `crate::apple::core_data::{collections, string}`,
//! `crate::apple::shared::object`, `crate::apple_objects::runtime`, and `crate::loader::run`.
//!
//! Main parts, in order: thread/retain/mode callback fixtures, thread perform and mode tests,
//! retention and cancel-reentrancy tests, ended-thread cleanup tests, and `modes:` filter tests.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{mpsc, Mutex, Once};
use std::time::Duration;

use super::clock::now;
use super::loop_core::{
    cf_run_loop_run_in_mode, current_loop, run_loop_current_mode, run_loop_object, run_loop_until,
    run_this_threads_loop_briefly, Loop,
};
use super::perform::{cancel_previous_matching, perform_after_delay, perform_pending};
use super::thread::{new_thread, CURRENT_THREAD};
use super::timer::timer_scheduled;
use super::DEFAULT_MODE;
use crate::apple::core_data::{collections, string};
use crate::apple::shared::object::{define_class, methods};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::loader::run;

static HEARD: Mutex<Vec<(String, Id)>> = Mutex::new(Vec::new());
static STOP: AtomicBool = AtomicBool::new(false);
static MODE_SEEN: Mutex<Vec<String>> = Mutex::new(Vec::new());
static COUNTS: Mutex<Vec<(Id, isize)>> = Mutex::new(Vec::new());
static COUNTS_WHEN_RUN: Mutex<Vec<(isize, isize)>> = Mutex::new(Vec::new());
static GO: AtomicBool = AtomicBool::new(false);
static REENTER_TARGET: AtomicUsize = AtomicUsize::new(0);
static KEEP_ALIVE_GO: AtomicBool = AtomicBool::new(false);
static RAN_FOR_ENDED: AtomicBool = AtomicBool::new(false);
static END_NOW: AtomicBool = AtomicBool::new(false);
static MODE_HEARD: Mutex<Vec<String>> = Mutex::new(Vec::new());
static WORKER_MODES: [Mutex<&str>; 2] = [Mutex::new(DEFAULT_MODE), Mutex::new(DEFAULT_MODE)];

fn wait_for(condition: impl Fn() -> bool) -> bool {
    let deadline = now() + 5.0;
    while !condition() && now() < deadline {
        std::thread::sleep(Duration::from_millis(5));
    }
    condition()
}

fn heard() -> Vec<String> {
    std::mem::take(&mut *HEARD.lock().unwrap())
        .into_iter()
        .map(|(text, _)| text)
        .collect()
}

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

extern "C" fn note(_this: Id, _: Sel, text: Id) {
    HEARD.lock().unwrap().push((
        string::get(text),
        runtime::send(runtime::class_named("NSThread"), "currentThread", &[]),
    ));
}

extern "C" fn serve(_this: Id, _: Sel, _: Id) {
    while !STOP.load(Ordering::Relaxed) {
        run_loop_until(current_loop(), Some(now() + 0.02), true, DEFAULT_MODE);
    }
}

extern "C" fn record_current_mode(_this: Id, _: Sel, _: Id) {
    let run_loop = runtime::send(runtime::class_named("NSRunLoop"), "currentRunLoop", &[]);
    let mode = runtime::send(run_loop, "currentMode", &[]);
    MODE_SEEN
        .lock()
        .unwrap()
        .push(if mode == 0 { "nil".into() } else { string::get(mode) });
}

extern "C" fn counted_retain(this: Id, _: Sel) -> Id {
    change(this, 1);
    this
}

extern "C" fn counted_release(this: Id, _: Sel) {
    change(this, -1);
}

extern "C" fn check(this: Id, _: Sel, argument: Id) {
    COUNTS_WHEN_RUN
        .lock()
        .unwrap()
        .push((count_of(this), count_of(argument)));
}

extern "C" fn serve_later(_this: Id, _: Sel, _: Id) {
    while !GO.load(Ordering::Relaxed) {
        std::thread::sleep(Duration::from_millis(5));
    }
    loop {
        run_loop_until(current_loop(), Some(now() + 0.02), true, DEFAULT_MODE);
    }
}

extern "C" fn noop_fired(_this: Id, _: Sel, _timer: Id) {}

/// Argument whose `-isEqual:` cancels another target's delayed performs.
extern "C" fn reentrant_is_equal(_this: Id, _: Sel, _other: Id) -> bool {
    runtime::send(
        runtime::class_named("NSObject"),
        "cancelPreviousPerformRequestsWithTarget:",
        &[REENTER_TARGET.load(Ordering::SeqCst)],
    );
    false
}

extern "C" fn keep_alive_then_end(this: Id, _: Sel, _: Id) {
    timer_scheduled(
        runtime::class_named("NSTimer"),
        0,
        30.0,
        this,
        runtime::sel("check:"),
        this,
        1,
    );
    run_loop_until(current_loop(), Some(now() + 0.01), true, DEFAULT_MODE);
    while !KEEP_ALIVE_GO.load(Ordering::SeqCst) {
        std::thread::sleep(Duration::from_millis(5));
    }
}

extern "C" fn never_run(_this: Id, _: Sel, _: Id) {
    RAN_FOR_ENDED.store(true, Ordering::SeqCst);
}

extern "C" fn end_later(_this: Id, _: Sel, _: Id) {
    while !END_NOW.load(Ordering::SeqCst) {
        std::thread::sleep(Duration::from_millis(5));
    }
}

extern "C" fn end_now(_this: Id, _: Sel, _: Id) {}

extern "C" fn note_mode(_this: Id, _: Sel, text: Id) {
    MODE_HEARD.lock().unwrap().push(string::get(text));
}

extern "C" fn serve_in_mode(_this: Id, _: Sel, which: Id) {
    loop {
        let mode = *WORKER_MODES[which].lock().unwrap();
        cf_run_loop_run_in_mode(string::make(mode), 0.02, 1);
    }
}

fn modes_setup(which: usize, tag: &'static str) -> (impl Fn(&str, Id, u8), impl Fn() -> Vec<String>) {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        run::setup();
        let class = define_class("PerformModesTarget", "NSObject", 8);
        methods(
            class,
            &[("note:", note_mode as usize), ("serveInMode:", serve_in_mode as usize)],
        );
    });
    let class = runtime::class_named("PerformModesTarget");
    let target = runtime::send(runtime::send(class, "alloc", &[]), "init", &[]);
    let thread_class = runtime::class_named("NSThread");
    let worker = runtime::send(
        runtime::send(thread_class, "alloc", &[]),
        "initWithTarget:selector:object:",
        &[target, runtime::sel("serveInMode:"), which],
    );
    runtime::send(worker, "start", &[]);
    let perform = move |text: &str, modes: Id, wait: u8| {
        let selector = runtime::sel("performSelector:onThread:withObject:waitUntilDone:modes:");
        let perform_method: extern "C" fn(Id, Sel, Sel, Id, Id, u8, Id) =
            unsafe { std::mem::transmute(runtime::imp_for(target, selector).unwrap()) };
        perform_method(
            target,
            selector,
            runtime::sel("note:"),
            worker,
            string::make(&format!("{tag}{text}")),
            wait,
            modes,
        );
    };
    let heard = move || {
        let mut all = MODE_HEARD.lock().unwrap();
        let (mine, others): (Vec<String>, Vec<String>) = all.drain(..).partition(|text| text.starts_with(tag));
        *all = others;
        mine.into_iter().map(|text| text[tag.len()..].to_string()).collect()
    };
    (perform, heard)
}

fn mode_array(names: &[&str]) -> Id {
    collections::array_from(&names.iter().map(|name| string::make(name)).collect::<Vec<_>>())
}

/// `performSelector:onThread:withObject:waitUntilDone:` executes inline or on the target thread's loop.
#[test]
fn messages_performed_on_thread_run_on_its_run_loop() {
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    let class = define_class("PerformTestTarget", "NSObject", 8);
    methods(class, &[("note:", note as usize), ("serve:", serve as usize)]);
    let target = runtime::send(runtime::send(class, "alloc", &[]), "init", &[]);
    let thread_class = runtime::class_named("NSThread");
    let here = runtime::send(thread_class, "currentThread", &[]);
    let perform = |thread_object: Id, text: &str, wait: usize| {
        let selector = runtime::sel("performSelector:onThread:withObject:waitUntilDone:");
        let implementation = runtime::imp_for(target, selector)
            .expect("-[NSObject performSelector:onThread:withObject:waitUntilDone:] is missing");
        let method: extern "C" fn(Id, Sel, Sel, Id, Id, u8) = unsafe { std::mem::transmute(implementation) };
        method(
            target,
            selector,
            runtime::sel("note:"),
            thread_object,
            string::make(text),
            wait as u8,
        );
    };
    perform(here, "now", 1);
    assert_eq!(heard(), ["now"], "this thread, waiting: done at once");

    let worker = runtime::send(
        runtime::send(thread_class, "alloc", &[]),
        "initWithTarget:selector:object:",
        &[target, runtime::sel("serve:"), 0],
    );
    runtime::send(worker, "start", &[]);
    perform(worker, "there", 1);
    let done = std::mem::take(&mut *HEARD.lock().unwrap());
    assert_eq!(
        done.iter()
            .map(|(text, thread_object)| (text.as_str(), *thread_object))
            .collect::<Vec<_>>(),
        [("there", worker)],
        "run by the worker's loop before the call returned"
    );
    perform(worker, "soon", 0);
    let deadline = now() + 5.0;
    while HEARD.lock().unwrap().is_empty() && now() < deadline {
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(heard(), ["soon"]);
    STOP.store(true, Ordering::Relaxed);
}

/// `-currentMode` returns the active mode while running and `nil` outside a run.
#[test]
fn run_loop_tells_the_mode_it_runs_in() {
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    let class = define_class("ModeTestTarget", "NSObject", 8);
    methods(class, &[("noteMode:", record_current_mode as usize)]);
    std::thread::spawn(move || {
        CURRENT_THREAD.with(|cell| cell.set(new_thread(0, 0, 0)));
        let target = runtime::send(runtime::send(class, "alloc", &[]), "init", &[]);
        record_current_mode(target, 0, 0);
        let selector = runtime::sel("performSelector:withObject:afterDelay:");
        let implementation = runtime::imp_for(target, selector).expect("performSelector:withObject:afterDelay:");
        let method: extern "C" fn(Id, Sel, Sel, Id, f64) = unsafe { std::mem::transmute(implementation) };
        method(target, selector, runtime::sel("noteMode:"), 0, 0.0);
        run_this_threads_loop_briefly();
        record_current_mode(target, 0, 0);
    })
    .join()
    .unwrap();
    assert_eq!(*MODE_SEEN.lock().unwrap(), ["nil", "kCFRunLoopDefaultMode", "nil"]);
}

/// `perform_pending` reports true for queued delayed performs until cancelled.
#[test]
fn delayed_perform_is_known_to_be_waiting_until_cancelled() {
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    let class = define_class("PendingTestTarget", "NSObject", 8);
    methods(class, &[("noteMode:", record_current_mode as usize)]);
    let target = runtime::send(runtime::send(class, "alloc", &[]), "init", &[]);
    let note_selector = runtime::sel("noteMode:");
    assert!(!perform_pending(target, note_selector));
    let selector = runtime::sel("performSelector:withObject:afterDelay:");
    let method: extern "C" fn(Id, Sel, Sel, Id, f64) =
        unsafe { std::mem::transmute(runtime::imp_for(target, selector).unwrap()) };
    method(target, selector, note_selector, 0, 30.0);
    assert!(perform_pending(target, note_selector), "waiting");
    assert!(!perform_pending(target, runtime::sel("other:")), "only that selector");
    runtime::send(
        runtime::class_named("NSObject"),
        "cancelPreviousPerformRequestsWithTarget:",
        &[target],
    );
    assert!(!perform_pending(target, note_selector), "cancelled");
}

/// `-currentMode` returns pointer-stable objects for both built-in and custom mode names.
#[test]
fn run_loop_mode_is_the_same_object_every_time() {
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    static MODE_LOOP: Loop = Loop::new();
    let object = run_loop_object(&MODE_LOOP);
    *MODE_LOOP.mode.lock().unwrap() = Some("UITrackingRunLoopMode".into());
    assert_eq!(string::get(run_loop_current_mode(object, 0)), "UITrackingRunLoopMode");
    *MODE_LOOP.mode.lock().unwrap() = Some("GameMode".into());
    let custom = run_loop_current_mode(object, 0);
    assert_eq!(string::get(custom), "GameMode");
    assert_eq!(
        run_loop_current_mode(object, 0),
        custom,
        "a mode of the game's own keeps its object"
    );
    *MODE_LOOP.mode.lock().unwrap() = None;
    assert_eq!(run_loop_current_mode(object, 0), 0, "nil while it isn't running");
}

/// Performed cross-thread messages retain receiver and argument until execution completes.
#[test]
fn performed_message_holds_receiver_and_argument_until_ran() {
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    let class = define_class("PerformCountedTarget", "NSObject", 8);
    methods(
        class,
        &[
            ("retain", counted_retain as usize),
            ("release", counted_release as usize),
            ("check:", check as usize),
            ("serveLater:", serve_later as usize),
        ],
    );
    let make = || {
        let object = runtime::send(runtime::send(class, "alloc", &[]), "init", &[]);
        change(object, 1);
        object
    };
    let (target, argument) = (make(), make());
    let thread_class = runtime::class_named("NSThread");
    let worker = runtime::send(
        runtime::send(thread_class, "alloc", &[]),
        "initWithTarget:selector:object:",
        &[target, runtime::sel("serveLater:"), 0],
    );
    runtime::send(worker, "start", &[]);
    let selector = runtime::sel("performSelector:onThread:withObject:waitUntilDone:");
    let perform: extern "C" fn(Id, Sel, Sel, Id, Id, u8) =
        unsafe { std::mem::transmute(runtime::imp_for(target, selector).unwrap()) };
    let held_by_thread = count_of(target) - 1;
    perform(target, selector, runtime::sel("check:"), worker, argument, 0);
    runtime::send(target, "release", &[]);
    runtime::send(argument, "release", &[]);
    GO.store(true, Ordering::Relaxed);
    assert!(
        wait_for(|| !COUNTS_WHEN_RUN.lock().unwrap().is_empty()),
        "the message never ran"
    );
    let (target_count, argument_count) = COUNTS_WHEN_RUN.lock().unwrap()[0];
    assert!(
        target_count > held_by_thread && argument_count > 0,
        "released before it ran: counts {target_count}, {argument_count}"
    );
    assert!(
        wait_for(|| count_of(target) == held_by_thread && count_of(argument) == 0),
        "not released after running: counts {}, {}",
        count_of(target),
        count_of(argument)
    );
}

/// Cancelling performs invokes `-isEqual:` outside timer locks so re-entrant cancels do not hang.
#[test]
fn reentrant_is_equal_that_cancels_performs_does_not_hang() {
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    let target_class = define_class("CancelReentryTarget", "NSObject", 8);
    methods(target_class, &[("fired:", noop_fired as usize)]);
    let argument_class = define_class("CancelReentryArgument", "NSObject", 8);
    methods(argument_class, &[("isEqual:", reentrant_is_equal as usize)]);
    let create = |class: Class| runtime::send(runtime::send(class, "alloc", &[]), "init", &[]);
    let (target, other_target, argument, other) = (
        create(target_class),
        create(target_class),
        create(argument_class),
        create(target_class),
    );
    REENTER_TARGET.store(other_target, Ordering::SeqCst);
    std::thread::spawn(move || {
        CURRENT_THREAD.with(|cell| cell.set(new_thread(0, 0, 0)));
        perform_after_delay(target, 0, runtime::sel("fired:"), argument, 30.0);
    })
    .join()
    .unwrap();
    let (finished, done) = mpsc::channel();
    std::thread::spawn(move || {
        cancel_previous_matching(0, 0, target, runtime::sel("fired:"), other);
        let _ = finished.send(());
    });
    assert!(done.recv_timeout(Duration::from_secs(5)).is_ok(), "the cancel hung");
    assert!(
        perform_pending(target, runtime::sel("fired:")),
        "not equal: still waiting"
    );
}

/// When an `NSThread` finishes, its run loop invalidates timers and releases their targets.
#[test]
fn thread_timers_release_targets_when_thread_ends() {
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    let class = define_class("TimerThreadEndTarget", "NSObject", 8);
    methods(
        class,
        &[
            ("retain", counted_retain as usize),
            ("release", counted_release as usize),
            ("check:", check as usize),
            ("keepAliveThenEnd:", keep_alive_then_end as usize),
        ],
    );
    let target = runtime::send(runtime::send(class, "alloc", &[]), "init", &[]);
    change(target, 1);
    let thread_class = runtime::class_named("NSThread");
    let worker = runtime::send(
        runtime::send(thread_class, "alloc", &[]),
        "initWithTarget:selector:object:",
        &[target, runtime::sel("keepAliveThenEnd:"), 0],
    );
    runtime::send(worker, "start", &[]);
    assert!(
        wait_for(|| count_of(target) >= 3),
        "the timer holds its target and user info: {}",
        count_of(target)
    );
    KEEP_ALIVE_GO.store(true, Ordering::SeqCst);
    assert!(
        wait_for(|| runtime::send(worker, "isFinished", &[]) & 0xFF != 0),
        "the thread never finished"
    );
    assert!(
        wait_for(|| count_of(target) == 1),
        "the ended thread's timer still holds its target: {}",
        count_of(target)
    );
}

/// Queued and post-exit work targeting an ended thread releases operands and wakes waiters.
#[test]
fn work_for_ended_thread_is_released() {
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    let class = define_class("PerformEndedTarget", "NSObject", 8);
    methods(
        class,
        &[
            ("retain", counted_retain as usize),
            ("release", counted_release as usize),
            ("neverRun:", never_run as usize),
            ("endLater:", end_later as usize),
        ],
    );
    let make = || {
        let object = runtime::send(runtime::send(class, "alloc", &[]), "init", &[]);
        change(object, 1);
        object
    };
    let (target, argument) = (make(), make());
    let thread_class = runtime::class_named("NSThread");
    let worker = runtime::send(
        runtime::send(thread_class, "alloc", &[]),
        "initWithTarget:selector:object:",
        &[target, runtime::sel("endLater:"), 0],
    );
    runtime::send(worker, "start", &[]);
    let baseline = (count_of(target), count_of(argument));
    let selector = runtime::sel("performSelector:onThread:withObject:waitUntilDone:");
    let perform: extern "C" fn(Id, Sel, Sel, Id, Id, u8) =
        unsafe { std::mem::transmute(runtime::imp_for(target, selector).unwrap()) };
    perform(target, selector, runtime::sel("neverRun:"), worker, argument, 0);
    END_NOW.store(true, Ordering::SeqCst);
    assert!(
        wait_for(|| (count_of(target), count_of(argument)) == baseline),
        "work queued for an ended thread still holds its objects"
    );
    let (finished, done) = mpsc::channel();
    std::thread::spawn(move || {
        perform(target, selector, runtime::sel("neverRun:"), worker, argument, 1);
        let _ = finished.send(());
    });
    assert!(
        done.recv_timeout(Duration::from_secs(5)).is_ok(),
        "a caller waiting for an ended thread never went on"
    );
    assert_eq!((count_of(target), count_of(argument)), baseline);
    assert!(!RAN_FOR_ENDED.load(Ordering::SeqCst), "an ended thread ran work");
}

/// Work sent to a thread that exited before anything was ever queued discards cleanly too.
#[test]
fn work_for_already_ended_thread_is_released() {
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    let class = define_class("PerformEarlyEndTarget", "NSObject", 8);
    methods(
        class,
        &[
            ("retain", counted_retain as usize),
            ("release", counted_release as usize),
            ("neverRun:", never_run as usize),
            ("endNow:", end_now as usize),
        ],
    );
    let make = || {
        let object = runtime::send(runtime::send(class, "alloc", &[]), "init", &[]);
        change(object, 1);
        object
    };
    let (target, argument) = (make(), make());
    let thread_class = runtime::class_named("NSThread");
    let worker = runtime::send(
        runtime::send(thread_class, "alloc", &[]),
        "initWithTarget:selector:object:",
        &[target, runtime::sel("endNow:"), 0],
    );
    runtime::send(worker, "start", &[]);
    assert!(
        wait_for(|| runtime::send(worker, "isFinished", &[]) & 0xFF != 0),
        "the thread never finished"
    );
    let baseline = (count_of(target), count_of(argument));
    let selector = runtime::sel("performSelector:onThread:withObject:waitUntilDone:");
    let perform: extern "C" fn(Id, Sel, Sel, Id, Id, u8) =
        unsafe { std::mem::transmute(runtime::imp_for(target, selector).unwrap()) };
    perform(target, selector, runtime::sel("neverRun:"), worker, argument, 0);
    assert_eq!(
        (count_of(target), count_of(argument)),
        baseline,
        "work for an ended thread holds its objects"
    );
    let (finished, done) = mpsc::channel();
    std::thread::spawn(move || {
        perform(target, selector, runtime::sel("neverRun:"), worker, argument, 1);
        let _ = finished.send(());
    });
    assert!(
        done.recv_timeout(Duration::from_secs(5)).is_ok(),
        "a caller waiting for an ended thread never went on"
    );
    assert_eq!((count_of(target), count_of(argument)), baseline);
    assert!(!RAN_FOR_ENDED.load(Ordering::SeqCst), "an ended thread ran work");
}

/// `modes:` with `nil` or an empty array does nothing; common modes include default mode.
#[test]
fn performed_messages_with_nil_or_no_modes_do_nothing() {
    let (perform, heard) = modes_setup(0, "a:");
    perform("nil", 0, 1);
    perform("none", mode_array(&[]), 1);
    std::thread::sleep(Duration::from_millis(200));
    assert!(heard().is_empty(), "nil or no modes: not performed");
    perform("common", mode_array(&["kCFRunLoopCommonModes"]), 1);
    assert_eq!(heard(), ["common"], "the default mode is a common mode");
}

/// A message for named modes waits until the target thread runs its loop in one of those modes.
#[test]
fn performed_messages_with_modes_run_only_in_those_modes() {
    let (perform, heard) = modes_setup(1, "b:");
    perform("other", mode_array(&["TestOtherMode"]), 0);
    std::thread::sleep(Duration::from_millis(300));
    assert!(
        heard().is_empty(),
        "not performed while the loop runs in the default mode"
    );
    *WORKER_MODES[1].lock().unwrap() = "TestOtherMode";
    assert!(
        wait_for(|| MODE_HEARD.lock().unwrap().iter().any(|text| text.starts_with("b:"))),
        "never performed in its mode"
    );
    assert_eq!(heard(), ["other"]);
}
