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

use std::collections::HashMap;
use std::fs::{File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::sync::Mutex;

use crate::apple::core_data::{collections, data, string};
use crate::apple::services::extras;
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::stubs;
use crate::apple_objects::runtime::{self, Class, Id, Sel};

const STREAM_INSTANCE_SIZE: usize = 16;
const STREAM_SLOT_OFFSET: usize = 8;

const STREAM_STATUS_NOT_OPEN: usize = 0;
const STREAM_STATUS_OPEN: usize = 2;
const STREAM_STATUS_AT_END: usize = 5;
const STREAM_STATUS_CLOSED: usize = 6;
const STREAM_STATUS_ERROR: usize = 7;

const DATA_WRITTEN_KEY: &str = "kCFStreamPropertyDataWritten";
const DATA_WRITTEN_ALIAS: &str = "NSStreamDataWrittenToMemoryStreamKey";
const FILE_OFFSET_KEY: &str = "kCFStreamPropertyFileCurrentOffset";
const FILE_OFFSET_ALIAS: &str = "NSStreamFileCurrentOffsetKey";

enum StreamBacking {
    None,
    InputData {
        bytes: Vec<u8>,
        offset: usize,
    },
    InputFile {
        path: String,
        file: Option<File>,
        pending_offset: u64,
    },
    OutputMemory {
        bytes: Vec<u8>,
    },
    OutputBuffer {
        pointer: usize,
        capacity: usize,
        written: usize,
    },
    OutputFile {
        path: String,
        append: bool,
        file: Option<File>,
        pending_offset: Option<u64>,
    },
}

struct StreamState {
    status: usize,
    error: Id,
    delegate: Id,
    properties: HashMap<String, Id>,
    backing: StreamBacking,
}

impl Default for StreamState {
    fn default() -> Self {
        Self {
            status: STREAM_STATUS_NOT_OPEN,
            error: 0,
            delegate: 0,
            properties: HashMap::new(),
            backing: StreamBacking::None,
        }
    }
}

impl Drop for StreamState {
    fn drop(&mut self) {
        if self.error != 0 {
            counted::release(self.error);
        }
        for (_, value) in self.properties.drain() {
            if value != 0 {
                counted::release(value);
            }
        }
    }
}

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
            ("scheduleInRunLoop:forMode:", stubs::return_nothing as usize),
            ("removeFromRunLoop:forMode:", stubs::return_nothing as usize),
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
    let mut state = state_of(this).lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if state.status != STREAM_STATUS_NOT_OPEN {
        return;
    }
    match &mut state.backing {
        StreamBacking::InputData { .. }
        | StreamBacking::OutputMemory { .. }
        | StreamBacking::OutputBuffer { .. }
        | StreamBacking::None => {
            state.status = STREAM_STATUS_OPEN;
        }
        StreamBacking::InputFile {
            path,
            file,
            pending_offset,
        } => match File::open(path.as_str()) {
            Ok(mut opened) => {
                if *pending_offset > 0 {
                    if let Err(io_error) = opened.seek(SeekFrom::Start(*pending_offset)) {
                        set_stream_error(&mut state, io_error);
                        return;
                    }
                }
                *file = Some(opened);
                state.status = STREAM_STATUS_OPEN;
            }
            Err(io_error) => set_stream_error(&mut state, io_error),
        },
        StreamBacking::OutputFile {
            path,
            append,
            file,
            pending_offset,
        } => {
            let mut options = OpenOptions::new();
            options.create(true).write(true);
            if *append {
                options.append(true);
            } else {
                options.truncate(true);
            }
            match options.open(path.as_str()) {
                Ok(mut opened) => {
                    if let Some(offset) = *pending_offset {
                        if let Err(io_error) = opened.seek(SeekFrom::Start(offset)) {
                            set_stream_error(&mut state, io_error);
                            return;
                        }
                    }
                    *file = Some(opened);
                    state.status = STREAM_STATUS_OPEN;
                }
                Err(io_error) => set_stream_error(&mut state, io_error),
            }
        }
    }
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

extern "C" fn stream_delegate(this: Id, _: Sel) -> Id {
    let state = state_of(this).lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if state.delegate == 0 {
        this
    } else {
        state.delegate
    }
}

extern "C" fn stream_set_delegate(this: Id, _: Sel, delegate: Id) {
    let mut state = state_of(this).lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    state.delegate = if delegate == this { 0 } else { delegate };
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
    if let Some(previous) = state.properties.remove(&name) {
        if previous != 0 {
            counted::release(previous);
        }
    }
    if value != 0 {
        counted::keep(value);
        state.properties.insert(name, value);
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
    match &mut state.backing {
        StreamBacking::InputData { bytes, offset } => {
            let remaining = bytes.len().saturating_sub(*offset);
            if remaining == 0 {
                state.status = STREAM_STATUS_AT_END;
                return 0;
            }
            let count = remaining.min(max_length);
            target[..count].copy_from_slice(&bytes[*offset..*offset + count]);
            *offset += count;
            count as isize
        }
        StreamBacking::InputFile { file: Some(file), .. } => match file.read(target) {
            Ok(0) => {
                state.status = STREAM_STATUS_AT_END;
                0
            }
            Ok(count) => count as isize,
            Err(io_error) => {
                set_stream_error(&mut state, io_error);
                -1
            }
        },
        _ => -1,
    }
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
    match &mut state.backing {
        StreamBacking::OutputMemory { bytes } => {
            bytes.extend_from_slice(source);
            max_length as isize
        }
        StreamBacking::OutputBuffer {
            pointer,
            capacity,
            written,
        } => {
            let remaining = capacity.saturating_sub(*written);
            if remaining == 0 {
                state.status = STREAM_STATUS_AT_END;
                return 0;
            }
            let count = remaining.min(max_length);
            let destination = unsafe { std::slice::from_raw_parts_mut((*pointer as *mut u8).add(*written), count) };
            destination.copy_from_slice(&source[..count]);
            *written += count;
            if *written == *capacity {
                state.status = STREAM_STATUS_AT_END;
            }
            count as isize
        }
        StreamBacking::OutputFile { file: Some(file), .. } => match file.write(source) {
            Ok(count) => count as isize,
            Err(io_error) => {
                set_stream_error(&mut state, io_error);
                -1
            }
        },
        _ => -1,
    }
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
