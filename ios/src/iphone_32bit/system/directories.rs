//! Darwin 32-bit directory stream calls (`opendir`, `readdir`, `readdir_r`, `closedir`, etc.).
//!
//! Used by `super::register` and tested by `crate::iphone_32bit::darwin_abi_tests`. Uses host
//! `libc` directory streams, `crate::apple_system::host_errno`, and `arm32_bridge::engine::{runtime,
//! apple_error_numbers}`.
//!
//! Each guest `DIR` allocation holds an embedded 64-bit-inode `struct dirent` buffer while the
//! host `libc::DIR` pointer stays in a host lookup table.
//!
//! Main parts, in order: layout constants, `register`, and directory table / `dirent` helpers.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use arm32_bridge::engine::apple_error_numbers::darwin_errno;
use arm32_bridge::engine::runtime::{mem, ArgSource, Ret, Uc};
use arm32_bridge::handler;

use super::super::{alloc, free, function};
use super::{checked, host_cstring, host_errno, set_errno_from_host};

/// Darwin 64-bit-inode `struct dirent`: `d_ino`, `d_seekoff`, `d_reclen`, `d_namlen`, `d_type`, `d_name[1024]`.
const DIRENT_SIZE: u32 = 1048;
/// Offset inside a guest `DIR` block where `readdir` stores its returned `struct dirent`.
const DIRECTORY_ENTRY_OFFSET: u32 = 8;
const MAX_NAME_LENGTH: usize = 1023;
const DIRENT_NAME_OFFSET: usize = 21;
const DARWIN_EBADF: u32 = 9;

/// Registers Darwin directory-iteration C functions (`opendir` through `seekdir`).
pub(super) fn register() {
    function(
        "opendir",
        handler!(|uc, args| {
            let path = args.u32();
            let mapped = unsafe { crate::apple::services::paths::host_zone_read_path_bytes(host_cstring(path)) };
            guest_directory(uc, unsafe { libc::opendir(mapped.as_ptr()) })
        })
        .unwrap(),
    );
    function(
        "fdopendir",
        handler!(|uc, args| {
            let descriptor = args.i32();
            guest_directory(uc, unsafe { libc::fdopendir(descriptor) })
        })
        .unwrap(),
    );
    function(
        "readdir",
        handler!(|uc, args| {
            let directory = args.u32();
            let Some(host) = host_directory(directory) else {
                mem().write_u32(uc.get_data().errno_slot, DARWIN_EBADF);
                return Ret::U32(0);
            };
            match next_entry(host) {
                Some(entry) => {
                    write_dirent(directory + DIRECTORY_ENTRY_OFFSET, &entry);
                    Ret::U32(directory + DIRECTORY_ENTRY_OFFSET)
                }
                None => {
                    if host_errno() != 0 {
                        set_errno_from_host(uc);
                    }
                    Ret::U32(0)
                }
            }
        })
        .unwrap(),
    );
    // readdir_r(directory, entry, &result): 0 with *result set to entry, or NULL at the end.
    function(
        "readdir_r",
        handler!(|uc, args| {
            let (directory, out, result) = (args.u32(), args.u32(), args.u32());
            let Some(host) = host_directory(directory) else {
                return Ret::U32(DARWIN_EBADF);
            };
            match next_entry(host) {
                Some(entry) => {
                    write_dirent(out, &entry);
                    mem().write_u32(result, out);
                    Ret::U32(0)
                }
                None => {
                    mem().write_u32(result, 0);
                    Ret::U32(darwin_errno(host_errno()) as u32)
                }
            }
        })
        .unwrap(),
    );
    function(
        "closedir",
        handler!(|uc, args| {
            let directory = args.u32();
            let host = open_directories()
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .remove(&directory);
            let Some(host) = host else {
                mem().write_u32(uc.get_data().errno_slot, DARWIN_EBADF);
                return Ret::U32(u32::MAX);
            };
            free(directory);
            checked(uc, unsafe { libc::closedir(host as *mut libc::DIR) } as i64)
        })
        .unwrap(),
    );
    function(
        "rewinddir",
        handler!(|uc, args| {
            if let Some(host) = host_directory(args.u32()) {
                unsafe { libc::rewinddir(host) };
            }
            Ret::U32(0)
        })
        .unwrap(),
    );
    function(
        "dirfd",
        handler!(|uc, args| match host_directory(args.u32()) {
            Some(host) => checked(uc, unsafe { libc::dirfd(host) } as i64),
            None => Ret::U32(u32::MAX),
        })
        .unwrap(),
    );
    // telldir(directory) -> long; seekdir(directory, long).
    function(
        "telldir",
        handler!(|uc, args| Ret::U32(
            host_directory(args.u32()).map_or(u32::MAX, |host| unsafe { libc::telldir(host) } as u32)
        ))
        .unwrap(),
    );
    function(
        "seekdir",
        handler!(|uc, args| {
            let (directory, position) = (args.u32(), args.i32());
            if let Some(host) = host_directory(directory) {
                unsafe { libc::seekdir(host, position as libc::c_long) };
            }
            Ret::U32(0)
        })
        .unwrap(),
    );
}

fn open_directories() -> &'static Mutex<HashMap<u32, usize>> {
    static OPEN: OnceLock<Mutex<HashMap<u32, usize>>> = OnceLock::new();
    OPEN.get_or_init(Default::default)
}

fn host_directory(directory: u32) -> Option<*mut libc::DIR> {
    open_directories()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&directory)
        .map(|&pointer| pointer as *mut libc::DIR)
}

/// Allocates a guest `DIR` wrapper for `host`, returning `0` and setting errno when `host` is null.
fn guest_directory(uc: &Uc, host: *mut libc::DIR) -> Ret {
    if host.is_null() {
        set_errno_from_host(uc);
        return Ret::U32(0);
    }
    let directory = alloc(DIRECTORY_ENTRY_OFFSET + DIRENT_SIZE);
    open_directories()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(directory, host as usize);
    Ret::U32(directory)
}

fn write_dirent(out: u32, entry: &libc::dirent) {
    let name = unsafe { std::ffi::CStr::from_ptr(entry.d_name.as_ptr()) }.to_bytes();
    let name = &name[..name.len().min(MAX_NAME_LENGTH)];
    let memory = mem();
    memory.write_u64(out, entry.d_ino);
    memory.write_u64(out + 8, entry.d_off as u64);
    memory.write_u16(out + 16, ((DIRENT_NAME_OFFSET + name.len() + 1 + 3) & !3) as u16);
    memory.write_u16(out + 18, name.len() as u16);
    // DT_* numbers match between Linux and Darwin.
    memory.write_u8(out + 20, entry.d_type);
    memory.write_bytes(out + DIRENT_NAME_OFFSET as u32, name);
    memory.write_u8(out + DIRENT_NAME_OFFSET as u32 + name.len() as u32, 0);
}

/// Reads the next host entry (`None` at end-of-stream or error, distinguished by host errno).
fn next_entry(host: *mut libc::DIR) -> Option<libc::dirent> {
    unsafe {
        *crate::apple_system::host_errno() = 0;
        libc::readdir(host).as_ref().copied()
    }
}
