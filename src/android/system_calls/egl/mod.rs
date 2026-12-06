//! EGL host bridge and shared opaque handle table for 32-bit Android games.
//!
//! Used by `super::handler_for`, `super::phone_handles`, `super::activity` (handle table), and
//! `super::gles` (`current_context` and `object_for`). Uses `crate::android::performance_hint`,
//! `crate::engine::{log, runtime}`, sibling modules (`gles`, `threads`), `extensions`,
//! `window_sensors`, and `libEGL`.
//!
//! Displays, configs, surfaces, contexts, images, sync fences, windows, loopers, and sensors are
//! 64-bit host pointers mapped stably to 32-bit guest handles so equality checks keep working.
//! EGL extension calls live in `extensions`, and window/looper/sensor calls live in
//! `window_sensors`.
//!
//! Main parts, in order: submodules, `NAMES` export list, shared pixel-size helper, Android-only
//! `host` module (`libEGL` FFI, handle table, `egl_handler`, and `handler`), PC stubs, and tests.

mod extension_filter;
#[cfg(target_os = "android")]
mod extensions;
#[cfg(target_os = "android")]
mod window_frame_rate;
#[cfg(target_os = "android")]
mod window_sensors;

#[cfg(not(target_os = "android"))]
use std::ffi::c_void;

#[cfg(not(target_os = "android"))]
use crate::engine::runtime::Handler;

/// Functions handled here. Only the phone build has them; the PC tool's
/// `imports` report counts them as handled.
pub const NAMES: &[&str] = &[
    "eglGetDisplay",
    "eglInitialize",
    "eglTerminate",
    "eglBindAPI",
    "eglQueryAPI",
    "eglReleaseThread",
    "eglWaitClient",
    "eglWaitGL",
    "eglWaitNative",
    "eglGetConfigs",
    "eglChooseConfig",
    "eglGetConfigAttrib",
    "eglCreateWindowSurface",
    "eglCreatePbufferSurface",
    "eglCreatePixmapSurface",
    "eglCreatePbufferFromClientBuffer",
    "eglDestroySurface",
    "eglQuerySurface",
    "eglSurfaceAttrib",
    "eglBindTexImage",
    "eglReleaseTexImage",
    "eglCopyBuffers",
    "eglCreateContext",
    "eglDestroyContext",
    "eglQueryContext",
    "eglMakeCurrent",
    "eglGetCurrentContext",
    "eglGetCurrentSurface",
    "eglGetCurrentDisplay",
    "eglSwapBuffers",
    "eglSwapInterval",
    "eglQueryString",
    "eglGetError",
    "eglCreateImageKHR",
    "eglDestroyImageKHR",
    "eglLockSurfaceKHR",
    "eglUnlockSurfaceKHR",
    "eglCreateSyncKHR",
    "eglDestroySyncKHR",
    "eglClientWaitSyncKHR",
    "eglSignalSyncKHR",
    "eglWaitSyncKHR",
    "eglGetSyncAttribKHR",
    "eglGetSystemTimeFrequencyNV",
    "eglGetSystemTimeNV",
    "eglGetCompositorTimingSupportedANDROID",
    "eglGetCompositorTimingANDROID",
    "eglGetFrameTimestampSupportedANDROID",
    "eglGetFrameTimestampsANDROID",
    "eglGetNextFrameIdANDROID",
    "eglPresentationTimeANDROID",
    "eglCreateNativeClientBufferANDROID",
    "eglGetNativeClientBufferANDROID",
    "eglCreateStreamKHR",
    "eglDestroyStreamKHR",
    "eglStreamAttribKHR",
    "eglQueryStreamKHR",
    "eglQueryStreamu64KHR",
    "eglQueryStreamTimeKHR",
    "eglStreamConsumerGLTextureExternalKHR",
    "eglStreamConsumerAcquireKHR",
    "eglStreamConsumerReleaseKHR",
    "eglCreateStreamProducerSurfaceKHR",
    "eglGetStreamFileDescriptorKHR",
    "eglCreateStreamFromFileDescriptorKHR",
    "eglSetDamageRegionKHR",
    "eglSwapBuffersWithDamageKHR",
    "eglSwapBuffersWithDamageEXT",
    "ANativeWindow_fromSurface",
    "ANativeWindow_toSurface",
    "ANativeWindow_acquire",
    "ANativeWindow_release",
    "ANativeWindow_getWidth",
    "ANativeWindow_getHeight",
    "ANativeWindow_getFormat",
    "ANativeWindow_setBuffersGeometry",
    "ANativeWindow_setFrameRate",
    "ANativeWindow_setFrameRateWithChangeStrategy",
    "ANativeWindow_lock",
    "ANativeWindow_unlockAndPost",
    "ALooper_forThread",
    "ALooper_prepare",
    "ALooper_acquire",
    "ALooper_release",
    "ALooper_wake",
    "ALooper_pollAll",
    "ALooper_pollOnce",
    "ALooper_addFd",
    "ALooper_removeFd",
    "ASensorManager_getInstance",
    "ASensorManager_getInstanceForPackage",
    "ASensorManager_getSensorList",
    "ASensorManager_getDefaultSensor",
    "ASensorManager_getDefaultSensorEx",
    "ASensorManager_createEventQueue",
    "ASensorManager_destroyEventQueue",
    "ASensorManager_createSharedMemoryDirectChannel",
    "ASensorManager_createHardwareBufferDirectChannel",
    "ASensorManager_destroyDirectChannel",
    "ASensorManager_configureDirectReport",
    "ASensor_getName",
    "ASensor_getVendor",
    "ASensor_getStringType",
    "ASensor_getType",
    "ASensor_getResolution",
    "ASensor_getMinDelay",
    "ASensor_getFifoMaxEventCount",
    "ASensor_getFifoReservedEventCount",
    "ASensor_getReportingMode",
    "ASensor_isWakeUpSensor",
    "ASensor_isDirectChannelTypeSupported",
    "ASensor_getHighestDirectReportRateLevel",
    "ASensorEventQueue_registerSensor",
    "ASensorEventQueue_enableSensor",
    "ASensorEventQueue_disableSensor",
    "ASensorEventQueue_setEventRate",
    "ASensorEventQueue_hasEvents",
    "ASensorEventQueue_getEvents",
];

/// Returns bytes per pixel for an `AHardwareBuffer_Format` / `ANativeWindow_LegacyFormat` code.
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
pub(crate) fn window_pixel_bytes(format: i32) -> usize {
    match format {
        // RGBA_8888 (1), RGBX_8888 (2), BGRA_8888 (5), RGBA_1010102 (0x2b), B10G10R10A2 (0x43), B10G10R10X2 (0x44)
        1 | 2 | 5 | 0x2B | 0x43 | 0x44 => 4,
        // RGB_888 (3)
        3 => 3,
        // RGB_565 (4), RGBA_5551 (6), RGBA_4444 (7), D16_UNORM (0x30), R16_UINT (0x39)
        4 | 6 | 7 | 0x30 | 0x39 => 2,
        // RGBA_F16 (0x16), R10G10B10A10_UNORM (0x3b)
        0x16 | 0x3B => 8,
        // A_8 (8), BLOB (0x21), S8_UINT (0x35), R8_UNORM (0x38)
        8 | 0x21 | 0x35 | 0x38 => 1,
        _ => 4,
    }
}

#[cfg(target_os = "android")]
mod host {
    use std::collections::HashMap;
    use std::ffi::c_void;
    use std::sync::Mutex;

    use super::super::{gles, threads};
    use super::{extensions, window_frame_rate, window_sensors};
    use crate::android::performance_hint;
    use crate::engine::log;
    use crate::engine::runtime::{mem, shared, ArgSource, Handler, Ret};
    use crate::handler;

    pub(super) type Pointer = *mut c_void;

    /// Handles are opaque numbers, never dereferenced by the game.
    const HANDLE_BASE: u32 = 0xDD00_0000;

    #[derive(Default)]
    struct Handles {
        to_host: HashMap<u32, usize>,
        to_guest: HashMap<usize, u32>,
        next: u32,
    }

    static HANDLES: Mutex<Option<Handles>> = Mutex::new(None);

    #[link(name = "EGL")]
    extern "C" {
        fn eglGetDisplay(native: Pointer) -> Pointer;
        fn eglInitialize(display: Pointer, major: *mut i32, minor: *mut i32) -> u32;
        fn eglTerminate(display: Pointer) -> u32;
        fn eglBindAPI(api: u32) -> u32;
        fn eglQueryAPI() -> u32;
        fn eglReleaseThread() -> u32;
        fn eglWaitClient() -> u32;
        fn eglWaitGL() -> u32;
        fn eglWaitNative(engine: i32) -> u32;
        fn eglGetConfigs(display: Pointer, configs: *mut Pointer, size: i32, count: *mut i32) -> u32;
        fn eglChooseConfig(
            display: Pointer,
            attributes: *const i32,
            configs: *mut Pointer,
            size: i32,
            count: *mut i32,
        ) -> u32;
        fn eglGetConfigAttrib(display: Pointer, config: Pointer, attribute: i32, value: *mut i32) -> u32;
        fn eglCreateWindowSurface(
            display: Pointer,
            config: Pointer,
            window: Pointer,
            attributes: *const i32,
        ) -> Pointer;
        fn eglCreatePbufferSurface(display: Pointer, config: Pointer, attributes: *const i32) -> Pointer;
        fn eglCreatePixmapSurface(
            display: Pointer,
            config: Pointer,
            pixmap: Pointer,
            attributes: *const i32,
        ) -> Pointer;
        fn eglCreatePbufferFromClientBuffer(
            display: Pointer,
            buffer_type: u32,
            buffer: Pointer,
            config: Pointer,
            attributes: *const i32,
        ) -> Pointer;
        fn eglDestroySurface(display: Pointer, surface: Pointer) -> u32;
        fn eglQuerySurface(display: Pointer, surface: Pointer, attribute: i32, value: *mut i32) -> u32;
        fn eglSurfaceAttrib(display: Pointer, surface: Pointer, attribute: i32, value: i32) -> u32;
        fn eglBindTexImage(display: Pointer, surface: Pointer, buffer: i32) -> u32;
        fn eglReleaseTexImage(display: Pointer, surface: Pointer, buffer: i32) -> u32;
        fn eglCopyBuffers(display: Pointer, surface: Pointer, target: Pointer) -> u32;
        fn eglCreateContext(display: Pointer, config: Pointer, share: Pointer, attributes: *const i32) -> Pointer;
        fn eglDestroyContext(display: Pointer, context: Pointer) -> u32;
        fn eglQueryContext(display: Pointer, context: Pointer, attribute: i32, value: *mut i32) -> u32;
        fn eglMakeCurrent(display: Pointer, draw: Pointer, read: Pointer, context: Pointer) -> u32;
        fn eglGetCurrentContext() -> Pointer;
        fn eglGetCurrentSurface(which: i32) -> Pointer;
        fn eglGetCurrentDisplay() -> Pointer;
        fn eglSwapBuffers(display: Pointer, surface: Pointer) -> u32;
        fn eglSwapInterval(display: Pointer, interval: i32) -> u32;
        fn eglQueryString(display: Pointer, name: i32) -> *const libc::c_char;
        fn eglGetError() -> i32;
        pub(super) fn eglGetProcAddress(name: *const libc::c_char) -> Pointer;
    }

    /// The guest handle for a host pointer (0 stays 0: `EGL_NO_*`).
    pub(super) fn guest(object: Pointer) -> u32 {
        if object.is_null() {
            return 0;
        }
        let mut handles = HANDLES.lock().unwrap();
        let handles = handles.get_or_insert_with(Handles::default);
        if let Some(&handle) = handles.to_guest.get(&(object as usize)) {
            return handle;
        }
        handles.next += 4;
        let handle = HANDLE_BASE + handles.next;
        handles.to_host.insert(handle, object as usize);
        handles.to_guest.insert(object as usize, handle);
        handle
    }

    /// Drops a handle whose object is gone (fences and images come and go).
    pub(super) fn forget(handle: u32) {
        let mut handles = HANDLES.lock().unwrap();
        if let Some(handles) = handles.as_mut() {
            if let Some(object) = handles.to_host.remove(&handle) {
                handles.to_guest.remove(&object);
            }
        }
    }

    /// Handles shared with `activity` and `gles` (`EGLImageKHR`, input queues, and events).
    pub fn handle_for(object: Pointer) -> u32 {
        guest(object)
    }

    pub fn object_for(handle: u32) -> Pointer {
        host(handle)
    }

    pub fn forget_handle(handle: u32) {
        forget(handle)
    }

    pub(super) fn host(handle: u32) -> Pointer {
        if handle == 0 {
            return std::ptr::null_mut();
        }
        let handles = HANDLES.lock().unwrap();
        let found = handles.as_ref().and_then(|table| table.to_host.get(&handle).copied());
        if found.is_none() {
            log::line(&format!("[bridge] EGL/window handle {handle:#x} is unknown"));
        }
        found.unwrap_or(0) as Pointer
    }

    /// Looks up `handle` in the handle table, returning `None` without logging if it is a raw ID.
    pub(super) fn known_host(handle: u32) -> Option<Pointer> {
        if handle == 0 {
            return Some(std::ptr::null_mut());
        }
        HANDLES
            .lock()
            .unwrap()
            .as_ref()
            .and_then(|table| table.to_host.get(&handle).copied())
            .map(|pointer| pointer as Pointer)
    }

    pub(super) fn int_pointer(guest_address: u32) -> *mut i32 {
        mem().host_or_null(guest_address) as *mut i32
    }

    /// Writes host configs to the guest's 32-bit `EGLConfig` array.
    fn write_configs(guest_array: u32, configs: &[Pointer], count: i32) {
        if guest_array == 0 {
            return;
        }
        for (i, config) in configs.iter().take(count.max(0) as usize).enumerate() {
            mem().write_u32(guest_array + i as u32 * 4, guest(*config));
        }
    }

    pub fn current_context() -> usize {
        unsafe { eglGetCurrentContext() as usize }
    }

    pub fn handler(name: &str) -> Option<Handler> {
        egl_handler(name)
            .or_else(|| extensions::handler(name))
            .or_else(|| window_sensors::handler(name))
    }

    fn egl_handler(name: &str) -> Option<Handler> {
        match name {
            "eglGetDisplay" => handler!(|uc, args| {
                // EGL_DEFAULT_DISPLAY is 0; Android has no other native display.
                let _native = args.u32();
                Ret::U32(guest(unsafe { eglGetDisplay(std::ptr::null_mut()) }))
            }),
            "eglInitialize" => handler!(|uc, args| {
                let (display, major, minor) = (host(args.u32()), args.u32(), args.u32());
                Ret::U32(unsafe { eglInitialize(display, int_pointer(major), int_pointer(minor)) })
            }),
            "eglTerminate" => handler!(|uc, args| Ret::U32(unsafe { eglTerminate(host(args.u32())) })),
            "eglBindAPI" => handler!(|uc, args| Ret::U32(unsafe { eglBindAPI(args.u32()) })),
            "eglQueryAPI" => handler!(|uc, args| Ret::U32(unsafe { eglQueryAPI() })),
            "eglReleaseThread" => handler!(|uc, args| Ret::U32(unsafe { eglReleaseThread() })),
            "eglWaitClient" => handler!(|uc, args| Ret::U32(unsafe { eglWaitClient() })),
            "eglWaitGL" => handler!(|uc, args| Ret::U32(unsafe { eglWaitGL() })),
            "eglWaitNative" => handler!(|uc, args| Ret::U32(unsafe { eglWaitNative(args.i32()) })),
            "eglGetConfigs" => handler!(|uc, args| {
                let (display, configs, size, count) = (host(args.u32()), args.u32(), args.i32(), args.u32());
                let mut host_configs = vec![std::ptr::null_mut(); size.max(0) as usize];
                let mut found = 0i32;
                let array = if configs == 0 {
                    std::ptr::null_mut()
                } else {
                    host_configs.as_mut_ptr()
                };
                let ok = unsafe { eglGetConfigs(display, array, size, &mut found) };
                write_configs(configs, &host_configs, found);
                if count != 0 {
                    mem().write_u32(count, found as u32);
                }
                Ret::U32(ok)
            }),
            "eglChooseConfig" => handler!(|uc, args| {
                let (display, attributes, configs, size, count) =
                    (host(args.u32()), args.u32(), args.u32(), args.i32(), args.u32());
                let mut host_configs = vec![std::ptr::null_mut(); size.max(0) as usize];
                let mut found = 0i32;
                let array = if configs == 0 {
                    std::ptr::null_mut()
                } else {
                    host_configs.as_mut_ptr()
                };
                let ok = unsafe { eglChooseConfig(display, int_pointer(attributes), array, size, &mut found) };
                write_configs(configs, &host_configs, found);
                if count != 0 {
                    mem().write_u32(count, found as u32);
                }
                Ret::U32(ok)
            }),
            "eglGetConfigAttrib" => handler!(|uc, args| {
                let (display, config, attribute, value) = (host(args.u32()), host(args.u32()), args.i32(), args.u32());
                Ret::U32(unsafe { eglGetConfigAttrib(display, config, attribute, int_pointer(value)) })
            }),
            "eglCreateWindowSurface" => handler!(|uc, args| {
                let (display, config, window, attributes) =
                    (host(args.u32()), host(args.u32()), host(args.u32()), args.u32());
                let surface = unsafe { eglCreateWindowSurface(display, config, window, int_pointer(attributes)) };
                if !surface.is_null() {
                    window_frame_rate::apply_preferred_frame_rate(window, "eglCreateWindowSurface");
                }
                Ret::U32(guest(surface))
            }),
            "eglCreatePbufferSurface" => handler!(|uc, args| {
                let (display, config, attributes) = (host(args.u32()), host(args.u32()), args.u32());
                Ret::U32(guest(unsafe {
                    eglCreatePbufferSurface(display, config, int_pointer(attributes))
                }))
            }),
            "eglCreatePixmapSurface" => handler!(|uc, args| {
                let (display, config, pixmap, attributes) =
                    (host(args.u32()), host(args.u32()), args.u32(), args.u32());
                let host_pixmap = known_host(pixmap).unwrap_or(pixmap as usize as Pointer);
                Ret::U32(guest(unsafe {
                    eglCreatePixmapSurface(display, config, host_pixmap, int_pointer(attributes))
                }))
            }),
            "eglCreatePbufferFromClientBuffer" => handler!(|uc, args| {
                let (display, buffer_type, buffer, config, attributes) =
                    (host(args.u32()), args.u32(), args.u32(), host(args.u32()), args.u32());
                let host_buffer = known_host(buffer).unwrap_or(buffer as usize as Pointer);
                Ret::U32(guest(unsafe {
                    eglCreatePbufferFromClientBuffer(display, buffer_type, host_buffer, config, int_pointer(attributes))
                }))
            }),
            "eglDestroySurface" => handler!(|uc, args| {
                let (display, surface) = (host(args.u32()), host(args.u32()));
                Ret::U32(unsafe { eglDestroySurface(display, surface) })
            }),
            "eglQuerySurface" => handler!(|uc, args| {
                let (display, surface, attribute, value) = (host(args.u32()), host(args.u32()), args.i32(), args.u32());
                Ret::U32(unsafe { eglQuerySurface(display, surface, attribute, int_pointer(value)) })
            }),
            "eglSurfaceAttrib" => handler!(|uc, args| {
                let (display, surface, attribute, value) = (host(args.u32()), host(args.u32()), args.i32(), args.i32());
                Ret::U32(unsafe { eglSurfaceAttrib(display, surface, attribute, value) })
            }),
            "eglBindTexImage" => handler!(|uc, args| {
                let (display, surface, buffer) = (host(args.u32()), host(args.u32()), args.i32());
                Ret::U32(unsafe { eglBindTexImage(display, surface, buffer) })
            }),
            "eglReleaseTexImage" => handler!(|uc, args| {
                let (display, surface, buffer) = (host(args.u32()), host(args.u32()), args.i32());
                Ret::U32(unsafe { eglReleaseTexImage(display, surface, buffer) })
            }),
            "eglCopyBuffers" => handler!(|uc, args| {
                let (display, surface, target) = (host(args.u32()), host(args.u32()), args.u32());
                let host_target = known_host(target).unwrap_or(target as usize as Pointer);
                Ret::U32(unsafe { eglCopyBuffers(display, surface, host_target) })
            }),
            "eglCreateContext" => handler!(|uc, args| {
                let (display, config, share, attributes) =
                    (host(args.u32()), host(args.u32()), host(args.u32()), args.u32());
                let context = unsafe { eglCreateContext(display, config, share, int_pointer(attributes)) };
                if !context.is_null() {
                    gles::context_created(context as usize, share as usize);
                }
                Ret::U32(guest(context))
            }),
            "eglDestroyContext" => handler!(|uc, args| {
                let (display, context) = (host(args.u32()), host(args.u32()));
                let done = unsafe { eglDestroyContext(display, context) };
                if done != 0 {
                    gles::context_destroyed(context as usize);
                }
                Ret::U32(done)
            }),
            "eglQueryContext" => handler!(|uc, args| {
                let (display, context, attribute, value) = (host(args.u32()), host(args.u32()), args.i32(), args.u32());
                Ret::U32(unsafe { eglQueryContext(display, context, attribute, int_pointer(value)) })
            }),
            "eglMakeCurrent" => handler!(|uc, args| {
                let (display, draw, read, context) =
                    (host(args.u32()), host(args.u32()), host(args.u32()), host(args.u32()));
                Ret::U32(unsafe { eglMakeCurrent(display, draw, read, context) })
            }),
            "eglGetCurrentContext" => handler!(|uc, args| Ret::U32(guest(unsafe { eglGetCurrentContext() }))),
            "eglGetCurrentSurface" => {
                handler!(|uc, args| Ret::U32(guest(unsafe { eglGetCurrentSurface(args.i32()) })))
            }
            "eglGetCurrentDisplay" => handler!(|uc, args| Ret::U32(guest(unsafe { eglGetCurrentDisplay() }))),
            "eglSwapBuffers" => handler!(|uc, args| {
                let (display, surface) = (host(args.u32()), host(args.u32()));
                let started = std::time::Instant::now();
                let done = unsafe { eglSwapBuffers(display, surface) };
                performance_hint::note_swap(started.elapsed());
                threads::frame_shown();
                Ret::U32(done)
            }),
            "eglSwapInterval" => handler!(|uc, args| {
                let (display, interval) = (host(args.u32()), args.i32());
                Ret::U32(unsafe { eglSwapInterval(display, interval) })
            }),
            "eglQueryString" => handler!(|uc, args| {
                const EGL_EXTENSIONS: i32 = 0x3055;
                let (display, which) = (args.u32(), args.i32());
                let host_display = if display == 0 {
                    std::ptr::null_mut()
                } else {
                    known_host(display).unwrap_or(1usize as Pointer)
                };
                let text = unsafe { eglQueryString(host_display, which) };
                if text.is_null() {
                    return Ret::U32(0);
                }
                let raw = unsafe { std::ffi::CStr::from_ptr(text) }.to_string_lossy().into_owned();
                let filtered = if which == EGL_EXTENSIONS {
                    super::extension_filter::filter_egl_extensions(&raw)
                } else {
                    raw
                };
                let key = format!("eglQueryString:{which:#x}:{filtered}");
                if let Some(&address) = shared().state.data_imports.get(&key) {
                    return Ret::U32(address);
                }
                Ret::U32(shared().cached_cstr(key, &filtered))
            }),
            "eglGetError" => handler!(|uc, args| Ret::U32(unsafe { eglGetError() } as u32)),
            _ => None,
        }
    }

    pub fn any_guest_window_frame_rate_set() -> bool {
        window_frame_rate::any_guest_window_frame_rate_set()
    }

    pub fn note_activity_window_created(window: Pointer) {
        window_frame_rate::note_activity_window_created(window);
    }

    pub fn apply_preferred_frame_rate(window: Pointer, source: &str) {
        window_frame_rate::apply_preferred_frame_rate(window, source);
    }

    pub fn forget_window_frame_rate(window: Pointer) {
        window_frame_rate::forget_window_frame_rate(window);
    }

    /// Whether the host phone can execute EGL function `name`.
    ///
    /// Surface locking (`eglLockSurfaceKHR`/`eglUnlockSurfaceKHR`) is declined because
    /// `EGL_BITMAP_POINTER_KHR` cannot return a 64-bit host pointer through a 32-bit `*EGLint`.
    pub fn proc_available(name: &str) -> bool {
        if matches!(name, "eglLockSurfaceKHR" | "eglUnlockSurfaceKHR") || !super::NAMES.contains(&name) {
            return false;
        }
        if name == "ANativeWindow_setFrameRate" {
            return window_frame_rate::has_set_frame_rate();
        }
        if name == "ANativeWindow_setFrameRateWithChangeStrategy" {
            return window_frame_rate::has_set_frame_rate_with_change_strategy();
        }
        if extensions::handler(name).is_some() {
            let Ok(symbol) = std::ffi::CString::new(name) else {
                return false;
            };
            return unsafe { !eglGetProcAddress(symbol.as_ptr()).is_null() };
        }
        true
    }
}

#[cfg(target_os = "android")]
pub use host::{
    any_guest_window_frame_rate_set, apply_preferred_frame_rate, current_context, forget_handle,
    forget_window_frame_rate, handle_for, handler, note_activity_window_created, object_for, proc_available,
};

/// The host EGL context current on this thread (0 = none).
#[cfg(not(target_os = "android"))]
pub fn current_context() -> usize {
    0
}

#[cfg(not(target_os = "android"))]
pub fn object_for(_handle: u32) -> *mut c_void {
    std::ptr::null_mut()
}

#[cfg(not(target_os = "android"))]
pub fn proc_available(name: &str) -> bool {
    !matches!(
        name,
        "eglLockSurfaceKHR"
            | "eglUnlockSurfaceKHR"
            | "ANativeWindow_setFrameRate"
            | "ANativeWindow_setFrameRateWithChangeStrategy"
    ) && NAMES.contains(&name)
}

#[cfg(not(target_os = "android"))]
pub fn handler(_name: &str) -> Option<Handler> {
    None
}

#[cfg(test)]
mod tests {
    use super::extension_filter::filter_egl_extensions;
    use super::{proc_available, window_pixel_bytes};

    #[test]
    fn filters_unsupported_egl_extensions() {
        let raw =
            "EGL_KHR_image_base EGL_ANDROID_native_fence_sync EGL_EXT_client_sync EGL_KHR_lock_surface3 EGL_KHR_fence_sync";
        assert_eq!(filter_egl_extensions(raw), "EGL_KHR_image_base EGL_KHR_fence_sync");
        assert!(proc_available("eglSwapBuffersWithDamageEXT"));
        assert!(!proc_available("eglClientSignalSyncEXT"));
        assert!(!proc_available("eglLockSurfaceKHR"));
    }

    #[test]
    fn window_pixel_sizes_match_android_formats() {
        assert_eq!(window_pixel_bytes(1), 4);
        assert_eq!(window_pixel_bytes(2), 4);
        assert_eq!(window_pixel_bytes(3), 3);
        assert_eq!(window_pixel_bytes(4), 2);
        assert_eq!(window_pixel_bytes(5), 4);
        assert_eq!(window_pixel_bytes(6), 2);
        assert_eq!(window_pixel_bytes(7), 2);
        assert_eq!(window_pixel_bytes(8), 1);
        assert_eq!(window_pixel_bytes(0x16), 8);
        assert_eq!(window_pixel_bytes(0x30), 2);
        assert_eq!(window_pixel_bytes(0x35), 1);
        assert_eq!(window_pixel_bytes(0x39), 2);
        assert_eq!(window_pixel_bytes(0x3B), 8);
    }
}
