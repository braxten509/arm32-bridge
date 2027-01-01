//! Unit tests for display-link frame rates, delayed native work, main-queue draining, and commits.
//!
//! Run under `cargo test` for `crate::apple::core_data::run_loop`. Uses `super::{clock, loop_core,
//! timer}`, `crate::apple::shared::counted`, `crate::apple_objects::runtime`,
//! `crate::apple_system::mach::test_blocks`, and `crate::loader::{run, symbols}`.
//!
//! Main parts, in order: display-link refresh/interval and delayed work tests, followed by
//! main-queue turn isolation, unwind recovery, autorelease pool commit-order tests, and stopping a loop.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, Once};

use super::loop_core::{
    post_after, run_loop_until, run_turns, take_due, End, Later, Loop, Work, ALREADY_OVER, AT_COMMIT,
};
use super::test_turns::{as_main, run_main_loop_briefly};
use super::thread::{new_thread, CURRENT_THREAD};
use super::timer::{link_interval, refresh_hz};
use super::DEFAULT_MODE;
use crate::apple::core_data::core_foundation::CFRunLoopObserverContext;
use crate::apple::core_data::string;
use crate::apple::shared::{counted, test_gate};
use crate::apple_objects::runtime;
use crate::apple_system::mach::test_blocks::running;
use crate::loader::{run, symbols};

static MAIN_QUEUE_RAN: Mutex<Vec<&str>> = Mutex::new(Vec::new());

fn ready() {
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
}

fn record_main_queue(label: &'static str) {
    MAIN_QUEUE_RAN.lock().unwrap().push(label);
}

#[own_test]
fn display_link_runs_at_the_screens_top_rate() {
    assert_eq!(refresh_hz(None, Some("120")), 120.0);
    assert_eq!(refresh_hz(Some("90"), Some("120")), 90.0, "the test switch wins");
    assert_eq!(refresh_hz(None, None), 60.0);
    assert_eq!(refresh_hz(Some("x"), Some("0")), 60.0);
}

#[own_test]
fn asking_for_every_second_frame_does_not_slow_the_game() {
    let refresh = 1.0 / 120.0;
    assert_eq!(link_interval(refresh, 2, false), refresh);
    assert_eq!(
        link_interval(refresh, 2, true),
        2.0 * refresh,
        "IOS_FRAME_INTERVAL=1 keeps the game's choice"
    );
}

/// Work posted for later runs on the main loop once its time has come, earliest first.
#[own_test]
fn work_posted_for_later_waits_for_its_time() {
    static ORDER: Mutex<Vec<u8>> = Mutex::new(Vec::new());
    let note = |number: u8, at: f64| Later::new(at, Box::new(move || ORDER.lock().unwrap().push(number)));
    let mut waiting = vec![note(2, 0.15), note(1, 0.05)];
    assert!(take_due(&mut waiting, 0.02).is_empty(), "nothing runs before its time");
    take_due(&mut waiting, 0.5).into_iter().for_each(|work| work());
    assert_eq!(*ORDER.lock().unwrap(), [1, 2]);

    static DUE_RAN: AtomicBool = AtomicBool::new(false);
    static LATE_RAN: AtomicBool = AtomicBool::new(false);
    as_main(|| {
        post_after(0.0, Box::new(|| DUE_RAN.store(true, Ordering::SeqCst)));
        post_after(1000.0, Box::new(|| LATE_RAN.store(true, Ordering::SeqCst)));
        run_main_loop_briefly();
    });
    assert!(DUE_RAN.load(Ordering::SeqCst), "due work runs on the main loop");
    assert!(!LATE_RAN.load(Ordering::SeqCst), "nothing runs before its time");
}

/// A timer created with plain `alloc`/`init` answers like an invalidated timer.
#[own_test]
fn plain_alloc_init_timer_can_be_invalidated() {
    ready();
    let class = runtime::class_named("NSTimer");
    let timer = runtime::send(runtime::send(class, "alloc", &[]), "init", &[]);
    runtime::send(timer, "invalidate", &[]);
    assert_eq!(runtime::send(timer, "isValid", &[]) as u8, 0);
    assert_eq!(runtime::send(timer, "userInfo", &[]), 0);
}

/// Each turn drains only main-queue blocks queued before it, skipping private modes and nesting.
#[own_test]
fn turn_runs_only_main_queue_blocks_queued_before_it() {
    let run_loop: &'static Loop = Box::leak(Box::new(Loop::new()));
    let turn = |mode: &str| run_loop_until(run_loop, Some(ALREADY_OVER), true, mode);
    let second = running(|| record_main_queue("b"));
    run_loop.push(Work::Block(running(move || {
        record_main_queue("a");
        run_loop.push(Work::Block(second));
    })));
    turn("custom");
    assert!(
        MAIN_QUEUE_RAN.lock().unwrap().is_empty(),
        "a main-queue block ran in a private mode"
    );
    turn(DEFAULT_MODE);
    assert_eq!(
        *MAIN_QUEUE_RAN.lock().unwrap(),
        ["a"],
        "the block queued during the drain waits for the next turn"
    );
    turn(DEFAULT_MODE);
    assert_eq!(*MAIN_QUEUE_RAN.lock().unwrap(), ["a", "b"]);
    MAIN_QUEUE_RAN.lock().unwrap().clear();
    run_loop.push(Work::Block(running(move || {
        record_main_queue("c");
        run_loop.push(Work::Native(Box::new(|| record_main_queue("other work"))));
        run_loop_until(run_loop, Some(ALREADY_OVER), false, DEFAULT_MODE);
        record_main_queue("c ends");
    })));
    run_loop.push(Work::Block(running(|| record_main_queue("d"))));
    turn(DEFAULT_MODE);
    assert_eq!(*MAIN_QUEUE_RAN.lock().unwrap(), ["c", "other work", "c ends", "d"]);
}

/// A main-queue block that unwinds still clears the draining flag so later blocks execute.
#[own_test]
fn main_queue_block_that_unwinds_leaves_queue_running() {
    static RAN: AtomicBool = AtomicBool::new(false);
    let run_loop: &'static Loop = Box::leak(Box::new(Loop::new()));
    run_loop.push(Work::Queue(Box::new(|| panic!("a block that unwinds"))));
    let turn = || run_loop_until(run_loop, Some(ALREADY_OVER), true, DEFAULT_MODE);
    assert!(std::panic::catch_unwind(std::panic::AssertUnwindSafe(turn)).is_err());
    run_loop.push(Work::Queue(Box::new(|| RAN.store(true, Ordering::SeqCst))));
    turn();
    assert!(RAN.load(Ordering::SeqCst), "the main queue stayed marked as draining");
}

/// The turn's autorelease pool drains after the commit so autoreleased objects live through it.
#[own_test]
fn turn_autoreleased_object_lives_through_commit() {
    const ISA: usize = 0x7000_0000;
    counted::count_class(ISA);
    let object = symbols::leak([ISA, 0]);
    static ALIVE_AT_COMMIT: AtomicBool = AtomicBool::new(false);
    let run_loop: &'static Loop = Box::leak(Box::new(Loop::new()));
    run_loop.push(Work::Native(Box::new(move || {
        counted::track(object, |_| {});
        counted::autorelease(object);
        AT_COMMIT.with(|cell| {
            *cell.borrow_mut() = Some(Box::new(move || {
                ALIVE_AT_COMMIT.store(counted::count(object).is_some(), Ordering::SeqCst)
            }))
        });
    })));
    run_loop_until(run_loop, Some(ALREADY_OVER), false, DEFAULT_MODE);
    assert!(
        ALIVE_AT_COMMIT.load(Ordering::SeqCst),
        "the pool let go before the commit"
    );
    assert_eq!(counted::count(object), None, "the pool let go after it");
}

/// A run without an end time goes on round after round, until the loop is told to stop.
#[own_test]
fn running_the_loop_goes_on_until_it_is_stopped() {
    static ROUNDS: Mutex<Vec<u8>> = Mutex::new(Vec::new());
    static STOPPED_LOOP: Loop = Loop::new();
    ready();
    let last = || {
        ROUNDS.lock().unwrap().push(2);
        STOPPED_LOOP.stop();
    };
    let first = move || {
        ROUNDS.lock().unwrap().push(1);
        STOPPED_LOOP.push(Work::Native(Box::new(last)));
    };
    STOPPED_LOOP.push(Work::Native(Box::new(first)));
    let end = run_turns(&STOPPED_LOOP, None, false, DEFAULT_MODE, None);
    assert!(matches!(end, End::Stopped));
    assert_eq!(*ROUNDS.lock().unwrap(), [1, 2], "both rounds ran before the loop ended");
}

/// Stopping a loop affects only its innermost run and is not cleared by a nested run.
#[own_test]
fn nested_run_keeps_each_run_stop_flag_separate() {
    static NESTED_LOOP: Loop = Loop::new();
    static OUTER_CONTINUED: AtomicBool = AtomicBool::new(false);
    ready();

    // Part 1: stopping the outer run survives a nested run started before returning to outer.
    NESTED_LOOP.push(Work::Native(Box::new(|| {
        NESTED_LOOP.stop();
        let inner = run_turns(&NESTED_LOOP, Some(ALREADY_OVER), false, DEFAULT_MODE, None);
        assert!(
            matches!(inner, End::TimedOut { .. }),
            "outer stop should not stop a later nested run"
        );
    })));
    let outer_after_nested = run_turns(&NESTED_LOOP, None, false, DEFAULT_MODE, None);
    assert!(
        matches!(outer_after_nested, End::Stopped),
        "nested run cleared the outer run's stop flag"
    );

    // Part 2: stopping the nested run does not stop the enclosing outer run.
    NESTED_LOOP.push(Work::Native(Box::new(|| {
        NESTED_LOOP.push(Work::Native(Box::new(|| NESTED_LOOP.stop())));
        let inner = run_turns(&NESTED_LOOP, None, false, DEFAULT_MODE, None);
        assert!(matches!(inner, End::Stopped));
        NESTED_LOOP.push(Work::Native(Box::new(|| {
            OUTER_CONTINUED.store(true, Ordering::SeqCst);
            NESTED_LOOP.stop();
        })));
    })));
    let outer_after_inner_stop = run_turns(&NESTED_LOOP, None, false, DEFAULT_MODE, None);
    assert!(matches!(outer_after_inner_stop, End::Stopped));
    assert!(
        OUTER_CONTINUED.load(Ordering::SeqCst),
        "stopping the inner run stopped the outer run too"
    );
}

/// A `BeforeWaiting` observer calling `CFRunLoopWakeUp` triggers another turn without blocking.
#[own_test]
fn before_waiting_wake_up_runs_another_turn_without_blocking() {
    const BEFORE_WAITING: usize = 0x20;
    const STOPPED: i32 = 2;
    static TURNS: AtomicUsize = AtomicUsize::new(0);

    ready();
    let lookup_function = |name: &str| symbols::lookup(name).expect(name).0;
    let get_current: extern "C" fn() -> runtime::Id =
        unsafe { std::mem::transmute(lookup_function("CFRunLoopGetCurrent")) };
    let observer_create: extern "C" fn(
        usize,
        usize,
        bool,
        isize,
        Option<extern "C" fn(runtime::Id, usize, usize)>,
        *const CFRunLoopObserverContext,
    ) -> runtime::Id = unsafe { std::mem::transmute(lookup_function("CFRunLoopObserverCreate")) };
    let add_observer: extern "C" fn(runtime::Id, runtime::Id, runtime::Id) =
        unsafe { std::mem::transmute(lookup_function("CFRunLoopAddObserver")) };
    let remove_observer: extern "C" fn(runtime::Id, runtime::Id, runtime::Id) =
        unsafe { std::mem::transmute(lookup_function("CFRunLoopRemoveObserver")) };
    let invalidate_observer: extern "C" fn(runtime::Id) =
        unsafe { std::mem::transmute(lookup_function("CFRunLoopObserverInvalidate")) };
    let run_in_mode: extern "C" fn(runtime::Id, f64, u8) -> i32 =
        unsafe { std::mem::transmute(lookup_function("CFRunLoopRunInMode")) };

    extern "C" fn on_before_waiting(_observer: runtime::Id, _activity: usize, run_loop: usize) {
        let turn = TURNS.fetch_add(1, Ordering::SeqCst) + 1;
        if turn == 1 {
            let wake_up: extern "C" fn(runtime::Id) =
                unsafe { std::mem::transmute(symbols::lookup("CFRunLoopWakeUp").unwrap().0) };
            wake_up(run_loop);
        } else {
            let stop: extern "C" fn(runtime::Id) =
                unsafe { std::mem::transmute(symbols::lookup("CFRunLoopStop").unwrap().0) };
            stop(run_loop);
        }
    }

    struct Cleanup(runtime::Id);
    impl Drop for Cleanup {
        fn drop(&mut self) {
            test_gate::clear_when_blocking();
            CURRENT_THREAD.with(|cell| cell.set(self.0));
        }
    }
    let previous = CURRENT_THREAD.with(|cell| cell.replace(new_thread(0, 0, 0)));
    let _cleanup = Cleanup(previous);

    let run_loop = get_current();
    let mode = string::make(DEFAULT_MODE);
    let port = runtime::send(runtime::class_named("NSPort"), "port", &[]);
    runtime::send(run_loop, "addPort:forMode:", &[port, mode]);

    let context = CFRunLoopObserverContext {
        info: run_loop,
        ..CFRunLoopObserverContext::default()
    };
    let observer = observer_create(0, BEFORE_WAITING, true, 0, Some(on_before_waiting), &context);
    add_observer(run_loop, observer, mode);

    TURNS.store(0, Ordering::SeqCst);
    let blocked = Arc::new(test_gate::Gate::new());
    test_gate::open_when_blocking(&blocked);
    let result = run_in_mode(mode, 60.0, 1);
    test_gate::clear_when_blocking();

    remove_observer(run_loop, observer, mode);
    invalidate_observer(observer);
    counted::release(observer);
    runtime::send(run_loop, "removePort:forMode:", &[port, mode]);

    assert_eq!(result, STOPPED, "CFRunLoopWakeUp must not count as a handled source");
    assert_eq!(
        TURNS.load(Ordering::SeqCst),
        2,
        "BeforeWaiting wake-up must trigger a second turn"
    );
    assert_eq!(
        blocked.opened(),
        0,
        "BeforeWaiting wake-up must skip waiting instead of blocking"
    );
}
