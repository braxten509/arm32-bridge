//! `libjnigraphics` bitmap inspection and pixel-locking functions for 32-bit Android games.
//!
//! Used by `super::handler_for` and `super::phone_handles`. Uses `super::jni_host` to map Java
//! `Bitmap` handles to host JNI objects, `crate::engine::runtime` for guest bounce buffers, and
//! `libjnigraphics.so` on Android.
//!
//! Because `AndroidBitmap_lockPixels` returns a 64-bit host pixel pointer that 32-bit guest code
//! cannot address, locked bitmaps are copied into a guest heap buffer and written back on unlock
//! only when the guest modified pixels (keeping immutable bitmaps safe).
//!
//! Main parts, in order: `NAMES` export list, shared dirty-copy helper, Android-only `host`
//! module (`BitmapInfo`, locked-bitmap tracking, and `handler`), PC stub, and unit tests.

#[cfg(not(target_os = "android"))]
use crate::engine::runtime::Handler;

/// Functions handled here. Only the phone build has them; the PC tool's
/// `imports` report counts them as handled.
pub const NAMES: &[&str] = &[
    "AndroidBitmap_getDataSpace",
    "AndroidBitmap_getInfo",
    "AndroidBitmap_lockPixels",
    "AndroidBitmap_unlockPixels",
];

/// Copies `source` into `destination` only when at least one byte differs.
///
/// Immutable Android bitmaps may live in read-only storage; skipping the write when the guest
/// only read the pixels avoids faulting while still flushing edits to mutable bitmaps.
#[cfg(any(target_os = "android", test))]
fn copy_if_changed(source: &[u8], destination: &mut [u8]) -> bool {
    if source == destination {
        return false;
    }
    destination.copy_from_slice(source);
    true
}

#[cfg(target_os = "android")]
mod host {
    use std::ffi::c_void;
    use std::sync::Mutex;

    use jni_sys::{jobject, JNIEnv};

    use super::super::jni_host;
    use super::copy_if_changed;
    use crate::engine::runtime::{self, mem, ArgSource, Handler, Ret};
    use crate::handler;

    const ALLOCATION_FAILED: i32 = -3;

    /// Matches `<android/bitmap.h>` `AndroidBitmapInfo` (identical 20-byte layout on 32- and 64-bit).
    #[repr(C)]
    #[derive(Default)]
    struct BitmapInfo {
        width: u32,
        height: u32,
        stride: u32,
        format: i32,
        flags: u32,
    }

    struct LockedBitmap {
        guest_bitmap: u32,
        global_ref: usize,
        host_pixels: usize,
        guest_copy: u32,
        byte_count: usize,
    }

    static LOCKED_BITMAPS: Mutex<Vec<LockedBitmap>> = Mutex::new(Vec::new());

    #[link(name = "jnigraphics")]
    extern "C" {
        fn AndroidBitmap_getInfo(env: *mut JNIEnv, bitmap: jobject, info: *mut BitmapInfo) -> i32;
        fn AndroidBitmap_lockPixels(env: *mut JNIEnv, bitmap: jobject, pixels: *mut *mut c_void) -> i32;
        fn AndroidBitmap_unlockPixels(env: *mut JNIEnv, bitmap: jobject) -> i32;
        fn AndroidBitmap_getDataSpace(env: *mut JNIEnv, bitmap: jobject) -> i32;
    }

    /// Dispatches `libjnigraphics` calls from guest code.
    pub fn handler(name: &str) -> Option<Handler> {
        match name {
            "AndroidBitmap_getInfo" => handler!(|uc, args| {
                let (_env, guest_bitmap, info_out) = (args.u32(), args.u32(), args.u32());
                let host_env = jni_host::env();
                let host_bitmap = jni_host::to_host(guest_bitmap);
                let info_pointer = mem().host_or_null(info_out) as *mut BitmapInfo;
                Ret::U32(unsafe { AndroidBitmap_getInfo(host_env, host_bitmap, info_pointer) } as u32)
            }),
            "AndroidBitmap_getDataSpace" => handler!(|uc, args| {
                let (_env, guest_bitmap) = (args.u32(), args.u32());
                let host_env = jni_host::env();
                let host_bitmap = jni_host::to_host(guest_bitmap);
                Ret::U32(unsafe { AndroidBitmap_getDataSpace(host_env, host_bitmap) } as u32)
            }),
            "AndroidBitmap_lockPixels" => handler!(|uc, args| {
                let (_env, guest_bitmap, pixels_out) = (args.u32(), args.u32(), args.u32());
                Ret::U32(lock_pixels(guest_bitmap, pixels_out) as u32)
            }),
            "AndroidBitmap_unlockPixels" => handler!(|uc, args| {
                let (_env, guest_bitmap) = (args.u32(), args.u32());
                Ret::U32(unlock_pixels(guest_bitmap) as u32)
            }),
            _ => None,
        }
    }

    fn lock_pixels(guest_bitmap: u32, pixels_out: u32) -> i32 {
        let host_env = jni_host::env();
        let host_bitmap = jni_host::to_host(guest_bitmap);
        if host_bitmap.is_null() {
            return unsafe { AndroidBitmap_lockPixels(host_env, host_bitmap, std::ptr::null_mut()) };
        }
        let mut info = BitmapInfo::default();
        let info_status = unsafe { AndroidBitmap_getInfo(host_env, host_bitmap, &mut info) };
        if info_status < 0 {
            return info_status;
        }
        let mut host_pixels: *mut c_void = std::ptr::null_mut();
        let pixels_slot = if pixels_out == 0 {
            std::ptr::null_mut()
        } else {
            &mut host_pixels
        };
        let lock_status = unsafe { AndroidBitmap_lockPixels(host_env, host_bitmap, pixels_slot) };
        if lock_status < 0 {
            return lock_status;
        }
        if pixels_out == 0 {
            return lock_status;
        }
        if host_pixels.is_null() {
            mem().write_u32(pixels_out, 0);
            return lock_status;
        }
        let byte_count = (info.stride as usize).saturating_mul(info.height as usize);
        let alloc_size = u32::try_from(byte_count.max(1)).unwrap_or(0);
        let guest_copy = if alloc_size == 0 {
            0
        } else {
            runtime::heap().malloc(alloc_size)
        };
        if guest_copy == 0 {
            unsafe { AndroidBitmap_unlockPixels(host_env, host_bitmap) };
            return ALLOCATION_FAILED;
        }
        if byte_count > 0 {
            unsafe {
                std::ptr::copy_nonoverlapping(host_pixels as *const u8, mem().host(guest_copy), byte_count);
            }
        }
        let global_ref = unsafe { ((**host_env).NewGlobalRef.unwrap())(host_env, host_bitmap) };
        LOCKED_BITMAPS
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .push(LockedBitmap {
                guest_bitmap,
                global_ref: global_ref as usize,
                host_pixels: host_pixels as usize,
                guest_copy,
                byte_count,
            });
        mem().write_u32(pixels_out, guest_copy);
        lock_status
    }

    fn unlock_pixels(guest_bitmap: u32) -> i32 {
        let host_env = jni_host::env();
        let host_bitmap = jni_host::to_host(guest_bitmap);
        if host_bitmap.is_null() {
            return unsafe { AndroidBitmap_unlockPixels(host_env, host_bitmap) };
        }
        let entry = {
            let mut locked = LOCKED_BITMAPS.lock().unwrap_or_else(|poison| poison.into_inner());
            let found = locked.iter().rposition(|item| {
                if item.global_ref != 0 {
                    unsafe {
                        ((**host_env).IsSameObject.unwrap())(host_env, item.global_ref as jobject, host_bitmap) != 0
                    }
                } else {
                    item.guest_bitmap == guest_bitmap
                }
            });
            found.map(|index| locked.remove(index))
        };
        if let Some(item) = entry {
            if item.byte_count > 0 && item.host_pixels != 0 {
                let guest_slice = unsafe { std::slice::from_raw_parts(mem().host(item.guest_copy), item.byte_count) };
                let host_slice =
                    unsafe { std::slice::from_raw_parts_mut(item.host_pixels as *mut u8, item.byte_count) };
                copy_if_changed(guest_slice, host_slice);
            }
            runtime::heap().free(item.guest_copy);
            if item.global_ref != 0 {
                unsafe { ((**host_env).DeleteGlobalRef.unwrap())(host_env, item.global_ref as jobject) };
            }
        }
        unsafe { AndroidBitmap_unlockPixels(host_env, host_bitmap) }
    }
}

#[cfg(target_os = "android")]
pub use host::handler;

#[cfg(not(target_os = "android"))]
pub fn handler(_name: &str) -> Option<Handler> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dirty_copy_skips_identical_buffers_and_flushes_edits() {
        let source = [1u8, 2, 3, 4];
        let mut unchanged = [1u8, 2, 3, 4];
        assert!(!copy_if_changed(&source, &mut unchanged));
        assert_eq!(unchanged, source);

        let edited = [9u8, 2, 3, 7];
        assert!(copy_if_changed(&edited, &mut unchanged));
        assert_eq!(unchanged, edited);
    }
}
