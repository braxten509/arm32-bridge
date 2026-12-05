//! Process environment variables (`getenv`, `setenv`, `putenv`, `unsetenv`, `clearenv`) and program name.
//!
//! Used by `super::handler`, `super::process_time`, and `super::super::data_import` (`environ`,
//! `__progname`). Uses `super::{checked, failed}` and `crate::engine::runtime`.
//!
//! The bridge keeps one guest-owned environment table serialized by `ENV_LOCK`, seeded once from
//! host variables. Mutations only allocate the changed entry (never recopying every variable) and
//! read live `putenv` guest buffers directly so in-place edits or renames stay accurate.
//!
//! Main parts, in order: `EnvironmentState` table, public `guest_getenv`/`guest_setenv`/
//! `write_guest_environ_slot`, `handler` dispatch, and guest `environ` synchronization helpers.

use std::sync::{Mutex, OnceLock};

use super::failed;
use crate::engine::runtime::{heap, mem, shared, ArgSource, Handler, Ret, Uc};
use crate::handler;

#[derive(Default)]
struct EnvironmentState {
    initialized: bool,
    /// Active guest `"KEY=VALUE\0"` entry pointers (either bridge-allocated or caller `putenv`).
    entries: Vec<u32>,
    /// Current guest `char **` table pointer and its allocated pointer capacity (including NULL).
    table_pointer: u32,
    table_capacity: usize,
}

fn environment_lock() -> &'static Mutex<EnvironmentState> {
    static LOCK: OnceLock<Mutex<EnvironmentState>> = OnceLock::new();
    LOCK.get_or_init(|| Mutex::new(EnvironmentState::default()))
}

/// Serialized `getenv` reading directly from the guest-owned environment table.
pub(super) fn guest_getenv(name_address: u32) -> Ret {
    if name_address == 0 {
        return Ret::U32(0);
    }
    let key_text = mem().string(name_address);
    if key_text.is_empty() || key_text.contains('=') {
        return Ret::U32(0);
    }
    let mut state = environment_lock().lock().unwrap_or_else(|poison| poison.into_inner());
    ensure_initialized(&mut state);
    if let Some((_, pointer, value_offset)) = find_entry(&state, &key_text) {
        return Ret::U32(pointer + value_offset);
    }
    Ret::U32(0)
}

/// Serialized `setenv` updating only the target entry and refreshing the guest `environ` table.
pub(super) fn guest_setenv(uc: &Uc, name_address: u32, value_address: u32, overwrite: i32) -> Ret {
    if name_address == 0 || value_address == 0 {
        return failed(uc, libc::EINVAL);
    }
    let key = mem().string(name_address);
    if key.is_empty() || key.contains('=') {
        return failed(uc, libc::EINVAL);
    }
    let value = mem().string(value_address);
    let mut state = environment_lock().lock().unwrap_or_else(|poison| poison.into_inner());
    ensure_initialized(&mut state);
    if let Some((existing_index, _, _)) = find_entry(&state, &key) {
        if overwrite == 0 {
            return Ret::U32(0);
        }
        let Some(entry_pointer) = allocate_assignment(&key, &value) else {
            return failed(uc, libc::ENOMEM);
        };
        state.entries[existing_index] = entry_pointer;
    } else {
        let Some(entry_pointer) = allocate_assignment(&key, &value) else {
            return failed(uc, libc::ENOMEM);
        };
        state.entries.push(entry_pointer);
    }
    sync_host_set(&key, &value);
    publish_guest_environ_locked(&mut state, None);
    Ret::U32(0)
}

/// Populates a newly allocated guest `environ` slot with the current guest environment.
pub(in crate::android::system_calls) fn write_guest_environ_slot(slot: u32) {
    let mut state = environment_lock().lock().unwrap_or_else(|poison| poison.into_inner());
    ensure_initialized(&mut state);
    publish_guest_environ_locked(&mut state, Some(slot));
}

pub(super) fn handler(name: &str) -> Option<Handler> {
    match name {
        "putenv" => handler!(|uc, args| {
            let assignment = args.u32();
            if assignment == 0 {
                return failed(uc, libc::EINVAL);
            }
            let text = mem().string(assignment);
            let mut state = environment_lock().lock().unwrap_or_else(|poison| poison.into_inner());
            ensure_initialized(&mut state);
            if let Some((key, value)) = text.split_once('=') {
                if key.is_empty() {
                    return failed(uc, libc::EINVAL);
                }
                remove_key(&mut state, key);
                state.entries.push(assignment);
                sync_host_set(key, value);
            } else {
                remove_key(&mut state, &text);
                sync_host_unset(&text);
            }
            publish_guest_environ_locked(&mut state, None);
            Ret::U32(0)
        }),
        "unsetenv" => handler!(|uc, args| {
            let name = args.u32();
            if name == 0 {
                return failed(uc, libc::EINVAL);
            }
            let key = mem().string(name);
            if key.is_empty() || key.contains('=') {
                return failed(uc, libc::EINVAL);
            }
            let mut state = environment_lock().lock().unwrap_or_else(|poison| poison.into_inner());
            ensure_initialized(&mut state);
            remove_key(&mut state, &key);
            sync_host_unset(&key);
            publish_guest_environ_locked(&mut state, None);
            Ret::U32(0)
        }),
        "clearenv" => handler!(|uc, args| {
            let mut state = environment_lock().lock().unwrap_or_else(|poison| poison.into_inner());
            state.initialized = true;
            state.entries.clear();
            let keys: Vec<std::ffi::CString> = std::env::vars_os()
                .filter_map(|(key, _)| std::ffi::CString::new(key.as_encoded_bytes()).ok())
                .collect();
            for key in keys {
                unsafe { libc::unsetenv(key.as_ptr()) };
            }
            publish_guest_environ_locked(&mut state, None);
            Ret::U32(0)
        }),
        "getprogname" => handler!(|uc, args| Ret::U32(current_progname_guest())),
        "setprogname" => handler!(|uc, args| {
            let name_address = args.u32();
            if name_address != 0 {
                let full = mem().string(name_address);
                let base = full.rsplit('/').next().unwrap_or(&full);
                let mut runtime = shared();
                let guest = runtime.cached_cstr(format!("progname:{base}"), base);
                runtime.state.progname_guest = guest;
                if let Some(&slot) = runtime.state.data_imports.get("__progname") {
                    mem().write_u32(slot, guest);
                }
            }
            Ret::Void
        }),
        _ => None,
    }
}

fn current_progname_guest() -> u32 {
    let mut runtime = shared();
    if runtime.state.progname_guest == 0 {
        let default_name = runtime.misc_cstr("arm32-bridge");
        runtime.state.progname_guest = default_name;
    }
    runtime.state.progname_guest
}

fn ensure_initialized(state: &mut EnvironmentState) {
    if state.initialized {
        return;
    }
    state.initialized = true;
    let host_entries: Vec<Vec<u8>> = std::env::vars_os()
        .map(|(key, value)| {
            let mut bytes = Vec::new();
            bytes.extend_from_slice(key.as_encoded_bytes());
            bytes.push(b'=');
            bytes.extend_from_slice(value.as_encoded_bytes());
            bytes.push(0);
            bytes
        })
        .collect();
    let memory = mem();
    let mut allocator = heap();
    for entry in &host_entries {
        let address = allocator.malloc(entry.len() as u32);
        if address != 0 {
            memory.write_bytes(address, entry);
            state.entries.push(address);
        }
    }
}

fn allocate_assignment(key: &str, value: &str) -> Option<u32> {
    let mut bytes = Vec::with_capacity(key.len() + value.len() + 2);
    bytes.extend_from_slice(key.as_bytes());
    bytes.push(b'=');
    bytes.extend_from_slice(value.as_bytes());
    bytes.push(0);
    let address = heap().malloc(bytes.len() as u32);
    if address == 0 {
        return None;
    }
    mem().write_bytes(address, &bytes);
    Some(address)
}

fn find_entry(state: &EnvironmentState, key: &str) -> Option<(usize, u32, u32)> {
    let memory = mem();
    for (index, &pointer) in state.entries.iter().enumerate().rev() {
        let entry = memory.string(pointer);
        if let Some((entry_key, _)) = entry.split_once('=') {
            if entry_key == key {
                return Some((index, pointer, entry_key.len() as u32 + 1));
            }
        }
    }
    None
}

fn remove_key(state: &mut EnvironmentState, key: &str) {
    let memory = mem();
    state.entries.retain(|&pointer| {
        memory
            .string(pointer)
            .split_once('=')
            .is_none_or(|(entry_key, _)| entry_key != key)
    });
}

fn sync_host_set(key: &str, value: &str) {
    if let (Ok(key_text), Ok(value_text)) = (std::ffi::CString::new(key), std::ffi::CString::new(value)) {
        unsafe { libc::setenv(key_text.as_ptr(), value_text.as_ptr(), 1) };
    }
}

fn sync_host_unset(key: &str) {
    if let Ok(key_text) = std::ffi::CString::new(key) {
        unsafe { libc::unsetenv(key_text.as_ptr()) };
    }
}

fn publish_guest_environ_locked(state: &mut EnvironmentState, explicit_slot: Option<u32>) {
    let slot = explicit_slot.or_else(|| shared().state.data_imports.get("environ").copied());
    let Some(slot) = slot else { return };
    let needed = state.entries.len() + 1;
    let table = if needed <= state.table_capacity && state.table_pointer != 0 {
        state.table_pointer
    } else {
        let capacity = needed.max(state.table_capacity.saturating_mul(2)).max(16);
        let allocated = heap().malloc((capacity * 4) as u32);
        if allocated == 0 {
            return;
        }
        state.table_pointer = allocated;
        state.table_capacity = capacity;
        allocated
    };
    let memory = mem();
    for (index, &pointer) in state.entries.iter().enumerate() {
        memory.write_u32(table + index as u32 * 4, pointer);
    }
    memory.write_u32(table + state.entries.len() as u32 * 4, 0);
    memory.write_u32(slot, table);
}
