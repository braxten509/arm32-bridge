//! Foundation `NSStream`, `NSInputStream`, and `NSOutputStream` stand-ins.
//!
//! Registered by `super::register` at startup so games and SDK libraries can read files or
//! `NSData` buffers and write memory, fixed buffers, or files through Cocoa's stream classes.
//!
//! Uses `crate::apple::core_data::{collections, data, string}`, `crate::apple::services::extras`,
//! `crate::apple::shared::{counted, object, stubs}`, and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: stream status constants, backing storage enum and `StreamState`,
//! `register`, state helpers, and `NSStream` / `NSInputStream` / `NSOutputStream` methods.

use std::fs::{File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::sync::Mutex;

use super::stream_events::{
    open_and_seek, post_event, post_to_loops, ready_event, StreamBacking, StreamState, EVENT_END_ENCOUNTERED,
    EVENT_ERROR_OCCURRED, EVENT_OPEN_COMPLETED, STREAM_STATUS_AT_END, STREAM_STATUS_CLOSED, STREAM_STATUS_ERROR,
    STREAM_STATUS_NOT_OPEN, STREAM_STATUS_OPEN,
};
use crate::apple::core_data::{collections, data, string};
use crate::apple::services::extras;
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

const STREAM_INSTANCE_SIZE: usize = 16;
const STREAM_SLOT_OFFSET: usize = 8;

const DATA_WRITTEN_KEY: &str = "kCFStreamPropertyDataWritten";
const DATA_WRITTEN_ALIAS: &str = "NSStreamDataWrittenToMemoryStreamKey";
const FILE_OFFSET_KEY: &str = "kCFStreamPropertyFileCurrentOffset";
const FILE_OFFSET_ALIAS: &str = "NSStreamFileCurrentOffsetKey";

/// Registers `NSStream`, `NSInputStream`, and `NSOutputStream` and their Objective-C methods.
pub(super) fn register() {
    let base = define_class("NSStream", "NSObject", STREAM_INSTANCE_SIZE);
    class_methods(
        base,
        &[(
            "getStreamsToHostNamed:port:inputStream:outputStream:",
            stream_get_to_host as usize,
        )],
    );
    methods(
        base,
        &[
            ("init", stream_init as usize),
            ("dealloc", stream_dealloc as usize),
            ("open", stream_open as usize),
            ("close", stream_close as usize),
            ("delegate", stream_delegate as usize),
            ("setDelegate:", stream_set_delegate as usize),
            ("propertyForKey:", stream_property_for_key as usize),
            ("setProperty:forKey:", stream_set_property as usize),
            ("scheduleInRunLoop:forMode:", stream_schedule as usize),
            ("removeFromRunLoop:forMode:", stream_unschedule as usize),
            ("streamStatus", stream_status as usize),
            ("streamError", stream_error as usize),
        ],
    );

    let input = define_class("NSInputStream", "NSStream", STREAM_INSTANCE_SIZE);
    class_methods(
        input,
        &[
            ("inputStreamWithData:", input_with_data as usize),
            ("inputStreamWithFileAtPath:", input_with_file as usize),
            ("inputStreamWithURL:", input_with_url as usize),
        ],
    );
    methods(
        input,
        &[
            ("initWithData:", input_init_data as usize),
            ("initWithFileAtPath:", input_init_file as usize),
            ("initWithURL:", input_init_url as usize),
            ("read:maxLength:", input_read as usize),
            ("getBuffer:length:", input_get_buffer as usize),
            ("hasBytesAvailable", input_has_bytes as usize),
        ],
    );

    let output = define_class("NSOutputStream", "NSStream", STREAM_INSTANCE_SIZE);
    class_methods(
        output,
        &[
            ("outputStreamToMemory", output_to_memory as usize),
            ("outputStreamToBuffer:capacity:", output_to_buffer as usize),
            ("outputStreamToFileAtPath:append:", output_to_file as usize),
            ("outputStreamWithURL:append:", output_with_url as usize),
        ],
    );
    methods(
        output,
        &[
            ("initToMemory", output_init_memory as usize),
            ("initToBuffer:capacity:", output_init_buffer as usize),
            ("initToFileAtPath:append:", output_init_file as usize),
            ("initWithURL:append:", output_init_url as usize),
            ("write:maxLength:", output_write as usize),
            ("hasSpaceAvailable", output_has_space as usize),
        ],
    );
}

fn state_of(object: Id) -> &'static Mutex<StreamState> {
    unsafe {
        let slot = (object + STREAM_SLOT_OFFSET) as *mut *mut Mutex<StreamState>;
        if (*slot).is_null() {
            *slot = Box::into_raw(Box::new(Mutex::new(StreamState::default())));
        }
        &**slot
    }
}

fn set_stream_error(state: &mut StreamState, error: std::io::Error) {
    let code = error.raw_os_error().unwrap_or(libc::EIO) as isize;
    let created = extras::error("NSPOSIXErrorDomain", code, &error.to_string());
    if state.error != 0 {
        counted::release(state.error);
    }
    counted::keep(created);
    state.error = created;
    state.status = STREAM_STATUS_ERROR;
}

fn url_file_path(url: Id) -> Option<String> {
    if url == 0 || runtime::send(url, "isFileURL", &[]) & 0xFF == 0 {
        return None;
    }
    let path = string::get(runtime::send(url, "path", &[]));
    (!path.is_empty()).then_some(path)
}

fn set_backing(this: Id, backing: StreamBacking) -> Id {
    let mut state = state_of(this).lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    state.backing = backing;
    state.status = STREAM_STATUS_NOT_OPEN;
    this
}

extern "C" fn stream_get_to_host(_: Class, _: Sel, _host: Id, _port: isize, input_out: *mut Id, output_out: *mut Id) {
    if !input_out.is_null() {
        unsafe { *input_out = 0 };
    }
    if !output_out.is_null() {
        unsafe { *output_out = 0 };
    }
}

extern "C" fn stream_init(this: Id, _: Sel) -> Id {
    let _ = state_of(this);
    this
}

extern "C" fn stream_dealloc(this: Id, _: Sel) {
    unsafe {
        let slot = (this + STREAM_SLOT_OFFSET) as *mut *mut Mutex<StreamState>;
        if !(*slot).is_null() {
            let owned = Box::from_raw(*slot);
            *slot = std::ptr::null_mut();
            drop(owned);
        }
    }
}

extern "C" fn stream_open(this: Id, _: Sel) {
    let events = {
        let mut guard = state_of(this).lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let state = &mut *guard;
        if state.status != STREAM_STATUS_NOT_OPEN {
            return;
        }
        let outcome: std::io::Result<()> = match &mut state.backing {
            StreamBacking::InputFile {
                path,
                file,
                pending_offset,
            } => open_and_seek(
                File::open(path.as_str()),
                (*pending_offset > 0).then_some(*pending_offset),
            )
            .map(|opened| *file = Some(opened)),
            StreamBacking::OutputFile {
                path,
                append,
                file,
                pending_offset,
            } => {
                let mut options = OpenOptions::new();
                options.create(true).write(true).append(*append).truncate(!*append);
                open_and_seek(options.open(path.as_str()), *pending_offset).map(|opened| *file = Some(opened))
            }
            _ => Ok(()),
        };
        let open_ok = match outcome {
            Ok(()) => {
                state.status = STREAM_STATUS_OPEN;
                true
            }
            Err(io_error) => {
                set_stream_error(state, io_error);
                false
            }
        };
        let loops = state.target_loops();
        let events = if loops.is_empty() {
            [0, 0]
        } else if open_ok {
            [EVENT_OPEN_COMPLETED, ready_event(&state.backing)]
        } else {
            [EVENT_ERROR_OCCURRED, 0]
        };
        (loops, events)
    };
    for event in events.1 {
        post_to_loops(this, &events.0, event);
    }
}

/// Reports whether `stream` is still open and scheduled on `target_loop`.
pub(super) fn stream_can_deliver(stream: Id, target_loop: Id) -> bool {
    let state = state_of(stream).lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    state.status != STREAM_STATUS_CLOSED
        && state
            .schedules
            .iter()
            .any(|&(scheduled_loop, _)| scheduled_loop == target_loop)
}

extern "C" fn stream_schedule(this: Id, _: Sel, target_loop: Id, mode: Id) {
    let mode_name = if mode == 0 { String::new() } else { string::get(mode) };
    let event = {
        let mut state = state_of(this).lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        state.add_schedule(target_loop, mode_name);
        match state.status {
            STREAM_STATUS_OPEN => ready_event(&state.backing),
            STREAM_STATUS_AT_END => EVENT_END_ENCOUNTERED,
            STREAM_STATUS_ERROR => EVENT_ERROR_OCCURRED,
            _ => 0,
        }
    };
    post_event(this, target_loop, event);
}

extern "C" fn stream_unschedule(this: Id, _: Sel, target_loop: Id, mode: Id) {
    let mode_name = if mode == 0 { String::new() } else { string::get(mode) };
    state_of(this)
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .remove_schedule(target_loop, &mode_name);
}

extern "C" fn stream_close(this: Id, _: Sel) {
    let mut state = state_of(this).lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    match &mut state.backing {
        StreamBacking::InputFile { file, .. } | StreamBacking::OutputFile { file, .. } => {
            *file = None;
        }
        _ => {}
    }
    state.status = STREAM_STATUS_CLOSED;
}

/// Returns `(delegate, owned)` using a zeroing weak load so torn-down delegates are skipped.
pub(super) fn stream_delegate_retained(stream: Id) -> (Id, bool) {
    let state = state_of(stream).lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if !state.has_explicit_delegate {
        return (stream, false);
    }
    let explicit = counted::load_weak_retained(&*state.delegate_slot as *const Id);
    if explicit != 0 {
        (explicit, true)
    } else {
        (0, false)
    }
}

extern "C" fn stream_delegate(this: Id, _: Sel) -> Id {
    let state = state_of(this).lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if !state.has_explicit_delegate {
        return this;
    }
    let loaded = counted::load_weak_retained(&*state.delegate_slot as *const Id);
    if loaded == 0 {
        0
    } else {
        counted::autorelease(loaded)
    }
}

extern "C" fn stream_set_delegate(this: Id, _: Sel, delegate: Id) {
    let mut state = state_of(this).lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let stored = if delegate == this { 0 } else { delegate };
    state.has_explicit_delegate = stored != 0;
    counted::store_weak(&mut *state.delegate_slot as *mut Id, stored);
}

extern "C" fn stream_property_for_key(this: Id, _: Sel, key: Id) -> Id {
    if key == 0 {
        return 0;
    }
    let name = string::get(key);
    let mut state = state_of(this).lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if name == DATA_WRITTEN_KEY || name == DATA_WRITTEN_ALIAS {
        return match &state.backing {
            StreamBacking::OutputMemory { bytes } => counted::autorelease(data::make(bytes)),
            _ => 0,
        };
    }
    if name == FILE_OFFSET_KEY || name == FILE_OFFSET_ALIAS {
        let offset = match &mut state.backing {
            StreamBacking::InputData { offset, .. } => Some(*offset as i64),
            StreamBacking::InputFile { file: Some(file), .. } | StreamBacking::OutputFile { file: Some(file), .. } => {
                file.stream_position().ok().map(|position| position as i64)
            }
            StreamBacking::InputFile { pending_offset, .. } => Some(*pending_offset as i64),
            StreamBacking::OutputFile { pending_offset, .. } => Some(pending_offset.unwrap_or(0) as i64),
            StreamBacking::OutputMemory { bytes } => Some(bytes.len() as i64),
            StreamBacking::OutputBuffer { written, .. } => Some(*written as i64),
            StreamBacking::None => None,
        };
        return offset.map(collections::number_int).unwrap_or(0);
    }
    state.properties.get(&name).copied().unwrap_or(0)
}

extern "C" fn stream_set_property(this: Id, _: Sel, value: Id, key: Id) -> bool {
    if key == 0 {
        return false;
    }
    let name = string::get(key);
    let mut state = state_of(this).lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if name == FILE_OFFSET_KEY || name == FILE_OFFSET_ALIAS {
        if value == 0 {
            return false;
        }
        let requested = if collections::is_number(value) {
            collections::number_as_i64(value)
        } else {
            runtime::send(value, "longLongValue", &[]) as i64
        };
        if requested < 0 {
            return false;
        }
        let target = requested as u64;
        let state = &mut *state;
        return match &mut state.backing {
            StreamBacking::InputData { bytes, offset } => {
                *offset = (target as usize).min(bytes.len());
                if state.status == STREAM_STATUS_AT_END && *offset < bytes.len() {
                    state.status = STREAM_STATUS_OPEN;
                }
                true
            }
            StreamBacking::InputFile { file: Some(file), .. } => {
                if file.seek(SeekFrom::Start(target)).is_ok() {
                    if state.status == STREAM_STATUS_AT_END {
                        state.status = STREAM_STATUS_OPEN;
                    }
                    true
                } else {
                    false
                }
            }
            StreamBacking::InputFile { pending_offset, .. } => {
                *pending_offset = target;
                true
            }
            StreamBacking::OutputFile { file: Some(file), .. } => file.seek(SeekFrom::Start(target)).is_ok(),
            StreamBacking::OutputFile { pending_offset, .. } => {
                *pending_offset = Some(target);
                true
            }
            _ => false,
        };
    }
    if value != 0 {
        counted::keep(value);
    }
    let previous = if value != 0 {
        state.properties.insert(name, value)
    } else {
        state.properties.remove(&name)
    };
    drop(state);
    if let Some(old) = previous {
        if old != 0 {
            counted::release(old);
        }
    }
    true
}

extern "C" fn stream_status(this: Id, _: Sel) -> usize {
    state_of(this)
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .status
}

extern "C" fn stream_error(this: Id, _: Sel) -> Id {
    state_of(this)
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .error
}

fn maybe_autorelease(instance: Id) -> Id {
    if instance == 0 {
        0
    } else {
        counted::autorelease(instance)
    }
}

fn init_file_input(this: Id, path: Option<String>) -> Id {
    match path {
        Some(path) => set_backing(
            this,
            StreamBacking::InputFile {
                path,
                file: None,
                pending_offset: 0,
            },
        ),
        None => {
            counted::release(this);
            0
        }
    }
}

fn init_file_output(this: Id, path: Option<String>, append: u8) -> Id {
    match path {
        Some(path) => set_backing(
            this,
            StreamBacking::OutputFile {
                path,
                append: append != 0,
                file: None,
                pending_offset: None,
            },
        ),
        None => {
            counted::release(this);
            0
        }
    }
}

extern "C" fn input_with_data(class: Class, selector: Sel, source: Id) -> Id {
    maybe_autorelease(input_init_data(runtime::alloc_instance(class), selector, source))
}

extern "C" fn input_with_file(class: Class, selector: Sel, path: Id) -> Id {
    maybe_autorelease(input_init_file(runtime::alloc_instance(class), selector, path))
}

extern "C" fn input_with_url(class: Class, selector: Sel, url: Id) -> Id {
    maybe_autorelease(input_init_url(runtime::alloc_instance(class), selector, url))
}

extern "C" fn input_init_data(this: Id, _: Sel, source: Id) -> Id {
    let bytes = if source == 0 { Vec::new() } else { data::bytes(source) };
    set_backing(this, StreamBacking::InputData { bytes, offset: 0 })
}

extern "C" fn input_init_file(this: Id, _: Sel, path: Id) -> Id {
    init_file_input(this, (path != 0).then(|| string::get(path)))
}

extern "C" fn input_init_url(this: Id, _: Sel, url: Id) -> Id {
    init_file_input(this, url_file_path(url))
}

extern "C" fn input_read(this: Id, _: Sel, buffer: *mut u8, max_length: usize) -> isize {
    if buffer.is_null() && max_length > 0 {
        return -1;
    }
    let (result, loops, follow_up) = {
        let mut state = state_of(this).lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if state.status == STREAM_STATUS_AT_END {
            return 0;
        }
        if state.status != STREAM_STATUS_OPEN {
            return -1;
        }
        if max_length == 0 {
            return 0;
        }
        let target = unsafe { std::slice::from_raw_parts_mut(buffer, max_length) };
        let state = &mut *state;
        let outcome = match &mut state.backing {
            StreamBacking::InputData { bytes, offset } => {
                let remaining = bytes.len().saturating_sub(*offset);
                if remaining == 0 {
                    state.status = STREAM_STATUS_AT_END;
                    (0, EVENT_END_ENCOUNTERED)
                } else {
                    let count = remaining.min(max_length);
                    target[..count].copy_from_slice(&bytes[*offset..*offset + count]);
                    *offset += count;
                    (count as isize, ready_event(&state.backing))
                }
            }
            StreamBacking::InputFile { file: Some(file), .. } => match file.read(target) {
                Ok(0) => {
                    state.status = STREAM_STATUS_AT_END;
                    (0, EVENT_END_ENCOUNTERED)
                }
                Ok(count) => (count as isize, ready_event(&state.backing)),
                Err(io_error) => {
                    set_stream_error(state, io_error);
                    (-1, EVENT_ERROR_OCCURRED)
                }
            },
            _ => (-1, 0),
        };
        (outcome.0, state.target_loops(), outcome.1)
    };
    post_to_loops(this, &loops, follow_up);
    result
}

/// Returns `false` because callers must fall back to `-read:maxLength:` when no direct buffer is exposed.
extern "C" fn input_get_buffer(_this: Id, _: Sel, _buffer: *mut *mut u8, _length: *mut usize) -> bool {
    false
}

extern "C" fn input_has_bytes(this: Id, _: Sel) -> bool {
    let mut state = state_of(this).lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if state.status != STREAM_STATUS_OPEN {
        return false;
    }
    match &mut state.backing {
        StreamBacking::InputData { bytes, offset } => *offset < bytes.len(),
        StreamBacking::InputFile { file: Some(file), .. } => match (file.stream_position(), file.metadata()) {
            (Ok(position), Ok(metadata)) if metadata.is_file() => position < metadata.len(),
            _ => true,
        },
        _ => false,
    }
}

extern "C" fn output_to_memory(class: Class, selector: Sel) -> Id {
    counted::autorelease(output_init_memory(runtime::alloc_instance(class), selector))
}

extern "C" fn output_to_buffer(class: Class, selector: Sel, buffer: *mut u8, capacity: usize) -> Id {
    counted::autorelease(output_init_buffer(
        runtime::alloc_instance(class),
        selector,
        buffer,
        capacity,
    ))
}

extern "C" fn output_to_file(class: Class, selector: Sel, path: Id, append: u8) -> Id {
    maybe_autorelease(output_init_file(runtime::alloc_instance(class), selector, path, append))
}

extern "C" fn output_with_url(class: Class, selector: Sel, url: Id, append: u8) -> Id {
    maybe_autorelease(output_init_url(runtime::alloc_instance(class), selector, url, append))
}

extern "C" fn output_init_memory(this: Id, _: Sel) -> Id {
    set_backing(this, StreamBacking::OutputMemory { bytes: Vec::new() })
}

extern "C" fn output_init_buffer(this: Id, _: Sel, buffer: *mut u8, capacity: usize) -> Id {
    let usable = if buffer.is_null() { 0 } else { capacity };
    set_backing(
        this,
        StreamBacking::OutputBuffer {
            pointer: buffer as usize,
            capacity: usable,
            written: 0,
        },
    )
}

extern "C" fn output_init_file(this: Id, _: Sel, path: Id, append: u8) -> Id {
    init_file_output(this, (path != 0).then(|| string::get(path)), append)
}

extern "C" fn output_init_url(this: Id, _: Sel, url: Id, append: u8) -> Id {
    init_file_output(this, url_file_path(url), append)
}

extern "C" fn output_write(this: Id, _: Sel, buffer: *const u8, max_length: usize) -> isize {
    if buffer.is_null() && max_length > 0 {
        return -1;
    }
    let (result, loops, follow_up) = {
        let mut state = state_of(this).lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if state.status == STREAM_STATUS_AT_END {
            return 0;
        }
        if state.status != STREAM_STATUS_OPEN {
            return -1;
        }
        if max_length == 0 {
            return 0;
        }
        let source = unsafe { std::slice::from_raw_parts(buffer, max_length) };
        let state = &mut *state;
        let outcome = match &mut state.backing {
            StreamBacking::OutputMemory { bytes } => {
                bytes.extend_from_slice(source);
                (max_length as isize, ready_event(&state.backing))
            }
            StreamBacking::OutputBuffer {
                pointer,
                capacity,
                written,
            } => {
                let remaining = capacity.saturating_sub(*written);
                if remaining == 0 {
                    state.status = STREAM_STATUS_AT_END;
                    (0, EVENT_END_ENCOUNTERED)
                } else {
                    let count = remaining.min(max_length);
                    let destination =
                        unsafe { std::slice::from_raw_parts_mut((*pointer as *mut u8).add(*written), count) };
                    destination.copy_from_slice(&source[..count]);
                    *written += count;
                    if *written == *capacity {
                        state.status = STREAM_STATUS_AT_END;
                    }
                    (count as isize, ready_event(&state.backing))
                }
            }
            StreamBacking::OutputFile { file: Some(file), .. } => match file.write(source) {
                Ok(count) => (count as isize, ready_event(&state.backing)),
                Err(io_error) => {
                    set_stream_error(state, io_error);
                    (-1, EVENT_ERROR_OCCURRED)
                }
            },
            _ => (-1, 0),
        };
        (outcome.0, state.target_loops(), outcome.1)
    };
    post_to_loops(this, &loops, follow_up);
    result
}

extern "C" fn output_has_space(this: Id, _: Sel) -> bool {
    let state = state_of(this).lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if state.status != STREAM_STATUS_OPEN {
        return false;
    }
    match &state.backing {
        StreamBacking::OutputMemory { .. } | StreamBacking::OutputFile { file: Some(_), .. } => true,
        StreamBacking::OutputBuffer { capacity, written, .. } => *written < *capacity,
        _ => false,
    }
}
