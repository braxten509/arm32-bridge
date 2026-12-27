//! `os_log`: the log objects, the functions Apple's logging macros call, and log packs.
//!
//! `register` is called by `super::register`; `define_log_class` by `crate::apple::register`,
//! because the class needs `NSObject`. Uses `super::message_format`, `super::keeping_errno`,
//! `crate::apple_objects::runtime`, `crate::apple::shared::object`, and `crate::loader`.
//!
//! What is written follows an iPhone with no logging profile: default, info, error, and fault
//! messages go to our log, debug messages are off, and the disabled log takes nothing.
//!
//! A log object is one per subsystem and category and lives for the whole run, as Apple's do,
//! so retaining and releasing it changes nothing.
//!
//! A log pack is Apple's 48-byte header followed by the compact buffer, and the game may write
//! the header's fields. What sending also needs is kept here, by the pack's address.
//!
//! Main parts, in order: message types, the log objects, the pack header and notes,
//! `define_log_class`, `register`, the C entry points, the pack functions, and writing a line.

use std::collections::{HashMap, VecDeque};
use std::sync::{Mutex, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

use super::keeping_errno;
use super::message_format::{format_message_structured, FormattedLog, RecordedComponent, Source};
use crate::apple::shared::object::define_class;
use crate::apple_objects::runtime::{self, Id};
use crate::loader::symbols::Registry;
use crate::loader::varargs;

const STORED_LOG_CAPACITY: usize = 4096;

/// One structured in-process log entry retained for `OSLogStore`.
#[derive(Clone, Debug)]
pub(crate) struct StoredLogEntry {
    pub(crate) timestamp: f64,
    pub(crate) level: isize,
    pub(crate) process_id: i32,
    pub(crate) thread_id: u64,
    pub(crate) subsystem: String,
    pub(crate) category: String,
    pub(crate) format_string: String,
    pub(crate) composed_message: String,
    pub(crate) components: Vec<RecordedComponent>,
}

static HISTORY: Mutex<Option<VecDeque<StoredLogEntry>>> = Mutex::new(None);
static LAUNCH_EPOCH: OnceLock<f64> = OnceLock::new();

fn current_epoch_seconds() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0.0, |duration| duration.as_secs_f64())
}

/// Returns the Unix timestamp when the logging subsystem started.
pub(crate) fn launch_epoch() -> f64 {
    *LAUNCH_EPOCH.get_or_init(current_epoch_seconds)
}

/// Returns a chronological snapshot of in-process `os_log` entries.
pub(crate) fn snapshot_entries() -> Vec<StoredLogEntry> {
    HISTORY
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .map(|ring| ring.iter().cloned().collect())
        .unwrap_or_default()
}

/// `os_log_type_t` values.
const TYPE_INFO: u8 = 0x01;
const TYPE_DEBUG: u8 = 0x02;
const TYPE_ERROR: u8 = 0x10;
const TYPE_FAULT: u8 = 0x11;
const CLASS_NAME: &str = "OS_os_log";
const INSTANCE_SIZE: usize = 16;

/// Every log object with its "subsystem:category" name; the default one is not listed.
static LOGS: Mutex<Vec<(Id, String)>> = Mutex::new(Vec::new());
static DEFAULT_LOG: OnceLock<Id> = OnceLock::new();
static DISABLED_LOG: OnceLock<Id> = OnceLock::new();

/// The start of Apple's `os_log_pack_s`; the compact buffer follows it.
#[repr(C)]
struct PackHeader {
    continuous_time: u64,
    wall_time: libc::timespec,
    /// The game's Mach-O header (`olp_mh`).
    image_header: usize,
    /// The logging call's return address (`olp_pc`), which the caller may fill in.
    caller: usize,
    format: *const libc::c_char,
}

const PACK_HEADER_BYTES: usize = std::mem::size_of::<PackHeader>();
const _: () = assert!(PACK_HEADER_BYTES == 48);

/// What sending a filled pack needs and its header has no field for.
#[derive(Clone, Copy)]
struct PackNote {
    buffer_bytes: usize,
    saved_errno: i32,
}

/// Packs are stack memory, so addresses come round again; past this many the notes start over.
const PACKS_REMEMBERED: usize = 1024;

static PACK_NOTES: Mutex<Option<HashMap<usize, PackNote>>> = Mutex::new(None);

/// Defines `OS_os_log` and the `_os_log_default` and `_os_log_disabled` objects. Those symbols
/// are the objects themselves, not pointers to them.
pub(super) fn define_log_class(registry: &mut Registry) {
    let class = define_class(CLASS_NAME, "NSObject", INSTANCE_SIZE);
    let default_log = *DEFAULT_LOG.get_or_init(|| runtime::alloc_instance(class));
    registry.data("_os_log_default", default_log);
    let disabled_log = *DISABLED_LOG.get_or_init(|| runtime::alloc_instance(class));
    registry.data("_os_log_disabled", disabled_log);
}

pub(super) fn register(registry: &mut Registry) {
    registry.function("os_log_create", log_create as usize);
    registry.function("_os_log_create", log_create_in_image as usize);
    registry.function("os_log_type_enabled", type_enabled as usize);
    registry.function("_os_log_impl", log_packed_buffer as usize);
    registry.function("_os_log_debug_impl", log_packed_buffer as usize);
    registry.function("_os_log_error_impl", log_packed_buffer as usize);
    registry.function("_os_log_fault_impl", log_packed_buffer as usize);
    registry.function("_os_log_internal", ios_os_log_internal as usize);
    registry.function("_os_log_pack_size", pack_size as usize);
    registry.function("_os_log_pack_fill", pack_fill as usize);
    registry.function("os_log_pack_send", pack_send as usize);
}

extern "C" fn log_create(subsystem: *const libc::c_char, category: *const libc::c_char) -> Id {
    let text = |pointer| String::from_utf8_lossy(unsafe { varargs::null_terminated_bytes(pointer) }).into_owned();
    let name = format!("{}:{}", text(subsystem), text(category));
    let mut logs = LOGS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some((log, _)) = logs.iter().find(|(_, existing)| *existing == name) {
        return *log;
    }
    let log = runtime::alloc_instance(runtime::class_named(CLASS_NAME));
    logs.push((log, name));
    log
}

extern "C" fn log_create_in_image(_dso: usize, subsystem: *const libc::c_char, category: *const libc::c_char) -> Id {
    log_create(subsystem, category)
}

extern "C" fn type_enabled(log: Id, kind: u8) -> bool {
    kind != TYPE_DEBUG && !is_disabled(log)
}

/// Reports whether `log` is `_os_log_disabled`.
pub(super) fn is_disabled(log: Id) -> bool {
    DISABLED_LOG.get() == Some(&log)
}

/// `_os_log_impl` and its debug, error, and fault twins: a format and the macro's compact buffer.
extern "C" fn log_packed_buffer(
    _dso: usize,
    log: Id,
    kind: u8,
    format: *const libc::c_char,
    buffer: *const u8,
    size: u32,
) {
    if !type_enabled(log, kind) {
        return;
    }
    keeping_errno(|saved_errno| {
        let bytes = if buffer.is_null() {
            &[]
        } else {
            unsafe { std::slice::from_raw_parts(buffer, size as usize) }
        };
        let format_bytes = unsafe { varargs::null_terminated_bytes(format) };
        let formatted = format_message_structured(format_bytes, Source::packed(bytes), saved_errno, true);
        write_line(log, kind, format_bytes, formatted);
    });
}

crate::apple_system::libc::variadic!(ios_os_log_internal, 4, ios_os_log_internal_impl);

/// `_os_log_internal`: the oldest form, with plain variadic arguments.
#[no_mangle]
unsafe extern "C" fn ios_os_log_internal_impl(
    _dso: usize,
    log: Id,
    kind: u8,
    format: *const libc::c_char,
    arguments: *const u64,
) {
    if !type_enabled(log, kind) {
        return;
    }
    keeping_errno(|saved_errno| {
        let format_bytes = unsafe { varargs::null_terminated_bytes(format) };
        let source = Source::variadic(arguments);
        let formatted = format_message_structured(format_bytes, source, saved_errno, true);
        write_line(log, kind, format_bytes, formatted);
    });
}

extern "C" fn pack_size(buffer_bytes: usize) -> usize {
    PACK_HEADER_BYTES.saturating_add(buffer_bytes)
}

/// Writes a pack's header and returns where the caller puts the compact buffer.
pub(super) fn write_pack_header(pack: *mut u8, size: usize, dso: usize, format: *const libc::c_char) -> *mut u8 {
    if pack.is_null() || size < PACK_HEADER_BYTES {
        return std::ptr::null_mut();
    }
    let header = PackHeader {
        continuous_time: 0,
        wall_time: libc::timespec { tv_sec: 0, tv_nsec: 0 },
        image_header: dso,
        caller: 0,
        format,
    };
    unsafe {
        (pack as *mut PackHeader).write_unaligned(header);
        pack.add(PACK_HEADER_BYTES)
    }
}

extern "C" fn pack_fill(
    pack: *mut u8,
    size: usize,
    saved_errno: i32,
    dso: usize,
    format: *const libc::c_char,
) -> *mut u8 {
    let buffer = write_pack_header(pack, size, dso, format);
    if !buffer.is_null() {
        let note = PackNote {
            buffer_bytes: size - PACK_HEADER_BYTES,
            saved_errno,
        };
        let mut guard = pack_notes();
        let notes = guard.get_or_insert_with(HashMap::new);
        if notes.len() >= PACKS_REMEMBERED {
            notes.clear();
        }
        notes.insert(pack as usize, note);
    }
    buffer
}

extern "C" fn pack_send(pack: *const u8, log: Id, kind: u8) {
    if pack.is_null() || !type_enabled(log, kind) {
        return;
    }
    let note = pack_notes()
        .as_ref()
        .and_then(|notes| notes.get(&(pack as usize)).copied());
    let Some(note) = note else {
        return;
    };
    keeping_errno(|_| {
        let header = unsafe { (pack as *const PackHeader).read_unaligned() };
        let bytes = unsafe { std::slice::from_raw_parts(pack.add(PACK_HEADER_BYTES), note.buffer_bytes) };
        let format_bytes = unsafe { varargs::null_terminated_bytes(header.format) };
        let formatted = format_message_structured(format_bytes, Source::packed(bytes), note.saved_errno, true);
        write_line(log, kind, format_bytes, formatted);
    });
}

fn pack_notes() -> std::sync::MutexGuard<'static, Option<HashMap<usize, PackNote>>> {
    PACK_NOTES.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn write_line(log: Id, kind: u8, format_bytes: &[u8], formatted: FormattedLog) {
    let raw_name = LOGS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .iter()
        .find(|(object, _)| *object == log)
        .map(|(_, name)| name.clone())
        .unwrap_or_default();
    let (subsystem, category) = raw_name
        .split_once(':')
        .map_or((String::new(), String::new()), |(first, second)| {
            (first.to_string(), second.to_string())
        });
    let _ = launch_epoch();
    let entry_level = match kind {
        TYPE_DEBUG => 1,
        TYPE_INFO => 2,
        TYPE_ERROR => 4,
        TYPE_FAULT => 5,
        _ => 3,
    };
    let entry = StoredLogEntry {
        timestamp: current_epoch_seconds(),
        level: entry_level,
        process_id: unsafe { libc::getpid() },
        thread_id: unsafe { libc::pthread_self() } as u64,
        subsystem,
        category,
        format_string: String::from_utf8_lossy(format_bytes).into_owned(),
        composed_message: formatted.message.clone(),
        components: formatted.components,
    };
    {
        let mut guard = HISTORY.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let ring = guard.get_or_insert_with(|| VecDeque::with_capacity(STORED_LOG_CAPACITY));
        if ring.len() >= STORED_LOG_CAPACITY {
            ring.pop_front();
        }
        ring.push_back(entry);
    }
    let name = if raw_name.is_empty() {
        String::new()
    } else {
        format!(" [{raw_name}]")
    };
    let level = match kind {
        TYPE_INFO => " Info",
        TYPE_ERROR => " Error",
        TYPE_FAULT => " Fault",
        _ => "",
    };
    crate::log!("os_log{name}{level}: {}", formatted.message);
}
