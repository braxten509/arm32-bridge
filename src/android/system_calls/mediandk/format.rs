//! Android `AMediaFormat_*` bridge for 32-bit games (all 19 API 28 functions).
//!
//! Used by `super::handler` and by `codec`, `codec_async`, `extractor`, and `muxer` to wrap,
//! resolve, and temporarily expose host `AMediaFormat*` pointers. Uses `super::host` and
//! `crate::engine::runtime`.
//!
//! Owns guest heap copies returned by `AMediaFormat_toString`, `AMediaFormat_getString`, and
//! `AMediaFormat_getBuffer` so they remain valid in 32-bit memory until replaced or deleted.
//!
//! Main parts, in order: `FormatEntry` handle table, cross-module wrap/lookup/borrowed helpers,
//! and `handler` dispatch for all 19 `AMediaFormat_*` functions.

use std::collections::HashMap;
use std::ffi::{c_char, c_void, CStr};
use std::sync::{Mutex, OnceLock};

use super::host::{
    copy_bytes_to_guest, copy_host_text_to_guest, mapped_range, next_handle, read_guest_text, read_optional_guest_text,
    resolve_symbol, AMEDIA_ERROR_INVALID_OBJECT, AMEDIA_ERROR_UNSUPPORTED, AMEDIA_OK,
};
use crate::engine::runtime::{heap, mem, ArgSource, Handler, Ret};
use crate::handler;

struct FormatEntry {
    host: usize,
    to_string_guest: Option<u32>,
    strings: HashMap<String, (u32, Vec<u8>)>,
    buffers: HashMap<String, (u32, Vec<u8>)>,
}

impl FormatEntry {
    fn new(host: usize) -> Self {
        Self {
            host,
            to_string_guest: None,
            strings: HashMap::new(),
            buffers: HashMap::new(),
        }
    }

    fn free_guest_copies(&mut self) {
        if let Some(address) = self.to_string_guest.take() {
            if address != 0 {
                heap().free(address);
            }
        }
        for (_, (address, _)) in self.strings.drain() {
            if address != 0 {
                heap().free(address);
            }
        }
        for (_, (address, _)) in self.buffers.drain() {
            if address != 0 {
                heap().free(address);
            }
        }
    }
}

fn formats() -> &'static Mutex<HashMap<u32, FormatEntry>> {
    static TABLE: OnceLock<Mutex<HashMap<u32, FormatEntry>>> = OnceLock::new();
    TABLE.get_or_init(|| Mutex::new(HashMap::new()))
}

pub(super) fn wrap(host: *mut c_void) -> u32 {
    if host.is_null() {
        return 0;
    }
    let handle = next_handle();
    formats()
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .insert(handle, FormatEntry::new(host as usize));
    handle
}

pub(super) fn lookup(handle: u32) -> Option<*mut c_void> {
    formats()
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .get(&handle)
        .map(|entry| entry.host as *mut c_void)
}

/// Dispatches all 19 Android API 28 `AMediaFormat_*` functions.
pub(super) fn handler(name: &str) -> Option<Handler> {
    match name {
        "AMediaFormat_new" => handler!(|uc, args| {
            let Some(symbol) = resolve_symbol("AMediaFormat_new") else {
                return Ret::U32(0);
            };
            let call: extern "C" fn() -> *mut c_void = unsafe { std::mem::transmute(symbol) };
            Ret::U32(wrap(call()))
        }),
        "AMediaFormat_delete" => handler!(|uc, args| {
            let handle = args.u32();
            if handle == 0 {
                return Ret::U32(AMEDIA_OK as u32);
            }
            let removed = formats()
                .lock()
                .unwrap_or_else(|poison| poison.into_inner())
                .remove(&handle);
            let Some(mut entry) = removed else {
                return Ret::U32(AMEDIA_ERROR_INVALID_OBJECT as u32);
            };
            entry.free_guest_copies();
            let Some(symbol) = resolve_symbol("AMediaFormat_delete") else {
                return Ret::U32(AMEDIA_ERROR_UNSUPPORTED as u32);
            };
            let call: extern "C" fn(*mut c_void) -> i32 = unsafe { std::mem::transmute(symbol) };
            Ret::U32(call(entry.host as *mut c_void) as u32)
        }),
        "AMediaFormat_toString" => handler!(|uc, args| {
            let handle = args.u32();
            let Some(host_format) = lookup(handle) else {
                return Ret::U32(0);
            };
            let Some(symbol) = resolve_symbol("AMediaFormat_toString") else {
                return Ret::U32(0);
            };
            let call: extern "C" fn(*mut c_void) -> *const c_char = unsafe { std::mem::transmute(symbol) };
            let host_text = call(host_format);
            if host_text.is_null() {
                return Ret::U32(0);
            }
            let guest_copy = copy_host_text_to_guest(host_text);
            if guest_copy == 0 {
                return Ret::U32(0);
            }
            let old = {
                let mut table = formats().lock().unwrap_or_else(|poison| poison.into_inner());
                table
                    .get_mut(&handle)
                    .and_then(|entry| entry.to_string_guest.replace(guest_copy))
            };
            if let Some(previous) = old {
                if previous != 0 {
                    heap().free(previous);
                }
            }
            Ret::U32(guest_copy)
        }),
        "AMediaFormat_getInt32" => handler!(|uc, args| {
            let (handle, key_address, out_address) = (args.u32(), args.u32(), args.u32());
            let (Some(host_format), Some(key)) = (lookup(handle), read_guest_text(key_address)) else {
                return Ret::U32(0);
            };
            if !mapped_range(out_address, 4) {
                return Ret::U32(0);
            }
            let Some(symbol) = resolve_symbol("AMediaFormat_getInt32") else {
                return Ret::U32(0);
            };
            let call: extern "C" fn(*mut c_void, *const c_char, *mut i32) -> bool =
                unsafe { std::mem::transmute(symbol) };
            let mut value = 0i32;
            let found = call(host_format, key.as_ptr(), &mut value);
            if found {
                mem().write_u32(out_address, value as u32);
            }
            Ret::U32(u32::from(found))
        }),
        "AMediaFormat_getInt64" => handler!(|uc, args| {
            let (handle, key_address, out_address) = (args.u32(), args.u32(), args.u32());
            let (Some(host_format), Some(key)) = (lookup(handle), read_guest_text(key_address)) else {
                return Ret::U32(0);
            };
            if !mapped_range(out_address, 8) {
                return Ret::U32(0);
            }
            let Some(symbol) = resolve_symbol("AMediaFormat_getInt64") else {
                return Ret::U32(0);
            };
            let call: extern "C" fn(*mut c_void, *const c_char, *mut i64) -> bool =
                unsafe { std::mem::transmute(symbol) };
            let mut value = 0i64;
            let found = call(host_format, key.as_ptr(), &mut value);
            if found {
                mem().write_u64(out_address, value as u64);
            }
            Ret::U32(u32::from(found))
        }),
        "AMediaFormat_getFloat" => handler!(|uc, args| {
            let (handle, key_address, out_address) = (args.u32(), args.u32(), args.u32());
            let (Some(host_format), Some(key)) = (lookup(handle), read_guest_text(key_address)) else {
                return Ret::U32(0);
            };
            if !mapped_range(out_address, 4) {
                return Ret::U32(0);
            }
            let Some(symbol) = resolve_symbol("AMediaFormat_getFloat") else {
                return Ret::U32(0);
            };
            let call: extern "C" fn(*mut c_void, *const c_char, *mut f32) -> bool =
                unsafe { std::mem::transmute(symbol) };
            let mut value = 0.0f32;
            let found = call(host_format, key.as_ptr(), &mut value);
            if found {
                mem().write_u32(out_address, value.to_bits());
            }
            Ret::U32(u32::from(found))
        }),
        "AMediaFormat_getDouble" => handler!(|uc, args| {
            let (handle, key_address, out_address) = (args.u32(), args.u32(), args.u32());
            let (Some(host_format), Some(key)) = (lookup(handle), read_guest_text(key_address)) else {
                return Ret::U32(0);
            };
            if !mapped_range(out_address, 8) {
                return Ret::U32(0);
            }
            let Some(symbol) = resolve_symbol("AMediaFormat_getDouble") else {
                return Ret::U32(0);
            };
            let call: extern "C" fn(*mut c_void, *const c_char, *mut f64) -> bool =
                unsafe { std::mem::transmute(symbol) };
            let mut value = 0.0f64;
            let found = call(host_format, key.as_ptr(), &mut value);
            if found {
                mem().write_u64(out_address, value.to_bits());
            }
            Ret::U32(u32::from(found))
        }),
        "AMediaFormat_getSize" => handler!(|uc, args| {
            let (handle, key_address, out_address) = (args.u32(), args.u32(), args.u32());
            let (Some(host_format), Some(key)) = (lookup(handle), read_guest_text(key_address)) else {
                return Ret::U32(0);
            };
            if !mapped_range(out_address, 4) {
                return Ret::U32(0);
            }
            let Some(symbol) = resolve_symbol("AMediaFormat_getSize") else {
                return Ret::U32(0);
            };
            let call: extern "C" fn(*mut c_void, *const c_char, *mut usize) -> bool =
                unsafe { std::mem::transmute(symbol) };
            let mut value = 0usize;
            let found = call(host_format, key.as_ptr(), &mut value);
            if !found {
                return Ret::U32(0);
            }
            let Ok(guest_value) = u32::try_from(value) else {
                return Ret::U32(0);
            };
            mem().write_u32(out_address, guest_value);
            Ret::U32(1)
        }),
        "AMediaFormat_getRect" => handler!(|uc, args| {
            let (handle, key_address, left_out, top_out, right_out, bottom_out) =
                (args.u32(), args.u32(), args.u32(), args.u32(), args.u32(), args.u32());
            let (Some(host_format), Some(key)) = (lookup(handle), read_guest_text(key_address)) else {
                return Ret::U32(0);
            };
            if !mapped_range(left_out, 4)
                || !mapped_range(top_out, 4)
                || !mapped_range(right_out, 4)
                || !mapped_range(bottom_out, 4)
            {
                return Ret::U32(0);
            }
            let Some(symbol) = resolve_symbol("AMediaFormat_getRect") else {
                return Ret::U32(0);
            };
            let call: extern "C" fn(*mut c_void, *const c_char, *mut i32, *mut i32, *mut i32, *mut i32) -> bool =
                unsafe { std::mem::transmute(symbol) };
            let (mut left, mut top, mut right, mut bottom) = (0i32, 0i32, 0i32, 0i32);
            let found = call(host_format, key.as_ptr(), &mut left, &mut top, &mut right, &mut bottom);
            if found {
                let memory = mem();
                memory.write_u32(left_out, left as u32);
                memory.write_u32(top_out, top as u32);
                memory.write_u32(right_out, right as u32);
                memory.write_u32(bottom_out, bottom as u32);
            }
            Ret::U32(u32::from(found))
        }),
        "AMediaFormat_getBuffer" => handler!(|uc, args| {
            let (handle, key_address, data_out, size_out) = (args.u32(), args.u32(), args.u32(), args.u32());
            Ret::U32(u32::from(get_buffer(handle, key_address, data_out, size_out)))
        }),
        "AMediaFormat_getString" => handler!(|uc, args| {
            let (handle, key_address, out_address) = (args.u32(), args.u32(), args.u32());
            Ret::U32(u32::from(get_string(handle, key_address, out_address)))
        }),
        "AMediaFormat_setInt32" => handler!(|uc, args| {
            let (handle, key_address, value) = (args.u32(), args.u32(), args.i32());
            if let (Some(host_format), Some(key), Some(symbol)) = (
                lookup(handle),
                read_guest_text(key_address),
                resolve_symbol("AMediaFormat_setInt32"),
            ) {
                let call: extern "C" fn(*mut c_void, *const c_char, i32) = unsafe { std::mem::transmute(symbol) };
                call(host_format, key.as_ptr(), value);
            }
            Ret::Void
        }),
        "AMediaFormat_setInt64" => handler!(|uc, args| {
            let (handle, key_address, value) = (args.u32(), args.u32(), args.i64());
            if let (Some(host_format), Some(key), Some(symbol)) = (
                lookup(handle),
                read_guest_text(key_address),
                resolve_symbol("AMediaFormat_setInt64"),
            ) {
                let call: extern "C" fn(*mut c_void, *const c_char, i64) = unsafe { std::mem::transmute(symbol) };
                call(host_format, key.as_ptr(), value);
            }
            Ret::Void
        }),
        "AMediaFormat_setFloat" => handler!(|uc, args| {
            let (handle, key_address, value) = (args.u32(), args.u32(), args.f32());
            if let (Some(host_format), Some(key), Some(symbol)) = (
                lookup(handle),
                read_guest_text(key_address),
                resolve_symbol("AMediaFormat_setFloat"),
            ) {
                let call: extern "C" fn(*mut c_void, *const c_char, f32) = unsafe { std::mem::transmute(symbol) };
                call(host_format, key.as_ptr(), value);
            }
            Ret::Void
        }),
        "AMediaFormat_setDouble" => handler!(|uc, args| {
            let (handle, key_address, value) = (args.u32(), args.u32(), args.f64());
            if let (Some(host_format), Some(key), Some(symbol)) = (
                lookup(handle),
                read_guest_text(key_address),
                resolve_symbol("AMediaFormat_setDouble"),
            ) {
                let call: extern "C" fn(*mut c_void, *const c_char, f64) = unsafe { std::mem::transmute(symbol) };
                call(host_format, key.as_ptr(), value);
            }
            Ret::Void
        }),
        "AMediaFormat_setSize" => handler!(|uc, args| {
            let (handle, key_address, value) = (args.u32(), args.u32(), args.u32());
            if let (Some(host_format), Some(key), Some(symbol)) = (
                lookup(handle),
                read_guest_text(key_address),
                resolve_symbol("AMediaFormat_setSize"),
            ) {
                let call: extern "C" fn(*mut c_void, *const c_char, usize) = unsafe { std::mem::transmute(symbol) };
                call(host_format, key.as_ptr(), value as usize);
            }
            Ret::Void
        }),
        "AMediaFormat_setRect" => handler!(|uc, args| {
            let (handle, key_address, left, top, right, bottom) =
                (args.u32(), args.u32(), args.i32(), args.i32(), args.i32(), args.i32());
            if let (Some(host_format), Some(key), Some(symbol)) = (
                lookup(handle),
                read_guest_text(key_address),
                resolve_symbol("AMediaFormat_setRect"),
            ) {
                let call: extern "C" fn(*mut c_void, *const c_char, i32, i32, i32, i32) =
                    unsafe { std::mem::transmute(symbol) };
                call(host_format, key.as_ptr(), left, top, right, bottom);
            }
            Ret::Void
        }),
        "AMediaFormat_setString" => handler!(|uc, args| {
            let (handle, key_address, value_address) = (args.u32(), args.u32(), args.u32());
            if let (Some(host_format), Some(key), Some(value), Some(symbol)) = (
                lookup(handle),
                read_guest_text(key_address),
                read_optional_guest_text(value_address),
                resolve_symbol("AMediaFormat_setString"),
            ) {
                let call: extern "C" fn(*mut c_void, *const c_char, *const c_char) =
                    unsafe { std::mem::transmute(symbol) };
                let value_pointer = value.as_ref().map_or(std::ptr::null(), |text| text.as_ptr());
                call(host_format, key.as_ptr(), value_pointer);
            }
            Ret::Void
        }),
        "AMediaFormat_setBuffer" => handler!(|uc, args| {
            let (handle, key_address, data_address, size) = (args.u32(), args.u32(), args.u32(), args.u32());
            if size > 0 && !mapped_range(data_address, u64::from(size)) {
                return Ret::Void;
            }
            if let (Some(host_format), Some(key), Some(symbol)) = (
                lookup(handle),
                read_guest_text(key_address),
                resolve_symbol("AMediaFormat_setBuffer"),
            ) {
                let call: extern "C" fn(*mut c_void, *const c_char, *const c_void, usize) =
                    unsafe { std::mem::transmute(symbol) };
                let host_data = mem().host_or_null(data_address) as *const c_void;
                call(host_format, key.as_ptr(), host_data, size as usize);
            }
            Ret::Void
        }),
        _ => None,
    }
}

fn get_string(handle: u32, key_address: u32, out_address: u32) -> bool {
    let (Some(host_format), Some(key)) = (lookup(handle), read_guest_text(key_address)) else {
        return false;
    };
    if !mapped_range(out_address, 4) {
        return false;
    }
    let Some(symbol) = resolve_symbol("AMediaFormat_getString") else {
        return false;
    };
    let call: extern "C" fn(*mut c_void, *const c_char, *mut *const c_char) -> bool =
        unsafe { std::mem::transmute(symbol) };
    let mut host_text: *const c_char = std::ptr::null();
    if !call(host_format, key.as_ptr(), &mut host_text) {
        return false;
    }
    if host_text.is_null() {
        mem().write_u32(out_address, 0);
        return true;
    }
    let key_name = key.to_string_lossy().into_owned();
    let bytes = unsafe { CStr::from_ptr(host_text) }.to_bytes().to_vec();
    let cached = {
        let table = formats().lock().unwrap_or_else(|poison| poison.into_inner());
        table
            .get(&handle)
            .and_then(|entry| entry.strings.get(&key_name))
            .filter(|(_, existing)| existing == &bytes)
            .map(|(address, _)| *address)
    };
    let guest_copy = match cached {
        Some(existing) => existing,
        None => {
            let allocated = heap().strdup(&bytes);
            if allocated == 0 {
                return false;
            }
            let old = {
                let mut table = formats().lock().unwrap_or_else(|poison| poison.into_inner());
                table
                    .get_mut(&handle)
                    .and_then(|entry| entry.strings.insert(key_name, (allocated, bytes)))
                    .map(|(address, _)| address)
            };
            if let Some(previous) = old {
                if previous != 0 {
                    heap().free(previous);
                }
            }
            allocated
        }
    };
    mem().write_u32(out_address, guest_copy);
    true
}

fn get_buffer(handle: u32, key_address: u32, data_out: u32, size_out: u32) -> bool {
    let (Some(host_format), Some(key)) = (lookup(handle), read_guest_text(key_address)) else {
        return false;
    };
    if !mapped_range(data_out, 4) || !mapped_range(size_out, 4) {
        return false;
    }
    let Some(symbol) = resolve_symbol("AMediaFormat_getBuffer") else {
        return false;
    };
    let call: extern "C" fn(*mut c_void, *const c_char, *mut *mut c_void, *mut usize) -> bool =
        unsafe { std::mem::transmute(symbol) };
    let mut host_data: *mut c_void = std::ptr::null_mut();
    let mut host_size: usize = 0;
    if !call(host_format, key.as_ptr(), &mut host_data, &mut host_size) {
        return false;
    }
    let Ok(guest_size) = u32::try_from(host_size) else {
        return false;
    };
    if host_data.is_null() {
        let memory = mem();
        memory.write_u32(data_out, 0);
        memory.write_u32(size_out, guest_size);
        return true;
    }
    let key_name = key.to_string_lossy().into_owned();
    let bytes = if host_size > 0 {
        unsafe { std::slice::from_raw_parts(host_data.cast::<u8>(), host_size) }.to_vec()
    } else {
        Vec::new()
    };
    let cached = {
        let table = formats().lock().unwrap_or_else(|poison| poison.into_inner());
        table
            .get(&handle)
            .and_then(|entry| entry.buffers.get(&key_name))
            .filter(|(_, existing)| existing == &bytes)
            .map(|(address, _)| *address)
    };
    let guest_copy = match cached {
        Some(existing) => existing,
        None => {
            let Some(allocated) = copy_bytes_to_guest(host_data.cast::<u8>(), host_size) else {
                return false;
            };
            let old = {
                let mut table = formats().lock().unwrap_or_else(|poison| poison.into_inner());
                table
                    .get_mut(&handle)
                    .and_then(|entry| entry.buffers.insert(key_name, (allocated, bytes)))
                    .map(|(address, _)| address)
            };
            if let Some(previous) = old {
                if previous != 0 {
                    heap().free(previous);
                }
            }
            allocated
        }
    };
    let memory = mem();
    memory.write_u32(data_out, guest_copy);
    memory.write_u32(size_out, guest_size);
    true
}
