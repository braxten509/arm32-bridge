//! Android `AMediaCodec_*` bridge for 32-bit games (all 29 API 28 codec functions).
//!
//! Used by `super::handler`, `super::codec_async`, and `super::codec_buffers`. Uses
//! `super::{codec_async, codec_buffers, codec_crypto, format, host}`, `super::super::egl` (for
//! `ANativeWindow*` handles), and `crate::engine::runtime`.
//!
//! Owns the `CodecEntry` handle table with atomic single-delete teardown, dispatches all 29
//! `AMediaCodec_*` entry points, tracks per-delivery output buffer spans, and delegates buffer
//! mirroring and naming to `codec_buffers`.
//!
//! Main parts, in order: `BufferMirror`, `CodecBuffers`, and `CodecEntry` tables, cross-module
//! helpers, `handler` dispatch, and `delete_codec`/`configure_codec`.

use std::collections::{HashMap, HashSet};
use std::ffi::{c_char, c_void};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use super::super::egl;
use super::codec_async::{set_async_callback, AsyncCallbackContext};
use super::codec_buffers::{get_codec_buffer, get_codec_name, queue_input_buffer, queue_secure_input_buffer};
use super::codec_crypto::lookup_crypto;
use super::format;
use super::host::{
    mapped_range, next_handle, read_guest_text, resolve_symbol, write_buffer_info, MediaCodecBufferInfo,
    AMEDIA_ERROR_INVALID_OBJECT, AMEDIA_ERROR_INVALID_PARAMETER, AMEDIA_ERROR_UNSUPPORTED, AMEDIA_OK,
};
use crate::engine::runtime::{heap, mem, without_gil, ArgSource, Handler, Ret};
use crate::handler;

#[derive(Clone, Copy)]
pub(super) struct BufferMirror {
    pub(super) active_host: Option<(usize, usize)>,
    pub(super) guest_pointer: u32,
    pub(super) guest_capacity: u32,
}

#[derive(Default)]
pub(super) struct CodecBuffers {
    pub(super) input_buffers: HashMap<usize, BufferMirror>,
    pub(super) output_buffers: HashMap<usize, BufferMirror>,
    pub(super) last_output_info: HashMap<usize, (i32, i32)>,
    pub(super) allocated_names: HashSet<u32>,
}

impl CodecBuffers {
    fn invalidate_all_active(&mut self) {
        for mirror in self.input_buffers.values_mut() {
            mirror.active_host = None;
        }
        for mirror in self.output_buffers.values_mut() {
            mirror.active_host = None;
        }
        self.last_output_info.clear();
    }

    fn free_guest_resources(&mut self) {
        for mirror in self.input_buffers.values() {
            if mirror.guest_pointer != 0 {
                heap().free(mirror.guest_pointer);
            }
        }
        self.input_buffers.clear();
        for mirror in self.output_buffers.values() {
            if mirror.guest_pointer != 0 {
                heap().free(mirror.guest_pointer);
            }
        }
        self.output_buffers.clear();
        self.last_output_info.clear();
        for name_address in self.allocated_names.drain() {
            if name_address != 0 {
                heap().free(name_address);
            }
        }
    }
}

pub(super) struct CodecEntry {
    pub(super) host: usize,
    pub(super) closing: AtomicBool,
    pub(super) operation_lock: Mutex<()>,
    pub(super) buffers: Mutex<CodecBuffers>,
    pub(super) async_context: Mutex<Option<Arc<AsyncCallbackContext>>>,
    pub(super) retired_contexts: Mutex<Vec<Arc<AsyncCallbackContext>>>,
}

impl CodecEntry {
    fn new(host: usize) -> Self {
        Self {
            host,
            closing: AtomicBool::new(false),
            operation_lock: Mutex::new(()),
            buffers: Mutex::new(CodecBuffers::default()),
            async_context: Mutex::new(None),
            retired_contexts: Mutex::new(Vec::new()),
        }
    }
}

fn codecs() -> &'static Mutex<HashMap<u32, Arc<CodecEntry>>> {
    static TABLE: OnceLock<Mutex<HashMap<u32, Arc<CodecEntry>>>> = OnceLock::new();
    TABLE.get_or_init(|| Mutex::new(HashMap::new()))
}

pub(super) fn lookup_codec_entry(handle: u32) -> Option<Arc<CodecEntry>> {
    codecs()
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .get(&handle)
        .filter(|entry| !entry.closing.load(Ordering::Acquire))
        .map(Arc::clone)
}

pub(super) fn record_output_info(handle: u32, index: usize, offset: i32, size: i32) {
    if let Some(entry) = lookup_codec_entry(handle) {
        entry
            .buffers
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .last_output_info
            .insert(index, (offset, size));
    }
}

/// Dispatches all 29 Android API 28 `AMediaCodec_*` functions.
pub(super) fn handler(name: &str) -> Option<Handler> {
    match name {
        "AMediaCodec_createCodecByName" | "AMediaCodec_createDecoderByType" | "AMediaCodec_createEncoderByType" => {
            handler!(|uc, args| {
                let Some(text) = read_guest_text(args.u32()) else {
                    return Ret::U32(0);
                };
                let Some(symbol) = resolve_symbol(uc.get_data().current_call) else {
                    return Ret::U32(0);
                };
                let call: extern "C" fn(*const c_char) -> *mut c_void = unsafe { std::mem::transmute(symbol) };
                let created = without_gil(move || call(text.as_ptr()));
                if created.is_null() {
                    return Ret::U32(0);
                }
                let handle = next_handle();
                codecs()
                    .lock()
                    .unwrap_or_else(|poison| poison.into_inner())
                    .insert(handle, Arc::new(CodecEntry::new(created as usize)));
                Ret::U32(handle)
            })
        }
        "AMediaCodec_delete" => handler!(|uc, args| { Ret::U32(delete_codec(args.u32()) as u32) }),
        "AMediaCodec_configure" => handler!(|uc, args| {
            let (codec_handle, format_handle, surface_handle, crypto_handle, flags) =
                (args.u32(), args.u32(), args.u32(), args.u32(), args.u32());
            Ret::U32(configure_codec(codec_handle, format_handle, surface_handle, crypto_handle, flags) as u32)
        }),
        "AMediaCodec_start"
        | "AMediaCodec_stop"
        | "AMediaCodec_flush"
        | "AMediaCodec_signalEndOfInputStream"
        | "AMediaCodec_releaseCrypto" => handler!(|uc, args| {
            let handle = args.u32();
            let call_name = uc.get_data().current_call;
            let Some(entry) = lookup_codec_entry(handle) else {
                return Ret::U32(AMEDIA_ERROR_INVALID_OBJECT as u32);
            };
            let Some(symbol) = resolve_symbol(call_name) else {
                return Ret::U32(AMEDIA_ERROR_UNSUPPORTED as u32);
            };
            let resets_buffers = call_name == "AMediaCodec_flush" || call_name == "AMediaCodec_stop";
            if resets_buffers {
                entry
                    .buffers
                    .lock()
                    .unwrap_or_else(|poison| poison.into_inner())
                    .invalidate_all_active();
            }
            let host_codec = entry.host;
            let call: extern "C" fn(*mut c_void) -> i32 = unsafe { std::mem::transmute(symbol) };
            let status = without_gil(move || call(host_codec as *mut c_void));
            if status == AMEDIA_OK && resets_buffers {
                entry
                    .buffers
                    .lock()
                    .unwrap_or_else(|poison| poison.into_inner())
                    .invalidate_all_active();
            }
            Ret::U32(status as u32)
        }),
        "AMediaCodec_getInputBuffer" => handler!(|uc, args| {
            let (handle, index, out_size) = (args.u32(), args.u32() as usize, args.u32());
            Ret::U32(get_codec_buffer(handle, index, out_size, true))
        }),
        "AMediaCodec_getOutputBuffer" => handler!(|uc, args| {
            let (handle, index, out_size) = (args.u32(), args.u32() as usize, args.u32());
            Ret::U32(get_codec_buffer(handle, index, out_size, false))
        }),
        "AMediaCodec_dequeueInputBuffer" => handler!(|uc, args| {
            let (handle, timeout_us) = (args.u32(), args.i64());
            let Some(entry) = lookup_codec_entry(handle) else {
                return Ret::U32(AMEDIA_ERROR_INVALID_OBJECT as u32);
            };
            let Some(symbol) = resolve_symbol("AMediaCodec_dequeueInputBuffer") else {
                return Ret::U32(AMEDIA_ERROR_UNSUPPORTED as u32);
            };
            let host_codec = entry.host;
            let call: extern "C" fn(*mut c_void, i64) -> isize = unsafe { std::mem::transmute(symbol) };
            let index = without_gil(move || call(host_codec as *mut c_void, timeout_us));
            Ret::U32(index as i32 as u32)
        }),
        "AMediaCodec_queueInputBuffer" => handler!(|uc, args| {
            let (handle, index, offset, size, time_us, flags) = (
                args.u32(),
                args.u32() as usize,
                args.i32(),
                args.u32() as usize,
                args.u64(),
                args.u32(),
            );
            Ret::U32(queue_input_buffer(handle, index, offset, size, time_us, flags) as u32)
        }),
        "AMediaCodec_queueSecureInputBuffer" => handler!(|uc, args| {
            let (handle, index, offset, crypto_info_handle, time_us, flags) = (
                args.u32(),
                args.u32() as usize,
                args.i32(),
                args.u32(),
                args.u64(),
                args.u32(),
            );
            Ret::U32(queue_secure_input_buffer(handle, index, offset, crypto_info_handle, time_us, flags) as u32)
        }),
        "AMediaCodec_dequeueOutputBuffer" => handler!(|uc, args| {
            let (handle, info_address, timeout_us) = (args.u32(), args.u32(), args.i64());
            let Some(entry) = lookup_codec_entry(handle) else {
                return Ret::U32(AMEDIA_ERROR_INVALID_OBJECT as u32);
            };
            if !mapped_range(info_address, 24) {
                return Ret::U32(AMEDIA_ERROR_INVALID_PARAMETER as u32);
            }
            let Some(symbol) = resolve_symbol("AMediaCodec_dequeueOutputBuffer") else {
                return Ret::U32(AMEDIA_ERROR_UNSUPPORTED as u32);
            };
            let host_codec = entry.host;
            let call: extern "C" fn(*mut c_void, *mut MediaCodecBufferInfo, i64) -> isize =
                unsafe { std::mem::transmute(symbol) };
            let (index, info) = without_gil(move || {
                let mut info = MediaCodecBufferInfo::default();
                let index = call(host_codec as *mut c_void, &mut info, timeout_us);
                (index, info)
            });
            if index >= 0 {
                write_buffer_info(info_address, &info);
                entry
                    .buffers
                    .lock()
                    .unwrap_or_else(|poison| poison.into_inner())
                    .last_output_info
                    .insert(index as usize, (info.offset, info.size));
            }
            Ret::U32(index as i32 as u32)
        }),
        "AMediaCodec_getOutputFormat" | "AMediaCodec_getInputFormat" => handler!(|uc, args| {
            let Some(entry) = lookup_codec_entry(args.u32()) else {
                return Ret::U32(0);
            };
            let Some(symbol) = resolve_symbol(uc.get_data().current_call) else {
                return Ret::U32(0);
            };
            let host_codec = entry.host;
            let call: extern "C" fn(*mut c_void) -> *mut c_void = unsafe { std::mem::transmute(symbol) };
            let host_format = without_gil(move || call(host_codec as *mut c_void));
            Ret::U32(format::wrap(host_format))
        }),
        "AMediaCodec_getBufferFormat" => handler!(|uc, args| {
            let (handle, index) = (args.u32(), args.u32() as usize);
            let Some(entry) = lookup_codec_entry(handle) else {
                return Ret::U32(0);
            };
            let Some(symbol) = resolve_symbol("AMediaCodec_getBufferFormat") else {
                return Ret::U32(0);
            };
            let host_codec = entry.host;
            let call: extern "C" fn(*mut c_void, usize) -> *mut c_void = unsafe { std::mem::transmute(symbol) };
            let host_format = without_gil(move || call(host_codec as *mut c_void, index));
            Ret::U32(format::wrap(host_format))
        }),
        "AMediaCodec_releaseOutputBuffer" => handler!(|uc, args| {
            let (handle, index, render) = (args.u32(), args.u32() as usize, args.u32() != 0);
            Ret::U32(release_output_buffer(handle, index, Some(render), None) as u32)
        }),
        "AMediaCodec_releaseOutputBufferAtTime" => handler!(|uc, args| {
            let (handle, index, timestamp_ns) = (args.u32(), args.u32() as usize, args.i64());
            Ret::U32(release_output_buffer(handle, index, None, Some(timestamp_ns)) as u32)
        }),
        "AMediaCodec_setOutputSurface" | "AMediaCodec_setInputSurface" => handler!(|uc, args| {
            let (handle, surface_handle) = (args.u32(), args.u32());
            let Some(entry) = lookup_codec_entry(handle) else {
                return Ret::U32(AMEDIA_ERROR_INVALID_OBJECT as u32);
            };
            let host_surface = if surface_handle == 0 {
                std::ptr::null_mut()
            } else {
                let surface = egl::object_for(surface_handle);
                if surface.is_null() {
                    return Ret::U32(AMEDIA_ERROR_INVALID_PARAMETER as u32);
                }
                surface
            };
            let Some(symbol) = resolve_symbol(uc.get_data().current_call) else {
                return Ret::U32(AMEDIA_ERROR_UNSUPPORTED as u32);
            };
            let host_codec = entry.host;
            let surface_address = host_surface as usize;
            let call: extern "C" fn(*mut c_void, *mut c_void) -> i32 = unsafe { std::mem::transmute(symbol) };
            Ret::U32(without_gil(move || call(host_codec as *mut c_void, surface_address as *mut c_void)) as u32)
        }),
        "AMediaCodec_createInputSurface" => handler!(|uc, args| {
            let (handle, surface_out) = (args.u32(), args.u32());
            let Some(entry) = lookup_codec_entry(handle) else {
                return Ret::U32(AMEDIA_ERROR_INVALID_OBJECT as u32);
            };
            if !mapped_range(surface_out, 4) {
                return Ret::U32(AMEDIA_ERROR_INVALID_PARAMETER as u32);
            }
            let Some(symbol) = resolve_symbol("AMediaCodec_createInputSurface") else {
                return Ret::U32(AMEDIA_ERROR_UNSUPPORTED as u32);
            };
            let host_codec = entry.host;
            let call: extern "C" fn(*mut c_void, *mut *mut c_void) -> i32 = unsafe { std::mem::transmute(symbol) };
            let (status, host_surface) = without_gil(move || {
                let mut host_surface: *mut c_void = std::ptr::null_mut();
                let status = call(host_codec as *mut c_void, &mut host_surface);
                (status, host_surface as usize)
            });
            if status == AMEDIA_OK {
                mem().write_u32(surface_out, egl::handle_for(host_surface as *mut c_void));
            }
            Ret::U32(status as u32)
        }),
        "AMediaCodec_createPersistentInputSurface" => handler!(|uc, args| {
            let surface_out = args.u32();
            if !mapped_range(surface_out, 4) {
                return Ret::U32(AMEDIA_ERROR_INVALID_PARAMETER as u32);
            }
            let Some(symbol) = resolve_symbol("AMediaCodec_createPersistentInputSurface") else {
                return Ret::U32(AMEDIA_ERROR_UNSUPPORTED as u32);
            };
            let call: extern "C" fn(*mut *mut c_void) -> i32 = unsafe { std::mem::transmute(symbol) };
            let (status, host_surface) = without_gil(move || {
                let mut host_surface: *mut c_void = std::ptr::null_mut();
                let status = call(&mut host_surface);
                (status, host_surface as usize)
            });
            if status == AMEDIA_OK {
                mem().write_u32(surface_out, egl::handle_for(host_surface as *mut c_void));
            }
            Ret::U32(status as u32)
        }),
        "AMediaCodec_setParameters" => handler!(|uc, args| {
            let (handle, format_handle) = (args.u32(), args.u32());
            let Some(entry) = lookup_codec_entry(handle) else {
                return Ret::U32(AMEDIA_ERROR_INVALID_OBJECT as u32);
            };
            let host_format = if format_handle == 0 {
                std::ptr::null_mut()
            } else {
                match format::lookup(format_handle) {
                    Some(pointer) => pointer,
                    None => return Ret::U32(AMEDIA_ERROR_INVALID_PARAMETER as u32),
                }
            };
            let Some(symbol) = resolve_symbol("AMediaCodec_setParameters") else {
                return Ret::U32(AMEDIA_ERROR_UNSUPPORTED as u32);
            };
            let host_codec = entry.host;
            let format_address = host_format as usize;
            let call: extern "C" fn(*mut c_void, *const c_void) -> i32 = unsafe { std::mem::transmute(symbol) };
            Ret::U32(without_gil(move || call(host_codec as *mut c_void, format_address as *const c_void)) as u32)
        }),
        "AMediaCodec_getName" => handler!(|uc, args| {
            let (handle, out_name) = (args.u32(), args.u32());
            Ret::U32(get_codec_name(handle, out_name) as u32)
        }),
        "AMediaCodec_releaseName" => handler!(|uc, args| {
            let (handle, name_address) = (args.u32(), args.u32());
            if name_address != 0 {
                let owned = lookup_codec_entry(handle).is_some_and(|entry| {
                    entry
                        .buffers
                        .lock()
                        .unwrap_or_else(|poison| poison.into_inner())
                        .allocated_names
                        .remove(&name_address)
                });
                if owned {
                    heap().free(name_address);
                }
            }
            Ret::Void
        }),
        "AMediaCodec_setAsyncNotifyCallback" => handler!(|uc, args| {
            let (handle, on_input, on_output, on_format, on_error, user_data) =
                (args.u32(), args.u32(), args.u32(), args.u32(), args.u32(), args.u32());
            Ret::U32(set_async_callback(handle, on_input, on_output, on_format, on_error, user_data) as u32)
        }),
        _ => None,
    }
}

fn release_output_buffer(handle: u32, index: usize, render: Option<bool>, timestamp_ns: Option<i64>) -> i32 {
    let Some(entry) = lookup_codec_entry(handle) else {
        return AMEDIA_ERROR_INVALID_OBJECT;
    };
    let symbol_name = if timestamp_ns.is_some() {
        "AMediaCodec_releaseOutputBufferAtTime"
    } else {
        "AMediaCodec_releaseOutputBuffer"
    };
    let Some(symbol) = resolve_symbol(symbol_name) else {
        return AMEDIA_ERROR_UNSUPPORTED;
    };
    // Clear previous output metadata before release so an async callback delivering the same index is not erased.
    let previous_info = {
        let mut state = entry.buffers.lock().unwrap_or_else(|poison| poison.into_inner());
        if let Some(mirror) = state.output_buffers.get_mut(&index) {
            mirror.active_host = None;
        }
        state.last_output_info.remove(&index)
    };
    let host_codec = entry.host;
    let status = match (render, timestamp_ns) {
        (Some(should_render), None) => {
            let call: extern "C" fn(*mut c_void, usize, bool) -> i32 = unsafe { std::mem::transmute(symbol) };
            without_gil(move || call(host_codec as *mut c_void, index, should_render))
        }
        (None, Some(timestamp)) => {
            let call: extern "C" fn(*mut c_void, usize, i64) -> i32 = unsafe { std::mem::transmute(symbol) };
            without_gil(move || call(host_codec as *mut c_void, index, timestamp))
        }
        _ => AMEDIA_ERROR_INVALID_PARAMETER,
    };
    if status != AMEDIA_OK {
        if let Some(saved) = previous_info {
            let mut state = entry.buffers.lock().unwrap_or_else(|poison| poison.into_inner());
            state.last_output_info.entry(index).or_insert(saved);
        }
    }
    status
}

fn delete_codec(handle: u32) -> i32 {
    if handle == 0 {
        return AMEDIA_OK;
    }
    // Atomically remove the handle so no second delete or new call can race with teardown.
    let removed = codecs()
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .remove(&handle);
    let Some(entry) = removed else {
        return AMEDIA_ERROR_INVALID_OBJECT;
    };
    if entry.closing.swap(true, Ordering::AcqRel) {
        return AMEDIA_ERROR_INVALID_OBJECT;
    }
    let Some(symbol) = resolve_symbol("AMediaCodec_delete") else {
        return AMEDIA_ERROR_UNSUPPORTED;
    };
    let call: extern "C" fn(*mut c_void) -> i32 = unsafe { std::mem::transmute(symbol) };
    let entry_for_delete = Arc::clone(&entry);
    // Keep async callback contexts alive until host delete finishes joining the callback thread.
    let status = without_gil(move || {
        let _serial = entry_for_delete
            .operation_lock
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        call(entry_for_delete.host as *mut c_void)
    });
    entry
        .buffers
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .free_guest_resources();
    *entry.async_context.lock().unwrap_or_else(|poison| poison.into_inner()) = None;
    entry
        .retired_contexts
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .clear();
    status
}

fn configure_codec(codec_handle: u32, format_handle: u32, surface_handle: u32, crypto_handle: u32, flags: u32) -> i32 {
    let Some(entry) = lookup_codec_entry(codec_handle) else {
        return AMEDIA_ERROR_INVALID_OBJECT;
    };
    let host_format = if format_handle == 0 {
        0usize
    } else {
        match format::lookup(format_handle) {
            Some(pointer) => pointer as usize,
            None => return AMEDIA_ERROR_INVALID_PARAMETER,
        }
    };
    let host_surface = if surface_handle == 0 {
        0usize
    } else {
        let surface = egl::object_for(surface_handle);
        if surface.is_null() {
            return AMEDIA_ERROR_INVALID_PARAMETER;
        }
        surface as usize
    };
    let host_crypto = if crypto_handle == 0 {
        0usize
    } else {
        match lookup_crypto(crypto_handle) {
            Some(pointer) => pointer as usize,
            None => return AMEDIA_ERROR_INVALID_PARAMETER,
        }
    };
    let Some(symbol) = resolve_symbol("AMediaCodec_configure") else {
        return AMEDIA_ERROR_UNSUPPORTED;
    };
    let host_codec = entry.host;
    type ConfigureCall = extern "C" fn(*mut c_void, *const c_void, *mut c_void, *mut c_void, u32) -> i32;
    let call: ConfigureCall = unsafe { std::mem::transmute(symbol) };
    without_gil(move || {
        call(
            host_codec as *mut c_void,
            host_format as *const c_void,
            host_surface as *mut c_void,
            host_crypto as *mut c_void,
            flags,
        )
    })
}
