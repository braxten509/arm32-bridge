//! Android `AMediaCodec_setAsyncNotifyCallback` trampolines and callback lifetime management.
//!
//! Used by `super::codec` to register, replace, and unregister asynchronous MediaCodec event
//! callbacks on Android builds. Uses `super::{codec, format, host}` and `crate::engine::{log,
//! runtime}`.
//!
//! Converts ARM32 by-value `AMediaCodecOnAsyncNotifyCallback` structs (4 guest pointers) into
//! ARM64 `HostAsyncNotifyCallback` structs backed by `Arc<AsyncCallbackContext>`, serializing
//! host registration and `Arc` ownership updates under the codec's operation lock.
//!
//! Main parts, in order: `AsyncCallbackContext`, `HostAsyncNotifyCallback`, `set_async_callback`,
//! and the four `extern "C"` host-to-guest callback trampolines.

use std::ffi::{c_char, c_void};
use std::sync::atomic::Ordering;
use std::sync::Arc;

use super::codec::{lookup_codec_entry, record_output_info};
use super::format;
use super::host::{
    copy_host_text_to_guest, resolve_symbol, write_buffer_info, MediaCodecBufferInfo, AMEDIA_ERROR_INVALID_OBJECT,
    AMEDIA_ERROR_UNSUPPORTED, AMEDIA_OK,
};
use crate::engine::log;
use crate::engine::runtime::{self, heap, without_gil};

pub(super) struct AsyncCallbackContext {
    pub(super) guest_codec: u32,
    pub(super) user_data: u32,
    pub(super) on_input: u32,
    pub(super) on_output: u32,
    pub(super) on_format: u32,
    pub(super) on_error: u32,
}

#[repr(C)]
struct HostAsyncNotifyCallback {
    on_async_input_available: Option<extern "C" fn(*mut c_void, *mut c_void, i32)>,
    on_async_output_available: Option<extern "C" fn(*mut c_void, *mut c_void, i32, *mut MediaCodecBufferInfo)>,
    on_async_format_changed: Option<extern "C" fn(*mut c_void, *mut c_void, *mut c_void)>,
    on_async_error: Option<extern "C" fn(*mut c_void, *mut c_void, i32, i32, *const c_char)>,
}

/// Registers or clears asynchronous MediaCodec callbacks for `codec_handle`.
pub(super) fn set_async_callback(
    codec_handle: u32,
    on_input: u32,
    on_output: u32,
    on_format: u32,
    on_error: u32,
    user_data: u32,
) -> i32 {
    let Some(entry) = lookup_codec_entry(codec_handle) else {
        return AMEDIA_ERROR_INVALID_OBJECT;
    };
    let Some(symbol) = resolve_symbol("AMediaCodec_setAsyncNotifyCallback") else {
        return AMEDIA_ERROR_UNSUPPORTED;
    };
    let has_any = on_input != 0 || on_output != 0 || on_format != 0 || on_error != 0;
    let new_context = has_any.then(|| {
        Arc::new(AsyncCallbackContext {
            guest_codec: codec_handle,
            user_data,
            on_input,
            on_output,
            on_format,
            on_error,
        })
    });
    let host_callbacks = HostAsyncNotifyCallback {
        on_async_input_available: (on_input != 0).then_some(input_available_trampoline as _),
        on_async_output_available: (on_output != 0).then_some(output_available_trampoline as _),
        on_async_format_changed: (on_format != 0).then_some(format_changed_trampoline as _),
        on_async_error: (on_error != 0).then_some(error_trampoline as _),
    };
    let raw_user_address = new_context.as_ref().map_or(0usize, |arc| Arc::as_ptr(arc) as usize);
    let call: extern "C" fn(*mut c_void, HostAsyncNotifyCallback, *mut c_void) -> i32 =
        unsafe { std::mem::transmute(symbol) };
    // Serialize teardown checks, host setter, and Arc swap so active callbacks never lose ownership.
    without_gil(move || {
        let _serial = entry.operation_lock.lock().unwrap_or_else(|poison| poison.into_inner());
        if entry.closing.load(Ordering::Acquire) {
            return AMEDIA_ERROR_INVALID_OBJECT;
        }
        let status = call(
            entry.host as *mut c_void,
            host_callbacks,
            raw_user_address as *mut c_void,
        );
        if status == AMEDIA_OK {
            let mut slot = entry.async_context.lock().unwrap_or_else(|poison| poison.into_inner());
            let previous = std::mem::replace(&mut *slot, new_context);
            drop(slot);
            // Retain replaced contexts until codec deletion in case Android still had queued events.
            if let Some(old_context) = previous {
                entry
                    .retired_contexts
                    .lock()
                    .unwrap_or_else(|poison| poison.into_inner())
                    .push(old_context);
            }
        }
        status
    })
}

extern "C" fn input_available_trampoline(_host_codec: *mut c_void, raw_context: *mut c_void, index: i32) {
    if raw_context.is_null() {
        return;
    }
    let context = unsafe { &*(raw_context as *const AsyncCallbackContext) };
    if context.on_input == 0 {
        return;
    }
    let _lock = runtime::hold_gil();
    let uc = runtime::engine();
    if let Err(error) = runtime::call_guest(
        uc,
        context.on_input,
        &[context.guest_codec, context.user_data, index as u32],
    ) {
        log::line(&format!("[bridge] AMediaCodec onAsyncInputAvailable failed: {error}"));
    }
}

extern "C" fn output_available_trampoline(
    _host_codec: *mut c_void,
    raw_context: *mut c_void,
    index: i32,
    info_pointer: *mut MediaCodecBufferInfo,
) {
    if raw_context.is_null() {
        return;
    }
    let context = unsafe { &*(raw_context as *const AsyncCallbackContext) };
    if context.on_output == 0 {
        return;
    }
    let _lock = runtime::hold_gil();
    let guest_info = if info_pointer.is_null() {
        0
    } else {
        let info = unsafe { *info_pointer };
        if index >= 0 {
            record_output_info(context.guest_codec, index as usize, info.offset, info.size);
        }
        let allocated = heap().malloc(24);
        if allocated != 0 {
            write_buffer_info(allocated, &info);
        }
        allocated
    };
    let uc = runtime::engine();
    if let Err(error) = runtime::call_guest(
        uc,
        context.on_output,
        &[context.guest_codec, context.user_data, index as u32, guest_info],
    ) {
        log::line(&format!("[bridge] AMediaCodec onAsyncOutputAvailable failed: {error}"));
    }
    if guest_info != 0 {
        heap().free(guest_info);
    }
}

extern "C" fn format_changed_trampoline(_host_codec: *mut c_void, raw_context: *mut c_void, host_format: *mut c_void) {
    if raw_context.is_null() {
        return;
    }
    let context = unsafe { &*(raw_context as *const AsyncCallbackContext) };
    if context.on_format == 0 {
        return;
    }
    let _lock = runtime::hold_gil();
    // AOSP allocates an owned AMediaFormat for onAsyncFormatChanged; the guest deletes it.
    let guest_format = format::wrap(host_format);
    let uc = runtime::engine();
    if let Err(error) = runtime::call_guest(
        uc,
        context.on_format,
        &[context.guest_codec, context.user_data, guest_format],
    ) {
        log::line(&format!("[bridge] AMediaCodec onAsyncFormatChanged failed: {error}"));
    }
}

extern "C" fn error_trampoline(
    _host_codec: *mut c_void,
    raw_context: *mut c_void,
    status_code: i32,
    action_code: i32,
    detail: *const c_char,
) {
    if raw_context.is_null() {
        return;
    }
    let context = unsafe { &*(raw_context as *const AsyncCallbackContext) };
    if context.on_error == 0 {
        return;
    }
    let _lock = runtime::hold_gil();
    let guest_detail = copy_host_text_to_guest(detail);
    let uc = runtime::engine();
    if let Err(error) = runtime::call_guest(
        uc,
        context.on_error,
        &[
            context.guest_codec,
            context.user_data,
            status_code as u32,
            action_code as u32,
            guest_detail,
        ],
    ) {
        log::line(&format!("[bridge] AMediaCodec onAsyncError failed: {error}"));
    }
    if guest_detail != 0 {
        heap().free(guest_detail);
    }
}
