//! Host `libaaudio.so` loader, handle tables, and audio-thread callback trampolines.
//!
//! Used by `super::aaudio` on Android builds to lazily load `libaaudio.so`, manage 32-bit guest
//! builder/stream handles, mirror host callback audio buffers into guest memory, and run blocking
//! open/close/I/O operations without holding the guest lock. Uses `crate::engine::{log, memory, runtime}`.
//!
//! Main parts, in order: AAudio ABI constants, builder/stream state tables, lazy `dlopen`/`dlsym`
//! helpers, audio/error callback trampolines, and `open_stream`/`close_stream`/`stream_transfer`.

#[cfg(target_os = "android")]
mod implementation {
    use std::collections::HashMap;
    use std::ffi::{c_void, CString};
    use std::sync::atomic::{AtomicI32, AtomicU32, Ordering};
    use std::sync::{Arc, Mutex, OnceLock};

    use crate::engine::log;
    use crate::engine::memory::layout;
    use crate::engine::runtime::{self, heap, mem, without_gil};

    pub(crate) const AAUDIO_OK: i32 = 0;
    pub(crate) const AAUDIO_STREAM_STATE_UNKNOWN: i32 = 1;
    const AAUDIO_DIRECTION_OUTPUT: i32 = 0;
    const AAUDIO_DIRECTION_INPUT: i32 = 1;
    const AAUDIO_FORMAT_PCM_I16: i32 = 1;
    const AAUDIO_FORMAT_PCM_FLOAT: i32 = 2;
    const AAUDIO_FORMAT_PCM_I24_PACKED: i32 = 3;
    const AAUDIO_FORMAT_PCM_I32: i32 = 4;
    const AAUDIO_FORMAT_IEC61937: i32 = 5;
    const AAUDIO_ERROR_ILLEGAL_ARGUMENT: i32 = -898;
    pub(crate) const AAUDIO_ERROR_INVALID_HANDLE: i32 = -892;
    pub(crate) const AAUDIO_ERROR_UNIMPLEMENTED: i32 = -890;
    pub(crate) const AAUDIO_ERROR_NULL: i32 = -886;
    const AAUDIO_ERROR_INVALID_FORMAT: i32 = -883;
    const AAUDIO_CALLBACK_RESULT_STOP: i32 = 1;
    const MAX_PREALLOC_MIRROR_BYTES: u32 = 1024 * 1024;

    pub(crate) struct BuilderEntry {
        pub(crate) host: usize,
        pub(crate) operation_lock: Arc<Mutex<()>>,
        pub(crate) data_callback: u32,
        pub(crate) data_user_data: u32,
        pub(crate) error_callback: u32,
        pub(crate) error_user_data: u32,
    }

    struct StreamCallbackContext {
        guest_stream: u32,
        data_callback: u32,
        data_user_data: u32,
        error_callback: u32,
        error_user_data: u32,
        frame_bytes: AtomicU32,
        direction: AtomicI32,
        guest_mirror: Mutex<(u32, u32)>,
    }

    struct StreamEntry {
        host: usize,
        frame_bytes: Option<u32>,
        callback_context: Option<Arc<StreamCallbackContext>>,
    }

    static NEXT_HANDLE: AtomicU32 = AtomicU32::new(1);

    pub(crate) fn next_handle() -> u32 {
        NEXT_HANDLE.fetch_add(1, Ordering::Relaxed)
    }

    pub(crate) fn builders() -> &'static Mutex<HashMap<u32, BuilderEntry>> {
        static MAP: OnceLock<Mutex<HashMap<u32, BuilderEntry>>> = OnceLock::new();
        MAP.get_or_init(|| Mutex::new(HashMap::new()))
    }

    fn streams() -> &'static Mutex<HashMap<u32, StreamEntry>> {
        static MAP: OnceLock<Mutex<HashMap<u32, StreamEntry>>> = OnceLock::new();
        MAP.get_or_init(|| Mutex::new(HashMap::new()))
    }

    fn library_handle() -> usize {
        static LIBRARY: OnceLock<usize> = OnceLock::new();
        *LIBRARY.get_or_init(|| unsafe { libc::dlopen(c"libaaudio.so".as_ptr(), libc::RTLD_NOW) as usize })
    }

    pub(crate) fn resolve_symbol(name: &str) -> Option<usize> {
        let handle = library_handle();
        if handle == 0 {
            return None;
        }
        let symbol = CString::new(name).ok()?;
        let address = unsafe { libc::dlsym(handle as *mut c_void, symbol.as_ptr()) as usize };
        (address != 0).then_some(address)
    }

    fn bytes_per_sample(format: i32) -> Option<u32> {
        match format {
            AAUDIO_FORMAT_PCM_I16 | AAUDIO_FORMAT_IEC61937 => Some(2),
            AAUDIO_FORMAT_PCM_I24_PACKED => Some(3),
            AAUDIO_FORMAT_PCM_FLOAT | AAUDIO_FORMAT_PCM_I32 => Some(4),
            _ => None,
        }
    }

    pub(crate) fn query_stream_i32(host_stream: usize, symbol_name: &str) -> i32 {
        let Some(function) = resolve_symbol(symbol_name) else {
            return AAUDIO_ERROR_UNIMPLEMENTED;
        };
        let call: extern "C" fn(*mut c_void) -> i32 = unsafe { std::mem::transmute(function) };
        call(host_stream as *mut c_void)
    }

    fn compute_frame_bytes(host_stream: usize) -> Option<u32> {
        let channels = query_stream_i32(host_stream, "AAudioStream_getChannelCount");
        if channels <= 0 {
            return None;
        }
        let format = query_stream_i32(host_stream, "AAudioStream_getFormat");
        let sample_bytes = bytes_per_sample(format)?;
        (channels as u32).checked_mul(sample_bytes)
    }

    fn ensure_callback_stream_published(guest_stream: u32, host_stream: *mut c_void) {
        if host_stream.is_null() {
            return;
        }
        let mut table = streams().lock().unwrap_or_else(|poison| poison.into_inner());
        table.entry(guest_stream).or_insert_with(|| StreamEntry {
            host: host_stream as usize,
            frame_bytes: compute_frame_bytes(host_stream as usize),
            callback_context: None,
        });
    }

    extern "C" fn data_callback_trampoline(
        host_stream: *mut c_void,
        user_data: *mut c_void,
        audio_data: *mut c_void,
        frame_count: i32,
    ) -> i32 {
        if user_data.is_null() || audio_data.is_null() || frame_count < 0 {
            return AAUDIO_CALLBACK_RESULT_STOP;
        }
        let context = unsafe { &*(user_data as *const StreamCallbackContext) };
        if context.data_callback == 0 {
            return AAUDIO_CALLBACK_RESULT_STOP;
        }
        ensure_callback_stream_published(context.guest_stream, host_stream);
        let mut frame_bytes = context.frame_bytes.load(Ordering::Acquire);
        if frame_bytes == 0 && !host_stream.is_null() {
            let Some(computed) = compute_frame_bytes(host_stream as usize) else {
                return AAUDIO_CALLBACK_RESULT_STOP;
            };
            frame_bytes = computed;
            context.frame_bytes.store(frame_bytes, Ordering::Release);
        }
        if frame_bytes == 0 {
            return AAUDIO_CALLBACK_RESULT_STOP;
        }
        let mut direction = context.direction.load(Ordering::Acquire);
        if direction < 0 && !host_stream.is_null() {
            direction = query_stream_i32(host_stream as usize, "AAudioStream_getDirection");
            context.direction.store(direction, Ordering::Release);
        }
        if direction != AAUDIO_DIRECTION_OUTPUT && direction != AAUDIO_DIRECTION_INPUT {
            return AAUDIO_CALLBACK_RESULT_STOP;
        }
        let Some(byte_count) = (frame_count as usize).checked_mul(frame_bytes as usize) else {
            return AAUDIO_CALLBACK_RESULT_STOP;
        };
        let Ok(needed_u32) = u32::try_from(byte_count.max(1)) else {
            return AAUDIO_CALLBACK_RESULT_STOP;
        };

        let _lock = runtime::hold_gil();
        let guest_buffer = {
            let mut mirror = context.guest_mirror.lock().unwrap_or_else(|poison| poison.into_inner());
            if mirror.0 == 0 || mirror.1 < needed_u32 {
                let grown = if mirror.0 == 0 {
                    heap().malloc(needed_u32)
                } else {
                    heap().realloc(mirror.0, needed_u32)
                };
                if grown == 0 {
                    return AAUDIO_CALLBACK_RESULT_STOP;
                }
                *mirror = (grown, needed_u32);
            }
            mirror.0
        };
        if byte_count > 0 {
            if direction == AAUDIO_DIRECTION_INPUT {
                unsafe {
                    std::ptr::copy_nonoverlapping(audio_data as *const u8, mem().host(guest_buffer), byte_count);
                }
            } else {
                unsafe {
                    std::ptr::write_bytes(mem().host(guest_buffer), 0, byte_count);
                }
            }
        }
        let uc = runtime::engine();
        let result = match runtime::call_guest(
            uc,
            context.data_callback,
            &[
                context.guest_stream,
                context.data_user_data,
                guest_buffer,
                frame_count as u32,
            ],
        ) {
            Ok(value) => value as i32,
            Err(error) => {
                log::line(&format!("[bridge] AAudio data callback failed: {error}"));
                AAUDIO_CALLBACK_RESULT_STOP
            }
        };
        if byte_count > 0 && direction == AAUDIO_DIRECTION_OUTPUT {
            unsafe {
                std::ptr::copy_nonoverlapping(mem().host(guest_buffer), audio_data as *mut u8, byte_count);
            }
        }
        result
    }

    extern "C" fn error_callback_trampoline(host_stream: *mut c_void, user_data: *mut c_void, error_code: i32) {
        if user_data.is_null() {
            return;
        }
        let context = unsafe { &*(user_data as *const StreamCallbackContext) };
        if context.error_callback == 0 {
            return;
        }
        ensure_callback_stream_published(context.guest_stream, host_stream);
        let _lock = runtime::hold_gil();
        let uc = runtime::engine();
        if let Err(error) = runtime::call_guest(
            uc,
            context.error_callback,
            &[context.guest_stream, context.error_user_data, error_code as u32],
        ) {
            log::line(&format!("[bridge] AAudio error callback failed: {error}"));
        }
    }

    fn set_host_builder_callbacks(host_builder: usize, data_context: *mut c_void, error_context: *mut c_void) {
        type SetData = extern "C" fn(*mut c_void, *const c_void, *mut c_void);
        type SetError = extern "C" fn(*mut c_void, *const c_void, *mut c_void);
        if let Some(symbol) = resolve_symbol("AAudioStreamBuilder_setDataCallback") {
            let call: SetData = unsafe { std::mem::transmute(symbol) };
            let trampoline = if data_context.is_null() {
                std::ptr::null()
            } else {
                data_callback_trampoline as *const () as *const c_void
            };
            call(host_builder as *mut c_void, trampoline, data_context);
        }
        if let Some(symbol) = resolve_symbol("AAudioStreamBuilder_setErrorCallback") {
            let call: SetError = unsafe { std::mem::transmute(symbol) };
            let trampoline = if error_context.is_null() {
                std::ptr::null()
            } else {
                error_callback_trampoline as *const () as *const c_void
            };
            call(host_builder as *mut c_void, trampoline, error_context);
        }
    }

    pub(crate) fn lookup_builder(handle: u32) -> Option<(usize, Arc<Mutex<()>>)> {
        builders()
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .get(&handle)
            .map(|entry| (entry.host, Arc::clone(&entry.operation_lock)))
    }

    pub(crate) fn lookup_stream(handle: u32) -> Option<(usize, Option<u32>)> {
        streams()
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .get(&handle)
            .map(|entry| (entry.host, entry.frame_bytes))
    }

    pub(crate) fn delete_builder(handle: u32) -> i32 {
        let removed = builders()
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .remove(&handle);
        let Some(entry) = removed else {
            return AAUDIO_ERROR_INVALID_HANDLE;
        };
        let Some(symbol) = resolve_symbol("AAudioStreamBuilder_delete") else {
            return AAUDIO_ERROR_UNIMPLEMENTED;
        };
        let call: extern "C" fn(*mut c_void) -> i32 = unsafe { std::mem::transmute(symbol) };
        let host_builder = entry.host;
        let operation_lock = entry.operation_lock;
        without_gil(move || {
            let _serial = operation_lock.lock().unwrap_or_else(|poison| poison.into_inner());
            call(host_builder as *mut c_void)
        })
    }

    pub(crate) fn open_stream(builder_handle: u32, stream_out: u32) -> i32 {
        if stream_out == 0 || !layout().mapped(stream_out, u64::from(stream_out) + 4) {
            return AAUDIO_ERROR_NULL;
        }
        let snapshot = {
            let guard = builders().lock().unwrap_or_else(|poison| poison.into_inner());
            guard.get(&builder_handle).map(|entry| {
                (
                    entry.host,
                    Arc::clone(&entry.operation_lock),
                    entry.data_callback,
                    entry.data_user_data,
                    entry.error_callback,
                    entry.error_user_data,
                )
            })
        };
        let Some((host_builder, operation_lock, data_callback, data_user_data, error_callback, error_user_data)) =
            snapshot
        else {
            return AAUDIO_ERROR_INVALID_HANDLE;
        };
        let Some(open_symbol) = resolve_symbol("AAudioStreamBuilder_openStream") else {
            return AAUDIO_ERROR_UNIMPLEMENTED;
        };
        let guest_stream_handle = next_handle();
        let context = (data_callback != 0 || error_callback != 0).then(|| {
            Arc::new(StreamCallbackContext {
                guest_stream: guest_stream_handle,
                data_callback,
                data_user_data,
                error_callback,
                error_user_data,
                frame_bytes: AtomicU32::new(0),
                direction: AtomicI32::new(-1),
                guest_mirror: Mutex::new((0, 0)),
            })
        });
        let raw_context = context
            .as_ref()
            .map_or(std::ptr::null_mut(), |arc| Arc::as_ptr(arc) as *mut c_void);
        let data_pointer = if data_callback != 0 {
            raw_context
        } else {
            std::ptr::null_mut()
        };
        let error_pointer = if error_callback != 0 {
            raw_context
        } else {
            std::ptr::null_mut()
        };
        let open_call: extern "C" fn(*mut c_void, *mut *mut c_void) -> i32 =
            unsafe { std::mem::transmute(open_symbol) };
        let (status, host_stream) = without_gil(move || {
            // Serialize builder callback swaps and openStream calls across threads.
            let _serial = operation_lock.lock().unwrap_or_else(|poison| poison.into_inner());
            set_host_builder_callbacks(host_builder, data_pointer, error_pointer);
            let mut created: *mut c_void = std::ptr::null_mut();
            let code = open_call(host_builder as *mut c_void, &mut created);
            set_host_builder_callbacks(host_builder, std::ptr::null_mut(), std::ptr::null_mut());
            (code, created as usize)
        });
        if status != AAUDIO_OK || host_stream == 0 {
            streams()
                .lock()
                .unwrap_or_else(|poison| poison.into_inner())
                .remove(&guest_stream_handle);
            if let Some(ref arc) = context {
                let mirror = arc.guest_mirror.lock().unwrap_or_else(|poison| poison.into_inner()).0;
                if mirror != 0 {
                    heap().free(mirror);
                }
            }
            return status;
        }
        let frame_bytes = compute_frame_bytes(host_stream);
        let direction = query_stream_i32(host_stream, "AAudioStream_getDirection");
        if let Some(ref arc) = context {
            if let Some(bytes) = frame_bytes {
                arc.frame_bytes.store(bytes, Ordering::Release);
                // Pre-allocate the callback mirror buffer off the real-time audio thread.
                let capacity_frames = query_stream_i32(host_stream, "AAudioStream_getBufferCapacityInFrames").max(0);
                let prealloc = (capacity_frames as u32)
                    .saturating_mul(bytes)
                    .min(MAX_PREALLOC_MIRROR_BYTES);
                if prealloc > 0 {
                    let mut mirror = arc.guest_mirror.lock().unwrap_or_else(|poison| poison.into_inner());
                    if mirror.0 == 0 {
                        let allocated = heap().malloc(prealloc);
                        if allocated != 0 {
                            *mirror = (allocated, prealloc);
                        }
                    }
                }
            }
            if direction == AAUDIO_DIRECTION_INPUT || direction == AAUDIO_DIRECTION_OUTPUT {
                arc.direction.store(direction, Ordering::Release);
            }
        }
        streams().lock().unwrap_or_else(|poison| poison.into_inner()).insert(
            guest_stream_handle,
            StreamEntry {
                host: host_stream,
                frame_bytes,
                callback_context: context,
            },
        );
        mem().write_u32(stream_out, guest_stream_handle);
        AAUDIO_OK
    }

    pub(crate) fn close_stream(handle: u32) -> i32 {
        let host_stream = match lookup_stream(handle) {
            Some((host, _)) => host,
            None => return AAUDIO_ERROR_INVALID_HANDLE,
        };
        let Some(symbol) = resolve_symbol("AAudioStream_close") else {
            return AAUDIO_ERROR_UNIMPLEMENTED;
        };
        let call: extern "C" fn(*mut c_void) -> i32 = unsafe { std::mem::transmute(symbol) };
        // Keep the stream entry and callback context alive until host close succeeds and drains callbacks.
        let status = without_gil(move || call(host_stream as *mut c_void));
        if status == AAUDIO_OK {
            let removed = streams()
                .lock()
                .unwrap_or_else(|poison| poison.into_inner())
                .remove(&handle);
            if let Some(entry) = removed {
                if let Some(context) = entry.callback_context {
                    let buffer = context
                        .guest_mirror
                        .lock()
                        .unwrap_or_else(|poison| poison.into_inner())
                        .0;
                    if buffer != 0 {
                        heap().free(buffer);
                    }
                }
            }
        }
        status
    }

    pub(crate) fn stream_transfer(handle: u32, buffer: u32, frame_count: i32, timeout_nanos: i64, write: bool) -> i32 {
        let Some((host_stream, frame_bytes)) = lookup_stream(handle) else {
            return AAUDIO_ERROR_INVALID_HANDLE;
        };
        if frame_count < 0 {
            return AAUDIO_ERROR_ILLEGAL_ARGUMENT;
        }
        let Some(frame_bytes) = frame_bytes else {
            return AAUDIO_ERROR_INVALID_FORMAT;
        };
        let Some(byte_count) = (frame_count as u64).checked_mul(u64::from(frame_bytes)) else {
            return AAUDIO_ERROR_ILLEGAL_ARGUMENT;
        };
        if buffer == 0 || (byte_count > 0 && !layout().mapped(buffer, u64::from(buffer) + byte_count)) {
            return AAUDIO_ERROR_NULL;
        }
        let symbol_name = if write {
            "AAudioStream_write"
        } else {
            "AAudioStream_read"
        };
        let Some(symbol) = resolve_symbol(symbol_name) else {
            return AAUDIO_ERROR_UNIMPLEMENTED;
        };
        let host_buffer = mem().host(buffer) as usize;
        let call: extern "C" fn(*mut c_void, *mut c_void, i32, i64) -> i32 = unsafe { std::mem::transmute(symbol) };
        without_gil(move || {
            call(
                host_stream as *mut c_void,
                host_buffer as *mut c_void,
                frame_count,
                timeout_nanos,
            )
        })
    }
}

#[cfg(target_os = "android")]
pub(super) use implementation::*;
