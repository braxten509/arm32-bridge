//! Android `AMediaDataSource_*` bridge for 32-bit games (all 6 API 28 data-source functions).
//!
//! Used by `super::handler` and `super::extractor` (`AMediaExtractor_setDataSourceCustom`). Uses
//! `super::host` and `crate::engine::{log, runtime}`.
//!
//! Bridges custom `readAt`, `getSize`, and `close` callbacks across threads using ARM32 EABI
//! 64-bit offsets and temporary guest read buffers, prevents double-delete on teardown, and
//! exposes `Arc<DataSourceState>` so extractors extend callback state lifetime across deletion.
//!
//! Main parts, in order: `DataSourceState` and `DataSourceEntry` tables, `lookup_data_source`,
//! `handler` dispatch, setter helpers, and the three `extern "C"` callback trampolines.

use std::collections::HashMap;
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use super::host::{next_handle, resolve_symbol};
use crate::engine::log;
use crate::engine::runtime::{self, heap, mem, without_gil, Arg, ArgSource, Handler, Ret};
use crate::handler;

const MAX_DATA_SOURCE_READ: usize = 16 * 1024 * 1024;

#[derive(Default)]
struct DataSourceCallbacks {
    user_data: u32,
    read_at: u32,
    get_size: u32,
    close: u32,
}

pub(super) struct DataSourceState {
    callbacks: Mutex<DataSourceCallbacks>,
}

struct DataSourceEntry {
    host: usize,
    closing: AtomicBool,
    operation_lock: Mutex<()>,
    state: Arc<DataSourceState>,
}

fn data_sources() -> &'static Mutex<HashMap<u32, Arc<DataSourceEntry>>> {
    static TABLE: OnceLock<Mutex<HashMap<u32, Arc<DataSourceEntry>>>> = OnceLock::new();
    TABLE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn lookup_entry(handle: u32) -> Option<Arc<DataSourceEntry>> {
    data_sources()
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .get(&handle)
        .filter(|entry| !entry.closing.load(Ordering::Acquire))
        .map(Arc::clone)
}

pub(super) fn lookup_data_source(handle: u32) -> Option<(usize, Arc<DataSourceState>)> {
    lookup_entry(handle).map(|entry| (entry.host, Arc::clone(&entry.state)))
}

/// Dispatches all 6 Android API 28 `AMediaDataSource_*` functions.
pub(super) fn handler(name: &str) -> Option<Handler> {
    match name {
        "AMediaDataSource_new" => handler!(|uc, args| { Ret::U32(create_data_source()) }),
        "AMediaDataSource_delete" => handler!(|uc, args| {
            let handle = args.u32();
            if handle == 0 {
                return Ret::Void;
            }
            let removed = data_sources()
                .lock()
                .unwrap_or_else(|poison| poison.into_inner())
                .remove(&handle);
            let Some(entry) = removed else {
                return Ret::Void;
            };
            if entry.closing.swap(true, Ordering::AcqRel) {
                return Ret::Void;
            }
            if let Some(symbol) = resolve_symbol("AMediaDataSource_delete") {
                let call: extern "C" fn(*mut c_void) = unsafe { std::mem::transmute(symbol) };
                without_gil(move || {
                    let _serial = entry.operation_lock.lock().unwrap_or_else(|poison| poison.into_inner());
                    call(entry.host as *mut c_void);
                    drop(entry.state.clone());
                });
            }
            Ret::Void
        }),
        "AMediaDataSource_setUserdata" => handler!(|uc, args| {
            let (handle, user_data) = (args.u32(), args.u32());
            if let Some(entry) = lookup_entry(handle) {
                entry
                    .state
                    .callbacks
                    .lock()
                    .unwrap_or_else(|poison| poison.into_inner())
                    .user_data = user_data;
            }
            Ret::Void
        }),
        "AMediaDataSource_setReadAt" => handler!(|uc, args| {
            let (handle, callback) = (args.u32(), args.u32());
            set_read_at(handle, callback);
            Ret::Void
        }),
        "AMediaDataSource_setGetSize" => handler!(|uc, args| {
            let (handle, callback) = (args.u32(), args.u32());
            set_get_size(handle, callback);
            Ret::Void
        }),
        "AMediaDataSource_setClose" => handler!(|uc, args| {
            let (handle, callback) = (args.u32(), args.u32());
            set_close(handle, callback);
            Ret::Void
        }),
        _ => None,
    }
}

fn create_data_source() -> u32 {
    let Some(new_symbol) = resolve_symbol("AMediaDataSource_new") else {
        return 0;
    };
    let Some(set_user_symbol) = resolve_symbol("AMediaDataSource_setUserdata") else {
        return 0;
    };
    let new_call: extern "C" fn() -> *mut c_void = unsafe { std::mem::transmute(new_symbol) };
    let host_source = new_call();
    if host_source.is_null() {
        return 0;
    }
    let state = Arc::new(DataSourceState {
        callbacks: Mutex::new(DataSourceCallbacks::default()),
    });
    let set_user: extern "C" fn(*mut c_void, *mut c_void) = unsafe { std::mem::transmute(set_user_symbol) };
    set_user(host_source, Arc::as_ptr(&state) as *mut c_void);
    let handle = next_handle();
    data_sources()
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .insert(
            handle,
            Arc::new(DataSourceEntry {
                host: host_source as usize,
                closing: AtomicBool::new(false),
                operation_lock: Mutex::new(()),
                state,
            }),
        );
    handle
}

fn set_read_at(handle: u32, callback: u32) {
    let Some(entry) = lookup_entry(handle) else {
        return;
    };
    let Some(symbol) = resolve_symbol("AMediaDataSource_setReadAt") else {
        return;
    };
    let _serial = entry.operation_lock.lock().unwrap_or_else(|poison| poison.into_inner());
    if entry.closing.load(Ordering::Acquire) {
        return;
    }
    entry
        .state
        .callbacks
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .read_at = callback;
    type ReadAtCallback = extern "C" fn(*mut c_void, i64, *mut c_void, usize) -> isize;
    let set_read: extern "C" fn(*mut c_void, Option<ReadAtCallback>) = unsafe { std::mem::transmute(symbol) };
    let trampoline = (callback != 0).then_some(read_at_trampoline as ReadAtCallback);
    set_read(entry.host as *mut c_void, trampoline);
}

fn set_get_size(handle: u32, callback: u32) {
    let Some(entry) = lookup_entry(handle) else {
        return;
    };
    let Some(symbol) = resolve_symbol("AMediaDataSource_setGetSize") else {
        return;
    };
    let _serial = entry.operation_lock.lock().unwrap_or_else(|poison| poison.into_inner());
    if entry.closing.load(Ordering::Acquire) {
        return;
    }
    entry
        .state
        .callbacks
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .get_size = callback;
    type GetSizeCallback = extern "C" fn(*mut c_void) -> isize;
    let set_size: extern "C" fn(*mut c_void, Option<GetSizeCallback>) = unsafe { std::mem::transmute(symbol) };
    let trampoline = (callback != 0).then_some(get_size_trampoline as GetSizeCallback);
    set_size(entry.host as *mut c_void, trampoline);
}

fn set_close(handle: u32, callback: u32) {
    let Some(entry) = lookup_entry(handle) else {
        return;
    };
    let Some(symbol) = resolve_symbol("AMediaDataSource_setClose") else {
        return;
    };
    let _serial = entry.operation_lock.lock().unwrap_or_else(|poison| poison.into_inner());
    if entry.closing.load(Ordering::Acquire) {
        return;
    }
    entry
        .state
        .callbacks
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .close = callback;
    type CloseCallback = extern "C" fn(*mut c_void);
    let set_close: extern "C" fn(*mut c_void, Option<CloseCallback>) = unsafe { std::mem::transmute(symbol) };
    let trampoline = (callback != 0).then_some(close_trampoline as CloseCallback);
    set_close(entry.host as *mut c_void, trampoline);
}

extern "C" fn read_at_trampoline(raw_state: *mut c_void, offset: i64, host_buffer: *mut c_void, size: usize) -> isize {
    if raw_state.is_null() {
        return -1;
    }
    if size == 0 {
        return 0;
    }
    if host_buffer.is_null() {
        return -1;
    }
    let state = unsafe { &*(raw_state as *const DataSourceState) };
    let (guest_callback, user_data) = {
        let callbacks = state.callbacks.lock().unwrap_or_else(|poison| poison.into_inner());
        (callbacks.read_at, callbacks.user_data)
    };
    if guest_callback == 0 {
        return -1;
    }
    let chunk = size.min(MAX_DATA_SOURCE_READ) as u32;
    let _lock = runtime::hold_gil();
    let guest_buffer = heap().malloc(chunk);
    if guest_buffer == 0 {
        return -1;
    }
    let uc = runtime::engine();
    let read_result = match runtime::call_guest_with(
        uc,
        guest_callback,
        &[
            Arg::Word(user_data),
            Arg::Pair(offset as u64),
            Arg::Word(guest_buffer),
            Arg::Word(chunk),
        ],
    ) {
        Ok(value) => value as i32,
        Err(error) => {
            log::line(&format!("[bridge] AMediaDataSource readAt callback failed: {error}"));
            -1
        }
    };
    let returned = if read_result > 0 {
        let copied = (read_result as usize).min(chunk as usize);
        unsafe {
            std::ptr::copy_nonoverlapping(mem().host(guest_buffer), host_buffer.cast::<u8>(), copied);
        }
        copied as isize
    } else {
        read_result as isize
    };
    heap().free(guest_buffer);
    returned
}

extern "C" fn get_size_trampoline(raw_state: *mut c_void) -> isize {
    if raw_state.is_null() {
        return -1;
    }
    let state = unsafe { &*(raw_state as *const DataSourceState) };
    let (guest_callback, user_data) = {
        let callbacks = state.callbacks.lock().unwrap_or_else(|poison| poison.into_inner());
        (callbacks.get_size, callbacks.user_data)
    };
    if guest_callback == 0 {
        return -1;
    }
    let _lock = runtime::hold_gil();
    let uc = runtime::engine();
    match runtime::call_guest(uc, guest_callback, &[user_data]) {
        Ok(value) => value as i32 as isize,
        Err(error) => {
            log::line(&format!("[bridge] AMediaDataSource getSize callback failed: {error}"));
            -1
        }
    }
}

extern "C" fn close_trampoline(raw_state: *mut c_void) {
    if raw_state.is_null() {
        return;
    }
    let state = unsafe { &*(raw_state as *const DataSourceState) };
    let (guest_callback, user_data) = {
        let callbacks = state.callbacks.lock().unwrap_or_else(|poison| poison.into_inner());
        (callbacks.close, callbacks.user_data)
    };
    if guest_callback == 0 {
        return;
    }
    let _lock = runtime::hold_gil();
    let uc = runtime::engine();
    if let Err(error) = runtime::call_guest(uc, guest_callback, &[user_data]) {
        log::line(&format!("[bridge] AMediaDataSource close callback failed: {error}"));
    }
}
