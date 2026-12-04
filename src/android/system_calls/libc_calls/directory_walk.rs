//! Directory descriptors and sorting for ARM32 callers.
//! The libc dispatcher shares its directory handles and ARM32 dirent layout with readdir.
//! dirfd and fdopendir connect descriptors to streams, alphasort compares names, and
//! file_tree_stream handles operations that call back into guest code.

use super::files_directories::{directory_handle, DIRENT_NAME};
use super::{checked, host_text, set_errno, sync_errno};
use crate::engine::runtime::{mem, shared, ArgSource, Handler, Ret};
use crate::handler;

pub(super) fn handler(name: &str) -> Option<Handler> {
    match name {
        "dirfd" => handler!(|uc, args| {
            let handle = args.u32();
            let Some(&(directory, _)) = shared().state.directories.get(&handle) else {
                set_errno(uc, libc::EINVAL);
                return Ret::U32(u32::MAX);
            };
            checked(uc, unsafe { libc::dirfd(directory as *mut libc::DIR) } as i64)
        }),
        "fdopendir" => handler!(|uc, args| {
            let directory = unsafe { libc::fdopendir(args.i32()) };
            if directory.is_null() {
                sync_errno(uc);
                return Ret::U32(0);
            }
            directory_handle(uc, directory)
        }),
        "alphasort" | "alphasort64" => handler!(|uc, args| {
            let (first_pointer, second_pointer) = (args.u32(), args.u32());
            let memory = mem();
            let first = memory.read_u32(first_pointer);
            let second = memory.read_u32(second_pointer);
            let left = host_text(first + DIRENT_NAME);
            let right = host_text(second + DIRENT_NAME);
            Ret::U32(unsafe { libc::strcoll(left, right) } as u32)
        }),
        _ => super::file_tree_stream::handler(name),
    }
}
