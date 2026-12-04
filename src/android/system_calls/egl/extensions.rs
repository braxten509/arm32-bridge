//! EGL extension bridges (`KHR` images/sync/lock, `NV` system time, `ANDROID` timestamps).
//!
//! Used by `super::host::handler` on Android builds. Uses `super::host` (`eglGetProcAddress`,
//! `guest`, `host`, `known_host`, `forget`, `int_pointer`, `Pointer`) and `crate::engine::{log,
//! runtime}`.
//!
//! Every extension entry point is resolved once through `eglGetProcAddress` and cached in an
//! atomic slot so unsupported driver extensions return `EGL_FALSE` / `0` cleanly instead of
//! failing to link.
//!
//! Main parts, in order: `extension!` lookup macro, GL-image target constants, and `handler`
//! dispatch.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Once;

use super::host::{eglGetProcAddress, forget, guest, host, int_pointer, known_host, Pointer};
use crate::engine::log;
use crate::engine::runtime::{self, mem, ArgSource, Handler, Ret};
use crate::handler;

/// EGL_GL_TEXTURE_2D_KHR ..= EGL_GL_RENDERBUFFER_KHR pass raw GL object IDs as `EGLClientBuffer`.
const GL_OBJECT_TARGET_FIRST: u32 = 0x30B1;
const GL_OBJECT_TARGET_LAST: u32 = 0x30B9;

/// Cached sentinel stored in `extension!` slots after `eglGetProcAddress` returns null.
const MISSING_EXTENSION: usize = 1;

/// Looks up an EGL extension function once through `eglGetProcAddress`.
macro_rules! extension {
    ($name:literal, fn($($t:ty),*) -> $r:ty) => {{
        static ADDRESS: AtomicUsize = AtomicUsize::new(0);
        let mut address = ADDRESS.load(Ordering::Relaxed);
        if address == 0 {
            let resolved = unsafe { eglGetProcAddress(concat!($name, "\0").as_ptr().cast()) } as usize;
            if resolved == 0 {
                log::line(concat!("[bridge] this phone has no ", $name));
                address = MISSING_EXTENSION;
            } else {
                address = resolved;
            }
            ADDRESS.store(address, Ordering::Relaxed);
        }
        if address == MISSING_EXTENSION {
            None
        } else {
            let function: unsafe extern "C" fn($($t),*) -> $r = unsafe { std::mem::transmute(address) };
            Some(function)
        }
    }};
}

/// Dispatches `egl*KHR`, `egl*NV`, and `egl*ANDROID` extension calls from guest code.
pub(super) fn handler(name: &str) -> Option<Handler> {
    match name {
        "eglCreateImageKHR" => handler!(|uc, args| {
            let (display, context, target, buffer, attributes) =
                (host(args.u32()), host(args.u32()), args.u32(), args.u32(), args.u32());
            let Some(create) = extension!(
                "eglCreateImageKHR",
                fn(Pointer, Pointer, u32, Pointer, *const i32) -> Pointer
            ) else {
                return Ret::U32(0);
            };
            let host_buffer = if (GL_OBJECT_TARGET_FIRST..=GL_OBJECT_TARGET_LAST).contains(&target) {
                buffer as usize as Pointer
            } else {
                known_host(buffer).unwrap_or(buffer as usize as Pointer)
            };
            Ret::U32(guest(unsafe {
                create(display, context, target, host_buffer, int_pointer(attributes))
            }))
        }),
        "eglDestroyImageKHR" => handler!(|uc, args| {
            let (display, image) = (host(args.u32()), args.u32());
            let Some(destroy) = extension!("eglDestroyImageKHR", fn(Pointer, Pointer) -> u32) else {
                return Ret::U32(0);
            };
            let result = unsafe { destroy(display, host(image)) };
            if result != 0 {
                forget(image);
            }
            Ret::U32(result)
        }),
        // Surface locking returns a 64-bit pixel pointer through `EGL_BITMAP_POINTER_KHR`, which
        // cannot fit into a 32-bit `*EGLint`; decline cleanly with `EGL_FALSE`.
        "eglLockSurfaceKHR" | "eglUnlockSurfaceKHR" => handler!(|uc, args| {
            static REPORTED: Once = Once::new();
            REPORTED.call_once(|| log::line("[bridge] eglLockSurfaceKHR is not supported in 32-bit mode"));
            Ret::U32(0)
        }),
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
            if result != 0 {
                forget(handle);
            }
            Ret::U32(result)
        }),
        "eglClientWaitSyncKHR" => handler!(|uc, args| {
            let (display, sync, flags, timeout) = (host(args.u32()), host(args.u32()), args.i32(), args.u64());
            let Some(wait) = extension!("eglClientWaitSyncKHR", fn(Pointer, Pointer, i32, u64) -> i32) else {
                return Ret::U32(0);
            };
            Ret::U32(runtime::without_gil(|| unsafe { wait(display, sync, flags, timeout) }) as u32)
        }),
        "eglSignalSyncKHR" => handler!(|uc, args| {
            let (display, sync, mode) = (host(args.u32()), host(args.u32()), args.u32());
            let Some(signal) = extension!("eglSignalSyncKHR", fn(Pointer, Pointer, u32) -> u32) else {
                return Ret::U32(0);
            };
            Ret::U32(unsafe { signal(display, sync, mode) })
        }),
        "eglWaitSyncKHR" => handler!(|uc, args| {
            let (display, sync, flags) = (host(args.u32()), host(args.u32()), args.i32());
            let Some(wait) = extension!("eglWaitSyncKHR", fn(Pointer, Pointer, i32) -> i32) else {
                return Ret::U32(0);
            };
            Ret::U32(unsafe { wait(display, sync, flags) } as u32)
        }),
        "eglGetSyncAttribKHR" => handler!(|uc, args| {
            let (display, sync, attribute, value) = (host(args.u32()), host(args.u32()), args.i32(), args.u32());
            let Some(get) = extension!("eglGetSyncAttribKHR", fn(Pointer, Pointer, i32, *mut i32) -> u32) else {
                return Ret::U32(0);
            };
            Ret::U32(unsafe { get(display, sync, attribute, int_pointer(value)) })
        }),
        "eglGetSystemTimeFrequencyNV" => handler!(|uc, args| {
            let Some(get) = extension!("eglGetSystemTimeFrequencyNV", fn() -> u64) else {
                return Ret::U64(0);
            };
            Ret::U64(unsafe { get() })
        }),
        "eglGetSystemTimeNV" => handler!(|uc, args| {
            let Some(get) = extension!("eglGetSystemTimeNV", fn() -> u64) else {
                return Ret::U64(0);
            };
            Ret::U64(unsafe { get() })
        }),
        "eglGetFrameTimestampSupportedANDROID" => handler!(|uc, args| {
            let (display, surface, timestamp) = (host(args.u32()), host(args.u32()), args.i32());
            let Some(get) = extension!("eglGetFrameTimestampSupportedANDROID", fn(Pointer, Pointer, i32) -> u32) else {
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
