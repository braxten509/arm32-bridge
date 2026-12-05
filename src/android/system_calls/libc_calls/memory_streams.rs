//! Guest-heap-backed `open_memstream` and `open_wmemstream` `FILE*` stream handlers.
//!
//! Used by `super::handler`, `super::stdio_streams`, `super::stdio_extensions`, and
//! `super::gnu_helpers` for memory-stream lifecycle and flush syncing. Uses
//! `super::stdio_streams::register_file`, `super` errno helpers, and `crate::engine::{memory, runtime}`.
//!
//! Each stream wraps a guest-heap-backed buffer in a `funopen`/`fopencookie` stream that writes
//! 32-bit guest pointers and lengths into the caller's output slots on flush and close. Wide
//! memory streams store and seek in 32-bit `wchar_t` units.
//!
//! Main parts, in order: constants, state types and registry, host FFI declarations, `handler`
//! dispatch, flush/close lifecycle hooks, and stream read/write/seek/close callbacks.

use std::collections::HashMap;
use std::ffi::{c_char, c_int, c_void};
use std::sync::{Arc, Mutex};

use super::stdio_streams::register_file;
use super::{set_errno, sync_errno};
use crate::engine::memory::layout;
use crate::engine::runtime::{self, mem, ArgSource, Handler, Ret, Uc};
use crate::handler;

const GUEST_WORD_BYTES: u32 = 4;
const NARROW_TERMINATOR_BYTES: u32 = 1;
const WIDE_UNIT_BYTES: u32 = 4;
const MIN_HEAP_GROWTH_BYTES: u32 = 64;
const MAX_NARROW_STREAM_BYTES: usize = 64 * 1024 * 1024;
const MAX_WIDE_STREAM_UNITS: usize = 16 * 1024 * 1024;

enum StreamStorage {
    Narrow {
        bytes: Vec<u8>,
        cursor: usize,
    },
    Wide {
        units: Vec<u32>,
        pending_utf8: Vec<u8>,
        cursor: usize,
    },
}

struct MemoryStreamState {
    storage: StreamStorage,
    guest_buffer: u32,
    guest_capacity: u32,
    pointer_out: u32,
    size_out: u32,
}

#[cfg(not(target_os = "android"))]
#[repr(C)]
struct CookieIoFunctions {
    read: Option<extern "C" fn(*mut c_void, *mut c_char, usize) -> isize>,
    write: Option<extern "C" fn(*mut c_void, *const c_char, usize) -> isize>,
    seek: Option<extern "C" fn(*mut c_void, *mut i64, c_int) -> c_int>,
    close: Option<extern "C" fn(*mut c_void) -> c_int>,
}

static MEMORY_STREAMS: Mutex<Option<HashMap<u32, Arc<Mutex<MemoryStreamState>>>>> = Mutex::new(None);

#[cfg(target_os = "android")]
extern "C" {
    fn funopen(
        cookie: *const c_void,
        read_function: Option<extern "C" fn(*mut c_void, *mut c_char, c_int) -> c_int>,
        write_function: Option<extern "C" fn(*mut c_void, *const c_char, c_int) -> c_int>,
        seek_function: Option<extern "C" fn(*mut c_void, libc::off_t, c_int) -> libc::off_t>,
        close_function: Option<extern "C" fn(*mut c_void) -> c_int>,
    ) -> *mut libc::FILE;
}

#[cfg(not(target_os = "android"))]
extern "C" {
    fn fopencookie(cookie: *mut c_void, mode: *const c_char, functions: CookieIoFunctions) -> *mut libc::FILE;
}

/// Dispatches `open_memstream` and `open_wmemstream`.
pub(super) fn handler(name: &str) -> Option<Handler> {
    match name {
        "open_memstream" => handler!(|uc, args| {
            let (pointer_out, size_out) = (args.u32(), args.u32());
            open_guest_memory_stream(uc, pointer_out, size_out, false)
        }),
        "open_wmemstream" => handler!(|uc, args| {
            let (pointer_out, size_out) = (args.u32(), args.u32());
            open_guest_memory_stream(uc, pointer_out, size_out, true)
        }),
        _ => None,
    }
}

/// Syncs a guest memory stream's buffer and output slots after `fflush`. Returns false on OOM.
pub(super) fn sync_memory_stream(file: u32) -> bool {
    let state = MEMORY_STREAMS
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .as_ref()
        .and_then(|map| map.get(&file).cloned());
    if let Some(state) = state {
        let mut locked = state.lock().unwrap_or_else(|poison| poison.into_inner());
        return sync_state_to_guest(&mut locked);
    }
    true
}

/// Syncs every open guest memory stream after `fflush(NULL)` or `_flushlbf()`.
pub(super) fn sync_all_memory_streams() -> bool {
    let states: Vec<Arc<Mutex<MemoryStreamState>>> = MEMORY_STREAMS
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .as_ref()
        .map(|map| map.values().cloned().collect())
        .unwrap_or_default();
    let mut all_ok = true;
    for state in states {
        let mut locked = state.lock().unwrap_or_else(|poison| poison.into_inner());
        if !sync_state_to_guest(&mut locked) {
            all_ok = false;
        }
    }
    all_ok
}

/// Removes memory-stream tracking once `fclose` or `freopen` has finished closing `file`.
pub(super) fn after_close_stream(file: u32) {
    if let Some(map) = MEMORY_STREAMS
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .as_mut()
    {
        map.remove(&file);
    }
}

fn slot_mapped(address: u32) -> bool {
    address != 0 && layout().mapped(address, u64::from(address) + u64::from(GUEST_WORD_BYTES))
}

fn open_guest_memory_stream(uc: &mut Uc, pointer_out: u32, size_out: u32, wide: bool) -> Ret {
    if pointer_out == 0 || size_out == 0 {
        set_errno(uc, libc::EINVAL);
        return Ret::U32(0);
    }
    if !slot_mapped(pointer_out) || !slot_mapped(size_out) {
        set_errno(uc, libc::EFAULT);
        return Ret::U32(0);
    }
    let initial_size = if wide { WIDE_UNIT_BYTES } else { NARROW_TERMINATOR_BYTES };
    let initial_buffer = runtime::heap().calloc(1, initial_size);
    if initial_buffer == 0 {
        set_errno(uc, libc::ENOMEM);
        return Ret::U32(0);
    }
    let storage = if wide {
        StreamStorage::Wide {
            units: Vec::new(),
            pending_utf8: Vec::new(),
            cursor: 0,
        }
    } else {
        StreamStorage::Narrow {
            bytes: Vec::new(),
            cursor: 0,
        }
    };
    let state = Arc::new(Mutex::new(MemoryStreamState {
        storage,
        guest_buffer: initial_buffer,
        guest_capacity: initial_size,
        pointer_out,
        size_out,
    }));
    let cookie = Arc::into_raw(Arc::clone(&state)) as *mut c_void;
    let stream = open_memory_stream_backend(cookie);
    if stream.is_null() {
        drop(unsafe { Arc::from_raw(cookie as *const Mutex<MemoryStreamState>) });
        runtime::heap().free(initial_buffer);
        sync_errno(uc);
        return Ret::U32(0);
    }
    let handle = register_file(uc, stream);
    if handle == 0 {
        runtime::heap().free(initial_buffer);
        return Ret::U32(0);
    }
    mem().write_u32(pointer_out, initial_buffer);
    mem().write_u32(size_out, 0);
    MEMORY_STREAMS
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .get_or_insert_with(HashMap::new)
        .insert(handle, state);
    Ret::U32(handle)
}

fn sync_state_to_guest(state: &mut MemoryStreamState) -> bool {
    if !runtime::gil_held() || !slot_mapped(state.pointer_out) || !slot_mapped(state.size_out) {
        return false;
    }
    match &state.storage {
        StreamStorage::Wide { units, .. } => {
            let Ok(unit_count) = u32::try_from(units.len()) else {
                return false;
            };
            let Some(needed_bytes) = unit_count
                .checked_add(1)
                .and_then(|total| total.checked_mul(WIDE_UNIT_BYTES))
            else {
                return false;
            };
            if !ensure_guest_capacity(state, needed_bytes) {
                return false;
            }
            let memory = mem();
            let StreamStorage::Wide { units, .. } = &state.storage else {
                unreachable!()
            };
            for (index, &unit) in units.iter().enumerate() {
                memory.write_u32(state.guest_buffer + index as u32 * WIDE_UNIT_BYTES, unit);
            }
            memory.write_u32(state.guest_buffer + unit_count * WIDE_UNIT_BYTES, 0);
            memory.write_u32(state.pointer_out, state.guest_buffer);
            memory.write_u32(state.size_out, unit_count);
            true
        }
        StreamStorage::Narrow { bytes, .. } => {
            let Ok(byte_count) = u32::try_from(bytes.len()) else {
                return false;
            };
            let Some(needed_bytes) = byte_count.checked_add(NARROW_TERMINATOR_BYTES) else {
                return false;
            };
            if !ensure_guest_capacity(state, needed_bytes) {
                return false;
            }
            let memory = mem();
            let StreamStorage::Narrow { bytes, .. } = &state.storage else {
                unreachable!()
            };
            if !bytes.is_empty() {
                memory.write_bytes(state.guest_buffer, bytes);
            }
            memory.write_u8(state.guest_buffer + byte_count, 0);
            memory.write_u32(state.pointer_out, state.guest_buffer);
            memory.write_u32(state.size_out, byte_count);
            true
        }
    }
}

fn ensure_guest_capacity(state: &mut MemoryStreamState, needed_bytes: u32) -> bool {
    if state.guest_capacity >= needed_bytes && state.guest_buffer != 0 {
        return true;
    }
    let grown = needed_bytes
        .max(state.guest_capacity.saturating_mul(2))
        .max(MIN_HEAP_GROWTH_BYTES);
    let resized = if state.guest_buffer == 0 {
        runtime::heap().malloc(grown)
    } else {
        runtime::heap().realloc(state.guest_buffer, grown)
    };
    if resized == 0 {
        return false;
    }
    state.guest_buffer = resized;
    state.guest_capacity = grown;
    true
}

fn append_wide_utf8(units: &mut Vec<u32>, pending_utf8: &mut Vec<u8>, cursor: &mut usize, incoming: &[u8]) -> bool {
    pending_utf8.extend_from_slice(incoming);
    let mut consumed = 0usize;
    let mut decoded = Vec::new();
    while consumed < pending_utf8.len() {
        match std::str::from_utf8(&pending_utf8[consumed..]) {
            Ok(valid) => {
                decoded.extend(valid.chars().map(|character| character as u32));
                consumed = pending_utf8.len();
                break;
            }
            Err(error) => {
                let valid_length = error.valid_up_to();
                if valid_length > 0 {
                    let valid = std::str::from_utf8(&pending_utf8[consumed..consumed + valid_length]).unwrap_or("");
                    decoded.extend(valid.chars().map(|character| character as u32));
                    consumed += valid_length;
                }
                match error.error_len() {
                    Some(invalid_length) => {
                        decoded.push(u32::from(char::REPLACEMENT_CHARACTER));
                        consumed += invalid_length;
                    }
                    None => break,
                }
            }
        }
    }
    pending_utf8.drain(..consumed);
    let Some(end) = cursor.checked_add(decoded.len()) else {
        return false;
    };
    if end > MAX_WIDE_STREAM_UNITS {
        return false;
    }
    if end > units.len() {
        units.resize(end, 0);
    }
    let start = *cursor;
    units[start..end].copy_from_slice(&decoded);
    *cursor = end;
    true
}

fn memory_stream_write(cookie: *mut c_void, data: *const c_char, length: usize) -> isize {
    let state = unsafe { &*(cookie as *const Mutex<MemoryStreamState>) };
    let mut locked = state.lock().unwrap_or_else(|poison| poison.into_inner());
    let incoming = if length == 0 {
        &[][..]
    } else {
        unsafe { std::slice::from_raw_parts(data as *const u8, length) }
    };
    let ok = match &mut locked.storage {
        StreamStorage::Narrow { bytes, cursor } => {
            let Some(end) = cursor.checked_add(incoming.len()) else {
                return -1;
            };
            if end > MAX_NARROW_STREAM_BYTES {
                return -1;
            }
            if end > bytes.len() {
                bytes.resize(end, 0);
            }
            let start = *cursor;
            bytes[start..end].copy_from_slice(incoming);
            *cursor = end;
            true
        }
        StreamStorage::Wide {
            units,
            pending_utf8,
            cursor,
        } => append_wide_utf8(units, pending_utf8, cursor, incoming),
    };
    if !ok || !sync_state_to_guest(&mut locked) {
        return -1;
    }
    incoming.len() as isize
}

fn memory_stream_seek(cookie: *mut c_void, offset: i64, whence: c_int) -> Option<i64> {
    let state = unsafe { &*(cookie as *const Mutex<MemoryStreamState>) };
    let mut locked = state.lock().unwrap_or_else(|poison| poison.into_inner());
    match &mut locked.storage {
        StreamStorage::Narrow { bytes, cursor } => {
            let base = match whence {
                libc::SEEK_SET => 0i64,
                libc::SEEK_CUR => *cursor as i64,
                libc::SEEK_END => bytes.len() as i64,
                _ => return None,
            };
            let target = base.checked_add(offset)?;
            if target < 0 || target as usize > MAX_NARROW_STREAM_BYTES {
                return None;
            }
            *cursor = target as usize;
            Some(target)
        }
        StreamStorage::Wide {
            units,
            pending_utf8,
            cursor,
        } => {
            pending_utf8.clear();
            let base = match whence {
                libc::SEEK_SET => 0i64,
                libc::SEEK_CUR => *cursor as i64,
                libc::SEEK_END => units.len() as i64,
                _ => return None,
            };
            let target = base.checked_add(offset)?;
            if target < 0 || target as usize > MAX_WIDE_STREAM_UNITS {
                return None;
            }
            *cursor = target as usize;
            Some(target)
        }
    }
}

fn memory_stream_close(cookie: *mut c_void) -> c_int {
    let state = unsafe { Arc::from_raw(cookie as *const Mutex<MemoryStreamState>) };
    let mut locked = state.lock().unwrap_or_else(|poison| poison.into_inner());
    if sync_state_to_guest(&mut locked) {
        0
    } else {
        -1
    }
}

#[cfg(target_os = "android")]
fn open_memory_stream_backend(cookie: *mut c_void) -> *mut libc::FILE {
    extern "C" fn write_trampoline(cookie: *mut c_void, buffer: *const c_char, size: c_int) -> c_int {
        memory_stream_write(cookie, buffer, size.max(0) as usize) as c_int
    }
    extern "C" fn seek_trampoline(cookie: *mut c_void, offset: libc::off_t, whence: c_int) -> libc::off_t {
        memory_stream_seek(cookie, offset as i64, whence).map_or(-1, |position| position as libc::off_t)
    }
    extern "C" fn close_trampoline(cookie: *mut c_void) -> c_int {
        memory_stream_close(cookie)
    }
    unsafe {
        funopen(
            cookie,
            None,
            Some(write_trampoline),
            Some(seek_trampoline),
            Some(close_trampoline),
        )
    }
}

#[cfg(not(target_os = "android"))]
fn open_memory_stream_backend(cookie: *mut c_void) -> *mut libc::FILE {
    extern "C" fn write_trampoline(cookie: *mut c_void, buffer: *const c_char, size: usize) -> isize {
        memory_stream_write(cookie, buffer, size).max(0)
    }
    extern "C" fn seek_trampoline(cookie: *mut c_void, offset: *mut i64, whence: c_int) -> c_int {
        match memory_stream_seek(cookie, unsafe { *offset }, whence) {
            Some(position) => {
                unsafe { *offset = position };
                0
            }
            None => -1,
        }
    }
    extern "C" fn close_trampoline(cookie: *mut c_void) -> c_int {
        memory_stream_close(cookie)
    }
    let functions = CookieIoFunctions {
        read: None,
        write: Some(write_trampoline),
        seek: Some(seek_trampoline),
        close: Some(close_trampoline),
    };
    unsafe { fopencookie(cookie, c"w".as_ptr(), functions) }
}
