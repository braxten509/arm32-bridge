//! How unit tests turn run loops.
//!
//! One turn at a time, with the delayed work brought forward, or asleep until work arrives.
//!
//! Used by unit tests across the iOS crate. Uses `super::loop_core` for the loops and their queues
//! and `super::clock` for the time.
//!
//! Main parts, in order: the right to act as the main thread, the main loop's turns, then the
//! calling thread's.

use std::sync::{Condvar, Mutex};

use super::clock::now;
use super::loop_core::{current_loop, main_work, run_loop_until, Later, ALREADY_OVER, MAIN_LATER, MAIN_LOOP};
use super::DEFAULT_MODE;

/// Which thread has the main turn, and how many times over.
static TURN: Mutex<(u64, usize)> = Mutex::new((0, 0));
static FREE: Condvar = Condvar::new();

/// The right to act as the main thread; it goes to the next thread when dropped.
pub struct MainTurn(());

/// Waits until no other test thread acts as the main thread, then does so itself.
pub fn main_turn() -> MainTurn {
    let caller = unsafe { libc::pthread_self() } as u64;
    let mut turn = TURN.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    while turn.1 > 0 && turn.0 != caller {
        turn = FREE.wait(turn).unwrap_or_else(|poisoned| poisoned.into_inner());
    }
    *turn = (caller, turn.1 + 1);
    MainTurn(())
}

impl Drop for MainTurn {
    fn drop(&mut self) {
        let mut turn = TURN.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        turn.1 -= 1;
        if turn.1 == 0 {
            FREE.notify_all();
        }
    }
}

/// Runs `work` under the test main-thread turn lock.
///
/// Test threads that hold it take turns at the main loop.
pub fn as_main<R>(work: impl FnOnce() -> R) -> R {
    main_work(true, work)
}

/// Runs one turn of the main run loop, without waiting for anything.
pub fn run_main_loop_briefly() {
    run_loop_until(&MAIN_LOOP, Some(ALREADY_OVER), false, DEFAULT_MODE);
}

/// Runs what this thread asked the main loop to do within `seconds`, then one turn.
///
/// It is as if that long had passed. Work asked for by other threads keeps its time, and so does
/// work asked for by the work run here.
pub fn run_main_loop_after(seconds: f64) {
    main_work(true, || {
        let (current, asked_by) = (now(), std::thread::current().id());
        let (mut due, rest): (Vec<Later>, Vec<Later>) = std::mem::take(&mut *MAIN_LATER.lock().unwrap())
            .into_iter()
            .partition(|later| later.asked_by == asked_by && later.at <= current + seconds);
        MAIN_LATER.lock().unwrap().extend(rest);
        due.sort_by(|first, second| first.at.total_cmp(&second.at));
        due.into_iter().for_each(|later| (later.work)());
        run_main_loop_briefly();
    });
}

/// Runs the main run loop until `done`, asleep until something posted to it wakes it.
///
/// Only for what reaches the main loop from another thread; it holds the main turn meanwhile.
pub fn run_main_loop_until(mut done: impl FnMut() -> bool) {
    main_work(true, || {
        let give_up = now() + crate::apple::shared::test_gate::HANG_LIMIT.as_secs_f64();
        while !done() {
            assert!(
                now() < give_up,
                "hung: what the test waits for never reached the main loop"
            );
            run_loop_until(&MAIN_LOOP, Some(give_up), true, DEFAULT_MODE);
        }
    });
}

/// Runs one turn of the calling thread's run loop, without waiting for anything.
pub fn run_this_threads_loop_briefly() {
    run_this_threads_loop_in(DEFAULT_MODE);
}

/// Runs one turn of the calling thread's run loop in `mode`, without waiting for anything.
///
/// Test threads share the main loop, so what a test adds in a mode of its own is only told of its own turns.
pub fn run_this_threads_loop_in(mode: &str) {
    run_loop_until(current_loop(), Some(ALREADY_OVER), false, mode);
}

/// Sleeps until the calling thread's run loop has something to do, and does it.
pub fn run_this_threads_loop_once() {
    run_loop_until(current_loop(), None, true, DEFAULT_MODE);
}
