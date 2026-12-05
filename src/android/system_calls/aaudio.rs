//! `libaaudio.so` low-latency audio dispatch for 32-bit Android games (Android API 26–28).
//!
//! Used by `super::handler_for` and `super::phone_handles`. Uses `super::aaudio_host` for lazy
//! `libaaudio.so` loading, 32-bit handle tables, and audio-thread callback trampolines.
//!
//! Covers all 54 Android API 28 `AAudio*` functions, releasing the guest lock around blocking
//! stream calls and validating guest output pointers before host writes.
//!
//! Main parts, in order: `NAMES` export list, Android `handler` dispatch, and PC stub.

#[cfg(not(target_os = "android"))]
use crate::engine::runtime::Handler;

/// All 54 Android API 28 `libaaudio.so` functions handled on the phone build.
pub const NAMES: &[&str] = &[
    "AAudio_convertResultToText",
    "AAudio_convertStreamStateToText",
    "AAudio_createStreamBuilder",
    "AAudio_getMMapPolicy",
    "AAudio_setMMapPolicy",
    "AAudioStreamBuilder_delete",
    "AAudioStreamBuilder_openStream",
    "AAudioStreamBuilder_setBufferCapacityInFrames",
    "AAudioStreamBuilder_setChannelCount",
    "AAudioStreamBuilder_setContentType",
    "AAudioStreamBuilder_setDataCallback",
    "AAudioStreamBuilder_setDeviceId",
    "AAudioStreamBuilder_setDirection",
    "AAudioStreamBuilder_setErrorCallback",
    "AAudioStreamBuilder_setFormat",
    "AAudioStreamBuilder_setFramesPerDataCallback",
    "AAudioStreamBuilder_setInputPreset",
    "AAudioStreamBuilder_setPerformanceMode",
    "AAudioStreamBuilder_setSampleRate",
    "AAudioStreamBuilder_setSamplesPerFrame",
    "AAudioStreamBuilder_setSessionId",
    "AAudioStreamBuilder_setSharingMode",
    "AAudioStreamBuilder_setUsage",
    "AAudioStream_close",
    "AAudioStream_getBufferCapacityInFrames",
    "AAudioStream_getBufferSizeInFrames",
    "AAudioStream_getChannelCount",
    "AAudioStream_getContentType",
    "AAudioStream_getDeviceId",
    "AAudioStream_getDirection",
    "AAudioStream_getFormat",
    "AAudioStream_getFramesPerBurst",
    "AAudioStream_getFramesPerDataCallback",
    "AAudioStream_getFramesRead",
    "AAudioStream_getFramesWritten",
    "AAudioStream_getInputPreset",
    "AAudioStream_getPerformanceMode",
    "AAudioStream_getSampleRate",
    "AAudioStream_getSamplesPerFrame",
    "AAudioStream_getSessionId",
    "AAudioStream_getSharingMode",
    "AAudioStream_getState",
    "AAudioStream_getTimestamp",
    "AAudioStream_getUsage",
    "AAudioStream_getXRunCount",
    "AAudioStream_isMMapUsed",
    "AAudioStream_read",
    "AAudioStream_requestFlush",
    "AAudioStream_requestPause",
    "AAudioStream_requestStart",
    "AAudioStream_requestStop",
    "AAudioStream_setBufferSizeInFrames",
    "AAudioStream_waitForStateChange",
    "AAudioStream_write",
];

#[cfg(target_os = "android")]
mod dispatch {
    use std::ffi::{c_char, c_void};
    use std::sync::{Arc, Mutex};

    use super::super::aaudio_host::{
        builders, close_stream, delete_builder, lookup_builder, lookup_stream, next_handle, open_stream,
        query_stream_i32, resolve_symbol, stream_transfer, BuilderEntry, AAUDIO_ERROR_INVALID_HANDLE,
        AAUDIO_ERROR_NULL, AAUDIO_ERROR_UNIMPLEMENTED, AAUDIO_OK, AAUDIO_STREAM_STATE_UNKNOWN,
    };
    use crate::engine::memory::layout;
    use crate::engine::runtime::{mem, shared, without_gil, ArgSource, Handler, Ret};
    use crate::handler;

    /// Dispatches all 54 Android API 28 `libaaudio.so` functions.
    pub fn handler(name: &str) -> Option<Handler> {
        match name {
            "AAudio_convertResultToText" | "AAudio_convertStreamStateToText" => handler!(|uc, args| {
                let code = args.i32();
                let call_name = uc.get_data().current_call;
                let text = resolve_symbol(call_name)
                    .map(|symbol| {
                        let call: extern "C" fn(i32) -> *const c_char = unsafe { std::mem::transmute(symbol) };
                        let pointer = call(code);
                        if pointer.is_null() {
                            String::new()
                        } else {
                            unsafe { std::ffi::CStr::from_ptr(pointer) }
                                .to_string_lossy()
                                .into_owned()
                        }
                    })
                    .unwrap_or_else(|| format!("AAUDIO_{code}"));
                Ret::U32(shared().cached_cstr(format!("{call_name}:{code}"), &text))
            }),
            "AAudio_getMMapPolicy" => handler!(|uc, args| {
                let Some(symbol) = resolve_symbol("AAudio_getMMapPolicy") else {
                    return Ret::U32(0);
                };
                let call: extern "C" fn() -> i32 = unsafe { std::mem::transmute(symbol) };
                Ret::U32(call() as u32)
            }),
            "AAudio_setMMapPolicy" => handler!(|uc, args| {
                let policy = args.i32();
                let Some(symbol) = resolve_symbol("AAudio_setMMapPolicy") else {
                    return Ret::U32(AAUDIO_ERROR_UNIMPLEMENTED as u32);
                };
                let call: extern "C" fn(i32) -> i32 = unsafe { std::mem::transmute(symbol) };
                Ret::U32(call(policy) as u32)
            }),
            "AAudio_createStreamBuilder" => handler!(|uc, args| {
                let out_address = args.u32();
                if out_address == 0 || !layout().mapped(out_address, u64::from(out_address) + 4) {
                    return Ret::U32(AAUDIO_ERROR_NULL as u32);
                }
                let Some(symbol) = resolve_symbol("AAudio_createStreamBuilder") else {
                    return Ret::U32(AAUDIO_ERROR_UNIMPLEMENTED as u32);
                };
                let call: extern "C" fn(*mut *mut c_void) -> i32 = unsafe { std::mem::transmute(symbol) };
                let mut host_builder: *mut c_void = std::ptr::null_mut();
                let status = call(&mut host_builder);
                if status == AAUDIO_OK && !host_builder.is_null() {
                    let handle = next_handle();
                    builders().lock().unwrap_or_else(|poison| poison.into_inner()).insert(
                        handle,
                        BuilderEntry {
                            host: host_builder as usize,
                            operation_lock: Arc::new(Mutex::new(())),
                            data_callback: 0,
                            data_user_data: 0,
                            error_callback: 0,
                            error_user_data: 0,
                        },
                    );
                    mem().write_u32(out_address, handle);
                }
                Ret::U32(status as u32)
            }),
            "AAudioStreamBuilder_delete" => handler!(|uc, args| Ret::U32(delete_builder(args.u32()) as u32)),
            "AAudioStreamBuilder_setDeviceId"
            | "AAudioStreamBuilder_setSampleRate"
            | "AAudioStreamBuilder_setChannelCount"
            | "AAudioStreamBuilder_setSamplesPerFrame"
            | "AAudioStreamBuilder_setFormat"
            | "AAudioStreamBuilder_setSharingMode"
            | "AAudioStreamBuilder_setDirection"
            | "AAudioStreamBuilder_setBufferCapacityInFrames"
            | "AAudioStreamBuilder_setPerformanceMode"
            | "AAudioStreamBuilder_setUsage"
            | "AAudioStreamBuilder_setContentType"
            | "AAudioStreamBuilder_setInputPreset"
            | "AAudioStreamBuilder_setSessionId"
            | "AAudioStreamBuilder_setFramesPerDataCallback" => handler!(|uc, args| {
                let (handle, value) = (args.u32(), args.i32());
                if let (Some((host_builder, operation_lock)), Some(symbol)) =
                    (lookup_builder(handle), resolve_symbol(uc.get_data().current_call))
                {
                    let call: extern "C" fn(*mut c_void, i32) = unsafe { std::mem::transmute(symbol) };
                    without_gil(move || {
                        let _serial = operation_lock.lock().unwrap_or_else(|poison| poison.into_inner());
                        call(host_builder as *mut c_void, value);
                    });
                }
                Ret::Void
            }),
            "AAudioStreamBuilder_setDataCallback" => handler!(|uc, args| {
                let (handle, callback, user_data) = (args.u32(), args.u32(), args.u32());
                if let Some(entry) = builders()
                    .lock()
                    .unwrap_or_else(|poison| poison.into_inner())
                    .get_mut(&handle)
                {
                    entry.data_callback = callback;
                    entry.data_user_data = user_data;
                }
                Ret::Void
            }),
            "AAudioStreamBuilder_setErrorCallback" => handler!(|uc, args| {
                let (handle, callback, user_data) = (args.u32(), args.u32(), args.u32());
                if let Some(entry) = builders()
                    .lock()
                    .unwrap_or_else(|poison| poison.into_inner())
                    .get_mut(&handle)
                {
                    entry.error_callback = callback;
                    entry.error_user_data = user_data;
                }
                Ret::Void
            }),
            "AAudioStreamBuilder_openStream" => handler!(|uc, args| {
                let (builder_handle, stream_out) = (args.u32(), args.u32());
                Ret::U32(open_stream(builder_handle, stream_out) as u32)
            }),
            "AAudioStream_close" => handler!(|uc, args| Ret::U32(close_stream(args.u32()) as u32)),
            "AAudioStream_requestStart"
            | "AAudioStream_requestPause"
            | "AAudioStream_requestFlush"
            | "AAudioStream_requestStop" => handler!(|uc, args| {
                let handle = args.u32();
                let Some((host_stream, _)) = lookup_stream(handle) else {
                    return Ret::U32(AAUDIO_ERROR_INVALID_HANDLE as u32);
                };
                let Some(symbol) = resolve_symbol(uc.get_data().current_call) else {
                    return Ret::U32(AAUDIO_ERROR_UNIMPLEMENTED as u32);
                };
                let call: extern "C" fn(*mut c_void) -> i32 = unsafe { std::mem::transmute(symbol) };
                Ret::U32(without_gil(move || call(host_stream as *mut c_void)) as u32)
            }),
            "AAudioStream_waitForStateChange" => handler!(|uc, args| {
                let (handle, input_state, next_state_out, timeout_nanos) =
                    (args.u32(), args.i32(), args.u32(), args.i64());
                let Some((host_stream, _)) = lookup_stream(handle) else {
                    return Ret::U32(AAUDIO_ERROR_INVALID_HANDLE as u32);
                };
                if next_state_out != 0 && !layout().mapped(next_state_out, u64::from(next_state_out) + 4) {
                    return Ret::U32(AAUDIO_ERROR_NULL as u32);
                }
                let Some(symbol) = resolve_symbol("AAudioStream_waitForStateChange") else {
                    return Ret::U32(AAUDIO_ERROR_UNIMPLEMENTED as u32);
                };
                let call: extern "C" fn(*mut c_void, i32, *mut i32, i64) -> i32 =
                    unsafe { std::mem::transmute(symbol) };
                let mut next_state = input_state;
                let has_out = next_state_out != 0;
                let (status, updated) = without_gil(move || {
                    let pointer = if has_out {
                        &mut next_state as *mut i32
                    } else {
                        std::ptr::null_mut()
                    };
                    let code = call(host_stream as *mut c_void, input_state, pointer, timeout_nanos);
                    (code, next_state)
                });
                if has_out {
                    mem().write_u32(next_state_out, updated as u32);
                }
                Ret::U32(status as u32)
            }),
            "AAudioStream_read" | "AAudioStream_write" => handler!(|uc, args| {
                let (handle, buffer, frame_count, timeout_nanos) = (args.u32(), args.u32(), args.i32(), args.i64());
                let is_write = uc.get_data().current_call == "AAudioStream_write";
                Ret::U32(stream_transfer(handle, buffer, frame_count, timeout_nanos, is_write) as u32)
            }),
            "AAudioStream_setBufferSizeInFrames" => handler!(|uc, args| {
                let (handle, frames) = (args.u32(), args.i32());
                let Some((host_stream, _)) = lookup_stream(handle) else {
                    return Ret::U32(AAUDIO_ERROR_INVALID_HANDLE as u32);
                };
                let Some(symbol) = resolve_symbol("AAudioStream_setBufferSizeInFrames") else {
                    return Ret::U32(AAUDIO_ERROR_UNIMPLEMENTED as u32);
                };
                let call: extern "C" fn(*mut c_void, i32) -> i32 = unsafe { std::mem::transmute(symbol) };
                Ret::U32(without_gil(move || call(host_stream as *mut c_void, frames)) as u32)
            }),
            "AAudioStream_getTimestamp" => handler!(|uc, args| {
                let (handle, clock_id, frame_out, time_out) = (args.u32(), args.i32(), args.u32(), args.u32());
                let Some((host_stream, _)) = lookup_stream(handle) else {
                    return Ret::U32(AAUDIO_ERROR_INVALID_HANDLE as u32);
                };
                if frame_out == 0
                    || time_out == 0
                    || !layout().mapped(frame_out, u64::from(frame_out) + 8)
                    || !layout().mapped(time_out, u64::from(time_out) + 8)
                {
                    return Ret::U32(AAUDIO_ERROR_NULL as u32);
                }
                let Some(symbol) = resolve_symbol("AAudioStream_getTimestamp") else {
                    return Ret::U32(AAUDIO_ERROR_UNIMPLEMENTED as u32);
                };
                let call: extern "C" fn(*mut c_void, libc::clockid_t, *mut i64, *mut i64) -> i32 =
                    unsafe { std::mem::transmute(symbol) };
                let (mut frame_position, mut time_nanos) = (0i64, 0i64);
                let status = call(
                    host_stream as *mut c_void,
                    clock_id as libc::clockid_t,
                    &mut frame_position,
                    &mut time_nanos,
                );
                if status == AAUDIO_OK {
                    mem().write_u64(frame_out, frame_position as u64);
                    mem().write_u64(time_out, time_nanos as u64);
                }
                Ret::U32(status as u32)
            }),
            "AAudioStream_getState" => handler!(|uc, args| {
                let handle = args.u32();
                let Some((host_stream, _)) = lookup_stream(handle) else {
                    return Ret::U32(AAUDIO_STREAM_STATE_UNKNOWN as u32);
                };
                let Some(symbol) = resolve_symbol("AAudioStream_getState") else {
                    return Ret::U32(AAUDIO_STREAM_STATE_UNKNOWN as u32);
                };
                let call: extern "C" fn(*mut c_void) -> i32 = unsafe { std::mem::transmute(symbol) };
                Ret::U32(call(host_stream as *mut c_void) as u32)
            }),
            "AAudioStream_getBufferSizeInFrames"
            | "AAudioStream_getFramesPerBurst"
            | "AAudioStream_getBufferCapacityInFrames"
            | "AAudioStream_getFramesPerDataCallback"
            | "AAudioStream_getXRunCount"
            | "AAudioStream_getSampleRate"
            | "AAudioStream_getChannelCount"
            | "AAudioStream_getSamplesPerFrame"
            | "AAudioStream_getDeviceId"
            | "AAudioStream_getFormat"
            | "AAudioStream_getSharingMode"
            | "AAudioStream_getPerformanceMode"
            | "AAudioStream_getDirection"
            | "AAudioStream_getSessionId"
            | "AAudioStream_getUsage"
            | "AAudioStream_getContentType"
            | "AAudioStream_getInputPreset" => handler!(|uc, args| {
                let handle = args.u32();
                let Some((host_stream, _)) = lookup_stream(handle) else {
                    return Ret::U32(AAUDIO_ERROR_INVALID_HANDLE as u32);
                };
                Ret::U32(query_stream_i32(host_stream, uc.get_data().current_call) as u32)
            }),
            "AAudioStream_getFramesWritten" | "AAudioStream_getFramesRead" => handler!(|uc, args| {
                let handle = args.u32();
                let Some((host_stream, _)) = lookup_stream(handle) else {
                    return Ret::U64(i64::from(AAUDIO_ERROR_INVALID_HANDLE) as u64);
                };
                let Some(symbol) = resolve_symbol(uc.get_data().current_call) else {
                    return Ret::U64(i64::from(AAUDIO_ERROR_UNIMPLEMENTED) as u64);
                };
                let call: extern "C" fn(*mut c_void) -> i64 = unsafe { std::mem::transmute(symbol) };
                Ret::U64(call(host_stream as *mut c_void) as u64)
            }),
            "AAudioStream_isMMapUsed" => handler!(|uc, args| {
                let handle = args.u32();
                let Some((host_stream, _)) = lookup_stream(handle) else {
                    return Ret::U32(0);
                };
                let Some(symbol) = resolve_symbol("AAudioStream_isMMapUsed") else {
                    return Ret::U32(0);
                };
                let call: extern "C" fn(*mut c_void) -> bool = unsafe { std::mem::transmute(symbol) };
                Ret::U32(call(host_stream as *mut c_void) as u32)
            }),
            _ => None,
        }
    }
}

#[cfg(target_os = "android")]
pub use dispatch::handler;

#[cfg(not(target_os = "android"))]
pub fn handler(_name: &str) -> Option<Handler> {
    None
}
