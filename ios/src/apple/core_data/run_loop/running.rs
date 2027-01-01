//! Running a loop from outside, and stopping it: `CFRunLoopRun`, `CFRunLoopStop` and `NSRunLoop`'s own calls.
//!
//! Used by `super::register` and `core_foundation::run_loop_control`.
//! Uses `loop_core::run_turns`, which does the work, and `core_foundation` for a loop's sources.
//!
//! Main parts, in order: `register`, the C calls, `NSRunLoop`'s calls, and whether a loop has anything to wait for.

use super::clock::now;
use super::loop_core::{current_run_loop, loop_of, run_turns, End, Loop, MAIN_LOOP};
use super::{mode_name, runtime_send_f64, DEFAULT_MODE};
use crate::apple::core_data::core_foundation::has_sources_or_timers_in;
use crate::apple::shared::object::methods;
use crate::apple_objects::runtime::{Class, Id, Sel};
use crate::loader::symbols::Registry;

const MAX_DEADLINE_SECONDS: f64 = 1e9;
/// How long a loop with nothing to wait for still looks out for late work.
const EMPTY_LOOP_SECONDS: f64 = 0.01;
/// `CFRunLoopRunResult`.
const FINISHED: i32 = 1;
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

/// Runs until `CFRunLoopStop`, or until a side thread's default mode has nothing left to wait for.
extern "C" fn cf_run_loop_run() {
    let object = current_run_loop();
    let run_loop = loop_of(object);
    if std::ptr::eq(run_loop, &MAIN_LOOP) {
        run_turns(run_loop, None, false, DEFAULT_MODE, None);
    } else if has_nothing_left(run_loop, object, DEFAULT_MODE) {
        let until = now() + EMPTY_LOOP_SECONDS;
        run_turns(run_loop, Some(until), true, DEFAULT_MODE, None);
    } else {
        run_turns(run_loop, None, false, DEFAULT_MODE, Some(object));
    }
}

/// `CFRunLoopRunInMode(mode, seconds, returnAfterSourceHandled)`.
pub(super) extern "C" fn cf_run_loop_run_in_mode(mode: Id, seconds: f64, return_after: u8) -> i32 {
    let mode_text = mode_name(mode);
    let object = current_run_loop();
    let run_loop = loop_of(object);
    // The main loop keeps common modes alive (main dispatch queue); worker and custom modes can empty.
    let can_empty = !std::ptr::eq(run_loop, &MAIN_LOOP) || !run_loop.has_common_mode(&mode_text);
    if can_empty && has_nothing_left(run_loop, object, &mode_text) {
        return FINISHED;
    }
    let until = now() + seconds.clamp(0.0, MAX_DEADLINE_SECONDS);
    let leaves_empty = can_empty.then_some(object);
    match run_turns(run_loop, Some(until), return_after != 0, &mode_text, leaves_empty) {
        End::Stopped => STOPPED,
        End::Handled => HANDLED_SOURCE,
        End::Emptied { .. } => FINISHED,
        End::TimedOut { .. } => TIMED_OUT,
    }
}

/// Ends the innermost run of a loop; one that isn't running takes no notice.
extern "C" fn cf_run_loop_stop(object: Id) {
    if object != 0 {
        loop_of(object).stop();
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
    let run_loop = loop_of(this);
    let until = date_deadline(date);
    let leaves_empty = (!std::ptr::eq(run_loop, &MAIN_LOOP)).then_some(this);
    if leaves_empty.is_some() && has_nothing_left(run_loop, this, DEFAULT_MODE) {
        return;
    }
    loop {
        match run_turns(run_loop, Some(until), false, DEFAULT_MODE, leaves_empty) {
            End::TimedOut { .. } | End::Emptied { .. } | End::Handled => return,
            End::Stopped => {
                if now() >= until || leaves_empty.is_some_and(|object| has_nothing_left(run_loop, object, DEFAULT_MODE))
                {
                    return;
                }
            }
        }
    }
}

/// Runs once in `mode` until an input source is handled, `date` passes, or the mode empties.
///
/// Timers fire while waiting without ending the call; returns `YES` whenever the run started.
extern "C" fn run_mode(this: Id, _: Sel, mode: Id, date: Id) -> bool {
    let mode_text = mode_name(mode);
    let run_loop = loop_of(this);
    let can_empty = !std::ptr::eq(run_loop, &MAIN_LOOP) || !run_loop.has_common_mode(&mode_text);
    if can_empty && has_nothing_left(run_loop, this, &mode_text) {
        return false;
    }
    let until = Some(date_deadline(date));
    let leaves_empty = can_empty.then_some(this);
    run_turns(run_loop, until, true, &mode_text, leaves_empty);
    true
}

extern "C" fn run(this: Id, _: Sel) {
    let run_loop = loop_of(this);
    let leaves_empty = (!std::ptr::eq(run_loop, &MAIN_LOOP)).then_some(this);
    if leaves_empty.is_some() && has_nothing_left(run_loop, this, DEFAULT_MODE) {
        return;
    }
    loop {
        match run_turns(run_loop, None, false, DEFAULT_MODE, leaves_empty) {
            End::TimedOut { .. } | End::Emptied { .. } | End::Handled => return,
            End::Stopped => {
                if leaves_empty.is_some_and(|object| has_nothing_left(run_loop, object, DEFAULT_MODE)) {
                    return;
                }
            }
        }
    }
}

// ----- What a loop waits for -----

/// Whether `mode` on `run_loop` has no queued work, timer, port, or live source left to wait for.
pub(super) fn has_nothing_left(run_loop: &Loop, object: Id, mode: &str) -> bool {
    !run_loop.has_queued_in_mode(mode)
        && !super::timer::has_timer_in_mode(run_loop, mode)
        && !run_loop.has_port_in_mode(mode)
        && !has_sources_or_timers_in(object, mode)
}
