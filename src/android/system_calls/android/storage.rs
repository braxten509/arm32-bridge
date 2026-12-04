//! Android OBB scanner (`AObbInfo`) and storage manager (`AStorageManager`) bridges.
//!
//! Used by `super::host::handler` on Android builds. Uses `super::host` (`add`, `get`, `remove`,
//! `copy_string`), `crate::engine::{log, runtime}`, and `libandroid.so`.
//!
//! Asynchronous OBB mount/unmount callbacks run on Android Binder threads, so each registered
//! guest callback is wrapped in a host trampoline that acquires the guest lock and copies the
//! mounted filename into temporary guest memory for the duration of the callback.
//!
//! Main parts, in order: `libandroid` FFI declarations, `ObbCallback` tracking, `handler`
//! dispatch, and the host-to-guest callback trampoline.

use std::collections::HashMap;
use std::ffi::{c_char, c_void, CStr};
use std::sync::Mutex;

use super::host::{add, copy_string, get, remove};
use crate::engine::log;
use crate::engine::runtime::{self, call_guest, engine, hold_gil, mem, ArgSource, Handler, Ret};
use crate::handler;

type HostObbCallback = Option<extern "C" fn(*const c_char, i32, *mut c_void)>;

#[derive(Clone, Copy)]
struct ObbCallback {
    owner: u32,
    function: u32,
    data: u32,
}

#[derive(Default)]
struct CallbackTable {
    next: usize,
    entries: HashMap<usize, ObbCallback>,
}

static CALLBACKS: Mutex<Option<CallbackTable>> = Mutex::new(None);

#[link(name = "android")]
extern "C" {
    fn AObbScanner_getObbInfo(filename: *const c_char) -> *mut c_void;
    fn AObbInfo_delete(info: *mut c_void);
    fn AObbInfo_getPackageName(info: *mut c_void) -> *const c_char;
    fn AObbInfo_getVersion(info: *mut c_void) -> i32;
    fn AObbInfo_getFlags(info: *mut c_void) -> i32;
    fn AStorageManager_new() -> *mut c_void;
    fn AStorageManager_delete(manager: *mut c_void);
    fn AStorageManager_mountObb(
        manager: *mut c_void,
        filename: *const c_char,
        key: *const c_char,
        callback: HostObbCallback,
        data: *mut c_void,
    );
    fn AStorageManager_unmountObb(
        manager: *mut c_void,
        filename: *const c_char,
        force: i32,
        callback: HostObbCallback,
        data: *mut c_void,
    );
    fn AStorageManager_isObbMounted(manager: *mut c_void, filename: *const c_char) -> i32;
    fn AStorageManager_getMountedObbPath(manager: *mut c_void, filename: *const c_char) -> *const c_char;
}

/// Dispatches `AObb*` and `AStorageManager_*` calls from guest code.
pub(super) fn handler(name: &str) -> Option<Handler> {
    match name {
        "AObbScanner_getObbInfo" => handler!(|uc, args| {
            let filename = mem().host_or_null(args.u32()) as *const c_char;
            Ret::U32(add(unsafe { AObbScanner_getObbInfo(filename) }))
        }),
        "AObbInfo_delete" => handler!(|uc, args| {
            let info = remove(args.u32());
            if !info.is_null() {
                unsafe { AObbInfo_delete(info) };
            }
            Ret::Void
        }),
        "AObbInfo_getPackageName" => handler!(|uc, args| {
            let handle = args.u32();
            let info = get(handle);
            let package = if info.is_null() {
                std::ptr::null()
            } else {
                unsafe { AObbInfo_getPackageName(info) }
            };
            Ret::U32(copy_string(handle, package))
        }),
        "AObbInfo_getVersion" => handler!(|uc, args| {
            let info = get(args.u32());
            Ret::U32(if info.is_null() {
                0
            } else {
                (unsafe { AObbInfo_getVersion(info) }) as u32
            })
        }),
        "AObbInfo_getFlags" => handler!(|uc, args| {
            let info = get(args.u32());
            Ret::U32(if info.is_null() {
                0
            } else {
                (unsafe { AObbInfo_getFlags(info) }) as u32
            })
        }),
        "AStorageManager_new" => handler!(|uc, args| Ret::U32(add(unsafe { AStorageManager_new() }))),
        "AStorageManager_delete" => handler!(|uc, args| {
            let handle = args.u32();
            if let Some(table) = CALLBACKS.lock().unwrap_or_else(|poison| poison.into_inner()).as_mut() {
                table.entries.retain(|_, entry| entry.owner != handle);
            }
            let manager = remove(handle);
            if !manager.is_null() {
                runtime::without_gil(|| unsafe { AStorageManager_delete(manager) });
            }
            Ret::Void
        }),
        "AStorageManager_mountObb" => handler!(|uc, args| {
            let (handle, filename, key, function, data) = (args.u32(), args.u32(), args.u32(), args.u32(), args.u32());
            let manager = get(handle);
            if !manager.is_null() {
                let (callback, host_data) = register_callback(handle, function, data);
                unsafe {
                    AStorageManager_mountObb(
                        manager,
                        mem().host_or_null(filename).cast(),
                        mem().host_or_null(key).cast(),
                        callback,
                        host_data,
                    )
                };
            }
            Ret::Void
        }),
        "AStorageManager_unmountObb" => handler!(|uc, args| {
            let (handle, filename, force, function, data) =
                (args.u32(), args.u32(), args.i32(), args.u32(), args.u32());
            let manager = get(handle);
            if !manager.is_null() {
                let (callback, host_data) = register_callback(handle, function, data);
                unsafe {
                    AStorageManager_unmountObb(manager, mem().host_or_null(filename).cast(), force, callback, host_data)
                };
            }
            Ret::Void
        }),
        "AStorageManager_isObbMounted" => handler!(|uc, args| {
            let (manager, filename) = (get(args.u32()), mem().host_or_null(args.u32()).cast());
            Ret::U32(if manager.is_null() {
                0
            } else {
                (unsafe { AStorageManager_isObbMounted(manager, filename) }) as u32
            })
        }),
        "AStorageManager_getMountedObbPath" => handler!(|uc, args| {
            let (handle, filename) = (args.u32(), mem().host_or_null(args.u32()).cast());
            let manager = get(handle);
            let path = if manager.is_null() {
                std::ptr::null()
            } else {
                unsafe { AStorageManager_getMountedObbPath(manager, filename) }
            };
            Ret::U32(copy_string(handle, path))
        }),
        _ => None,
    }
}

fn register_callback(owner: u32, function: u32, data: u32) -> (HostObbCallback, *mut c_void) {
    if function == 0 {
        return (None, data as usize as *mut c_void);
    }
    let mut guard = CALLBACKS.lock().unwrap_or_else(|poison| poison.into_inner());
    let table = guard.get_or_insert_with(CallbackTable::default);
    table.next = table.next.wrapping_add(1).max(1);
    let token = table.next;
    table.entries.insert(token, ObbCallback { owner, function, data });
    (Some(obb_callback), token as *mut c_void)
}

extern "C" fn obb_callback(filename: *const c_char, state: i32, data: *mut c_void) {
    let token = data as usize;
    if token == 0 {
        return;
    }
    let Some(callback) = CALLBACKS
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .as_ref()
        .and_then(|table| table.entries.get(&token).copied())
    else {
        return;
    };
    let _guard = hold_gil();
    let uc = engine();
    let guest_filename = if filename.is_null() {
        0
    } else {
        let bytes = unsafe { CStr::from_ptr(filename) }.to_bytes().to_vec();
        runtime::heap().strdup(&bytes)
    };
    if let Err(error) = call_guest(uc, callback.function, &[guest_filename, state as u32, callback.data]) {
        log::line(&format!("[bridge] OBB callback failed: {error}"));
    }
    if guest_filename != 0 {
        runtime::heap().free(guest_filename);
    }
}
