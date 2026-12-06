//! CoreFoundation `CFWriteStream` allocated-buffer, fixed-buffer, file, bound-pair, and socket sinks.
//!
//! Used by `super::register`, `super::read_streams`, `super::property_lists`, and
//! `crate::apple::media::web::socket_stream` so all write streams share one `CFWriteStream`
//! class and runtime type ID.
//!
//! Uses `super::{read_streams, urls}`, `crate::apple::core_data::{collections, data}`,
//! `crate::apple::services::extras`, `crate::apple::shared::counted`,
//! `crate::apple_objects::runtime`, and `crate::loader::symbols`.
//!
//! Main parts, in order: `WriteSink` and table, `register`, public write-stream hooks, allocation
//! and cleanup helpers, and `CFWriteStream*` C entry points.

use std::collections::HashMap;
use std::fs::{File, OpenOptions};
use std::io::Write;
use std::sync::{Arc, Mutex, OnceLock};

use super::read_streams::{
    BoundChannel, CFStreamClientContext, CFStreamError, DOMAIN_POSIX, EVENT_ERROR_OCCURRED, EVENT_OPEN_COMPLETED,
    POSIX_ENOENT, STATUS_CLOSED, STATUS_ERROR, STATUS_NOT_OPEN, STATUS_OPEN,
};
use super::urls::file_path_of;
use crate::apple::core_data::{collections, data};
use crate::apple::services::extras;
use crate::apple::shared::counted;
use crate::apple_objects::runtime::{self, Id};
use crate::loader::symbols::Registry;

pub(super) enum WriteSink {
    Allocated(Vec<u8>),
    FixedBuffer {
        pointer: usize,
        capacity: usize,
        written: usize,
    },
    File {
        path: String,
        handle: Option<File>,
    },
    Bound(Arc<Mutex<BoundChannel>>),
    NativeSocket {
        descriptor: i32,
    },
}

struct WriteStreamEntry {
    sink: WriteSink,
    status: isize,
    error: CFStreamError,
    properties: HashMap<String, Id>,
    client_events: usize,
    client_callback: Option<extern "C" fn(Id, usize, usize)>,
    client_context: CFStreamClientContext,
}

fn write_table() -> &'static Mutex<HashMap<Id, WriteStreamEntry>> {
    static TABLE: OnceLock<Mutex<HashMap<Id, WriteStreamEntry>>> = OnceLock::new();
    TABLE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Registers the 8 missing `CFWriteStream*` C functions.
pub(super) fn register(registry: &mut Registry) {
    registry.function("CFWriteStreamCopyError", cf_write_stream_copy_error as usize);
    registry.function(
        "CFWriteStreamCreateWithAllocatedBuffers",
        cf_write_stream_create_with_allocated_buffers as usize,
    );
    registry.function(
        "CFWriteStreamCreateWithBuffer",
        cf_write_stream_create_with_buffer as usize,
    );
    registry.function("CFWriteStreamCreateWithFile", cf_write_stream_create_with_file as usize);
    registry.function("CFWriteStreamGetError", cf_write_stream_get_error as usize);
    registry.function(
        "CFWriteStreamScheduleWithRunLoop",
        cf_write_stream_schedule_with_run_loop as usize,
    );
    registry.function("CFWriteStreamSetClient", cf_write_stream_set_client as usize);
    registry.function(
        "CFWriteStreamUnscheduleFromRunLoop",
        cf_write_stream_unschedule_from_run_loop as usize,
    );
}

/// Opens a CoreFoundation-owned write stream, returning `Some(ok)` if managed here.
pub fn open_write_stream(stream: Id) -> Option<bool> {
    let mut table = write_table().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let entry = table.get_mut(&stream)?;
    let append = entry
        .properties
        .get("kCFStreamPropertyAppendToFile")
        .is_some_and(|&value| value != 0 && collections::number_as_i64(value) != 0);
    let ok = match &mut entry.sink {
        WriteSink::Allocated(_) | WriteSink::FixedBuffer { .. } | WriteSink::Bound(_) => true,
        WriteSink::NativeSocket { descriptor } => *descriptor >= 0,
        WriteSink::File { path, handle } => {
            let mut opener = OpenOptions::new();
            opener.create(true).write(true);
            if append {
                opener.append(true);
            } else {
                opener.truncate(true);
            }
            match opener.open(path) {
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
            }
        }
    };
    entry.status = if ok { STATUS_OPEN } else { STATUS_ERROR };
    let notify = (
        entry.client_callback,
        entry.client_events,
        entry.client_context.info,
        if ok { EVENT_OPEN_COMPLETED } else { EVENT_ERROR_OCCURRED },
    );
    drop(table);
    if let (Some(callback), events, info, event) = notify {
        if events & event != 0 {
            callback(stream, event, info);
        }
    }
    Some(ok)
}

/// Writes to a CoreFoundation-owned write stream, returning `Some(written)` if managed here.
pub fn write_to_stream(stream: Id, buffer: *const u8, length: isize) -> Option<isize> {
    let mut table = write_table().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let entry = table.get_mut(&stream)?;
    if buffer.is_null() || length < 0 {
        return Some(-1);
    }
    if entry.status != STATUS_OPEN {
        return Some(-1);
    }
    let slice = unsafe { std::slice::from_raw_parts(buffer, length as usize) };
    let written = match &mut entry.sink {
        WriteSink::Allocated(out) => {
            out.extend_from_slice(slice);
            slice.len() as isize
        }
        WriteSink::FixedBuffer {
            pointer,
            capacity,
            written,
        } => {
            let remaining = capacity.saturating_sub(*written);
            let take = remaining.min(slice.len());
            if *pointer != 0 && take > 0 {
                unsafe {
                    std::ptr::copy_nonoverlapping(slice.as_ptr(), (*pointer as *mut u8).add(*written), take);
                }
            }
            *written += take;
            take as isize
        }
        WriteSink::File { handle, .. } => match handle.as_mut() {
            Some(file) => match file.write(slice) {
                Ok(count) => count as isize,
                Err(_) => {
                    entry.status = STATUS_ERROR;
                    -1
                }
            },
            None => -1,
        },
        WriteSink::Bound(channel) => {
            let mut guard = channel.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            let room = guard.capacity.saturating_sub(guard.bytes.len());
            let take = room.min(slice.len());
            guard.bytes.extend(&slice[..take]);
            take as isize
        }
        WriteSink::NativeSocket { descriptor } => unsafe {
            libc::send(*descriptor, slice.as_ptr() as *const libc::c_void, slice.len(), 0)
        },
    };
    Some(written)
}

/// Closes a CoreFoundation-owned write stream, returning `true` if managed here.
pub fn close_write_stream(stream: Id) -> bool {
    let mut table = write_table().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let Some(entry) = table.get_mut(&stream) else {
        return false;
    };
    match &mut entry.sink {
        WriteSink::File { handle, .. } => *handle = None,
        WriteSink::Bound(channel) => {
            channel
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .writer_closed = true;
        }
        _ => {}
    }
    entry.status = STATUS_CLOSED;
    true
}

/// Reports whether a CoreFoundation-owned write stream can accept more bytes.
pub fn write_stream_can_accept(stream: Id) -> Option<bool> {
    let table = write_table().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let entry = table.get(&stream)?;
    if entry.status != STATUS_OPEN {
        return Some(false);
    }
    Some(match &entry.sink {
        WriteSink::FixedBuffer { capacity, written, .. } => *written < *capacity,
        WriteSink::Bound(channel) => {
            let guard = channel.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            guard.bytes.len() < guard.capacity
        }
        _ => true,
    })
}

/// Returns the status of a CoreFoundation-owned write stream.
pub fn write_stream_status(stream: Id) -> Option<isize> {
    write_table()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&stream)
        .map(|entry| entry.status)
}

/// Copies a property from a CoreFoundation-owned write stream.
pub fn write_stream_copy_property(stream: Id, name: &str) -> Option<Id> {
    let table = write_table().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let entry = table.get(&stream)?;
    if name == "kCFStreamPropertyDataWritten" {
        if let WriteSink::Allocated(bytes) = &entry.sink {
            return Some(data::make(bytes));
        }
    }
    if name == "kCFStreamPropertySocketNativeHandle" {
        if let WriteSink::NativeSocket { descriptor } = entry.sink {
            return Some(data::make(&descriptor.to_ne_bytes()));
        }
    }
    let found = entry.properties.get(name).copied().unwrap_or(0);
    if found != 0 {
        counted::retain(found);
    }
    Some(found)
}

/// Sets a property on a CoreFoundation-owned write stream.
pub fn write_stream_set_property(stream: Id, name: &str, value: Id) -> Option<bool> {
    let mut table = write_table().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let entry = table.get_mut(&stream)?;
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

/// Writes `bytes` to any open `CFWriteStream` (both CF and CFNetwork streams).
pub(super) fn write_all_to_stream(stream: Id, bytes: &[u8]) -> isize {
    let Some((write_address, _)) = crate::loader::symbols::lookup("CFWriteStreamWrite") else {
        return 0;
    };
    let write_stream: extern "C" fn(Id, *const u8, isize) -> isize = unsafe { std::mem::transmute(write_address) };
    let mut total = 0usize;
    while total < bytes.len() {
        let written = write_stream(stream, bytes[total..].as_ptr(), (bytes.len() - total) as isize);
        if written <= 0 {
            return if total == 0 { 0 } else { total as isize };
        }
        total += written as usize;
    }
    total as isize
}

pub(super) fn alloc_write_stream(sink: WriteSink) -> Id {
    let class = runtime::class_named("CFWriteStream");
    if class == 0 {
        return 0;
    }
    let object_id = runtime::alloc_instance(class);
    write_table()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(
            object_id,
            WriteStreamEntry {
                sink,
                status: STATUS_NOT_OPEN,
                error: CFStreamError::default(),
                properties: HashMap::new(),
                client_events: 0,
                client_callback: None,
                client_context: CFStreamClientContext::default(),
            },
        );
    counted::track(object_id, clean_up_cf_write_stream);
    object_id
}

fn clean_up_cf_write_stream(object_id: Id) {
    let removed = write_table()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .remove(&object_id);
    if let Some(entry) = removed {
        if let Some(release) = entry.client_context.release {
            release(entry.client_context.info);
        }
        for (_, value) in entry.properties {
            if value != 0 {
                counted::release(value);
            }
        }
    }
    runtime::object_finished(object_id);
}

extern "C" fn cf_write_stream_create_with_allocated_buffers(_allocator: usize, _buffer_allocator: Id) -> Id {
    alloc_write_stream(WriteSink::Allocated(Vec::new()))
}

extern "C" fn cf_write_stream_create_with_buffer(_allocator: usize, buffer: *mut u8, capacity: isize) -> Id {
    alloc_write_stream(WriteSink::FixedBuffer {
        pointer: buffer as usize,
        capacity: capacity.max(0) as usize,
        written: 0,
    })
}

extern "C" fn cf_write_stream_create_with_file(_allocator: usize, file_url: Id) -> Id {
    let Some(path) = file_path_of(file_url) else {
        return 0;
    };
    alloc_write_stream(WriteSink::File { path, handle: None })
}

extern "C" fn cf_write_stream_get_error(stream: Id) -> CFStreamError {
    write_table()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&stream)
        .map_or(CFStreamError::default(), |entry| entry.error)
}

extern "C" fn cf_write_stream_copy_error(stream: Id) -> Id {
    let error = cf_write_stream_get_error(stream);
    if error.domain == 0 && error.error == 0 {
        0
    } else {
        extras::error("NSPOSIXErrorDomain", error.error as isize, "Write stream error")
    }
}

extern "C" fn cf_write_stream_set_client(
    stream: Id,
    stream_events: usize,
    callback: Option<extern "C" fn(Id, usize, usize)>,
    context: *const CFStreamClientContext,
) -> bool {
    let exists = write_table()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .contains_key(&stream);
    if !exists {
        return true;
    }
    let mut next_context = if context.is_null() {
        CFStreamClientContext::default()
    } else {
        unsafe { *context }
    };
    if let Some(retain) = next_context.retain {
        next_context.info = retain(next_context.info);
    }
    let old = {
        let mut table = write_table().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let Some(entry) = table.get_mut(&stream) else {
            drop(table);
            if let Some(release) = next_context.release {
                release(next_context.info);
            }
            return true;
        };
        let previous = std::mem::replace(&mut entry.client_context, next_context);
        entry.client_events = stream_events;
        entry.client_callback = callback;
        previous
    };
    if let Some(release) = old.release {
        release(old.info);
    }
    true
}

extern "C" fn cf_write_stream_schedule_with_run_loop(_stream: Id, _run_loop: Id, _mode: Id) {}

extern "C" fn cf_write_stream_unschedule_from_run_loop(_stream: Id, _run_loop: Id, _mode: Id) {}
