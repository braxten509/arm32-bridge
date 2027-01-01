//! Pause/resume gates and active live-transfer hooks for `NSURLSession` and `NSURLConnection`.
//!
//! Used by `super::{session, session_delivery, session_stream, session_transfer, session_upload}` and
//! `crate::loader::android_http`. Keeps active transfer synchronization separate from finished task
//! records so tasks can release memory on completion while running transfers pause and stream cleanly.
//!
//! Uses `super::{connection, session_pieces, session_stream, session_transfer, session_upload,
//! stream_task}`, `crate::apple_objects::runtime`, and `gamebridge_offline::Response`.
//!
//! Main parts, in order: `TaskGate`, `StreamSink`, `ActiveTransfer` registry, and Android JNI hooks.

use std::collections::HashMap;
use std::fs::File;
#[cfg(target_os = "android")]
use std::io::Write;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

#[cfg(target_os = "android")]
use gamebridge_offline::Response;

use super::session_pieces::Download;
use super::session_upload::UploadReader;
use crate::apple_objects::runtime::Id;

#[cfg(target_os = "android")]
const HEADER_ALLOW_CHUNKS: i32 = 0;
#[cfg(target_os = "android")]
const HEADER_DISCARD_CHUNKS: i32 = 1;
#[cfg(target_os = "android")]
const RESULT_OK: i32 = 0;
#[cfg(target_os = "android")]
const RESULT_CANCELLED: i32 = -999;
#[cfg(target_os = "android")]
const RESULT_TIMEOUT: i32 = -1001;
#[cfg(target_os = "android")]
const RESULT_WRITE_ERROR: i32 = -3003;

static NEXT_TRANSFER_ID: AtomicUsize = AtomicUsize::new(1);
static ACTIVE_TRANSFERS: Mutex<Option<HashMap<usize, Arc<ActiveTransfer>>>> = Mutex::new(None);

struct GateState {
    suspended: bool,
    cancelled: bool,
    producing_resume: bool,
    paused_since: Option<Instant>,
    total_paused: Duration,
}

/// Shared synchronization gate for one `NSURLSessionTask` transfer.
///
/// Blocking readers call `wait_if_suspended` between chunks so suspending a task pauses network
/// reads, excludes paused time from active clocks, and still wakes immediately on `resume` or `cancel`.
pub struct TaskGate {
    created: Instant,
    state: Mutex<GateState>,
    changed: Condvar,
}

impl TaskGate {
    pub(super) fn new() -> Arc<Self> {
        Arc::new(Self {
            created: Instant::now(),
            state: Mutex::new(GateState {
                suspended: false,
                cancelled: false,
                producing_resume: false,
                paused_since: None,
                total_paused: Duration::ZERO,
            }),
            changed: Condvar::new(),
        })
    }

    pub(super) fn suspend(&self) {
        let mut state = self.state.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if !state.cancelled && !state.suspended {
            state.suspended = true;
            state.paused_since = Some(Instant::now());
        }
    }

    pub(super) fn resume(&self) {
        let mut state = self.state.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if state.suspended {
            state.suspended = false;
            if let Some(since) = state.paused_since.take() {
                state.total_paused += since.elapsed();
            }
            self.changed.notify_all();
        }
    }

    pub(super) fn cancel(&self, producing_resume: bool) {
        let mut state = self.state.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        state.cancelled = true;
        state.producing_resume |= producing_resume;
        state.suspended = false;
        if let Some(since) = state.paused_since.take() {
            state.total_paused += since.elapsed();
        }
        self.changed.notify_all();
    }

    pub fn is_suspended(&self) -> bool {
        let state = self.state.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        state.suspended && !state.cancelled
    }

    pub fn is_cancelled(&self) -> bool {
        self.state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .cancelled
    }

    pub(super) fn wants_resume_data(&self) -> bool {
        self.state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .producing_resume
    }

    /// Waits while suspended. Returns `true` to continue, or `false` if the task was cancelled.
    pub fn wait_if_suspended(&self) -> bool {
        let mut state = self.state.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        while state.suspended && !state.cancelled {
            state = self
                .changed
                .wait(state)
                .unwrap_or_else(|poisoned| poisoned.into_inner());
        }
        !state.cancelled
    }

    /// Monotonic active time accumulated by this gate since creation, excluding suspended intervals.
    pub(super) fn active_now(&self) -> Duration {
        let state = self.state.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let paused = state.total_paused + state.paused_since.map_or(Duration::ZERO, |since| since.elapsed());
        self.created.elapsed().saturating_sub(paused)
    }

    /// Active wall time since a mark obtained from `active_now()`.
    pub(super) fn active_elapsed_since(&self, mark: Duration) -> Duration {
        self.active_now().saturating_sub(mark)
    }

    /// Remaining active time out of `limit` since `mark`.
    pub(super) fn active_remaining_since(&self, mark: Duration, limit: Duration) -> Duration {
        limit.saturating_sub(self.active_elapsed_since(mark))
    }
}

/// Destination for streamed response headers and chunks during a live HTTP request.
pub(super) enum StreamSink {
    None,
    SessionData {
        task: Id,
        url_object: Id,
        deliver_chunks: bool,
    },
    SessionDownload {
        task: Id,
        download: Download,
        file: File,
        written: u64,
        expected: Option<u64>,
    },
    SessionStream {
        task: Id,
    },
    Connection {
        connection: Id,
        url_object: Id,
        deliver_chunks: bool,
    },
}

/// Per-request live hooks registered while Android or host `curl` executes one HTTP exchange.
pub(crate) struct ActiveTransfer {
    #[allow(dead_code)]
    pub(super) task: Id,
    pub(super) gate: Option<Arc<TaskGate>>,
    pub(super) started_mark: Duration,
    pub(super) resource_limit: Duration,
    pub(super) upload: Mutex<Option<UploadReader>>,
    pub(super) sink: Mutex<StreamSink>,
    pub(super) last_headers: Mutex<Option<(u16, Vec<(String, String)>)>>,
    pub(super) streamed_response: Mutex<bool>,
    #[allow(dead_code)]
    pub(super) resume_offset: u64,
    #[allow(dead_code)]
    pub(super) download_resumed: Mutex<bool>,
}

/// Guard that unregisters an `ActiveTransfer` automatically when the request ends.
pub(super) struct TransferRegistration {
    pub(super) identifier: usize,
    pub(super) transfer: Arc<ActiveTransfer>,
}

impl Drop for TransferRegistration {
    fn drop(&mut self) {
        if let Some(table) = ACTIVE_TRANSFERS
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .as_mut()
        {
            table.remove(&self.identifier);
        }
    }
}

pub(super) fn register_transfer(transfer: Arc<ActiveTransfer>) -> TransferRegistration {
    let identifier = NEXT_TRANSFER_ID.fetch_add(1, Ordering::Relaxed);
    ACTIVE_TRANSFERS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_or_insert_with(HashMap::new)
        .insert(identifier, transfer.clone());
    TransferRegistration { identifier, transfer }
}

#[cfg(target_os = "android")]
fn lookup_transfer(identifier: usize) -> Option<Arc<ActiveTransfer>> {
    ACTIVE_TRANSFERS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()?
        .get(&identifier)
        .cloned()
}

/// Reports whether the transfer's task is currently suspended.
#[cfg(target_os = "android")]
pub fn android_is_suspended(transfer_id: usize) -> bool {
    lookup_transfer(transfer_id)
        .and_then(|transfer| transfer.gate.as_ref().map(|gate| gate.is_suspended()))
        .unwrap_or(false)
}

/// Reports whether the transfer's task has been cancelled.
#[cfg(target_os = "android")]
pub fn android_is_cancelled(transfer_id: usize) -> bool {
    lookup_transfer(transfer_id)
        .and_then(|transfer| transfer.gate.as_ref().map(|gate| gate.is_cancelled()))
        .unwrap_or(false)
}

/// Called from Android before reading or writing a chunk; blocks while suspended, returns false on cancel.
#[cfg(target_os = "android")]
pub fn android_wait(transfer_id: usize) -> bool {
    let Some(transfer) = lookup_transfer(transfer_id) else {
        return true;
    };
    match &transfer.gate {
        Some(gate) => gate.wait_if_suspended(),
        None => true,
    }
}

/// Called from Android to read the next chunk of a streamed upload body (`>0` bytes, `0` EOF, `-1` error).
#[cfg(target_os = "android")]
pub fn android_read_upload(transfer_id: usize, buffer: &mut [u8]) -> isize {
    let Some(transfer) = lookup_transfer(transfer_id) else {
        return 0;
    };
    let mut guard = transfer.upload.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let Some(reader) = guard.as_mut() else {
        return 0;
    };
    match reader.read_chunk(buffer) {
        Ok(count) => count as isize,
        Err(_) => -1,
    }
}

/// Called from Android when falling back from HTTPS to HTTP after upload bytes were already read.
#[cfg(target_os = "android")]
pub fn android_reset_upload(transfer_id: usize) -> bool {
    let Some(transfer) = lookup_transfer(transfer_id) else {
        return false;
    };
    let mut guard = transfer.upload.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let Some(reader) = guard.as_mut() else {
        return true;
    };
    reader.prepare_attempt(true).is_ok()
}

/// Called from Android when response headers arrive; returns `0` (stream), `1` (discard body), or error code.
#[cfg(target_os = "android")]
pub fn android_headers(transfer_id: usize, status: u16, headers: Vec<(String, String)>, expected_length: i64) -> i32 {
    use super::session_stream::{self, HeaderAction};
    use super::session_transfer::Failure;

    let Some(transfer) = lookup_transfer(transfer_id) else {
        return HEADER_ALLOW_CHUNKS;
    };
    *transfer
        .last_headers
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner()) = Some((status, headers.clone()));
    let response = Response::from_parts(status, headers, Vec::new());
    if transfer.task != 0
        && transfer.resume_offset > 0
        && status == 206
        && super::session_pieces::parse_content_range(&response)
            .is_some_and(|(start, _)| start == transfer.resume_offset)
    {
        let mut resumed = transfer
            .download_resumed
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if !*resumed {
            *resumed = true;
            let expected = if expected_length >= 0 {
                expected_length
            } else {
                super::session_pieces::expected_total_from_range(&response, transfer.resume_offset)
            };
            session_stream::download_resumed(transfer.task, transfer.resume_offset, expected);
        }
    }
    let is_redirect = matches!(status, 301 | 302 | 303 | 307 | 308)
        && response.header("Location").is_some_and(|value| !value.is_empty());
    if is_redirect {
        return HEADER_ALLOW_CHUNKS;
    }
    let sink_kind = {
        let sink = transfer.sink.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        match *sink {
            StreamSink::SessionData { task, url_object, .. } => Some((true, task, url_object)),
            StreamSink::Connection {
                connection, url_object, ..
            } => Some((false, connection, url_object)),
            _ => None,
        }
    };
    let Some((is_session, target, url_object)) = sink_kind else {
        return HEADER_ALLOW_CHUNKS;
    };
    let expected = (expected_length >= 0).then_some(expected_length as u64);
    if is_session {
        match session_stream::stream_headers_arrived(
            target,
            url_object,
            &response,
            expected,
            transfer.started_mark,
            transfer.resource_limit,
        ) {
            Ok(HeaderAction::AllowData { deliver_chunks }) => {
                *transfer
                    .streamed_response
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner()) = true;
                let mut sink = transfer.sink.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
                if let StreamSink::SessionData {
                    deliver_chunks: flag, ..
                } = &mut *sink
                {
                    *flag = deliver_chunks;
                }
                if deliver_chunks {
                    HEADER_ALLOW_CHUNKS
                } else {
                    HEADER_DISCARD_CHUNKS
                }
            }
            Ok(HeaderAction::BecomeDownload { new_task }) => {
                let Ok((download, file)) = Download::new() else {
                    return RESULT_WRITE_ERROR;
                };
                *transfer
                    .streamed_response
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner()) = true;
                *transfer.sink.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = StreamSink::SessionDownload {
                    task: new_task,
                    download,
                    file,
                    written: 0,
                    expected,
                };
                HEADER_ALLOW_CHUNKS
            }
            Ok(HeaderAction::BecomeStream { new_task }) => {
                *transfer
                    .streamed_response
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner()) = true;
                *transfer.sink.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) =
                    StreamSink::SessionStream { task: new_task };
                HEADER_ALLOW_CHUNKS
            }
            Err(Failure::Timeout) => RESULT_TIMEOUT,
            Err(_) => RESULT_CANCELLED,
        }
    } else {
        let Some(deliver_chunks) = super::connection::stream_headers_arrived(target, url_object, &response, expected)
        else {
            return RESULT_CANCELLED;
        };
        *transfer
            .streamed_response
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = true;
        let mut sink = transfer.sink.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if let StreamSink::Connection {
            deliver_chunks: flag, ..
        } = &mut *sink
        {
            *flag = deliver_chunks;
        }
        if deliver_chunks {
            HEADER_ALLOW_CHUNKS
        } else {
            HEADER_DISCARD_CHUNKS
        }
    }
}

/// Called from Android as each chunk of a streamed response arrives; returns `0`, `-999`, `-1001`, or `-3003`.
#[cfg(target_os = "android")]
pub fn android_chunk(transfer_id: usize, chunk: Option<Vec<u8>>, count: usize) -> i32 {
    use super::session_transfer::Failure;

    let Some(transfer) = lookup_transfer(transfer_id) else {
        return RESULT_CANCELLED;
    };
    if let Some(gate) = &transfer.gate {
        if !gate.wait_if_suspended() {
            return RESULT_CANCELLED;
        }
    }
    let mut sink = transfer.sink.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    match &mut *sink {
        StreamSink::None => RESULT_OK,
        StreamSink::SessionData {
            task, deliver_chunks, ..
        } => {
            let task = *task;
            let deliver = *deliver_chunks;
            drop(sink);
            if !deliver {
                return match super::session_stream::stream_bytes_counted(task, count) {
                    Ok(()) => RESULT_OK,
                    Err(Failure::Timeout) => RESULT_TIMEOUT,
                    Err(_) => RESULT_CANCELLED,
                };
            }
            let bytes = chunk.unwrap_or_default();
            match super::session_stream::stream_chunk_arrived(
                task,
                bytes,
                transfer.started_mark,
                transfer.resource_limit,
            ) {
                Ok(()) => RESULT_OK,
                Err(Failure::Timeout) => RESULT_TIMEOUT,
                Err(_) => RESULT_CANCELLED,
            }
        }
        StreamSink::SessionDownload {
            task,
            file,
            written,
            expected,
            ..
        } => {
            let bytes = chunk.unwrap_or_default();
            if bytes.is_empty() {
                return RESULT_OK;
            }
            if file.write_all(&bytes).is_err() {
                return RESULT_WRITE_ERROR;
            }
            *written = written.saturating_add(bytes.len() as u64);
            let task = *task;
            let total = *written;
            let expected = *expected;
            drop(sink);
            super::session_stream::download_progress(task, bytes.len() as u64, total, expected);
            if super::session_delivery::cancelled(task) {
                RESULT_CANCELLED
            } else {
                RESULT_OK
            }
        }
        StreamSink::SessionStream { task } => {
            let task = *task;
            drop(sink);
            let bytes = chunk.unwrap_or_default();
            if super::stream_task::push_converted_bytes(task, bytes) {
                RESULT_OK
            } else {
                RESULT_CANCELLED
            }
        }
        StreamSink::Connection {
            connection,
            deliver_chunks,
            ..
        } => {
            let connection = *connection;
            let deliver = *deliver_chunks;
            drop(sink);
            if !deliver {
                return if super::connection::is_cancelled(connection) {
                    RESULT_CANCELLED
                } else {
                    RESULT_OK
                };
            }
            let bytes = chunk.unwrap_or_default();
            if super::connection::stream_chunk_arrived(connection, bytes) {
                RESULT_OK
            } else {
                RESULT_CANCELLED
            }
        }
    }
}
