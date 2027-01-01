//! Buffered incoming HTTP body stream backing a data task converted via `BecomeStream`.
//!
//! Used by `super::{session_control, session_host_http, session_pieces, session_stream,
//! session_transfer, stream_task}` when `URLSession:dataTask:didReceiveResponse:completionHandler:`
//! answers `NSURLSessionResponseBecomeStream`.
//!
//! Uses `std::collections::VecDeque`, `std::sync::{Arc, Condvar, Mutex}`, and `std::time::{Duration,
//! Instant}` to hand body chunks to `NSURLSessionStreamTask.readDataOfMinLength:...` in order with
//! bounded backpressure, timeout handling, and cancellation wakeup.
//!
//! Main parts, in order: `ConvertedBody` state, producer methods (`push`, `finish`, `close_read`,
//! `cancel`), and consumer `read`.

use std::collections::VecDeque;
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use super::stream_task::{CANCELLED, TIMED_OUT};

/// Bounds unread converted HTTP body bytes (~1 MB) so fast responses exert backpressure.
const MAX_BUFFERED_BYTES: usize = 1024 * 1024;
const WAIT_POLL: Duration = Duration::from_millis(50);

struct BodyState {
    bytes: VecDeque<u8>,
    eof: bool,
    closed: bool,
    error: Option<isize>,
}

/// Thread-safe byte pipe carrying an HTTP response body into a converted `NSURLSessionStreamTask`.
pub(super) struct ConvertedBody {
    state: Mutex<BodyState>,
    changed: Condvar,
}

/// Runs queued operations on a converted `NSURLSessionStreamTask` until closed or cancelled.
pub(super) fn run_converted_loop(
    this: crate::apple_objects::runtime::Id,
    body: Arc<ConvertedBody>,
    waiting: std::sync::mpsc::Receiver<super::stream_task::Operation>,
) {
    use super::stream_task::{
        answer_read, answer_write, finish, half_closed, is_cancelled, note_received, refuse, Operation, CANCELLED,
        CONNECTION_LOST, SECURE_CONNECTION_FAILED,
    };
    let limit = |timeout: f64| (timeout > 0.0).then(|| Duration::from_secs_f64(timeout.min(f64::from(u32::MAX))));
    for operation in waiting {
        if is_cancelled(this) {
            refuse(operation, CANCELLED);
            continue;
        }
        match operation {
            Operation::Read {
                least,
                most,
                timeout,
                handler,
            } => {
                let (bytes, at_eof, failure) = body.read(least, most, limit(timeout));
                note_received(this, bytes.len() as i64);
                answer_read(handler, bytes, at_eof, failure);
            }
            Operation::Write { handler, .. } => answer_write(handler, Some(CONNECTION_LOST)),
            Operation::CloseRead => {
                body.close_read();
                half_closed(this, true);
            }
            Operation::CloseWrite => half_closed(this, false),
            Operation::Secure => {
                body.cancel();
                finish(this, Some(SECURE_CONNECTION_FAILED));
            }
            Operation::Capture => {
                body.cancel();
                finish(this, Some(CONNECTION_LOST));
            }
        }
    }
    if is_cancelled(this) {
        finish(this, Some(CANCELLED));
    }
}

impl ConvertedBody {
    pub(super) fn new() -> Arc<Self> {
        Arc::new(Self {
            state: Mutex::new(BodyState {
                bytes: VecDeque::new(),
                eof: false,
                closed: false,
                error: None,
            }),
            changed: Condvar::new(),
        })
    }

    /// Appends incoming HTTP body bytes, waiting while the buffer is full; returns false if closed.
    pub(super) fn push(&self, chunk: Vec<u8>) -> bool {
        if chunk.is_empty() {
            return true;
        }
        let mut state = self.state.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        while state.bytes.len() >= MAX_BUFFERED_BYTES && !state.closed && state.error.is_none() {
            state = self
                .changed
                .wait(state)
                .unwrap_or_else(|poisoned| poisoned.into_inner());
        }
        if state.closed || state.error.is_some() {
            return false;
        }
        state.bytes.extend(chunk);
        self.changed.notify_all();
        true
    }

    /// Marks end-of-body or transfer failure and wakes any waiting stream reader.
    pub(super) fn finish(&self, outcome: Result<(), isize>) {
        let mut state = self.state.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        match outcome {
            Ok(()) => state.eof = true,
            Err(code) => {
                if state.error.is_none() {
                    state.error = Some(code);
                }
            }
        }
        self.changed.notify_all();
    }

    /// Closes the read side (from `closeRead`), waking blocked producers and readers.
    pub(super) fn close_read(&self) {
        let mut state = self.state.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        state.closed = true;
        state.eof = true;
        self.changed.notify_all();
    }

    /// Cancels the converted stream body, waking blocked producers and readers immediately.
    pub(super) fn cancel(&self) {
        let mut state = self.state.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        state.closed = true;
        state.error = Some(CANCELLED);
        self.changed.notify_all();
    }

    /// Reads between `least` and `most` bytes (up to `timeout`), returning `(bytes, at_eof, error)`.
    pub(super) fn read(&self, least: usize, most: usize, timeout: Option<Duration>) -> (Vec<u8>, bool, Option<isize>) {
        let deadline = timeout.map(|limit| Instant::now() + limit);
        let mut output = Vec::new();
        let mut state = self.state.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        loop {
            while output.len() < most {
                let Some(byte) = state.bytes.pop_front() else {
                    break;
                };
                output.push(byte);
            }
            if !output.is_empty() {
                self.changed.notify_all();
            }
            if output.len() >= most || (output.len() >= least && (!output.is_empty() || least == 0)) {
                let at_eof = state.eof && state.bytes.is_empty();
                return (output, at_eof, None);
            }
            if let Some(code) = state.error {
                return (output, false, Some(code));
            }
            if state.eof || state.closed {
                return (output, true, None);
            }
            if let Some(end) = deadline {
                let now = Instant::now();
                if now >= end {
                    return (output, false, Some(TIMED_OUT));
                }
                let wait = end.saturating_duration_since(now).min(WAIT_POLL);
                let (next, _) = self
                    .changed
                    .wait_timeout(state, wait)
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                state = next;
            } else {
                state = self
                    .changed
                    .wait(state)
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
            }
        }
    }
}
