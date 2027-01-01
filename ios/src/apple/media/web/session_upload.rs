//! Streamed HTTP upload body sources and `NSInputStream` reader with `needNewBodyStream:` retries.
//!
//! Used by `super::{session, session_control, session_settings, session_transfer, transport}` so
//! file uploads and `HTTPBodyStream` requests stream while sending, respect declared `Content-Length`,
//! hash the sent bytes for offline recording/replay, and wait across temporary stream gaps.
//!
//! Uses `super::{session_control, session_delivery, session_stream, session_transfer}`,
//! `gamebridge_offline::http::BodyHasher`, `crate::apple::services::network::support`,
//! `crate::apple::shared::counted`, `crate::apple_objects::runtime`, and `crate::apple_system::mach`.
//!
//! Main parts, in order: stream status constants, `UploadSource`, `UploadReader`, `read_stream_chunk`,
//! and `ask_new_body_stream`.

use std::fs::File;
use std::io::Read;
use std::path::PathBuf;
use std::sync::mpsc::{channel, RecvTimeoutError, Sender};
use std::sync::Arc;
use std::time::{Duration, Instant};

use gamebridge_offline::http::BodyHasher;

use super::session_control::TaskGate;
use super::session_delivery;
use super::session_stream;
use super::session_transfer::Failure;
use crate::apple::services::network::support::allocate_answer_block;
use crate::apple::shared::counted;
use crate::apple_objects::runtime::{self, Id};
use crate::apple_system::mach::{block_release, BlockHeader};

/// `NSStreamStatus` values from Foundation.
const STREAM_STATUS_NOT_OPEN: usize = 0;
const STREAM_STATUS_AT_END: usize = 5;
const STREAM_STATUS_CLOSED: usize = 6;
const STREAM_STATUS_ERROR: usize = 7;

/// Maximum small upload body kept for offline privacy scrubbing and family servers (`privacy.rs` cap).
const MAX_PRIVACY_CAPTURE_BYTES: usize = 64 * 1024;
/// How long an upload stream reader sleeps between empty polls when a stream is still open.
const STREAM_GAP_POLL: Duration = Duration::from_millis(2);
/// How often a waiting delegate callback checks whether the task was cancelled or timed out.
const DELEGATE_POLL: Duration = Duration::from_millis(50);

/// How a session task provides its HTTP request body without eagerly copying streams into RAM.
pub(super) enum UploadSource {
    Empty,
    Bytes(Vec<u8>),
    File(PathBuf),
    Stream {
        stream: Id,
        streamed_request: bool,
        declared_length: Option<u64>,
    },
}

impl UploadSource {
    pub(super) fn known_length(&self) -> Option<u64> {
        match self {
            Self::Empty => Some(0),
            Self::Bytes(bytes) => Some(bytes.len() as u64),
            Self::File(path) => std::fs::metadata(path).ok().map(|meta| meta.len()),
            Self::Stream { declared_length, .. } => *declared_length,
        }
    }

    pub(super) fn is_empty(&self) -> bool {
        match self {
            Self::Empty => true,
            Self::Bytes(bytes) => bytes.is_empty(),
            Self::File(_) | Self::Stream { .. } => false,
        }
    }

    pub(super) fn is_streamed(&self) -> bool {
        matches!(self, Self::File(_) | Self::Stream { .. })
    }
}

impl Drop for UploadSource {
    fn drop(&mut self) {
        if let Self::Stream { stream, .. } = self {
            if *stream != 0 {
                counted::release(*stream);
                *stream = 0;
            }
        }
    }
}

/// Active upload body reader used during a live transfer, supporting retries and SHA-256 hashing.
pub(super) struct UploadReader {
    task: Id,
    gate: Arc<TaskGate>,
    source: UploadReaderState,
    expected: i64,
    sent_total: u64,
    started_mark: Duration,
    idle: Duration,
    resource: Duration,
    hasher: BodyHasher,
    capture_body: bool,
    captured: Option<Vec<u8>>,
}

enum UploadReaderState {
    Empty,
    Bytes {
        bytes: Vec<u8>,
        offset: usize,
    },
    File {
        path: PathBuf,
        file: Option<File>,
    },
    Stream {
        stream: Id,
        streamed_request: bool,
        opened: bool,
        consumed: bool,
    },
}

impl UploadReader {
    pub(super) fn new(
        task: Id,
        gate: Arc<TaskGate>,
        mut source: UploadSource,
        started_mark: Duration,
        idle: Duration,
        resource: Duration,
        capture_body: bool,
    ) -> Self {
        let expected = source.known_length().map_or(-1, |length| length as i64);
        let state = match &mut source {
            UploadSource::Empty => UploadReaderState::Empty,
            UploadSource::Bytes(bytes) => UploadReaderState::Bytes {
                bytes: std::mem::take(bytes),
                offset: 0,
            },
            UploadSource::File(path) => UploadReaderState::File {
                path: std::mem::take(path),
                file: None,
            },
            UploadSource::Stream {
                stream,
                streamed_request,
                ..
            } => UploadReaderState::Stream {
                stream: std::mem::replace(stream, 0),
                streamed_request: *streamed_request,
                opened: false,
                consumed: false,
            },
        };
        Self {
            task,
            gate,
            source: state,
            expected,
            sent_total: 0,
            started_mark,
            idle,
            resource,
            hasher: BodyHasher::new(),
            capture_body,
            captured: capture_body.then(Vec::new),
        }
    }

    pub(super) fn is_empty(&self) -> bool {
        match &self.source {
            UploadReaderState::Empty => true,
            UploadReaderState::Bytes { bytes, .. } => bytes.is_empty(),
            UploadReaderState::File { .. } | UploadReaderState::Stream { .. } => false,
        }
    }

    pub(super) fn known_length(&self) -> Option<u64> {
        if self.expected >= 0 {
            Some(self.expected as u64)
        } else {
            None
        }
    }

    /// Updates declared length from a redirected request's `Content-Length` header if streaming.
    pub(super) fn update_declared_length(&mut self, declared: Option<u64>) {
        if matches!(self.source, UploadReaderState::Stream { .. }) {
            self.expected = declared.map_or(-1, |length| length as i64);
        }
    }

    pub(super) fn clear_body(&mut self) {
        self.close_stream();
        self.source = UploadReaderState::Empty;
        self.expected = 0;
        self.sent_total = 0;
        self.hasher = BodyHasher::new();
        self.captured = None;
    }

    /// Returns `(sha256_fingerprint, small_body_for_privacy_or_family)` for what was actually sent.
    pub(super) fn take_sent_summary(&mut self) -> (Option<String>, Vec<u8>) {
        let fingerprint = std::mem::take(&mut self.hasher).finish();
        let captured = self.captured.take().unwrap_or_default();
        (fingerprint, captured)
    }

    /// Prepares the body for an initial send or a retry/redirect.
    ///
    /// For `uploadTaskWithStreamedRequest:` or a consumed stream, asks the delegate's
    /// `URLSession:task:needNewBodyStream:` for a fresh stream.
    pub(super) fn prepare_attempt(&mut self, retry: bool) -> Result<(), Failure> {
        self.sent_total = 0;
        self.hasher = BodyHasher::new();
        self.captured = self.capture_body.then(Vec::new);
        match &mut self.source {
            UploadReaderState::Empty => Ok(()),
            UploadReaderState::Bytes { offset, .. } => {
                *offset = 0;
                Ok(())
            }
            UploadReaderState::File { path, file } => {
                let opened = File::open(path).map_err(|_| Failure::Connect)?;
                if let Ok(meta) = opened.metadata() {
                    self.expected = meta.len() as i64;
                }
                *file = Some(opened);
                Ok(())
            }
            UploadReaderState::Stream {
                stream,
                streamed_request,
                opened,
                consumed,
            } => {
                let needs_fresh = (*stream == 0 && *streamed_request) || (retry && *consumed);
                if needs_fresh {
                    if *stream != 0 {
                        if *opened {
                            runtime::send(*stream, "close", &[]);
                        }
                        counted::release(*stream);
                        *stream = 0;
                        *opened = false;
                    }
                    let fresh = ask_new_body_stream(self.task, &self.gate, self.started_mark, self.resource)?;
                    *stream = fresh;
                    *opened = false;
                    *consumed = false;
                }
                if *stream == 0 {
                    return Err(Failure::BodyStreamExhausted);
                }
                Ok(())
            }
        }
    }

    /// Reads the next chunk of upload data into `target`, hashing sent bytes and reporting progress.
    pub(super) fn read_chunk(&mut self, target: &mut [u8]) -> Result<usize, Failure> {
        if !self.gate.wait_if_suspended() {
            return Err(Failure::Cancelled);
        }
        if self.gate.active_elapsed_since(self.started_mark) >= self.resource {
            return Err(Failure::Timeout);
        }
        let count = match &mut self.source {
            UploadReaderState::Empty => 0,
            UploadReaderState::Bytes { bytes, offset } => {
                let remaining = bytes.len().saturating_sub(*offset);
                let count = remaining.min(target.len());
                target[..count].copy_from_slice(&bytes[*offset..*offset + count]);
                *offset += count;
                count
            }
            UploadReaderState::File { path, file } => {
                if file.is_none() {
                    *file = Some(File::open(path).map_err(|_| Failure::Connect)?);
                }
                file.as_mut().unwrap().read(target).map_err(|_| Failure::Connect)?
            }
            UploadReaderState::Stream {
                stream,
                opened,
                consumed,
                ..
            } => {
                if *stream == 0 {
                    return Ok(0);
                }
                if !*opened {
                    if runtime::send(*stream, "streamStatus", &[]) == STREAM_STATUS_NOT_OPEN {
                        runtime::send(*stream, "open", &[]);
                    }
                    *opened = true;
                }
                let read = read_stream_chunk(
                    *stream,
                    target,
                    Some((&self.gate, self.started_mark)),
                    self.idle,
                    self.resource,
                )?;
                if read > 0 {
                    *consumed = true;
                } else {
                    runtime::send(*stream, "close", &[]);
                }
                read
            }
        };
        if count > 0 {
            let chunk = &target[..count];
            self.hasher.update(chunk);
            if let Some(buffer) = self.captured.as_mut() {
                if buffer.len().saturating_add(count) <= MAX_PRIVACY_CAPTURE_BYTES {
                    buffer.extend_from_slice(chunk);
                } else {
                    self.captured = None;
                }
            }
            self.sent_total += count as u64;
            if self.task != 0 {
                session_stream::upload_progress(self.task, count as u64, self.sent_total, self.expected);
            }
        }
        Ok(count)
    }

    fn close_stream(&mut self) {
        if let UploadReaderState::Stream { stream, opened, .. } = &mut self.source {
            if *stream != 0 {
                if *opened {
                    runtime::send(*stream, "close", &[]);
                }
                counted::release(*stream);
                *stream = 0;
                *opened = false;
            }
        }
    }
}

impl Drop for UploadReader {
    fn drop(&mut self) {
        self.close_stream();
    }
}

/// Reads one chunk from an `NSInputStream`, waiting across temporary gaps on the active clock.
pub(super) fn read_stream_chunk(
    stream: Id,
    target: &mut [u8],
    gate_clock: Option<(&TaskGate, Duration)>,
    idle: Duration,
    resource: Duration,
) -> Result<usize, Failure> {
    if stream == 0 || target.is_empty() {
        return Ok(0);
    }
    if runtime::send(stream, "streamStatus", &[]) == STREAM_STATUS_NOT_OPEN {
        runtime::send(stream, "open", &[]);
    }
    let wall_started = Instant::now();
    let mut gap_mark: Option<Duration> = None;
    let mut gap_wall: Option<Instant> = None;
    loop {
        if let Some((gate, started_mark)) = gate_clock {
            if !gate.wait_if_suspended() {
                return Err(Failure::Cancelled);
            }
            if gate.active_elapsed_since(started_mark) >= resource {
                return Err(Failure::Timeout);
            }
        } else if wall_started.elapsed() >= resource {
            return Err(Failure::Timeout);
        }
        let status = runtime::send(stream, "streamStatus", &[]);
        if status == STREAM_STATUS_AT_END || status == STREAM_STATUS_CLOSED {
            return Ok(0);
        }
        if status == STREAM_STATUS_ERROR {
            return Err(Failure::Connect);
        }
        let available = runtime::send(stream, "hasBytesAvailable", &[]) & 0xFF != 0;
        if available {
            let count =
                runtime::send(stream, "read:maxLength:", &[target.as_mut_ptr() as usize, target.len()]) as isize;
            if count > 0 {
                return Ok(count as usize);
            }
            if count < 0 {
                return Err(Failure::Connect);
            }
            let after_status = runtime::send(stream, "streamStatus", &[]);
            if after_status == STREAM_STATUS_AT_END || after_status == STREAM_STATUS_CLOSED {
                return Ok(0);
            }
            if after_status == STREAM_STATUS_ERROR {
                return Err(Failure::Connect);
            }
        }
        let gap_elapsed = match gate_clock {
            Some((gate, _)) => {
                let mark = *gap_mark.get_or_insert_with(|| gate.active_now());
                gate.active_elapsed_since(mark)
            }
            None => gap_wall.get_or_insert_with(Instant::now).elapsed(),
        };
        if gap_elapsed >= idle {
            return Err(Failure::Timeout);
        }
        std::thread::sleep(STREAM_GAP_POLL);
    }
}

/// Asks the session delegate for a new upload body stream via `URLSession:task:needNewBodyStream:`.
fn ask_new_body_stream(task: Id, gate: &TaskGate, started_mark: Duration, resource: Duration) -> Result<Id, Failure> {
    let Some(session) = session_delivery::body_stream_listener(task) else {
        return Err(Failure::BodyStreamExhausted);
    };
    let (sender, receiver) = channel::<Id>();
    session_delivery::tell_later(task, move || {
        if session_delivery::cancelled(task) {
            return;
        }
        let block = body_stream_block(sender);
        session_delivery::tell_need_body_stream(session, task, block);
        block_release(block as *mut BlockHeader);
    });
    loop {
        if gate.is_cancelled() {
            return Err(Failure::Cancelled);
        }
        let remaining = gate.active_remaining_since(started_mark, resource);
        if remaining.is_zero() {
            return Err(Failure::Timeout);
        }
        match receiver.recv_timeout(remaining.min(DELEGATE_POLL)) {
            Ok(stream) => {
                if gate.is_cancelled() {
                    if stream != 0 {
                        counted::release(stream);
                    }
                    return Err(Failure::Cancelled);
                }
                if stream == 0 {
                    return Err(Failure::BodyStreamExhausted);
                }
                return Ok(stream);
            }
            Err(RecvTimeoutError::Disconnected) => return Err(Failure::BodyStreamExhausted),
            Err(RecvTimeoutError::Timeout) => {}
        }
    }
}

fn body_stream_block(sender: Sender<Id>) -> usize {
    allocate_answer_block(Box::new(move |stream| {
        if stream != 0 {
            counted::keep(stream);
        }
        let _ = sender.send(stream);
    }))
}
