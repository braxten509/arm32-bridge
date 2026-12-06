//! `libandroid` asset, configuration, OBB, storage, hardware-buffer, and platform bridges.
//!
//! Used by `super::handler_for`, `super::phone_handles`, and `super::activity` (for
//! `asset_manager_handle`). Uses `crate::engine::runtime`, `super::jni_host`, `libandroid.so`,
//! and its submodules (`configuration`, `hardware_buffer`, `platform`, `storage`).
//!
//! Host `AAssetManager`, `AAsset`, `AAssetDir`, `AConfiguration`, `AObbInfo`, and
//! `AStorageManager` pointers are 64-bit, so the guest receives opaque 32-bit handles backed by
//! `Assets` and reads data straight into guest memory.
//!
//! Main parts, in order: submodules, `NAMES` export list, Android-only `host` module (`Assets`
//! handle table and asset `handler`), and PC stubs.

#[cfg(target_os = "android")]
mod configuration;
#[cfg(target_os = "android")]
pub(super) mod hardware_buffer;
#[cfg(target_os = "android")]
mod platform;
#[cfg(target_os = "android")]
mod storage;

#[cfg(not(target_os = "android"))]
use crate::engine::runtime::Handler;

/// Functions handled here. Only the phone build has them; the PC tool's
/// `imports` report counts them as handled.
pub const NAMES: &[&str] = &[
    "AAssetManager_fromJava",
    "AAssetManager_open",
    "AAssetManager_openDir",
    "AAssetDir_getNextFileName",
    "AAssetDir_rewind",
    "AAssetDir_close",
    "AAsset_read",
    "AAsset_seek",
    "AAsset_seek64",
    "AAsset_getLength",
    "AAsset_getLength64",
    "AAsset_getRemainingLength",
    "AAsset_getRemainingLength64",
    "AAsset_getBuffer",
    "AAsset_openFileDescriptor",
    "AAsset_openFileDescriptor64",
    "AAsset_isAllocated",
    "AAsset_close",
    "AConfiguration_new",
    "AConfiguration_delete",
    "AConfiguration_fromAssetManager",
    "AConfiguration_copy",
    "AConfiguration_diff",
    "AConfiguration_match",
    "AConfiguration_isBetterThan",
    "AConfiguration_getOrientation",
    "AConfiguration_getLanguage",
    "AConfiguration_getCountry",
    "AConfiguration_getSdkVersion",
    "AConfiguration_getDensity",
    "AConfiguration_getKeyboard",
    "AConfiguration_getKeysHidden",
    "AConfiguration_getNavigation",
    "AConfiguration_getNavHidden",
    "AConfiguration_getTouchscreen",
    "AConfiguration_getScreenSize",
    "AConfiguration_getScreenLong",
    "AConfiguration_getScreenWidthDp",
    "AConfiguration_getScreenHeightDp",
    "AConfiguration_getSmallestScreenWidthDp",
    "AConfiguration_getLayoutDirection",
    "AConfiguration_getUiModeType",
    "AConfiguration_getUiModeNight",
    "AConfiguration_getMcc",
    "AConfiguration_getMnc",
    "AConfiguration_setOrientation",
    "AConfiguration_setLanguage",
    "AConfiguration_setCountry",
    "AConfiguration_setSdkVersion",
    "AConfiguration_setDensity",
    "AConfiguration_setKeyboard",
    "AConfiguration_setKeysHidden",
    "AConfiguration_setNavigation",
    "AConfiguration_setNavHidden",
    "AConfiguration_setTouchscreen",
    "AConfiguration_setScreenSize",
    "AConfiguration_setScreenLong",
    "AConfiguration_setScreenWidthDp",
    "AConfiguration_setScreenHeightDp",
    "AConfiguration_setSmallestScreenWidthDp",
    "AConfiguration_setLayoutDirection",
    "AConfiguration_setUiModeType",
    "AConfiguration_setUiModeNight",
    "AConfiguration_setMcc",
    "AConfiguration_setMnc",
    "AObbScanner_getObbInfo",
    "AObbInfo_delete",
    "AObbInfo_getPackageName",
    "AObbInfo_getVersion",
    "AObbInfo_getFlags",
    "AStorageManager_new",
    "AStorageManager_delete",
    "AStorageManager_mountObb",
    "AStorageManager_unmountObb",
    "AStorageManager_isObbMounted",
    "AStorageManager_getMountedObbPath",
    "AChoreographer_getInstance",
    "AChoreographer_postFrameCallback",
    "AChoreographer_postFrameCallbackDelayed",
    "AChoreographer_postFrameCallback64",
    "AChoreographer_postFrameCallbackDelayed64",
    "AHardwareBuffer_acquire",
    "AHardwareBuffer_allocate",
    "AHardwareBuffer_describe",
    "AHardwareBuffer_fromHardwareBuffer",
    "AHardwareBuffer_getNativeHandle",
    "AHardwareBuffer_lock",
    "AHardwareBuffer_recvHandleFromUnixSocket",
    "AHardwareBuffer_release",
    "AHardwareBuffer_sendHandleToUnixSocket",
    "AHardwareBuffer_toHardwareBuffer",
    "AHardwareBuffer_unlock",
    "ASharedMemory_create",
    "ASharedMemory_dupFromJava",
    "ASharedMemory_getSize",
    "ASharedMemory_setProt",
    "ASurfaceTexture_acquireANativeWindow",
    "ASurfaceTexture_attachToGLContext",
    "ASurfaceTexture_detachFromGLContext",
    "ASurfaceTexture_fromSurfaceTexture",
    "ASurfaceTexture_getTimestamp",
    "ASurfaceTexture_getTransformMatrix",
    "ASurfaceTexture_release",
    "ASurfaceTexture_updateTexImage",
    "ATrace_beginSection",
    "ATrace_endSection",
    "ATrace_isEnabled",
    "android_getaddrinfofornetwork",
    "android_setprocnetwork",
    "android_setsocknetwork",
];

#[cfg(target_os = "android")]
mod host {
    use std::collections::HashMap;
    use std::ffi::c_void;

    use super::super::jni_host;
    use super::{configuration, hardware_buffer, platform, storage};
    use crate::engine::runtime::{self, mem, shared, ArgSource, Handler, Ret};
    use crate::handler;

    const HANDLE_BASE: u32 = 0xDC00_0000;

    #[link(name = "android")]
    extern "C" {
        fn AAssetManager_fromJava(env: *mut jni_sys::JNIEnv, manager: jni_sys::jobject) -> *mut c_void;
        fn AAssetManager_open(manager: *mut c_void, name: *const libc::c_char, mode: i32) -> *mut c_void;
        fn AAssetManager_openDir(manager: *mut c_void, name: *const libc::c_char) -> *mut c_void;
        fn AAssetDir_getNextFileName(directory: *mut c_void) -> *const libc::c_char;
        fn AAssetDir_rewind(directory: *mut c_void);
        fn AAssetDir_close(directory: *mut c_void);
        fn AAsset_read(asset: *mut c_void, buffer: *mut c_void, count: usize) -> i32;
        fn AAsset_seek(asset: *mut c_void, offset: libc::off_t, whence: i32) -> libc::off_t;
        fn AAsset_seek64(asset: *mut c_void, offset: i64, whence: i32) -> i64;
        fn AAsset_getLength(asset: *mut c_void) -> libc::off_t;
        fn AAsset_getLength64(asset: *mut c_void) -> i64;
        fn AAsset_getRemainingLength(asset: *mut c_void) -> libc::off_t;
        fn AAsset_getRemainingLength64(asset: *mut c_void) -> i64;
        fn AAsset_getBuffer(asset: *mut c_void) -> *const c_void;
        fn AAsset_openFileDescriptor(asset: *mut c_void, start: *mut libc::off_t, length: *mut libc::off_t) -> i32;
        fn AAsset_openFileDescriptor64(asset: *mut c_void, start: *mut i64, length: *mut i64) -> i32;
        fn AAsset_isAllocated(asset: *mut c_void) -> i32;
        fn AAsset_close(asset: *mut c_void);
    }

    #[derive(Default)]
    pub struct Assets {
        objects: HashMap<u32, usize>,
        next: u32,
        /// Guest buffer copies made by `AAsset_getBuffer`, freed on close.
        copies: HashMap<u32, u32>,
        /// Deduplicated guest strings owned by each handle (directory names, OBB paths), freed on close.
        strings: HashMap<u32, HashMap<Vec<u8>, u32>>,
    }

    pub(super) fn add(object: *mut c_void) -> u32 {
        if object.is_null() {
            return 0;
        }
        let mut shared = shared();
        let assets = &mut shared.state.assets;
        assets.next += 4;
        let handle = HANDLE_BASE + assets.next;
        assets.objects.insert(handle, object as usize);
        handle
    }

    /// The guest handle for a host `AAssetManager` (NativeActivity hands the game one).
    pub fn asset_manager_handle(manager: *mut c_void) -> u32 {
        add(manager)
    }

    pub(super) fn get(handle: u32) -> *mut c_void {
        shared().state.assets.objects.get(&handle).copied().unwrap_or(0) as *mut c_void
    }

    pub(super) fn remove(handle: u32) -> *mut c_void {
        let mut shared = shared();
        let assets = &mut shared.state.assets;
        if let Some(copy) = assets.copies.remove(&handle) {
            runtime::heap().free(copy);
        }
        if let Some(strings) = assets.strings.remove(&handle) {
            for copy in strings.into_values() {
                runtime::heap().free(copy);
            }
        }
        assets.objects.remove(&handle).unwrap_or(0) as *mut c_void
    }

    pub(super) fn copy_string(handle: u32, text: *const libc::c_char) -> u32 {
        if text.is_null() {
            return 0;
        }
        let bytes = unsafe { std::ffi::CStr::from_ptr(text) }.to_bytes().to_vec();
        if let Some(&existing) = shared()
            .state
            .assets
            .strings
            .get(&handle)
            .and_then(|table| table.get(&bytes))
        {
            return existing;
        }
        let copy = runtime::heap().strdup(&bytes);
        shared()
            .state
            .assets
            .strings
            .entry(handle)
            .or_default()
            .insert(bytes, copy);
        copy
    }

    /// Dispatches `libandroid` asset, configuration, OBB, storage, hardware-buffer, and platform calls.
    pub fn handler(name: &str) -> Option<Handler> {
        asset_handler(name)
            .or_else(|| configuration::handler(name))
            .or_else(|| storage::handler(name))
            .or_else(|| hardware_buffer::handler(name))
            .or_else(|| platform::handler(name))
    }

    fn asset_handler(name: &str) -> Option<Handler> {
        match name {
            "AAssetManager_fromJava" => handler!(|uc, args| {
                let (_env, manager) = (args.u32(), args.u32());
                let env = jni_host::env();
                Ret::U32(add(unsafe { AAssetManager_fromJava(env, jni_host::to_host(manager)) }))
            }),
            "AAssetManager_open" => handler!(|uc, args| {
                let (manager, name, mode) = (args.u32(), args.u32(), args.i32());
                let name = mem().host(name) as *const libc::c_char;
                Ret::U32(add(unsafe { AAssetManager_open(get(manager), name, mode) }))
            }),
            "AAssetManager_openDir" => handler!(|uc, args| {
                let (manager, name) = (args.u32(), args.u32());
                let name = mem().host(name) as *const libc::c_char;
                Ret::U32(add(unsafe { AAssetManager_openDir(get(manager), name) }))
            }),
            "AAssetDir_getNextFileName" => handler!(|uc, args| {
                let directory = args.u32();
                let name = unsafe { AAssetDir_getNextFileName(get(directory)) };
                Ret::U32(copy_string(directory, name))
            }),
            "AAssetDir_rewind" => handler!(|uc, args| {
                let directory = get(args.u32());
                if !directory.is_null() {
                    unsafe { AAssetDir_rewind(directory) };
                }
                Ret::Void
            }),
            "AAssetDir_close" => handler!(|uc, args| {
                let directory = remove(args.u32());
                if !directory.is_null() {
                    unsafe { AAssetDir_close(directory) };
                }
                Ret::Void
            }),
            "AAsset_read" => handler!(|uc, args| {
                let (asset, buffer, count) = (args.u32(), args.u32(), args.u32());
                Ret::U32(unsafe { AAsset_read(get(asset), mem().host(buffer).cast(), count as usize) } as u32)
            }),
            "AAsset_seek" => handler!(|uc, args| {
                let (asset, offset, whence) = (args.u32(), args.i32(), args.i32());
                Ret::U32(unsafe { AAsset_seek(get(asset), offset as libc::off_t, whence) } as u32)
            }),
            "AAsset_seek64" => handler!(|uc, args| {
                let (asset, offset, whence) = (args.u32(), args.i64(), args.i32());
                Ret::U64(unsafe { AAsset_seek64(get(asset), offset, whence) } as u64)
            }),
            "AAsset_getLength" => handler!(|uc, args| Ret::U32(unsafe { AAsset_getLength(get(args.u32())) } as u32)),
            "AAsset_getLength64" => {
                handler!(|uc, args| Ret::U64(unsafe { AAsset_getLength64(get(args.u32())) } as u64))
            }
            "AAsset_getRemainingLength" => {
                handler!(|uc, args| Ret::U32(unsafe { AAsset_getRemainingLength(get(args.u32())) } as u32))
            }
            "AAsset_getRemainingLength64" => {
                handler!(|uc, args| Ret::U64(unsafe { AAsset_getRemainingLength64(get(args.u32())) } as u64))
            }
            "AAsset_isAllocated" => {
                handler!(|uc, args| Ret::U32(unsafe { AAsset_isAllocated(get(args.u32())) } as u32))
            }
            "AAsset_getBuffer" => handler!(|uc, args| {
                let asset = args.u32();
                if let Some(&existing) = shared().state.assets.copies.get(&asset) {
                    return Ret::U32(existing);
                }
                let length = unsafe { AAsset_getLength(get(asset)) } as u32;
                let data = unsafe { AAsset_getBuffer(get(asset)) } as *const u8;
                if data.is_null() {
                    return Ret::U32(0);
                }
                let copy = runtime::heap().malloc(length.max(1));
                unsafe { std::ptr::copy_nonoverlapping(data, mem().host(copy), length as usize) };
                if let Some(old) = shared().state.assets.copies.insert(asset, copy) {
                    runtime::heap().free(old);
                }
                Ret::U32(copy)
            }),
            "AAsset_openFileDescriptor" => handler!(|uc, args| {
                let (asset, start_out, length_out) = (args.u32(), args.u32(), args.u32());
                let (mut start, mut length): (libc::off_t, libc::off_t) = (0, 0);
                let descriptor = unsafe { AAsset_openFileDescriptor(get(asset), &mut start, &mut length) };
                if descriptor >= 0 {
                    if start_out != 0 {
                        mem().write_u32(start_out, start as u32);
                    }
                    if length_out != 0 {
                        mem().write_u32(length_out, length as u32);
                    }
                }
                Ret::U32(descriptor as u32)
            }),
            "AAsset_openFileDescriptor64" => handler!(|uc, args| {
                let (asset, start_out, length_out) = (args.u32(), args.u32(), args.u32());
                let (mut start, mut length) = (0i64, 0i64);
                let descriptor = unsafe { AAsset_openFileDescriptor64(get(asset), &mut start, &mut length) };
                if descriptor >= 0 {
                    if start_out != 0 {
                        mem().write_u64(start_out, start as u64);
                    }
                    if length_out != 0 {
                        mem().write_u64(length_out, length as u64);
                    }
                }
                Ret::U32(descriptor as u32)
            }),
            "AAsset_close" => handler!(|uc, args| {
                let asset = remove(args.u32());
                if !asset.is_null() {
                    unsafe { AAsset_close(asset) };
                }
                Ret::Void
            }),
            _ => None,
        }
    }
}

#[cfg(target_os = "android")]
pub use host::{asset_manager_handle, handler, Assets};

#[cfg(not(target_os = "android"))]
#[derive(Default)]
pub struct Assets;

#[cfg(not(target_os = "android"))]
pub fn handler(_name: &str) -> Option<Handler> {
    None
}
