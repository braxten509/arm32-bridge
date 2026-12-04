//! Dynamic linker stand-ins: `dladdr`, `dlopen`, `dlsym`, and dyld image callbacks.
//!
//! Used by `super::register` when initializing Apple system symbols. Uses `crate::loader` to
//! query the loaded main executable image and symbol table, `crate::apple_objects::runtime::cstr`
//! for C strings, and `crate::apple::services::paths` for the simulated executable path.
//!
//! Main parts, in order: loader constants, `DynamicLinkInfo` C layout, `register`, and private
//! `dl*` and dyld callback implementations.

use crate::loader::symbols::{leak_cstr, lookup, Registry};
use std::sync::OnceLock;

const SHARED_STANDIN_HANDLE: usize = 1;
const LIBRARY_NOT_FOUND: i32 = -1;

#[repr(C)]
struct DynamicLinkInfo {
    file_name: usize,
    file_base: usize,
    symbol_name: usize,
    symbol_address: usize,
}

/// Registers dynamic loader and dyld image notification symbols.
pub(super) fn register(registry: &mut Registry) {
    registry.function("dladdr", ios_dladdr as usize);
    registry.function("dlopen", ios_dlopen as usize);
    registry.function("dlsym", ios_dlsym as usize);
    registry.function("_dyld_register_func_for_add_image", dyld_register_add_image as usize);
    registry.function(
        "_dyld_register_func_for_remove_image",
        dyld_register_remove_image as usize,
    );
    registry.function("NSVersionOfLinkTimeLibrary", ns_version_of_link_time_library as usize);
}

extern "C" fn ios_dladdr(address: usize, info: *mut DynamicLinkInfo) -> i32 {
    let Some(loaded) = crate::loader::try_loaded() else {
        return 0;
    };
    if address < loaded.start || address >= loaded.end {
        return 0;
    }
    static PATH: OnceLock<usize> = OnceLock::new();
    let path = *PATH.get_or_init(|| leak_cstr(&crate::apple::services::paths::apple_executable_path()));
    unsafe {
        *info = DynamicLinkInfo {
            file_name: path,
            file_base: loaded.start,
            symbol_name: 0,
            symbol_address: 0,
        };
    }
    1
}

extern "C" fn ios_dlopen(path: *const libc::c_char, _mode: i32) -> usize {
    let path = unsafe { crate::apple_objects::runtime::cstr(path as usize) };
    crate::log!("dlopen {path}: handing back our shared stand-in");
    SHARED_STANDIN_HANDLE
}

extern "C" fn ios_dlsym(_handle: usize, name: *const libc::c_char) -> usize {
    let name = unsafe { crate::apple_objects::runtime::cstr(name as usize) };
    match lookup(&format!("_{name}")) {
        Some((address, _)) => address,
        None => {
            crate::log!("dlsym {name}: not available");
            0
        }
    }
}

extern "C" fn dyld_register_add_image(callback: usize) {
    let Some(loaded) = crate::loader::try_loaded() else {
        return;
    };
    let handler: extern "C" fn(usize, isize) = unsafe { std::mem::transmute(callback) };
    handler(loaded.start, loaded.slide as isize);
}

extern "C" fn dyld_register_remove_image(_callback: usize) {}

extern "C" fn ns_version_of_link_time_library(name: *const libc::c_char) -> i32 {
    let name = unsafe { crate::apple_objects::runtime::cstr(name as usize) };
    crate::log!("NSVersionOfLinkTimeLibrary {name}: answered -1");
    LIBRARY_NOT_FOUND
}
