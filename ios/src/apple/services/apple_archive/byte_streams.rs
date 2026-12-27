//! Apple Archive core byte streams (`AAFileStream*`, `AASharedBufferPipe*`, `AAByteStream*`, `AACustomByteStream*`).
//!
//! Used by `super::register`, `super::compression_streams`, `super::archive_streams`, and
//! `super::encryption`. Uses `crate::apple_system::io` and `crate::loader::symbols::Registry`.
//!
//! Main parts, in order: `register`, callback and pipe types, `ByteStream` dispatch, internal I/O
//! helpers, and the file, pipe, and custom byte-stream C entry points.

use super::compression_streams::{CompressionWriter, DecompressionReader};
use super::encryption_streams::{DecryptionReader, EncryptionWriter};
use super::{host_path_from_pointer, STATUS_ERROR, STATUS_OK};
use crate::loader::symbols::Registry;
use std::collections::VecDeque;
use std::ffi::CString;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};

/// So much more room at a time for a read whose size a file states.
const READ_STEP: usize = 1 << 20;

/// Registers core Apple Archive byte-stream C entry points.
pub(super) fn register(registry: &mut Registry) {
    registry.function("AAFileStreamOpenWithPath", file_stream_open_with_path as usize);
    registry.function("AAFileStreamOpenWithFD", file_stream_open_with_descriptor as usize);
    registry.function("AATempFileStreamOpen", temporary_file_stream_open as usize);
    registry.function("AASharedBufferPipeOpen", shared_buffer_pipe_open as usize);
    registry.function("AAByteStreamRead", byte_stream_read as usize);
    registry.function("AAByteStreamPRead", byte_stream_read_at as usize);
    registry.function("AAByteStreamWrite", byte_stream_write as usize);
    registry.function("AAByteStreamPWrite", byte_stream_write_at as usize);
    registry.function("AAByteStreamSeek", byte_stream_seek as usize);
    registry.function("AAByteStreamCancel", byte_stream_cancel as usize);
    registry.function("AAByteStreamClose", byte_stream_close as usize);
    registry.function("AACustomByteStreamOpen", custom_byte_stream_open as usize);
    registry.function("AACustomByteStreamSetData", custom_byte_stream_set_data as usize);
    registry.function("AACustomByteStreamSetCloseProc", custom_byte_stream_set_close as usize);
    registry.function(
        "AACustomByteStreamSetCancelProc",
        custom_byte_stream_set_cancel as usize,
    );
    registry.function("AACustomByteStreamSetReadProc", custom_byte_stream_set_read as usize);
    registry.function("AACustomByteStreamSetWriteProc", custom_byte_stream_set_write as usize);
    registry.function(
        "AACustomByteStreamSetPReadProc",
        custom_byte_stream_set_read_at as usize,
    );
    registry.function(
        "AACustomByteStreamSetPWriteProc",
        custom_byte_stream_set_write_at as usize,
    );
    registry.function("AACustomByteStreamSetSeekProc", custom_byte_stream_set_seek as usize);
    super::compression_streams::register(registry);
}

type CloseProc = unsafe extern "C" fn(*mut libc::c_void) -> i32;
type CancelProc = unsafe extern "C" fn(*mut libc::c_void);
type ReadProc = unsafe extern "C" fn(*mut libc::c_void, *mut u8, usize) -> isize;
type WriteProc = unsafe extern "C" fn(*mut libc::c_void, *const u8, usize) -> isize;
type ReadAtProc = unsafe extern "C" fn(*mut libc::c_void, *mut u8, usize, i64) -> isize;
type WriteAtProc = unsafe extern "C" fn(*mut libc::c_void, *const u8, usize, i64) -> isize;
type SeekProc = unsafe extern "C" fn(*mut libc::c_void, i64, i32) -> i64;

#[derive(Default)]
pub(super) struct CustomByteCallbacks {
    data: *mut libc::c_void,
    close: Option<CloseProc>,
    cancel: Option<CancelProc>,
    read: Option<ReadProc>,
    write: Option<WriteProc>,
    read_at: Option<ReadAtProc>,
    write_at: Option<WriteAtProc>,
    seek: Option<SeekProc>,
}

struct PipeInner {
    queue: VecDeque<u8>,
    capacity: usize,
    writer_closed: bool,
    reader_closed: bool,
    cancelled: bool,
}

pub(super) struct SharedPipe {
    state: Mutex<PipeInner>,
    ready: Condvar,
}

pub(super) enum ByteStreamKind {
    File { descriptor: i32, closes: bool },
    PipeWriter(Arc<SharedPipe>),
    PipeReader(Arc<SharedPipe>),
    CompressionOutput(CompressionWriter),
    DecompressionInput(DecompressionReader),
    EncryptionOutput(Box<EncryptionWriter>),
    DecryptionInput(Box<DecryptionReader>),
    Custom(CustomByteCallbacks),
}

pub(super) struct ByteStream {
    pub(super) cancelled: AtomicBool,
    pub(super) kind: ByteStreamKind,
}

/// Allocates an opaque heap `ByteStream` wrapping `kind`.
pub(super) fn wrap_stream(kind: ByteStreamKind) -> *mut ByteStream {
    Box::into_raw(Box::new(ByteStream {
        cancelled: AtomicBool::new(false),
        kind,
    }))
}

/// Writes the complete `bytes` slice into `stream`, failing on short write or error.
pub(super) unsafe fn write_all_bytes(stream: *mut ByteStream, bytes: &[u8]) -> Result<(), ()> {
    let mut written = 0usize;
    while written < bytes.len() {
        let count = byte_stream_write(stream, bytes.as_ptr().add(written), bytes.len() - written);
        if count <= 0 {
            return Err(());
        }
        written += count as usize;
    }
    Ok(())
}

/// Cuts a file stream off at `length` bytes; other streams keep what they hold.
pub(super) unsafe fn truncate_stream(stream: *mut ByteStream, length: u64) -> Result<(), ()> {
    let ByteStreamKind::File { descriptor, .. } = &(*stream).kind else {
        return Ok(());
    };
    let length = i64::try_from(length).map_err(|_| ())?;
    if libc::ftruncate(*descriptor, length) < 0 {
        return Err(());
    }
    Ok(())
}

/// Adds to `output` the next bytes of `stream`, `count` of them or as many as there are.
pub(super) unsafe fn read_up_to(stream: *mut ByteStream, count: usize, output: &mut Vec<u8>) -> Result<(), ()> {
    fill_up_to(count, output, |room, _| {
        byte_stream_read(stream, room.as_mut_ptr(), room.len())
    })
}

/// `read_up_to` by positional reads from `offset` on.
pub(super) unsafe fn read_at_up_to(
    stream: *mut ByteStream,
    offset: usize,
    count: usize,
    output: &mut Vec<u8>,
) -> Result<(), ()> {
    fill_up_to(count, output, |room, done| {
        let Some(at) = offset.checked_add(done).and_then(|at| i64::try_from(at).ok()) else {
            return -1;
        };
        byte_stream_read_at(stream, room.as_mut_ptr(), room.len(), at)
    })
}

/// The count may come from a file: memory grows only with what `read` really gives.
fn fill_up_to(count: usize, output: &mut Vec<u8>, mut read: impl FnMut(&mut [u8], usize) -> isize) -> Result<(), ()> {
    let start = output.len();
    let mut done = 0;
    while done < count {
        let room = (count - done).min(READ_STEP);
        output.try_reserve(room).map_err(|_| ())?;
        output.resize(start + done + room, 0);
        let got = read(&mut output[start + done..], done);
        match usize::try_from(got) {
            Ok(0) => break,
            Ok(got) if got <= room => done += got,
            _ => return Err(()),
        }
    }
    output.truncate(start + done);
    Ok(())
}

/// Reads exactly `count` bytes from `stream`, returning `Ok(None)` at clean EOF before byte 0.
pub(super) unsafe fn read_exact_or_eof(stream: *mut ByteStream, count: usize) -> Result<Option<Vec<u8>>, ()> {
    // The count may come from a damaged file: memory grows only with what is really there.
    let mut buffer = Vec::new();
    let mut read_total = 0usize;
    while read_total < count {
        if read_total == buffer.len() {
            buffer.resize(count.min(read_total + READ_STEP), 0);
        }
        let got = byte_stream_read(stream, buffer.as_mut_ptr().add(read_total), buffer.len() - read_total);
        if got < 0 {
            return Err(());
        }
        if got == 0 {
            return if read_total == 0 { Ok(None) } else { Err(()) };
        }
        read_total += got as usize;
    }
    Ok(Some(buffer))
}

/// Reads all remaining bytes from `stream` until EOF.
pub(super) unsafe fn read_all_bytes(stream: *mut ByteStream) -> Result<Vec<u8>, ()> {
    let mut output = Vec::new();
    let mut scratch = [0u8; 16_384];
    loop {
        let got = byte_stream_read(stream, scratch.as_mut_ptr(), scratch.len());
        if got < 0 {
            return Err(());
        }
        if got == 0 {
            return Ok(output);
        }
        output.extend_from_slice(&scratch[..got as usize]);
    }
}

/// Reads at `offset` from `stream` into `buffer`.
pub(super) unsafe fn read_at_bytes(stream: *mut ByteStream, buffer: &mut [u8], offset: i64) -> isize {
    byte_stream_read_at(stream, buffer.as_mut_ptr(), buffer.len(), offset)
}

/// Seeks `stream` using standard `SEEK_SET`/`SEEK_CUR`/`SEEK_END` origin values.
pub(super) unsafe fn seek_bytes(stream: *mut ByteStream, offset: i64, origin: i32) -> i64 {
    byte_stream_seek(stream, offset, origin)
}

unsafe extern "C" fn file_stream_open_with_path(path: *const libc::c_char, flags: i32, mode: u16) -> *mut ByteStream {
    let Some(host_path) = host_path_from_pointer(path) else {
        return std::ptr::null_mut();
    };
    let Ok(path_text) = CString::new(host_path.as_os_str().as_bytes()) else {
        return std::ptr::null_mut();
    };
    let host_flags = crate::apple_system::io::open_flags(flags);
    let descriptor = libc::open(path_text.as_ptr(), host_flags, libc::c_uint::from(mode));
    if descriptor < 0 {
        return std::ptr::null_mut();
    }
    wrap_stream(ByteStreamKind::File {
        descriptor,
        closes: true,
    })
}

unsafe extern "C" fn file_stream_open_with_descriptor(descriptor: i32, closes: i32) -> *mut ByteStream {
    if descriptor < 0 {
        return std::ptr::null_mut();
    }
    wrap_stream(ByteStreamKind::File {
        descriptor,
        closes: closes != 0,
    })
}

unsafe extern "C" fn temporary_file_stream_open() -> *mut ByteStream {
    let mut template = std::env::temp_dir()
        .join("apple-archive-XXXXXX")
        .into_os_string()
        .into_vec();
    template.push(0);
    let descriptor = libc::mkstemp(template.as_mut_ptr() as *mut libc::c_char);
    if descriptor < 0 {
        return std::ptr::null_mut();
    }
    libc::unlink(template.as_ptr() as *const libc::c_char);
    wrap_stream(ByteStreamKind::File {
        descriptor,
        closes: true,
    })
}

unsafe extern "C" fn shared_buffer_pipe_open(
    output: *mut *mut ByteStream,
    input: *mut *mut ByteStream,
    capacity: usize,
) -> i32 {
    if output.is_null() || input.is_null() {
        return STATUS_ERROR;
    }
    let pipe = Arc::new(SharedPipe {
        state: Mutex::new(PipeInner {
            queue: VecDeque::new(),
            capacity: capacity.max(4096),
            writer_closed: false,
            reader_closed: false,
            cancelled: false,
        }),
        ready: Condvar::new(),
    });
    *output = wrap_stream(ByteStreamKind::PipeWriter(Arc::clone(&pipe)));
    *input = wrap_stream(ByteStreamKind::PipeReader(pipe));
    STATUS_OK
}

pub(super) unsafe extern "C" fn byte_stream_read(stream: *mut ByteStream, buffer: *mut u8, count: usize) -> isize {
    if stream.is_null() || (buffer.is_null() && count > 0) || (*stream).cancelled.load(Ordering::Relaxed) {
        return -1;
    }
    let slice = if count == 0 {
        &mut []
    } else {
        std::slice::from_raw_parts_mut(buffer, count)
    };
    match &mut (*stream).kind {
        ByteStreamKind::File { descriptor, .. } => libc::read(*descriptor, buffer as *mut libc::c_void, count),
        ByteStreamKind::PipeReader(pipe) => {
            let mut inner = pipe.state.lock().unwrap();
            while inner.queue.is_empty() && !inner.writer_closed && !inner.cancelled {
                inner = pipe.ready.wait(inner).unwrap();
            }
            if inner.cancelled {
                return -1;
            }
            let take = inner.queue.len().min(slice.len());
            for slot in slice.iter_mut().take(take) {
                *slot = inner.queue.pop_front().unwrap();
            }
            pipe.ready.notify_all();
            take as isize
        }
        ByteStreamKind::DecompressionInput(reader) => reader.read(slice),
        ByteStreamKind::DecryptionInput(reader) => reader.read(slice),
        ByteStreamKind::Custom(custom) => custom.read.map_or(-1, |callback| callback(custom.data, buffer, count)),
        _ => -1,
    }
}

pub(super) unsafe extern "C" fn byte_stream_read_at(
    stream: *mut ByteStream,
    buffer: *mut u8,
    count: usize,
    offset: i64,
) -> isize {
    if stream.is_null() || (buffer.is_null() && count > 0) || (*stream).cancelled.load(Ordering::Relaxed) {
        return -1;
    }
    let slice = if count == 0 {
        &mut []
    } else {
        std::slice::from_raw_parts_mut(buffer, count)
    };
    match &mut (*stream).kind {
        ByteStreamKind::File { descriptor, .. } => libc::pread(*descriptor, buffer as *mut libc::c_void, count, offset),
        ByteStreamKind::DecompressionInput(reader) => reader.read_at(slice, offset),
        ByteStreamKind::DecryptionInput(reader) => reader.read_at(slice, offset),
        ByteStreamKind::Custom(custom) => custom
            .read_at
            .map_or(-1, |callback| callback(custom.data, buffer, count, offset)),
        _ => -1,
    }
}

pub(super) unsafe extern "C" fn byte_stream_write(stream: *mut ByteStream, buffer: *const u8, count: usize) -> isize {
    if stream.is_null() || (buffer.is_null() && count > 0) || (*stream).cancelled.load(Ordering::Relaxed) {
        return -1;
    }
    let slice = if count == 0 {
        &[]
    } else {
        std::slice::from_raw_parts(buffer, count)
    };
    match &mut (*stream).kind {
        ByteStreamKind::File { descriptor, .. } => libc::write(*descriptor, buffer as *const libc::c_void, count),
        ByteStreamKind::PipeWriter(pipe) => {
            let mut inner = pipe.state.lock().unwrap();
            let mut written = 0usize;
            while written < slice.len() {
                while inner.queue.len() >= inner.capacity && !inner.reader_closed && !inner.cancelled {
                    inner = pipe.ready.wait(inner).unwrap();
                }
                if inner.reader_closed || inner.cancelled {
                    return -1;
                }
                let room = inner.capacity - inner.queue.len();
                let take = room.min(slice.len() - written);
                inner.queue.extend(&slice[written..written + take]);
                written += take;
                pipe.ready.notify_all();
            }
            written as isize
        }
        ByteStreamKind::CompressionOutput(writer) => writer.write(slice),
        ByteStreamKind::EncryptionOutput(writer) => writer.write(slice),
        ByteStreamKind::Custom(custom) => custom.write.map_or(-1, |callback| callback(custom.data, buffer, count)),
        _ => -1,
    }
}

pub(super) unsafe extern "C" fn byte_stream_write_at(
    stream: *mut ByteStream,
    buffer: *const u8,
    count: usize,
    offset: i64,
) -> isize {
    if stream.is_null() || (buffer.is_null() && count > 0) || (*stream).cancelled.load(Ordering::Relaxed) {
        return -1;
    }
    match &mut (*stream).kind {
        ByteStreamKind::File { descriptor, .. } => {
            libc::pwrite(*descriptor, buffer as *const libc::c_void, count, offset)
        }
        ByteStreamKind::Custom(custom) => custom
            .write_at
            .map_or(-1, |callback| callback(custom.data, buffer, count, offset)),
        _ => -1,
    }
}

unsafe extern "C" fn byte_stream_seek(stream: *mut ByteStream, offset: i64, origin: i32) -> i64 {
    if stream.is_null() || (*stream).cancelled.load(Ordering::Relaxed) {
        return -1;
    }
    match &mut (*stream).kind {
        ByteStreamKind::File { descriptor, .. } => libc::lseek(*descriptor, offset, origin),
        ByteStreamKind::DecompressionInput(reader) => reader.seek(offset, origin),
        ByteStreamKind::DecryptionInput(reader) => reader.seek(offset, origin),
        ByteStreamKind::Custom(custom) => custom.seek.map_or(-1, |callback| callback(custom.data, offset, origin)),
        _ => -1,
    }
}

unsafe extern "C" fn byte_stream_cancel(stream: *mut ByteStream) {
    if stream.is_null() {
        return;
    }
    (*stream).cancelled.store(true, Ordering::Relaxed);
    match &(*stream).kind {
        ByteStreamKind::PipeWriter(pipe) | ByteStreamKind::PipeReader(pipe) => {
            let mut inner = pipe.state.lock().unwrap();
            inner.cancelled = true;
            pipe.ready.notify_all();
        }
        ByteStreamKind::Custom(custom) => {
            if let Some(callback) = custom.cancel {
                callback(custom.data);
            }
        }
        _ => {}
    }
}

pub(super) unsafe extern "C" fn byte_stream_close(stream: *mut ByteStream) -> i32 {
    if stream.is_null() {
        return STATUS_OK;
    }
    let mut boxed = Box::from_raw(stream);
    let cancelled = boxed.cancelled.load(Ordering::Relaxed);
    match &mut boxed.kind {
        ByteStreamKind::File { descriptor, closes } => {
            if *closes && libc::close(*descriptor) < 0 {
                return STATUS_ERROR;
            }
            STATUS_OK
        }
        ByteStreamKind::PipeWriter(pipe) => {
            let mut inner = pipe.state.lock().unwrap();
            inner.writer_closed = true;
            pipe.ready.notify_all();
            STATUS_OK
        }
        ByteStreamKind::PipeReader(pipe) => {
            let mut inner = pipe.state.lock().unwrap();
            inner.reader_closed = true;
            pipe.ready.notify_all();
            STATUS_OK
        }
        ByteStreamKind::CompressionOutput(writer) => writer.finish(),
        // A cancelled writer drops what it holds.
        ByteStreamKind::EncryptionOutput(_) if cancelled => STATUS_ERROR,
        ByteStreamKind::EncryptionOutput(writer) => writer.finish(None),
        ByteStreamKind::DecompressionInput(_) => STATUS_OK,
        ByteStreamKind::DecryptionInput(reader) => reader.close(),
        ByteStreamKind::Custom(custom) => custom.close.map_or(STATUS_OK, |callback| callback(custom.data)),
    }
}

unsafe extern "C" fn custom_byte_stream_open() -> *mut ByteStream {
    wrap_stream(ByteStreamKind::Custom(CustomByteCallbacks::default()))
}

unsafe extern "C" fn custom_byte_stream_set_data(stream: *mut ByteStream, data: *mut libc::c_void) {
    if !stream.is_null() {
        if let ByteStreamKind::Custom(custom) = &mut (*stream).kind {
            custom.data = data;
        }
    }
}

unsafe extern "C" fn custom_byte_stream_set_close(stream: *mut ByteStream, callback: CloseProc) {
    if !stream.is_null() {
        if let ByteStreamKind::Custom(custom) = &mut (*stream).kind {
            custom.close = Some(callback);
        }
    }
}

unsafe extern "C" fn custom_byte_stream_set_cancel(stream: *mut ByteStream, callback: CancelProc) {
    if !stream.is_null() {
        if let ByteStreamKind::Custom(custom) = &mut (*stream).kind {
            custom.cancel = Some(callback);
        }
    }
}

unsafe extern "C" fn custom_byte_stream_set_read(stream: *mut ByteStream, callback: ReadProc) {
    if !stream.is_null() {
        if let ByteStreamKind::Custom(custom) = &mut (*stream).kind {
            custom.read = Some(callback);
        }
    }
}

unsafe extern "C" fn custom_byte_stream_set_write(stream: *mut ByteStream, callback: WriteProc) {
    if !stream.is_null() {
        if let ByteStreamKind::Custom(custom) = &mut (*stream).kind {
            custom.write = Some(callback);
        }
    }
}

unsafe extern "C" fn custom_byte_stream_set_read_at(stream: *mut ByteStream, callback: ReadAtProc) {
    if !stream.is_null() {
        if let ByteStreamKind::Custom(custom) = &mut (*stream).kind {
            custom.read_at = Some(callback);
        }
    }
}

unsafe extern "C" fn custom_byte_stream_set_write_at(stream: *mut ByteStream, callback: WriteAtProc) {
    if !stream.is_null() {
        if let ByteStreamKind::Custom(custom) = &mut (*stream).kind {
            custom.write_at = Some(callback);
        }
    }
}

unsafe extern "C" fn custom_byte_stream_set_seek(stream: *mut ByteStream, callback: SeekProc) {
    if !stream.is_null() {
        if let ByteStreamKind::Custom(custom) = &mut (*stream).kind {
            custom.seek = Some(callback);
        }
    }
}
