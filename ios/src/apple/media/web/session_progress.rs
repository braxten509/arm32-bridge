//! How far a `NSURLSession` task has come: its counts, its `NSProgress`, and telling who watches it.
//!
//! A loading screen often watches a task's `countOfBytesReceived` or its `progress` instead of
//! asking, so every change of these is told, on the thread where it happened, as Apple does.
//!
//! Used by `super::session` and `super::session_delivery`. Uses `super::session_delivery`'s task
//! table, `crate::apple::shared::{object, properties}` and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: `register`, telling of changes, the counts, and the task's `NSProgress`.

use super::session_delivery::{cancelled, listener, tell, tell_later, with_task, TaskRecord, TASK_STATE_COMPLETED};
use crate::apple::shared::object::{changing, methods};
use crate::apple::shared::properties::{property_get, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};

const PROGRESS_KEY: &str = "taskProgress";
const BODY_SENT: &str = "URLSession:task:didSendBodyData:totalBytesSent:totalBytesExpectedToSend:";
const DOWNLOAD_RESUMED: &str = "URLSession:downloadTask:didResumeAtOffset:expectedTotalBytes:";
const DOWNLOAD_PROGRESS: &str = "URLSession:downloadTask:didWriteData:totalBytesWritten:totalBytesExpectedToWrite:";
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
    with_task(this, |record| record.bytes_received)
        .unwrap_or_else(|| property_get(this, "countOfBytesReceived").unwrap_or(0) as i64)
}

extern "C" fn expected(this: Id, _: Sel) -> i64 {
    with_task(this, |record| record.bytes_expected)
        .unwrap_or_else(|| property_get(this, "countOfBytesExpectedToReceive").map_or(-1, |value| value as i64))
}

extern "C" fn sent(this: Id, _: Sel) -> i64 {
    with_task(this, |record| record.bytes_sent)
        .unwrap_or_else(|| property_get(this, "countOfBytesSent").unwrap_or(0) as i64)
}

extern "C" fn to_send(this: Id, _: Sel) -> i64 {
    with_task(this, |record| record.bytes_expected_to_send)
        .unwrap_or_else(|| property_get(this, "countOfBytesExpectedToSend").unwrap_or(0) as i64)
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
    property_set_object(this, PROGRESS_KEY, made);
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
    })
    .unwrap_or_else(|| {
        if property_get(task, "error").unwrap_or(0) == 0 {
            1.0
        } else {
            0.0
        }
    });
    let done = (share.min(1.0) * WHOLE as f64) as i64;
    let progress = progress as Id;
    changing(progress, "completedUnitCount", || {
        runtime::send(progress, "setCompletedUnitCount:", &[done as usize])
    });
}

// ----- Delegate byte-progress notifications -----

/// Reports upload body bytes sent during a streamed or file upload.
pub(super) fn upload_progress(task: Id, count: u64, total: u64, expected: i64) {
    let keys = ["countOfBytesSent", "countOfBytesExpectedToSend"];
    let session = change(task, &keys, |record| {
        if record.cancelled || record.converted || record.state == TASK_STATE_COMPLETED {
            return None;
        }
        record.bytes_sent = total as i64;
        record.bytes_expected_to_send = expected;
        (record.completion_handler == 0).then_some(record.session)
    })
    .flatten();
    if let Some(session) = session {
        tell_later(task, move || {
            if !cancelled(task) {
                tell(
                    listener(session, task, BODY_SENT),
                    BODY_SENT,
                    &[session, task, count as usize, total as usize, expected as usize],
                );
            }
        });
    }
}

/// Tells the delegate that a resumed download continued from `offset`.
pub(super) fn download_resumed(task: Id, offset: u64, expected: i64) {
    let keys = ["countOfBytesReceived", "countOfBytesExpectedToReceive"];
    let session = change(task, &keys, |record| {
        if record.cancelled || record.converted || record.state == TASK_STATE_COMPLETED {
            return None;
        }
        record.bytes_received = offset as i64;
        record.bytes_expected = expected;
        (record.completion_handler == 0).then_some(record.session)
    })
    .flatten();
    show(task);
    if let Some(session) = session {
        tell_later(task, move || {
            if !cancelled(task) {
                tell(
                    listener(session, task, DOWNLOAD_RESUMED),
                    DOWNLOAD_RESUMED,
                    &[session, task, offset as usize, expected as usize],
                );
            }
        });
    }
}

/// Coalesces chunks when the game's delegate queue is busy.
pub(super) fn download_progress(task: Id, count: u64, total: u64, expected: Option<u64>) {
    let keys = ["countOfBytesExpectedToReceive", "countOfBytesReceived"];
    let offered = change(task, &keys, |record| {
        if record.cancelled || record.converted || record.state == TASK_STATE_COMPLETED {
            return false;
        }
        let offer = record.completion_handler == 0 && record.unreported_bytes == 0;
        if record.completion_handler == 0 {
            record.unreported_bytes = record.unreported_bytes.saturating_add(count);
        }
        record.bytes_received = total as i64;
        record.bytes_expected = expected.map_or(-1, |length| length as i64);
        offer
    });
    show(task);
    if offered == Some(true) {
        tell_later(task, move || {
            if let Some((session, count, total, expected)) = with_task(task, |record| {
                (
                    record.session,
                    std::mem::take(&mut record.unreported_bytes),
                    record.bytes_received,
                    record.bytes_expected,
                )
            })
            .filter(|_| !cancelled(task))
            {
                tell(
                    listener(session, task, DOWNLOAD_PROGRESS),
                    DOWNLOAD_PROGRESS,
                    &[session, task, count as usize, total as usize, expected as usize],
                );
            }
        });
    }
}
