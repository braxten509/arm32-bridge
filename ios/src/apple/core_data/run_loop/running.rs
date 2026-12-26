//! Running a loop from outside, and stopping it: `CFRunLoopRun`, `CFRunLoopStop` and `NSRunLoop`'s own calls.
//!
//! Used by `super::register` and `core_foundation::run_loop_control`.
//! Uses `loop_core::run_turns`, which does the work, and `core_foundation` for a loop's sources.
//!
//! Main parts, in order: `register`, the C calls, `NSRunLoop`'s calls, and whether a loop has anything to wait for.

use std::sync::atomic::Ordering;

use super::clock::now;
use super::loop_core::{current_loop, current_run_loop, loop_of, run_loop_until, run_turns, End, Loop, MAIN_LOOP};
use super::{mode_name, runtime_send_f64, DEFAULT_MODE};
use crate::apple::core_data::core_foundation::has_sources;
use crate::apple::shared::object::methods;
use crate::apple_objects::runtime::{Class, Id, Sel};
use crate::loader::symbols::Registry;

const MAX_DEADLINE_SECONDS: f64 = 1e9;
/// How long a loop with nothing to wait for still looks out for late work.
const EMPTY_LOOP_SECONDS: f64 = 0.01;
/// `CFRunLoopRunResult`.
const STOPPED: i32 = 2;
const TIMED_OUT: i32 = 3;
const HANDLED_SOURCE: i32 = 4;

pub(super) fn register(class: Class, registry: &mut Registry) {
    methods(
        class,
        &[
            ("runUntilDate:", run_until as usize),
            ("runMode:beforeDate:", run_mode as usize),
            ("run", run as usize),
        ],
    );
    registry.function("CFRunLoopRun", cf_run_loop_run as usize);
    registry.function("CFRunLoopRunInMode", cf_run_loop_run_in_mode as usize);
    registry.function("CFRunLoopStop", cf_run_loop_stop as usize);
}

// ----- The C calls -----

/// Runs until `CFRunLoopStop`, or until a side thread's loop has nothing left to wait for.
extern "C" fn cf_run_loop_run() {
    let object = current_run_loop();
    let run_loop = loop_of(object);
    if std::ptr::eq(run_loop, &MAIN_LOOP) {
        run_turns(run_loop, None, false, DEFAULT_MODE, None);
    } else if is_empty(run_loop, object) {
        let until = now() + EMPTY_LOOP_SECONDS;
        run_turns(run_loop, Some(until), true, DEFAULT_MODE, None);
    } else {
        run_turns(run_loop, None, false, DEFAULT_MODE, Some(object));
    }
}

/// `CFRunLoopRunInMode(mode, seconds, returnAfterSourceHandled)`.
pub(super) extern "C" fn cf_run_loop_run_in_mode(mode: Id, seconds: f64, return_after: u8) -> i32 {
    let until = now() + seconds.clamp(0.0, MAX_DEADLINE_SECONDS);
    match run_turns(current_loop(), Some(until), return_after != 0, &mode_name(mode), None) {
        End::Stopped => STOPPED,
        End::Handled => HANDLED_SOURCE,
        End::TimedOut { .. } => TIMED_OUT,
    }
}

/// Ends the innermost run of a loop; one that isn't running takes no notice.
extern "C" fn cf_run_loop_stop(object: Id) {
    if object != 0 {
        let run_loop = loop_of(object);
        run_loop.stopped.store(true, Ordering::SeqCst);
        run_loop.notify();
    }
}

// ----- `NSRunLoop` -----

fn date_deadline(date: Id) -> f64 {
    let seconds = if date == 0 {
        0.0
    } else {
        runtime_send_f64(date, "timeIntervalSinceNow")
    };
    now() + seconds.clamp(0.0, MAX_DEADLINE_SECONDS)
}

extern "C" fn run_until(this: Id, _: Sel, date: Id) {
    run_loop_until(loop_of(this), Some(date_deadline(date)), false, DEFAULT_MODE);
}

/// `-runMode:beforeDate:` handles at most one round of work before `date`.
extern "C" fn run_mode(this: Id, _: Sel, mode: Id, date: Id) -> bool {
    let until = Some(date_deadline(date));
    run_turns(loop_of(this), until, true, &mode_name(mode), None);
    true
}

extern "C" fn run(this: Id, _: Sel) {
    run_loop_until(loop_of(this), None, false, DEFAULT_MODE);
}

// ----- What a loop waits for -----

/// Whether nothing could ever wake this loop: no work, timer, source or port.
pub(super) fn is_empty(run_loop: &Loop, object: Id) -> bool {
    run_loop.is_idle() && !has_sources(object)
}
