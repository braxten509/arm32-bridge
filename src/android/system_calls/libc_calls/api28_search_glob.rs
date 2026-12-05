//! Android API 28 hash-table (`hsearch*`), `glob`/`globfree`, `getsubopt`, and `hasmntopt` handlers.
//!
//! Used by `super::handler` to dispatch `hcreate*`/`hdestroy*`/`hsearch*`, `glob`/`globfree`,
//! `getsubopt`, and `hasmntopt`. Uses `super::{host_text, set_errno}` and `crate::engine::runtime`.
//!
//! Translates bionic's BSD-style `GLOB_*` flags and negative error codes against glibc on Linux
//! hosts, tracks contiguous guest `gl_pathv` allocations, and allocates stable 8-byte guest
//! `ENTRY` records for `<search.h>` hash tables.
//!
//! Main parts, in order: constants/registries and host FFI, `handler` dispatch, hash-table
//! helpers, glob translator, and `getsubopt`/`hasmntopt`.

use std::collections::{HashMap, HashSet};
use std::ffi::{c_char, c_int, c_void};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Mutex, OnceLock};

use super::set_errno;
use crate::engine::memory::layout;
use crate::engine::runtime::{heap, mem, without_gil, ArgSource, Handler, Ret};
use crate::handler;

const ACTION_FIND: u32 = 0;
const ACTION_ENTER: u32 = 1;
const GUEST_ENTRY_BYTES: u32 = 8;
const GUEST_GLOB_BYTES: u64 = 44;

const BIONIC_GLOB_APPEND: i32 = 0x0001;
const BIONIC_GLOB_DOOFFS: i32 = 0x0002;
const BIONIC_GLOB_ALTDIRFUNC: i32 = 0x0040;
const BIONIC_GLOB_NOSPACE: i32 = -1;
const BIONIC_GLOB_ABORTED: i32 = -2;

#[cfg(not(target_os = "android"))]
const BIONIC_GLOB_ERROR: i32 = 0x0004;
#[cfg(not(target_os = "android"))]
const BIONIC_GLOB_MARK: i32 = 0x0008;
#[cfg(not(target_os = "android"))]
const BIONIC_GLOB_NOCHECK: i32 = 0x0010;
#[cfg(not(target_os = "android"))]
const BIONIC_GLOB_NOSORT: i32 = 0x0020;
#[cfg(not(target_os = "android"))]
const BIONIC_GLOB_BRACE: i32 = 0x0080;
#[cfg(not(target_os = "android"))]
const BIONIC_GLOB_NOMAGIC: i32 = 0x0200;
#[cfg(not(target_os = "android"))]
const BIONIC_GLOB_TILDE: i32 = 0x0800;
#[cfg(not(target_os = "android"))]
const BIONIC_GLOB_NOESCAPE: i32 = 0x2000;
#[cfg(not(target_os = "android"))]
const BIONIC_GLOB_NOMATCH: i32 = -3;

#[cfg(not(target_os = "android"))]
#[repr(C)]
struct HostGlob {
    path_count: usize,
    path_vector: *mut *mut c_char,
    reserved_offset: usize,
    flags: c_int,
    padding: c_int,
    callbacks: [usize; 5],
}

#[cfg(target_os = "android")]
#[repr(C)]
struct HostGlob {
    path_count: usize,
    match_count: usize,
    reserved_offset: usize,
    flags: c_int,
    padding: c_int,
    path_vector: *mut *mut c_char,
    callbacks: [usize; 6],
}

struct HashTable {
    entries: HashMap<Vec<u8>, u32>,
}

impl HashTable {
    fn new(capacity: usize) -> Self {
        Self {
            entries: HashMap::with_capacity(capacity.min(65_536)),
        }
    }

    fn destroy(&mut self) {
        for (_, entry_address) in self.entries.drain() {
            heap().free(entry_address);
        }
    }
}

static NEXT_TABLE_HANDLE: AtomicU32 = AtomicU32::new(1);

fn global_hash_table() -> &'static Mutex<Option<HashTable>> {
    static TABLE: OnceLock<Mutex<Option<HashTable>>> = OnceLock::new();
    TABLE.get_or_init(|| Mutex::new(None))
}

fn reentrant_hash_tables() -> &'static Mutex<HashMap<u32, HashTable>> {
    static TABLES: OnceLock<Mutex<HashMap<u32, HashTable>>> = OnceLock::new();
    TABLES.get_or_init(|| Mutex::new(HashMap::new()))
}

fn live_glob_blocks() -> &'static Mutex<HashSet<u32>> {
    static BLOCKS: OnceLock<Mutex<HashSet<u32>>> = OnceLock::new();
    BLOCKS.get_or_init(|| Mutex::new(HashSet::new()))
}

extern "C" {
    fn glob(pattern: *const c_char, flags: c_int, error_callback: *const c_void, result: *mut HostGlob) -> c_int;
    fn globfree(result: *mut HostGlob);
}

/// Dispatches `hcreate*`/`hdestroy*`/`hsearch*`, `glob`/`globfree`, `getsubopt`, and `hasmntopt`.
pub(super) fn handler(name: &str) -> Option<Handler> {
    match name {
        "hcreate" => handler!(|uc, args| {
            let count = args.u32() as usize;
            let mut slot = global_hash_table().lock().unwrap_or_else(|poison| poison.into_inner());
            if let Some(mut previous) = slot.take() {
                previous.destroy();
            }
            *slot = Some(HashTable::new(count));
            Ret::U32(1)
        }),
        "hdestroy" => handler!(|uc, args| {
            let mut slot = global_hash_table().lock().unwrap_or_else(|poison| poison.into_inner());
            if let Some(mut previous) = slot.take() {
                previous.destroy();
            }
            Ret::Void
        }),
        "hsearch" => handler!(|uc, args| {
            // ARM32 AAPCS passes 8-byte `ENTRY { key, data }` in (r0, r1) and `action` in r2.
            let (key_address, data_address, action) = (args.u32(), args.u32(), args.u32());
            let mut slot = global_hash_table().lock().unwrap_or_else(|poison| poison.into_inner());
            let Some(table) = slot.as_mut() else {
                set_errno(uc, libc::ESRCH);
                return Ret::U32(0);
            };
            match table_search(table, key_address, data_address, action) {
                Ok(entry_address) => Ret::U32(entry_address),
                Err(error) => {
                    set_errno(uc, error);
                    Ret::U32(0)
                }
            }
        }),
        "hcreate_r" => handler!(|uc, args| {
            let (count, table_slot) = (args.u32() as usize, args.u32());
            if !layout().mapped(table_slot, u64::from(table_slot) + 4) {
                set_errno(uc, libc::EINVAL);
                return Ret::U32(0);
            }
            let handle = NEXT_TABLE_HANDLE.fetch_add(1, Ordering::Relaxed);
            reentrant_hash_tables()
                .lock()
                .unwrap_or_else(|poison| poison.into_inner())
                .insert(handle, HashTable::new(count));
            mem().write_u32(table_slot, handle);
            Ret::U32(1)
        }),
        "hdestroy_r" => handler!(|uc, args| {
            let table_slot = args.u32();
            if table_slot != 0 && layout().mapped(table_slot, u64::from(table_slot) + 4) {
                let handle = mem().read_u32(table_slot);
                mem().write_u32(table_slot, 0);
                if let Some(mut table) = reentrant_hash_tables()
                    .lock()
                    .unwrap_or_else(|poison| poison.into_inner())
                    .remove(&handle)
                {
                    table.destroy();
                }
            }
            Ret::Void
        }),
        "hsearch_r" => handler!(|uc, args| {
            let (key_address, data_address, action, return_out, table_slot) =
                (args.u32(), args.u32(), args.u32(), args.u32(), args.u32());
            if return_out == 0
                || table_slot == 0
                || !layout().mapped(return_out, u64::from(return_out) + 4)
                || !layout().mapped(table_slot, u64::from(table_slot) + 4)
            {
                set_errno(uc, libc::EINVAL);
                return Ret::U32(0);
            }
            let handle = mem().read_u32(table_slot);
            let mut tables = reentrant_hash_tables()
                .lock()
                .unwrap_or_else(|poison| poison.into_inner());
            let Some(table) = tables.get_mut(&handle) else {
                mem().write_u32(return_out, 0);
                set_errno(uc, libc::EINVAL);
                return Ret::U32(0);
            };
            match table_search(table, key_address, data_address, action) {
                Ok(entry_address) => {
                    mem().write_u32(return_out, entry_address);
                    Ret::U32(1)
                }
                Err(error) => {
                    mem().write_u32(return_out, 0);
                    set_errno(uc, error);
                    Ret::U32(0)
                }
            }
        }),
        "glob" => handler!(|uc, args| {
            let (pattern, flags, _error_callback, result_address) = (args.u32(), args.i32(), args.u32(), args.u32());
            Ret::U32(handle_glob(pattern, flags, result_address) as u32)
        }),
        "globfree" => handler!(|uc, args| {
            handle_globfree(args.u32());
            Ret::Void
        }),
        "getsubopt" => handler!(|uc, args| {
            let (option_slot, tokens_address, value_slot) = (args.u32(), args.u32(), args.u32());
            Ret::U32(handle_getsubopt(option_slot, tokens_address, value_slot) as u32)
        }),
        "hasmntopt" => handler!(|uc, args| {
            let (entry_address, option_address) = (args.u32(), args.u32());
            Ret::U32(handle_hasmntopt(entry_address, option_address))
        }),
        _ => None,
    }
}

fn table_search(table: &mut HashTable, key_address: u32, data_address: u32, action: u32) -> Result<u32, i32> {
    if key_address == 0 {
        return Err(libc::EINVAL);
    }
    let key_bytes = mem().null_terminated(key_address).to_bytes().to_vec();
    if let Some(&existing) = table.entries.get(&key_bytes) {
        return Ok(existing);
    }
    if action == ACTION_FIND {
        return Err(libc::ESRCH);
    }
    if action != ACTION_ENTER {
        return Err(libc::EINVAL);
    }
    let slot = heap().malloc(GUEST_ENTRY_BYTES);
    if slot == 0 {
        return Err(libc::ENOMEM);
    }
    let memory = mem();
    memory.write_u32(slot, key_address);
    memory.write_u32(slot + 4, data_address);
    table.entries.insert(key_bytes, slot);
    Ok(slot)
}

fn translate_glob_flags_to_host(flags: i32) -> i32 {
    #[cfg(target_os = "android")]
    {
        flags & !(BIONIC_GLOB_APPEND | BIONIC_GLOB_DOOFFS)
    }
    #[cfg(not(target_os = "android"))]
    {
        const MAP: &[(i32, i32)] = &[
            (BIONIC_GLOB_ERROR, 1),
            (BIONIC_GLOB_MARK, 2),
            (BIONIC_GLOB_NOSORT, 4),
            (BIONIC_GLOB_NOCHECK, 16),
            (BIONIC_GLOB_NOESCAPE, 64),
            (BIONIC_GLOB_BRACE, 1024),
            (BIONIC_GLOB_NOMAGIC, 2048),
            (BIONIC_GLOB_TILDE, 4096),
        ];
        MAP.iter()
            .filter(|&&(bionic, _)| flags & bionic != 0)
            .fold(0, |acc, &(_, host)| acc | host)
    }
}

fn translate_glob_status_to_guest(status: i32) -> i32 {
    #[cfg(target_os = "android")]
    {
        status
    }
    #[cfg(not(target_os = "android"))]
    {
        match status {
            0 => 0,
            1 => BIONIC_GLOB_NOSPACE,
            2 => BIONIC_GLOB_ABORTED,
            3 => BIONIC_GLOB_NOMATCH,
            _ => BIONIC_GLOB_ABORTED,
        }
    }
}

fn handle_glob(pattern: u32, flags: i32, result_address: u32) -> i32 {
    if pattern == 0
        || flags & BIONIC_GLOB_ALTDIRFUNC != 0
        || !layout().mapped(result_address, u64::from(result_address) + GUEST_GLOB_BYTES)
    {
        return BIONIC_GLOB_ABORTED;
    }
    let Ok(pattern_text) = std::ffi::CString::new(mem().null_terminated(pattern).to_bytes()) else {
        return BIONIC_GLOB_ABORTED;
    };
    let memory = mem();
    let append = flags & BIONIC_GLOB_APPEND != 0;
    let lead_nulls = if flags & BIONIC_GLOB_DOOFFS != 0 {
        memory.read_u32(result_address + 8) as usize
    } else {
        0
    };
    let mut existing_paths: Vec<Vec<u8>> = Vec::new();
    let previous_block = if append {
        let old_count = memory.read_u32(result_address) as usize;
        let old_offs = memory.read_u32(result_address + 8) as usize;
        let old_vector = memory.read_u32(result_address + 16);
        if old_vector != 0 {
            for index in 0..old_count {
                let entry_pointer = memory.read_u32(old_vector + (old_offs + index) as u32 * 4);
                if entry_pointer != 0 {
                    existing_paths.push(memory.null_terminated(entry_pointer).to_bytes().to_vec());
                }
            }
        }
        old_vector
    } else {
        0
    };
    let host_flags = translate_glob_flags_to_host(flags);
    let (raw_status, matched) = without_gil(move || {
        let mut host_result: HostGlob = unsafe { std::mem::zeroed() };
        let status = unsafe { glob(pattern_text.as_ptr(), host_flags, std::ptr::null(), &mut host_result) };
        let mut items: Vec<Vec<u8>> = Vec::new();
        if status == 0 && !host_result.path_vector.is_null() {
            for index in 0..host_result.path_count {
                let pointer = unsafe { *host_result.path_vector.add(index) };
                if !pointer.is_null() {
                    items.push(unsafe { std::ffi::CStr::from_ptr(pointer) }.to_bytes().to_vec());
                }
            }
        }
        unsafe { globfree(&mut host_result) };
        (status, items)
    });
    let guest_status = translate_glob_status_to_guest(raw_status);
    if guest_status != 0 {
        if !append {
            memory.write_u32(result_address, 0);
            memory.write_u32(result_address + 4, 0);
            memory.write_u32(result_address + 16, 0);
        }
        return guest_status;
    }
    let matched_count = matched.len();
    existing_paths.extend(matched);
    let total_paths = existing_paths.len();
    let pointer_slots = lead_nulls + total_paths + 1;
    let table_bytes = (pointer_slots as u32).saturating_mul(4);
    let text_bytes: u32 = existing_paths.iter().map(|path| path.len() as u32 + 1).sum();
    let block = heap().calloc(1, table_bytes.saturating_add(text_bytes));
    if block == 0 {
        return BIONIC_GLOB_NOSPACE;
    }
    let mut text_cursor = block + table_bytes;
    for (index, path) in existing_paths.iter().enumerate() {
        memory.write_bytes(text_cursor, path);
        memory.write_u8(text_cursor + path.len() as u32, 0);
        memory.write_u32(block + (lead_nulls + index) as u32 * 4, text_cursor);
        text_cursor += path.len() as u32 + 1;
    }
    memory.write_u32(block + (lead_nulls + total_paths) as u32 * 4, 0);
    if previous_block != 0
        && live_glob_blocks()
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .remove(&previous_block)
    {
        heap().free(previous_block);
    }
    live_glob_blocks()
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .insert(block);
    memory.write_u32(result_address, total_paths as u32);
    memory.write_u32(result_address + 4, matched_count as u32);
    memory.write_u32(result_address + 8, lead_nulls as u32);
    memory.write_u32(result_address + 12, flags as u32);
    memory.write_u32(result_address + 16, block);
    0
}

fn handle_globfree(result_address: u32) {
    if result_address == 0 || !layout().mapped(result_address, u64::from(result_address) + GUEST_GLOB_BYTES) {
        return;
    }
    let memory = mem();
    let vector = memory.read_u32(result_address + 16);
    if vector != 0
        && live_glob_blocks()
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .remove(&vector)
    {
        heap().free(vector);
    }
    memory.write_u32(result_address, 0);
    memory.write_u32(result_address + 4, 0);
    memory.write_u32(result_address + 16, 0);
}

fn handle_getsubopt(option_slot: u32, tokens_address: u32, value_slot: u32) -> i32 {
    if option_slot == 0 || tokens_address == 0 || value_slot == 0 {
        return -1;
    }
    let memory = mem();
    memory.write_u32(value_slot, 0);
    let mut cursor = memory.read_u32(option_slot);
    if cursor == 0 {
        return -1;
    }
    while memory.read_u8(cursor) == b',' || memory.read_u8(cursor) == b' ' || memory.read_u8(cursor) == b'\t' {
        cursor += 1;
    }
    if memory.read_u8(cursor) == 0 {
        memory.write_u32(option_slot, cursor);
        return -1;
    }
    let start = cursor;
    let mut equals_position = None;
    loop {
        let byte = memory.read_u8(cursor);
        if byte == 0 || byte == b',' {
            let next = if byte == b',' {
                memory.write_u8(cursor, 0);
                cursor + 1
            } else {
                cursor
            };
            memory.write_u32(option_slot, next);
            break;
        }
        if byte == b'=' && equals_position.is_none() {
            equals_position = Some(cursor);
        }
        cursor += 1;
    }
    let key_end = equals_position.unwrap_or(cursor);
    let key_bytes = memory.bytes(start, (key_end - start) as usize).to_vec();
    let mut index = 0u32;
    loop {
        let token_pointer = memory.read_u32(tokens_address + index * 4);
        if token_pointer == 0 {
            memory.write_u32(value_slot, start);
            return -1;
        }
        if memory.null_terminated(token_pointer).to_bytes() == key_bytes.as_slice() {
            if let Some(equals) = equals_position {
                memory.write_u8(equals, 0);
                memory.write_u32(value_slot, equals + 1);
            }
            return index as i32;
        }
        index += 1;
    }
}

fn handle_hasmntopt(entry_address: u32, option_address: u32) -> u32 {
    if entry_address == 0 || option_address == 0 {
        return 0;
    }
    let memory = mem();
    let options_pointer = memory.read_u32(entry_address + 12);
    if options_pointer == 0 {
        return 0;
    }
    let wanted = memory.null_terminated(option_address).to_bytes().to_vec();
    let options = memory.null_terminated(options_pointer).to_bytes().to_vec();
    let mut offset = 0usize;
    while offset <= options.len() {
        let rest = &options[offset..];
        let token_end = rest.iter().position(|&byte| byte == b',').unwrap_or(rest.len());
        let token = &rest[..token_end];
        let name_end = token.iter().position(|&byte| byte == b'=').unwrap_or(token.len());
        if &token[..name_end] == wanted.as_slice() {
            return options_pointer + offset as u32;
        }
        if token_end == rest.len() {
            break;
        }
        offset += token_end + 1;
    }
    0
}
