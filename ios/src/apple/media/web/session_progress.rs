//! How far a `NSURLSession` task has come: its counts, its `NSProgress`, and telling who watches it.
//!
//! A loading screen often watches a task's `countOfBytesReceived` or its `progress` instead of
//! asking, so every change of these is told, on the thread where it happened, as Apple does.
//!
//! Used by `super::session` and `super::session_delivery`. Uses `super::session_delivery`'s task
//! table, `crate::apple::shared::{object, properties}` and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: `register`, telling of changes, the counts, and the task's `NSProgress`.

use super::session_delivery::{with_task, TaskRecord, TASK_STATE_COMPLETED};
use crate::apple::shared::object::{changing, methods};
use crate::apple::shared::properties::{property_get, property_set};
use crate::apple_objects::runtime::{self, Id, Sel};

const PROGRESS_KEY: &str = "taskProgress";
/// Fine enough for a bar that moves smoothly.
const WHOLE: i64 = 100_000;
/// An answer that has come at all counts as this much, before any of its data.
const ANSWERED: f64 = 0.05;

/// Adds the counts and `progress` to `NSURLSessionTask`.
pub(super) fn register() {
    methods(
        runtime::class_named("NSURLSessionTask"),
        &[
            ("countOfBytesReceived", received as usize),
            ("countOfBytesExpectedToReceive", expected as usize),
            ("countOfBytesSent", sent as usize),
            ("countOfBytesExpectedToSend", to_send as usize),
            ("progress", progress as usize),
        ],
    );
}

// ----- Telling of changes -----

/// Changes a task's record, telling who watches `keys`. `change` must not call the game.
pub(super) fn change<R>(task: Id, keys: &[&str], change: impl FnOnce(&mut TaskRecord) -> R) -> Option<R> {
    match keys {
        [] => with_task(task, change),
        [key, rest @ ..] => changing(task, key, || self::change(task, rest, change)),
    }
}

// ----- The counts -----

extern "C" fn received(this: Id, _: Sel) -> i64 {
    with_task(this, |record| record.bytes_received).unwrap_or(0)
}

extern "C" fn expected(this: Id, _: Sel) -> i64 {
    with_task(this, |record| record.bytes_expected).unwrap_or(-1)
}

/// What the game sends goes out in one piece, just before the answer comes.
extern "C" fn sent(this: Id, _: Sel) -> i64 {
    let answered = with_task(this, |record| record.response_object != 0).unwrap_or(false);
    if answered {
        to_send(this, 0)
    } else {
        0
    }
}

extern "C" fn to_send(this: Id, _: Sel) -> i64 {
    with_task(this, |record| {
        record
            .parsed_request
            .as_ref()
            .map_or(0, |request| request.body.len() as i64)
    })
    .unwrap_or(0)
}

// ----- The task's `NSProgress` -----

/// Made when the game first asks; most never do.
extern "C" fn progress(this: Id, _: Sel) -> Id {
    if let Some(known) = property_get(this, PROGRESS_KEY).filter(|&known| known != 0) {
        return known as Id;
    }
    let made = runtime::send(
        runtime::class_named("NSProgress"),
        "discreteProgressWithTotalUnitCount:",
        &[WHOLE as usize],
    );
    runtime::send(made, "retain", &[]);
    property_set(this, PROGRESS_KEY, made as u64);
    show(this);
    made
}

/// Moves the task's `NSProgress`, if the game has one, to where the task is now.
pub(super) fn show(task: Id) {
    let Some(progress) = property_get(task, PROGRESS_KEY).filter(|&known| known != 0) else {
        return;
    };
    let share = with_task(task, |record| {
        if record.state == TASK_STATE_COMPLETED && record.error_object == 0 {
            1.0
        } else if record.bytes_expected > 0 && record.bytes_received > 0 {
            ANSWERED + (1.0 - ANSWERED) * record.bytes_received as f64 / record.bytes_expected as f64
        } else if record.response_object != 0 {
            ANSWERED
        } else {
            0.0
        }
    });
    let done = (share.unwrap_or(1.0).min(1.0) * WHOLE as f64) as i64;
    let progress = progress as Id;
    changing(progress, "completedUnitCount", || {
        runtime::send(progress, "setCompletedUnitCount:", &[done as usize])
    });
}
