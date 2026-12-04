//! EGL host bridge and shared opaque handle table for 32-bit Android games.
//!
//! Used by `super::handler_for`, `super::activity` (handle table), and `super::gles`
//! (`current_context`). Uses `crate::android::performance_hint`, `crate::engine::{log, runtime}`,
//! sibling modules (`gles`, `threads`), `window_sensors`, and `libEGL`.
//!
//! Displays, configs, surfaces, contexts, windows, loopers, and sensors are 64-bit host pointers,
//! mapped stably to 32-bit guest handles so equality checks keep working. Native window, looper,
//! and sensor handlers live in `window_sensors`.
//!
//! Main parts, in order: `NAMES` export list, Android-only `host` module (`libEGL` FFI, shared
//! handle table, `egl_handler`, and `handler`), and PC stubs.

#[cfg(target_os = "android")]
mod window_sensors;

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
    "eglDestroySurface",
    "eglQuerySurface",
    "eglSurfaceAttrib",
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
    "eglCreateSyncKHR",
    "eglDestroySyncKHR",
    "eglClientWaitSyncKHR",
    "eglGetSyncAttribKHR",
    "eglGetFrameTimestampSupportedANDROID",
    "eglGetFrameTimestampsANDROID",
    "eglGetNextFrameIdANDROID",
    "eglPresentationTimeANDROID",
    "ANativeWindow_fromSurface",
    "ANativeWindow_toSurface",
    "ANativeWindow_acquire",
    "ANativeWindow_release",
    "ANativeWindow_getWidth",
    "ANativeWindow_getHeight",
    "ANativeWindow_getFormat",
    "ANativeWindow_setBuffersGeometry",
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
    "ASensorManager_getSensorList",
    "ASensorManager_getDefaultSensor",
    "ASensorManager_createEventQueue",
    "ASensorManager_destroyEventQueue",
    "ASensor_getName",
    "ASensor_getVendor",
    "ASensor_getType",
    "ASensor_getResolution",
    "ASensor_getMinDelay",
    "ASensorEventQueue_enableSensor",
    "ASensorEventQueue_disableSensor",
    "ASensorEventQueue_setEventRate",
    "ASensorEventQueue_hasEvents",
    "ASensorEventQueue_getEvents",
];

#[cfg(not(target_os = "android"))]
use crate::engine::runtime::Handler;

#[cfg(target_os = "android")]
mod host {
    use std::collections::HashMap;
    use std::ffi::c_void;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Mutex;

    use super::super::{gles, threads};
    use super::window_sensors;
    use crate::android::performance_hint;
    use crate::engine::log;
    use crate::engine::runtime::{self, mem, shared, ArgSource, Handler, Ret};
    use crate::handler;

    pub(super) type Pointer = *mut c_void;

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
        fn eglDestroySurface(display: Pointer, surface: Pointer) -> u32;
        fn eglQuerySurface(display: Pointer, surface: Pointer, attribute: i32, value: *mut i32) -> u32;
        fn eglSurfaceAttrib(display: Pointer, surface: Pointer, attribute: i32, value: i32) -> u32;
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
        fn eglGetProcAddress(name: *const libc::c_char) -> Pointer;
    }

    /// An EGL extension function, looked up once through eglGetProcAddress.
    macro_rules! extension {
        ($name:literal, fn($($t:ty),*) -> $r:ty) => {{
            static ADDRESS: AtomicUsize = AtomicUsize::new(0);
            let mut address = ADDRESS.load(Ordering::Relaxed);
            if address == 0 {
                address = unsafe { eglGetProcAddress(concat!($name, "\0").as_ptr().cast()) } as usize;
                ADDRESS.store(address, Ordering::Relaxed);
            }
            if address == 0 {
                log::line(concat!("[bridge] this phone has no ", $name));
                None
            } else {
                let function: unsafe extern "C" fn($($t),*) -> $r = unsafe { std::mem::transmute(address) };
                Some(function)
            }
        }};
    }

    /// Handles are opaque numbers, never dereferenced by the game.
    const HANDLE_BASE: u32 = 0xDD00_0000;

    #[derive(Default)]
    struct Handles {
        to_host: HashMap<u32, usize>,
        to_guest: HashMap<usize, u32>,
        next: u32,
    }

    static HANDLES: Mutex<Option<Handles>> = Mutex::new(None);

    /// The guest handle for a host pointer (0 stays 0: EGL_NO_*).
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

    /// Drops a handle whose object is gone (fences come and go every frame).
    pub(super) fn forget(handle: u32) {
        let mut handles = HANDLES.lock().unwrap();
        if let Some(handles) = handles.as_mut() {
            if let Some(object) = handles.to_host.remove(&handle) {
                handles.to_guest.remove(&object);
            }
        }
    }

    /// Handles shared with activity.rs (input queues and events use the same table).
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

    fn int_pointer(guest_address: u32) -> *mut i32 {
        mem().host_or_null(guest_address) as *mut i32
    }

    /// Writes host configs to the guest's 32-bit EGLConfig array.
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
        egl_handler(name).or_else(|| window_sensors::handler(name))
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
                Ret::U32(guest(unsafe {
                    eglCreateWindowSurface(display, config, window, int_pointer(attributes))
                }))
            }),
            "eglCreatePbufferSurface" => handler!(|uc, args| {
                let (display, config, attributes) = (host(args.u32()), host(args.u32()), args.u32());
                Ret::U32(guest(unsafe {
                    eglCreatePbufferSurface(display, config, int_pointer(attributes))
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
                let (display, which) = (args.u32(), args.i32());
                let key = format!("eglQueryString:{display:#x}:{which:#x}");
                if let Some(&address) = shared().state.data_imports.get(&key) {
                    return Ret::U32(address);
                }
                let text = unsafe { eglQueryString(host(display), which) };
                if text.is_null() {
                    return Ret::U32(0);
                }
                let text = unsafe { std::ffi::CStr::from_ptr(text) }.to_string_lossy().into_owned();
                Ret::U32(shared().cached_cstr(key, &text))
            }),
            "eglGetError" => handler!(|uc, args| Ret::U32(unsafe { eglGetError() } as u32)),
            "eglCreateSyncKHR" => handler!(|uc, args| {
                let (display, kind, attributes) = (host(args.u32()), args.u32(), args.u32());
                let Some(create) = extension!("eglCreateSyncKHR", fn(Pointer, u32, *const i32) -> Pointer) else {
                    return Ret::U32(0);
                };
                Ret::U32(guest(unsafe { create(display, kind, int_pointer(attributes)) }))
            }),
            "eglDestroySyncKHR" => handler!(|uc, args| {
                let (display, handle) = (host(args.u32()), args.u32());
                let Some(destroy) = extension!("eglDestroySyncKHR", fn(Pointer, Pointer) -> u32) else {
                    return Ret::U32(0);
                };
                let result = unsafe { destroy(display, host(handle)) };
                forget(handle);
                Ret::U32(result)
            }),
            "eglClientWaitSyncKHR" => handler!(|uc, args| {
                let (display, sync, flags, timeout) = (host(args.u32()), host(args.u32()), args.i32(), args.u64());
                let Some(wait) = extension!("eglClientWaitSyncKHR", fn(Pointer, Pointer, i32, u64) -> i32) else {
                    return Ret::U32(0);
                };
                Ret::U32(runtime::without_gil(|| unsafe { wait(display, sync, flags, timeout) }) as u32)
            }),
            "eglGetSyncAttribKHR" => handler!(|uc, args| {
                let (display, sync, attribute, value) = (host(args.u32()), host(args.u32()), args.i32(), args.u32());
                let Some(get) = extension!("eglGetSyncAttribKHR", fn(Pointer, Pointer, i32, *mut i32) -> u32) else {
                    return Ret::U32(0);
                };
                Ret::U32(unsafe { get(display, sync, attribute, int_pointer(value)) })
            }),
            "eglGetFrameTimestampSupportedANDROID" => handler!(|uc, args| {
                let (display, surface, timestamp) = (host(args.u32()), host(args.u32()), args.i32());
                let Some(get) = extension!("eglGetFrameTimestampSupportedANDROID", fn(Pointer, Pointer, i32) -> u32)
                else {
                    return Ret::U32(0);
                };
                Ret::U32(unsafe { get(display, surface, timestamp) })
            }),
            // (display, surface, frame id, count, which timestamps, int64 results)
            "eglGetFrameTimestampsANDROID" => handler!(|uc, args| {
                let (display, surface, frame) = (host(args.u32()), host(args.u32()), args.u64());
                let (count, which, values) = (args.i32(), args.u32(), args.u32());
                let Some(get) = extension!(
                    "eglGetFrameTimestampsANDROID",
                    fn(Pointer, Pointer, u64, i32, *const i32, *mut i64) -> u32
                ) else {
                    return Ret::U32(0);
                };
                let values = mem().host_or_null(values) as *mut i64;
                Ret::U32(unsafe { get(display, surface, frame, count, int_pointer(which), values) })
            }),
            "eglGetNextFrameIdANDROID" => handler!(|uc, args| {
                let (display, surface, frame) = (host(args.u32()), host(args.u32()), args.u32());
                let Some(get) = extension!("eglGetNextFrameIdANDROID", fn(Pointer, Pointer, *mut u64) -> u32) else {
                    return Ret::U32(0);
                };
                Ret::U32(unsafe { get(display, surface, mem().host_or_null(frame) as *mut u64) })
            }),
            "eglPresentationTimeANDROID" => handler!(|uc, args| {
                let (display, surface, time) = (host(args.u32()), host(args.u32()), args.i64());
                let Some(set) = extension!("eglPresentationTimeANDROID", fn(Pointer, Pointer, i64) -> u32) else {
                    return Ret::U32(0);
                };
                Ret::U32(unsafe { set(display, surface, time) })
            }),
            _ => None,
        }
    }
}

#[cfg(target_os = "android")]
pub use host::{current_context, forget_handle, handle_for, handler, object_for};

/// The host EGL context current on this thread (0 = none).
#[cfg(not(target_os = "android"))]
pub fn current_context() -> usize {
    0
}

#[cfg(not(target_os = "android"))]
pub fn handler(_name: &str) -> Option<Handler> {
    None
}
