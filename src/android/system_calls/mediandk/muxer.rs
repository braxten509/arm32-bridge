//! Android `AMediaMuxer_*` bridge for 32-bit games (all 8 API 28 muxer functions).
//!
//! Used by `super::handler`. Uses `super::{format, host}` and `crate::engine::runtime`.
//!
//! Wraps 64-bit `AMediaMuxer*` pointers in opaque 32-bit handles, validates guest sample data and
//! `AMediaCodecBufferInfo` spans, and runs blocking muxer calls without holding the guest lock.
//!
//! Main parts, in order: `muxers` handle table, `handler` dispatch, and `write_sample_data`.

use std::collections::HashMap;
use std::ffi::c_void;
use std::sync::{Mutex, OnceLock};

use super::format;
use super::host::{
    mapped_range, next_handle, read_buffer_info, resolve_symbol, MediaCodecBufferInfo, AMEDIA_ERROR_INVALID_OBJECT,
    AMEDIA_ERROR_INVALID_PARAMETER, AMEDIA_ERROR_UNSUPPORTED, AMEDIA_OK,
};
use crate::engine::runtime::{mem, without_gil, ArgSource, Handler, Ret};
use crate::handler;

fn muxers() -> &'static Mutex<HashMap<u32, usize>> {
    static TABLE: OnceLock<Mutex<HashMap<u32, usize>>> = OnceLock::new();
    TABLE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn lookup(handle: u32) -> Option<usize> {
    muxers()
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .get(&handle)
        .copied()
}

/// Dispatches all 8 Android API 28 `AMediaMuxer_*` functions.
pub(super) fn handler(name: &str) -> Option<Handler> {
    match name {
        "AMediaMuxer_new" => handler!(|uc, args| {
            let (descriptor, output_format) = (args.i32(), args.i32());
            let Some(symbol) = resolve_symbol("AMediaMuxer_new") else {
                return Ret::U32(0);
            };
            let call: extern "C" fn(i32, i32) -> *mut c_void = unsafe { std::mem::transmute(symbol) };
            let created = without_gil(move || call(descriptor, output_format));
            if created.is_null() {
                return Ret::U32(0);
            }
            let handle = next_handle();
            muxers()
                .lock()
                .unwrap_or_else(|poison| poison.into_inner())
                .insert(handle, created as usize);
            Ret::U32(handle)
        }),
        "AMediaMuxer_delete" => handler!(|uc, args| {
            let handle = args.u32();
            if handle == 0 {
                return Ret::U32(AMEDIA_OK as u32);
            }
            let removed = muxers()
                .lock()
                .unwrap_or_else(|poison| poison.into_inner())
                .remove(&handle);
            let Some(host_muxer) = removed else {
                return Ret::U32(AMEDIA_ERROR_INVALID_OBJECT as u32);
            };
            let Some(symbol) = resolve_symbol("AMediaMuxer_delete") else {
                return Ret::U32(AMEDIA_ERROR_UNSUPPORTED as u32);
            };
            let call: extern "C" fn(*mut c_void) -> i32 = unsafe { std::mem::transmute(symbol) };
            Ret::U32(without_gil(move || call(host_muxer as *mut c_void)) as u32)
        }),
        "AMediaMuxer_setLocation" => handler!(|uc, args| {
            let (handle, latitude, longitude) = (args.u32(), args.f32(), args.f32());
            let Some(host_muxer) = lookup(handle) else {
                return Ret::U32(AMEDIA_ERROR_INVALID_OBJECT as u32);
            };
            let Some(symbol) = resolve_symbol("AMediaMuxer_setLocation") else {
                return Ret::U32(AMEDIA_ERROR_UNSUPPORTED as u32);
            };
            let call: extern "C" fn(*mut c_void, f32, f32) -> i32 = unsafe { std::mem::transmute(symbol) };
            Ret::U32(call(host_muxer as *mut c_void, latitude, longitude) as u32)
        }),
        "AMediaMuxer_setOrientationHint" => handler!(|uc, args| {
            let (handle, degrees) = (args.u32(), args.i32());
            let Some(host_muxer) = lookup(handle) else {
                return Ret::U32(AMEDIA_ERROR_INVALID_OBJECT as u32);
            };
            let Some(symbol) = resolve_symbol("AMediaMuxer_setOrientationHint") else {
                return Ret::U32(AMEDIA_ERROR_UNSUPPORTED as u32);
            };
            let call: extern "C" fn(*mut c_void, i32) -> i32 = unsafe { std::mem::transmute(symbol) };
            Ret::U32(call(host_muxer as *mut c_void, degrees) as u32)
        }),
        "AMediaMuxer_addTrack" => handler!(|uc, args| {
            let (handle, format_handle) = (args.u32(), args.u32());
            let Some(host_muxer) = lookup(handle) else {
                return Ret::U32(AMEDIA_ERROR_INVALID_OBJECT as u32);
            };
            let Some(host_format) = format::lookup(format_handle) else {
                return Ret::U32(AMEDIA_ERROR_INVALID_PARAMETER as u32);
            };
            let Some(symbol) = resolve_symbol("AMediaMuxer_addTrack") else {
                return Ret::U32(AMEDIA_ERROR_UNSUPPORTED as u32);
            };
            let format_address = host_format as usize;
            let call: extern "C" fn(*mut c_void, *const c_void) -> isize = unsafe { std::mem::transmute(symbol) };
            let track = without_gil(move || call(host_muxer as *mut c_void, format_address as *const c_void));
            Ret::U32(track as i32 as u32)
        }),
        "AMediaMuxer_start" | "AMediaMuxer_stop" => handler!(|uc, args| {
            let Some(host_muxer) = lookup(args.u32()) else {
                return Ret::U32(AMEDIA_ERROR_INVALID_OBJECT as u32);
            };
            let Some(symbol) = resolve_symbol(uc.get_data().current_call) else {
                return Ret::U32(AMEDIA_ERROR_UNSUPPORTED as u32);
            };
            let call: extern "C" fn(*mut c_void) -> i32 = unsafe { std::mem::transmute(symbol) };
            Ret::U32(without_gil(move || call(host_muxer as *mut c_void)) as u32)
        }),
        "AMediaMuxer_writeSampleData" => handler!(|uc, args| {
            let (handle, track_index, data_address, info_address) =
                (args.u32(), args.u32() as usize, args.u32(), args.u32());
            Ret::U32(write_sample_data(handle, track_index, data_address, info_address) as u32)
        }),
        _ => None,
    }
}

fn write_sample_data(handle: u32, track_index: usize, data_address: u32, info_address: u32) -> i32 {
    let Some(host_muxer) = lookup(handle) else {
        return AMEDIA_ERROR_INVALID_OBJECT;
    };
    let Some(info) = read_buffer_info(info_address) else {
        return AMEDIA_ERROR_INVALID_PARAMETER;
    };
    if info.offset < 0 || info.size < 0 {
        return AMEDIA_ERROR_INVALID_PARAMETER;
    }
    let Some(span) = (info.offset as u64).checked_add(info.size as u64) else {
        return AMEDIA_ERROR_INVALID_PARAMETER;
    };
    if span > 0 && !mapped_range(data_address, span) {
        return AMEDIA_ERROR_INVALID_PARAMETER;
    }
    let Some(symbol) = resolve_symbol("AMediaMuxer_writeSampleData") else {
        return AMEDIA_ERROR_UNSUPPORTED;
    };
    let host_data = mem().host_or_null(data_address) as usize;
    type WriteCall = extern "C" fn(*mut c_void, usize, *const u8, *const MediaCodecBufferInfo) -> i32;
    let call: WriteCall = unsafe { std::mem::transmute(symbol) };
    without_gil(move || call(host_muxer as *mut c_void, track_index, host_data as *const u8, &info))
}
