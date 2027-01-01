//! Streaming response pipes and bounded file streams under a unified per-page lifetime.
//!
//! Used by `super` (`page_opened`/`page_closed`), `super::requests` (file Range streaming and scheme
//! response streaming), `services::web_kit::scheme_tasks` (pushing headers, chunks, EOF, and errors),
//! and `loader::android_web` (reading chunks and closing cancelled streams from Android).
//!
//! Main parts, in order: stream head and sink types, temp-file spill buffer, unified page-lifetime
//! registry, scheme-stream producer/consumer API, and bounded local-file streaming.

use std::collections::{HashMap, HashSet, VecDeque};
use std::fs::{File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use crate::apple::core_data::foundation::bundle;
use crate::apple::core_data::run_loop;

/// Maximum bytes held in RAM per stream before background producers pause or main-thread chunks spill.
const MAX_MEMORY_BYTES: usize = 2 * 1024 * 1024;
/// Queued bytes below which paused background producers resume.
const LOW_WATER_BYTES: usize = 512 * 1024;
/// Hard disk safety cap for one spilled stream so a runaway producer cannot fill device storage.
const MAX_SPILL_BYTES: u64 = 256 * 1024 * 1024;
/// Maximum time Android waits for a scheme handler to send response headers.
const HEAD_WAIT_TIMEOUT: Duration = Duration::from_secs(60);
/// Maximum idle time waiting for the next chunk of an open scheme stream before aborting.
const READ_IDLE_TIMEOUT: Duration = Duration::from_secs(120);
/// Return code from `read_stream` indicating the stream reached EOF.
pub const READ_EOF: i32 = -1;
/// Return code from `read_stream` indicating a mid-stream network failure.
pub const READ_FAILED: i32 = -2;

/// Response metadata sent as soon as `didReceiveResponse:` arrives or a file range opens.
#[derive(Clone, Debug)]
pub struct StreamHead {
    pub status: u16,
    pub kind: String,
    pub encoding: String,
    pub headers: Vec<(String, String)>,
}

/// Result of waiting for a scheme handler's initial response head.
pub enum HeadOutcome {
    Ready(u64, StreamHead),
    Failed(String),
    Cancelled,
}

enum HeadState {
    Waiting,
    Ready(StreamHead),
    Failed(String),
    Closed,
}

/// Temporary file backing overflow bytes so main-thread producers never block or grow RAM unboundedly.
struct SpillBuffer {
    file: File,
    path: PathBuf,
    read_offset: u64,
    write_offset: u64,
}

impl SpillBuffer {
    fn create(stream_id: u64) -> Option<Self> {
        let folder = spill_folder();
        let _ = std::fs::create_dir_all(&folder);
        let path = folder.join(format!("web-stream-{}-{stream_id}.tmp", std::process::id()));
        let file = OpenOptions::new()
            .create(true)
            .truncate(true)
            .read(true)
            .write(true)
            .open(&path)
            .ok()?;
        Some(Self {
            file,
            path,
            read_offset: 0,
            write_offset: 0,
        })
    }

    fn available(&self) -> u64 {
        self.write_offset.saturating_sub(self.read_offset)
    }

    fn append(&mut self, bytes: &[u8]) -> bool {
        let next_end = self.write_offset.saturating_add(bytes.len() as u64);
        if next_end.saturating_sub(self.read_offset) > MAX_SPILL_BYTES {
            return false;
        }
        if self.file.seek(SeekFrom::Start(self.write_offset)).is_err() {
            return false;
        }
        if self.file.write_all(bytes).is_err() {
            return false;
        }
        self.write_offset = next_end;
        true
    }

    fn read_into(&mut self, into: &mut [u8]) -> Option<usize> {
        let available = self.available();
        if available == 0 {
            return Some(0);
        }
        let wanted = (into.len() as u64).min(available) as usize;
        self.file.seek(SeekFrom::Start(self.read_offset)).ok()?;
        let count = self.file.read(&mut into[..wanted]).ok()?;
        self.read_offset += count as u64;
        if self.read_offset == self.write_offset {
            self.read_offset = 0;
            self.write_offset = 0;
            let _ = self.file.set_len(0);
        }
        Some(count)
    }
}

impl Drop for SpillBuffer {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

fn spill_folder() -> PathBuf {
    let home = bundle::home();
    if !home.is_empty() {
        PathBuf::from(home).join("tmp")
    } else {
        std::env::temp_dir()
    }
}

struct PipeInner {
    head: HeadState,
    chunks: VecDeque<Vec<u8>>,
    queued_bytes: usize,
    spill: Option<SpillBuffer>,
    finished: bool,
    failed: Option<String>,
    closed: bool,
    on_cancel: Option<Box<dyn FnOnce() + Send>>,
}

struct PipeStream {
    identifier: u64,
    page_token: u64,
    state: Mutex<PipeInner>,
    changed: Condvar,
}

struct FileStream {
    page_token: u64,
    file: File,
    remaining: u64,
    closed: bool,
}

enum StreamEntry {
    Pipe(Arc<PipeStream>),
    File(Arc<Mutex<FileStream>>),
}

impl StreamEntry {
    fn page_token(&self) -> u64 {
        match self {
            StreamEntry::Pipe(pipe) => pipe.page_token,
            StreamEntry::File(file) => file.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).page_token,
        }
    }
}

#[derive(Default)]
struct StreamRegistry {
    live_pages: HashSet<u64>,
    entries: HashMap<u64, StreamEntry>,
}

/// Producer handle handed to `scheme_tasks` for one streaming web request.
#[derive(Clone)]
pub struct StreamSink {
    identifier: u64,
    stream: Arc<PipeStream>,
}

static NEXT_STREAM: AtomicU64 = AtomicU64::new(1);
static REGISTRY: Mutex<Option<StreamRegistry>> = Mutex::new(None);

fn registry() -> std::sync::MutexGuard<'static, Option<StreamRegistry>> {
    REGISTRY.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Registers page `token` as live so streams can be opened for it.
pub fn page_opened(token: u64) {
    let mut guard = registry();
    guard
        .get_or_insert_with(StreamRegistry::default)
        .live_pages
        .insert(token);
}

/// Closes page `token`, preventing any new streams and waking/cancelling every active stream.
pub fn page_closed(token: u64) {
    let extracted: Vec<StreamEntry> = {
        let mut guard = registry();
        let Some(state) = guard.as_mut() else {
            return;
        };
        state.live_pages.remove(&token);
        let ids: Vec<u64> = state
            .entries
            .iter()
            .filter(|(_, entry)| entry.page_token() == token)
            .map(|(&id, _)| id)
            .collect();
        ids.into_iter().filter_map(|id| state.entries.remove(&id)).collect()
    };
    for entry in extracted {
        close_entry(entry);
    }
}

/// Opens a new scheme stream bound to `page_token`; returns `None` if the page is already closed.
///
/// `on_cancel` is invoked at most once if Android or page teardown closes the stream before the
/// producer calls `finish` or `fail`.
pub fn open_stream(page_token: u64, on_cancel: impl FnOnce() + Send + 'static) -> Option<(u64, StreamSink)> {
    let mut guard = registry();
    let state = guard.get_or_insert_with(StreamRegistry::default);
    if !state.live_pages.contains(&page_token) {
        return None;
    }
    let identifier = NEXT_STREAM.fetch_add(1, Ordering::Relaxed);
    let stream = Arc::new(PipeStream {
        identifier,
        page_token,
        state: Mutex::new(PipeInner {
            head: HeadState::Waiting,
            chunks: VecDeque::new(),
            queued_bytes: 0,
            spill: None,
            finished: false,
            failed: None,
            closed: false,
            on_cancel: Some(Box::new(on_cancel)),
        }),
        changed: Condvar::new(),
    });
    state.entries.insert(identifier, StreamEntry::Pipe(stream.clone()));
    Some((identifier, StreamSink { identifier, stream }))
}

/// Opens a bounded local-file stream bound to `page_token`, reading directly from disk in chunks.
pub fn open_file_stream(page_token: u64, file: File, length: u64) -> Option<u64> {
    let mut guard = registry();
    let state = guard.get_or_insert_with(StreamRegistry::default);
    if !state.live_pages.contains(&page_token) {
        return None;
    }
    let identifier = NEXT_STREAM.fetch_add(1, Ordering::Relaxed);
    let entry = Arc::new(Mutex::new(FileStream {
        page_token,
        file,
        remaining: length,
        closed: false,
    }));
    state.entries.insert(identifier, StreamEntry::File(entry));
    Some(identifier)
}

impl StreamSink {
    /// Reports whether Android or page teardown has already closed this stream.
    pub fn is_closed(&self) -> bool {
        let inner = self
            .stream
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        inner.closed
    }

    /// Sends the HTTP response headers, unblocking `shouldInterceptRequest` immediately.
    pub fn send_head(&self, head: StreamHead) -> bool {
        let mut inner = self
            .stream
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if inner.closed || inner.finished || inner.failed.is_some() {
            return false;
        }
        inner.head = HeadState::Ready(head);
        self.stream.changed.notify_all();
        true
    }

    /// Pushes response bytes, pausing background producers at the memory cap and spilling
    /// main-thread producers to a temporary file so the game thread never blocks or OOMs.
    pub fn push_bytes(&self, bytes: Vec<u8>) -> bool {
        if bytes.is_empty() {
            return true;
        }
        let mut inner = self
            .stream
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if !run_loop::is_main_thread() {
            while !inner.closed && !inner.finished && inner.failed.is_none() && inner.queued_bytes >= MAX_MEMORY_BYTES {
                inner = self
                    .stream
                    .changed
                    .wait(inner)
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
            }
        }
        if inner.closed || inner.finished || inner.failed.is_some() {
            return false;
        }
        let already_spilling = inner.spill.as_ref().is_some_and(|spill| spill.available() > 0);
        let exceeds_memory = inner.queued_bytes.saturating_add(bytes.len()) > MAX_MEMORY_BYTES;
        if already_spilling || exceeds_memory {
            if inner.spill.is_none() {
                inner.spill = SpillBuffer::create(self.stream.identifier);
            }
            if let Some(spill) = inner.spill.as_mut() {
                if !spill.append(&bytes) {
                    inner.failed = Some("Response stream exceeded spill limit".to_string());
                    inner.on_cancel = None;
                    self.stream.changed.notify_all();
                    return false;
                }
                self.stream.changed.notify_all();
                return true;
            }
            inner.failed = Some("Response stream could not create temporary spill file".to_string());
            inner.on_cancel = None;
            self.stream.changed.notify_all();
            return false;
        }
        inner.queued_bytes += bytes.len();
        inner.chunks.push_back(bytes);
        self.stream.changed.notify_all();
        true
    }

    /// Marks the stream cleanly finished (`didFinish`); clears any cancel hook so stop never fires.
    pub fn finish(&self) {
        let mut inner = self
            .stream
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        inner.finished = true;
        inner.on_cancel = None;
        self.stream.changed.notify_all();
    }

    /// Marks the stream failed (`didFailWithError:`); wakes header or chunk waiters with an error.
    pub fn fail(&self, message: String) {
        let mut inner = self
            .stream
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if matches!(inner.head, HeadState::Waiting) {
            inner.head = HeadState::Failed(message.clone());
        }
        inner.failed = Some(message);
        inner.on_cancel = None;
        self.stream.changed.notify_all();
    }

    /// Marks the stream cancelled from the Rust side (for example, navigation stopped).
    pub fn cancel_from_host(&self) {
        let mut inner = self
            .stream
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if matches!(inner.head, HeadState::Waiting) {
            inner.head = HeadState::Closed;
        }
        inner.closed = true;
        inner.on_cancel = None;
        inner.chunks.clear();
        inner.queued_bytes = 0;
        inner.spill = None;
        self.stream.changed.notify_all();
        drop(inner);
        remove_entry(self.identifier);
    }
}

/// Blocks on Android's loader thread until `didReceiveResponse:`, failure, page close, or timeout.
pub fn wait_for_head(identifier: u64) -> HeadOutcome {
    let Some(StreamEntry::Pipe(stream)) = lookup_entry(identifier) else {
        return HeadOutcome::Cancelled;
    };
    let deadline = Instant::now() + HEAD_WAIT_TIMEOUT;
    let mut inner = stream.state.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    while matches!(inner.head, HeadState::Waiting) {
        if inner.closed {
            break;
        }
        let Some(remaining) = deadline.checked_duration_since(Instant::now()) else {
            inner.closed = true;
            inner.head = HeadState::Closed;
            let cancel = inner.on_cancel.take();
            drop(inner);
            remove_entry(identifier);
            if let Some(cancel) = cancel {
                cancel();
            }
            return HeadOutcome::Cancelled;
        };
        let (guard, _) = stream
            .changed
            .wait_timeout(inner, remaining)
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        inner = guard;
    }
    match &inner.head {
        HeadState::Ready(head) => HeadOutcome::Ready(identifier, head.clone()),
        HeadState::Failed(message) => {
            let reason = message.clone();
            drop(inner);
            remove_entry(identifier);
            HeadOutcome::Failed(reason)
        }
        HeadState::Closed | HeadState::Waiting => {
            drop(inner);
            remove_entry(identifier);
            HeadOutcome::Cancelled
        }
    }
}

/// Reads up to `into.len()` bytes from stream `identifier`, returning bytes read, `READ_EOF`, or `READ_FAILED`.
pub fn read_stream(identifier: u64, into: &mut [u8]) -> i32 {
    if into.is_empty() {
        return 0;
    }
    let Some(entry) = lookup_entry(identifier) else {
        return READ_EOF;
    };
    match entry {
        StreamEntry::File(file_stream) => read_file_stream(identifier, &file_stream, into),
        StreamEntry::Pipe(stream) => read_pipe_stream(identifier, &stream, into),
    }
}

fn read_file_stream(identifier: u64, entry: &Arc<Mutex<FileStream>>, into: &mut [u8]) -> i32 {
    let mut state = entry.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if state.closed || state.remaining == 0 {
        drop(state);
        remove_entry(identifier);
        return READ_EOF;
    }
    let wanted = (into.len() as u64).min(state.remaining) as usize;
    match state.file.read(&mut into[..wanted]) {
        Ok(0) => {
            state.remaining = 0;
            drop(state);
            remove_entry(identifier);
            READ_EOF
        }
        Ok(count) => {
            state.remaining -= count as u64;
            count as i32
        }
        Err(_) => {
            state.closed = true;
            drop(state);
            remove_entry(identifier);
            READ_FAILED
        }
    }
}

fn read_pipe_stream(identifier: u64, stream: &Arc<PipeStream>, into: &mut [u8]) -> i32 {
    let mut deadline = Instant::now() + READ_IDLE_TIMEOUT;
    let mut inner = stream.state.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    loop {
        if let Some(front) = inner.chunks.front_mut() {
            let count = front.len().min(into.len());
            into[..count].copy_from_slice(&front[..count]);
            if count == front.len() {
                inner.chunks.pop_front();
            } else {
                front.drain(..count);
            }
            inner.queued_bytes = inner.queued_bytes.saturating_sub(count);
            if inner.queued_bytes < LOW_WATER_BYTES {
                stream.changed.notify_all();
            }
            return count as i32;
        }
        if let Some(spill) = inner.spill.as_mut() {
            if spill.available() > 0 {
                match spill.read_into(into) {
                    Some(count) if count > 0 => return count as i32,
                    Some(_) => {}
                    None => {
                        inner.failed = Some("Temporary spill read failed".to_string());
                    }
                }
            }
        }
        if inner.failed.is_some() {
            inner.spill = None;
            drop(inner);
            remove_entry(identifier);
            return READ_FAILED;
        }
        if inner.finished || inner.closed {
            inner.spill = None;
            drop(inner);
            remove_entry(identifier);
            return READ_EOF;
        }
        let Some(remaining) = deadline.checked_duration_since(Instant::now()) else {
            inner.closed = true;
            inner.spill = None;
            let cancel = inner.on_cancel.take();
            stream.changed.notify_all();
            drop(inner);
            remove_entry(identifier);
            if let Some(cancel) = cancel {
                cancel();
            }
            return READ_FAILED;
        };
        let (guard, timed_out) = stream
            .changed
            .wait_timeout(inner, remaining)
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        inner = guard;
        if !timed_out.timed_out() {
            deadline = Instant::now() + READ_IDLE_TIMEOUT;
        }
    }
}

/// Closes stream `identifier` from Android; invokes `on_cancel` if the task is still active.
pub fn close_stream(identifier: u64) {
    let Some(entry) = remove_entry(identifier) else {
        return;
    };
    close_entry(entry);
}

fn close_entry(entry: StreamEntry) {
    match entry {
        StreamEntry::File(file_stream) => {
            let mut state = file_stream.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            state.closed = true;
            state.remaining = 0;
        }
        StreamEntry::Pipe(stream) => {
            let cancel = {
                let mut inner = stream.state.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
                inner.closed = true;
                if matches!(inner.head, HeadState::Waiting) {
                    inner.head = HeadState::Closed;
                }
                inner.chunks.clear();
                inner.queued_bytes = 0;
                inner.spill = None;
                stream.changed.notify_all();
                if !inner.finished && inner.failed.is_none() {
                    inner.on_cancel.take()
                } else {
                    None
                }
            };
            if let Some(cancel) = cancel {
                cancel();
            }
        }
    }
}

fn lookup_entry(identifier: u64) -> Option<StreamEntry> {
    let guard = registry();
    let entry = guard.as_ref()?.entries.get(&identifier)?;
    Some(match entry {
        StreamEntry::Pipe(pipe) => StreamEntry::Pipe(pipe.clone()),
        StreamEntry::File(file) => StreamEntry::File(file.clone()),
    })
}

fn remove_entry(identifier: u64) -> Option<StreamEntry> {
    registry().as_mut().and_then(|state| state.entries.remove(&identifier))
}
