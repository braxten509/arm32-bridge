//! CoreFoundation `CFReadStream` backends and stream-pair constructors.
//!
//! Used by `super::register`, `super::property_lists`, `super::write_streams`, and
//! `crate::apple::media::web::cfnetwork` so memory, file, bound-pair, and native-socket read
//! streams share one `CFReadStream` class and runtime type ID.
//!
//! Uses `super::{allocator_frees, sockets, urls, write_streams}`,
//! `crate::apple::core_data::{collections, data}`, `crate::apple::services::extras`,
//! `crate::apple::shared::counted`, `crate::apple_objects::runtime`, and
//! `crate::loader::symbols`.
//!
//! Main parts, in order: status/event constants, `CFStreamError`/`CFStreamClientContext`/
//! `BoundChannel` types, `register`, public read-stream hooks, and `CFReadStream*`/`CFStream*`
//! C entry points.

use std::collections::{HashMap, VecDeque};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::sync::{Arc, Mutex, OnceLock};

use super::allocator_frees;
use super::sockets::CFSocketSignature;
use super::stream_clients::{
    self, EVENT_CAN_ACCEPT, EVENT_END_ENCOUNTERED, EVENT_ERROR_OCCURRED, EVENT_HAS_BYTES, EVENT_OPEN_COMPLETED,
};
use super::urls::file_path_of;
use super::write_streams::{alloc_write_stream, WriteSink};
use crate::apple::core_data::{collections, data};
use crate::apple::services::{extras, paths};
use crate::apple::shared::counted;
use crate::apple_objects::runtime::{self, Id};
use crate::loader::symbols::Registry;

pub(super) const STATUS_NOT_OPEN: isize = 0;
pub(super) const STATUS_OPEN: isize = 2;
const STATUS_AT_END: isize = 5;
pub(super) const STATUS_CLOSED: isize = 6;
pub(super) const STATUS_ERROR: isize = 7;
pub(super) const DOMAIN_POSIX: isize = 1;
pub(super) const POSIX_ENOENT: i32 = 2;
const STREAM_CHUNK_BYTES: usize = 4096;

/// C ABI layout of `CFStreamError`.
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct CFStreamError {
    pub domain: isize,
    pub error: i32,
}

/// C ABI layout of `CFStreamClientContext`.
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct CFStreamClientContext {
    pub version: isize,
    pub info: usize,
    pub retain: Option<extern "C" fn(usize) -> usize>,
    pub release: Option<extern "C" fn(usize)>,
    pub copy_description: Option<extern "C" fn(usize) -> Id>,
}

pub(super) struct BoundChannel {
    pub(super) bytes: VecDeque<u8>,
    pub(super) capacity: usize,
    pub(super) writer_closed: bool,
    /// The two streams, for as long as each lives.
    pub(super) reader: Id,
    pub(super) writer: Id,
}

enum ReadSource {
    Memory {
        bytes: Vec<u8>,
        cursor: usize,
        original_ptr: usize,
        free_original: bool,
    },
    File {
        path: String,
        handle: Option<File>,
        eof: bool,
    },
    Bound(Arc<Mutex<BoundChannel>>),
    NativeSocket {
        descriptor: i32,
        eof: bool,
    },
}

/// What a client can be told of next.
enum Next {
    Bytes,
    End,
    /// Another stream or nobody knows.
    Unknown,
    Socket(i32),
}

impl ReadSource {
    fn next(&self) -> Next {
        match self {
            ReadSource::Memory { bytes, cursor, .. } if *cursor < bytes.len() => Next::Bytes,
            ReadSource::Memory { .. } | ReadSource::File { eof: true, .. } => Next::End,
            ReadSource::File { .. } => Next::Bytes,
            ReadSource::Bound(channel) => {
                let guard = channel.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
                match (guard.bytes.is_empty(), guard.writer_closed) {
                    (false, _) => Next::Bytes,
                    (true, true) => Next::End,
                    (true, false) => Next::Unknown,
                }
            }
            ReadSource::NativeSocket { descriptor, .. } => Next::Socket(*descriptor),
        }
    }
}

struct ReadStreamEntry {
    source: ReadSource,
    status: isize,
    error: CFStreamError,
    properties: HashMap<String, Id>,
}

fn read_table() -> &'static Mutex<HashMap<Id, ReadStreamEntry>> {
    static TABLE: OnceLock<Mutex<HashMap<Id, ReadStreamEntry>>> = OnceLock::new();
    TABLE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Registers the `CFReadStream*` and `CFStreamCreate*Pair*` C functions.
pub(super) fn register(registry: &mut Registry) {
    registry.function("CFReadStreamCopyError", cf_read_stream_copy_error as usize);
    registry.function(
        "CFReadStreamCreateWithBytesNoCopy",
        cf_read_stream_create_with_bytes_no_copy as usize,
    );
    registry.function("CFReadStreamCreateWithFile", cf_read_stream_create_with_file as usize);
    registry.function("CFReadStreamGetBuffer", cf_read_stream_get_buffer as usize);
    registry.function("CFReadStreamGetError", cf_read_stream_get_error as usize);

    registry.function("CFStreamCreateBoundPair", cf_stream_create_bound_pair as usize);
    registry.function(
        "CFStreamCreatePairWithPeerSocketSignature",
        cf_stream_create_pair_with_signature as usize,
    );
    registry.function(
        "CFStreamCreatePairWithSocket",
        cf_stream_create_pair_with_socket as usize,
    );
}

/// Opens a CoreFoundation-owned read stream, returning `Some(ok)` if managed here.
pub fn open_read_stream(stream: Id) -> Option<bool> {
    let mut table = read_table().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let entry = table.get_mut(&stream)?;
    let ok = match &mut entry.source {
        ReadSource::Memory { .. } | ReadSource::Bound(_) => true,
        ReadSource::NativeSocket { descriptor, .. } => *descriptor >= 0,
        ReadSource::File { path, handle, .. } => match File::open(paths::host_path_string(path)) {
            Ok(file) => {
                *handle = Some(file);
                true
            }
            Err(_) => {
                entry.error = CFStreamError {
                    domain: DOMAIN_POSIX,
                    error: POSIX_ENOENT,
                };
                false
            }
        },
    };
    entry.status = match &entry.source {
        _ if !ok => STATUS_ERROR,
        ReadSource::Memory { bytes, .. } if bytes.is_empty() => STATUS_AT_END,
        _ => STATUS_OPEN,
    };
    drop(table);
    stream_clients::tell(stream, if ok { EVENT_OPEN_COMPLETED } else { EVENT_ERROR_OCCURRED });
    tell_what_is_next(stream);
    Some(ok)
}

/// Tells the client that there is more to read, or that there never will be.
pub(super) fn tell_what_is_next(stream: Id) {
    let next = {
        let table = read_table().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        table.get(&stream).map(|entry| (entry.status, entry.source.next()))
    };
    match next {
        Some((STATUS_AT_END, _)) => stream_clients::tell(stream, EVENT_END_ENCOUNTERED),
        Some((STATUS_OPEN, Next::Bytes)) => stream_clients::tell(stream, EVENT_HAS_BYTES),
        Some((STATUS_OPEN, Next::End)) => stream_clients::tell(stream, EVENT_END_ENCOUNTERED),
        Some((STATUS_OPEN, Next::Socket(descriptor))) => {
            stream_clients::tell_when_ready(stream, descriptor, EVENT_HAS_BYTES, is_open);
        }
        _ => {}
    }
}

fn is_open(stream: Id) -> bool {
    read_stream_status(stream) == Some(STATUS_OPEN)
}

/// Reads from a CoreFoundation-owned read stream, returning `Some(count)` if managed here.
pub fn read_from_stream(stream: Id, buffer: *mut u8, max_length: isize) -> Option<isize> {
    let mut table = read_table().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let entry = table.get_mut(&stream)?;
    if buffer.is_null() || max_length <= 0 {
        return Some(0);
    }
    if entry.status != STATUS_OPEN && entry.status != STATUS_AT_END {
        return Some(-1);
    }
    let out = unsafe { std::slice::from_raw_parts_mut(buffer, max_length as usize) };
    let count = match &mut entry.source {
        ReadSource::Memory { bytes, cursor, .. } => {
            let available = bytes.len().saturating_sub(*cursor);
            let take = available.min(out.len());
            out[..take].copy_from_slice(&bytes[*cursor..*cursor + take]);
            *cursor += take;
            if *cursor >= bytes.len() {
                entry.status = STATUS_AT_END;
            }
            take as isize
        }
        ReadSource::File { handle, eof, .. } => match handle.as_mut() {
            Some(file) => match file.read(out) {
                Ok(0) => {
                    *eof = true;
                    entry.status = STATUS_AT_END;
                    0
                }
                Ok(read_count) => read_count as isize,
                Err(_) => {
                    entry.status = STATUS_ERROR;
                    -1
                }
            },
            None => -1,
        },
        ReadSource::Bound(channel) => {
            let mut guard = channel.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            let take = guard.bytes.len().min(out.len());
            for slot in out.iter_mut().take(take) {
                *slot = guard.bytes.pop_front().unwrap_or(0);
            }
            if guard.bytes.is_empty() && guard.writer_closed {
                entry.status = STATUS_AT_END;
            }
            take as isize
        }
        ReadSource::NativeSocket { descriptor, eof } => {
            let read_count = unsafe { libc::recv(*descriptor, buffer as *mut libc::c_void, out.len(), 0) };
            if read_count == 0 {
                *eof = true;
                entry.status = STATUS_AT_END;
            } else if read_count < 0 {
                entry.status = STATUS_ERROR;
            }
            read_count
        }
    };
    let writer = match &entry.source {
        ReadSource::Bound(channel) => {
            let guard = channel.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            guard.writer
        }
        _ => 0,
    };
    drop(table);
    if writer != 0 {
        stream_clients::tell(writer, EVENT_CAN_ACCEPT);
    }
    tell_what_is_next(stream);
    Some(count)
}

/// Closes a CoreFoundation-owned read stream, returning `true` if managed here.
pub fn close_read_stream(stream: Id) -> bool {
    let mut table = read_table().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let Some(entry) = table.get_mut(&stream) else {
        return false;
    };
    if let ReadSource::File { handle, .. } = &mut entry.source {
        *handle = None;
    }
    // One that failed stays failed.
    if entry.status != STATUS_ERROR {
        entry.status = STATUS_CLOSED;
    }
    true
}

/// Reports whether a CoreFoundation-owned read stream has bytes ready to read.
pub fn read_stream_has_bytes(stream: Id) -> Option<bool> {
    let table = read_table().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let entry = table.get(&stream)?;
    if entry.status != STATUS_OPEN {
        return Some(false);
    }
    Some(match &entry.source {
        ReadSource::Memory { bytes, cursor, .. } => *cursor < bytes.len(),
        ReadSource::File { eof, .. } | ReadSource::NativeSocket { eof, .. } => !*eof,
        ReadSource::Bound(channel) => !channel
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .bytes
            .is_empty(),
    })
}

/// Returns the status of a CoreFoundation-owned read stream.
pub fn read_stream_status(stream: Id) -> Option<isize> {
    read_table()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&stream)
        .map(|entry| entry.status)
}

/// Copies a property from a CoreFoundation-owned read stream.
pub fn read_stream_copy_property(stream: Id, name: &str) -> Option<Id> {
    let mut table = read_table().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let entry = table.get_mut(&stream)?;
    if name == "kCFStreamPropertyFileCurrentOffset" {
        if let ReadSource::File { handle: Some(file), .. } = &mut entry.source {
            if let Ok(position) = file.stream_position() {
                return Some(collections::number_int(position as i64));
            }
        }
    }
    if name == "kCFStreamPropertySocketNativeHandle" {
        if let ReadSource::NativeSocket { descriptor, .. } = entry.source {
            return Some(data::make(&descriptor.to_ne_bytes()));
        }
    }
    let found = entry.properties.get(name).copied().unwrap_or(0);
    if found != 0 {
        counted::retain(found);
    }
    Some(found)
}

/// Sets a property on a CoreFoundation-owned read stream.
pub fn read_stream_set_property(stream: Id, name: &str, value: Id) -> Option<bool> {
    let mut table = read_table().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let entry = table.get_mut(&stream)?;
    if name == "kCFStreamPropertyFileCurrentOffset" && value != 0 {
        let offset = collections::number_as_i64(value).max(0) as u64;
        if let ReadSource::File { handle: Some(file), .. } = &mut entry.source {
            return Some(file.seek(SeekFrom::Start(offset)).is_ok());
        }
    }
    if value != 0 {
        counted::retain(value);
        if let Some(old) = entry.properties.insert(name.to_string(), value) {
            counted::release(old);
        }
    } else if let Some(old) = entry.properties.remove(name) {
        counted::release(old);
    }
    Some(true)
}

/// Drains bytes from any open `CFReadStream` (both CF and CFNetwork streams).
pub(super) fn read_all_from_stream(stream: Id, limit: Option<usize>) -> Vec<u8> {
    let mut collected = Vec::new();
    let Some((read_address, _)) = crate::loader::symbols::lookup("CFReadStreamRead") else {
        return collected;
    };
    let read_stream: extern "C" fn(Id, *mut u8, isize) -> isize = unsafe { std::mem::transmute(read_address) };
    let mut chunk = [0u8; STREAM_CHUNK_BYTES];
    loop {
        let want = match limit {
            Some(max_total) => {
                let remaining = max_total.saturating_sub(collected.len());
                if remaining == 0 {
                    break;
                }
                remaining.min(chunk.len())
            }
            None => chunk.len(),
        };
        let count = read_stream(stream, chunk.as_mut_ptr(), want as isize);
        if count <= 0 {
            break;
        }
        collected.extend_from_slice(&chunk[..count as usize]);
    }
    collected
}

fn alloc_read_stream(source: ReadSource) -> Id {
    let class = runtime::class_named("CFReadStream");
    if class == 0 {
        return 0;
    }
    let object_id = runtime::alloc_instance(class);
    read_table()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(
            object_id,
            ReadStreamEntry {
                source,
                status: STATUS_NOT_OPEN,
                error: CFStreamError::default(),
                properties: HashMap::new(),
            },
        );
    counted::track(object_id, clean_up_cf_read_stream);
    object_id
}

fn clean_up_cf_read_stream(object_id: Id) {
    let removed = read_table()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .remove(&object_id);
    stream_clients::forget(object_id);
    if let Some(entry) = removed {
        if let ReadSource::Bound(channel) = &entry.source {
            channel.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).reader = 0;
        }
        if let ReadSource::Memory {
            original_ptr,
            free_original: true,
            ..
        } = entry.source
        {
            if original_ptr != 0 {
                data::game_free()(original_ptr as *mut u8);
            }
        }
        for (_, value) in entry.properties {
            if value != 0 {
                counted::release(value);
            }
        }
    }
    runtime::object_finished(object_id);
}

extern "C" fn cf_read_stream_create_with_bytes_no_copy(
    _allocator: usize,
    bytes: *const u8,
    length: isize,
    deallocator: Id,
) -> Id {
    let copy = if bytes.is_null() || length <= 0 {
        Vec::new()
    } else {
        unsafe { std::slice::from_raw_parts(bytes, length as usize) }.to_vec()
    };
    let free_original = !bytes.is_null() && allocator_frees(deallocator, "CFReadStreamCreateWithBytesNoCopy");
    alloc_read_stream(ReadSource::Memory {
        bytes: copy,
        cursor: 0,
        original_ptr: bytes as usize,
        free_original,
    })
}

extern "C" fn cf_read_stream_create_with_file(_allocator: usize, file_url: Id) -> Id {
    let Some(path) = file_path_of(file_url) else {
        return 0;
    };
    alloc_read_stream(ReadSource::File {
        path,
        handle: None,
        eof: false,
    })
}

extern "C" fn cf_read_stream_get_buffer(stream: Id, max_bytes: isize, bytes_read: *mut isize) -> *const u8 {
    let table = read_table().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(entry) = table.get(&stream) {
        if let ReadSource::Memory { bytes, cursor, .. } = &entry.source {
            let remaining = bytes.len().saturating_sub(*cursor);
            let available = if max_bytes > 0 {
                remaining.min(max_bytes as usize)
            } else {
                remaining
            };
            if !bytes_read.is_null() {
                unsafe { *bytes_read = available as isize };
            }
            return if available > 0 {
                unsafe { bytes.as_ptr().add(*cursor) }
            } else {
                std::ptr::null()
            };
        }
    }
    if !bytes_read.is_null() {
        unsafe { *bytes_read = 0 };
    }
    std::ptr::null()
}

extern "C" fn cf_read_stream_get_error(stream: Id) -> CFStreamError {
    read_table()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&stream)
        .map_or(CFStreamError::default(), |entry| entry.error)
}

extern "C" fn cf_read_stream_copy_error(stream: Id) -> Id {
    let error = cf_read_stream_get_error(stream);
    if error.domain == 0 && error.error == 0 {
        stream_clients::error_of(stream)
    } else {
        extras::error("NSPOSIXErrorDomain", error.error as isize, "Read stream error")
    }
}

extern "C" fn cf_stream_create_bound_pair(
    _allocator: usize,
    read_stream_out: *mut Id,
    write_stream_out: *mut Id,
    buffer_size: isize,
) {
    let channel = Arc::new(Mutex::new(BoundChannel {
        bytes: VecDeque::new(),
        capacity: (buffer_size.max(1) as usize).max(STREAM_CHUNK_BYTES),
        writer_closed: false,
        reader: 0,
        writer: 0,
    }));
    let mut ends = [0; 2];
    if !read_stream_out.is_null() {
        ends[0] = alloc_read_stream(ReadSource::Bound(channel.clone()));
        unsafe { *read_stream_out = ends[0] };
    }
    if !write_stream_out.is_null() {
        ends[1] = alloc_write_stream(WriteSink::Bound(channel.clone()));
        unsafe { *write_stream_out = ends[1] };
    }
    let mut channel = channel.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    [channel.reader, channel.writer] = ends;
}

extern "C" fn cf_stream_create_pair_with_socket(
    _allocator: usize,
    descriptor: i32,
    read_stream_out: *mut Id,
    write_stream_out: *mut Id,
) {
    unsafe {
        if !read_stream_out.is_null() {
            *read_stream_out = alloc_read_stream(ReadSource::NativeSocket { descriptor, eof: false });
        }
        if !write_stream_out.is_null() {
            *write_stream_out = alloc_write_stream(WriteSink::NativeSocket { descriptor });
        }
    }
}

extern "C" fn cf_stream_create_pair_with_signature(
    allocator: usize,
    _signature: *const CFSocketSignature,
    read_stream_out: *mut Id,
    write_stream_out: *mut Id,
) {
    cf_stream_create_pair_with_socket(allocator, -1, read_stream_out, write_stream_out);
}
