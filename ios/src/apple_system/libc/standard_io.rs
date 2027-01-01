//! Standard I/O stream and path wrappers for 64-bit Apple games.
//!
//! Used by `super::register`. Uses `crate::apple_system::{heap, set_host_errno}`,
//! `crate::apple::services::paths::host_path_c`, `crate::loader::symbols::Registry`, and host `libc`.
//!
//! `getline` allocates and grows its buffer with the game's heap so `free` stays on the guest
//! allocator. As on Apple, it fails on a read error but keeps a last line that has no newline.
//!
//! Main parts, in order: constants, host declarations, stream lock guard, `register`, and the
//! stream and path wrappers.

use libc::c_char;

use super::apple_files::{self, AppleFile};
use crate::loader::symbols::Registry;

/// Starting allocation size for `getline` when the caller supplies no buffer.
const INITIAL_LINE_CAPACITY: usize = 128;
/// Apple `<stdio.h>` buffering modes for `setvbuf`.
const APPLE_IOFBF: i32 = 0;
const APPLE_IOLBF: i32 = 1;
const APPLE_IONBF: i32 = 2;

extern "C" {
    fn feof_unlocked(stream: *mut libc::FILE) -> i32;
    fn getc_unlocked(stream: *mut libc::FILE) -> i32;
    #[link_name = "rewind"]
    fn host_rewind(stream: *mut libc::FILE);
}

pub(super) fn register(registry: &mut Registry) {
    registry.function("fdopen", open_descriptor_stream as usize);
    registry.function("getline", read_line as usize);
    registry.function("getdelim", read_up_to as usize);
    registry.function("putc", put_character as usize);
    registry.function("remove", remove_path as usize);
    registry.function("rewind", rewind_stream as usize);
    registry.function("setvbuf", set_stream_buffer as usize);
    registry.function("ungetc", unget_character as usize);
}

extern "C" fn open_descriptor_stream(descriptor: i32, mode: *const c_char) -> *mut AppleFile {
    if mode.is_null() {
        crate::apple_system::set_host_errno(libc::EINVAL);
        return std::ptr::null_mut();
    }
    unsafe {
        let host = libc::fdopen(descriptor, mode);
        apple_files::wrap_host(host, apple_files::flags_from_mode(mode))
    }
}

extern "C" fn read_line(line_pointer: *mut *mut c_char, capacity_pointer: *mut usize, stream: *mut AppleFile) -> isize {
    read_up_to(line_pointer, capacity_pointer, i32::from(b'\n'), stream)
}

/// POSIX `getdelim` backed by the game's heap so callers can safely pass `*line_pointer` to `free`.
pub(super) extern "C" fn read_up_to(
    line_pointer: *mut *mut c_char,
    capacity_pointer: *mut usize,
    last: i32,
    stream: *mut AppleFile,
) -> isize {
    if line_pointer.is_null() || capacity_pointer.is_null() || stream.is_null() {
        crate::apple_system::set_host_errno(libc::EINVAL);
        return -1;
    }
    let Some(host_stream) = (unsafe { apple_files::host_stream(stream) }) else {
        crate::apple_system::set_host_errno(libc::EBADF);
        return -1;
    };
    let mut buffer = unsafe { *line_pointer } as *mut u8;
    let mut capacity = unsafe { *capacity_pointer };
    if buffer.is_null() || capacity == 0 {
        let grown = crate::apple_system::heap::realloc(buffer.cast(), INITIAL_LINE_CAPACITY) as *mut u8;
        if grown.is_null() {
            crate::apple_system::set_host_errno(libc::ENOMEM);
            return -1;
        }
        buffer = grown;
        capacity = INITIAL_LINE_CAPACITY;
        unsafe {
            *line_pointer = buffer.cast();
            *capacity_pointer = capacity;
        }
    }
    let _lock = unsafe { apple_files::HostLock::acquire(host_stream) };
    unsafe { apple_files::reconcile_guest_flags_unlocked(stream, host_stream) };
    let mut length = 0usize;
    let mut stream_failed = false;
    loop {
        let byte = unsafe { getc_unlocked(host_stream) };
        if byte == libc::EOF {
            // Not `ferror`: an error left over from an earlier call must not fail this one.
            stream_failed = unsafe { feof_unlocked(host_stream) } == 0;
            unsafe { apple_files::sync_end_and_error_unlocked(stream, host_stream) };
            break;
        }
        if length == isize::MAX as usize {
            unsafe { *buffer.add(length) = 0 };
            crate::apple_system::set_host_errno(libc::EOVERFLOW);
            return -1;
        }
        let Some(needed) = length.checked_add(2) else {
            unsafe { *buffer.add(length) = 0 };
            crate::apple_system::set_host_errno(libc::ENOMEM);
            return -1;
        };
        if needed > capacity {
            let new_capacity = capacity.saturating_mul(2).max(needed);
            let grown = crate::apple_system::heap::realloc(buffer.cast(), new_capacity) as *mut u8;
            if grown.is_null() {
                unsafe { *buffer.add(length) = 0 };
                crate::apple_system::set_host_errno(libc::ENOMEM);
                return -1;
            }
            buffer = grown;
            capacity = new_capacity;
            unsafe {
                *line_pointer = buffer.cast();
                *capacity_pointer = capacity;
            }
        }
        unsafe { *buffer.add(length) = byte as u8 };
        length += 1;
        if byte == last {
            break;
        }
    }
    unsafe { *buffer.add(length) = 0 };
    if length == 0 || stream_failed {
        return -1;
    }
    length as isize
}

extern "C" fn put_character(character: i32, stream: *mut AppleFile) -> i32 {
    if stream.is_null() {
        crate::apple_system::set_host_errno(libc::EINVAL);
        return libc::EOF;
    }
    unsafe { apple_files::ios_fputc(character, stream) }
}

extern "C" fn remove_path(path: *const c_char) -> i32 {
    if path.is_null() {
        crate::apple_system::set_host_errno(libc::EFAULT);
        return -1;
    }
    unsafe {
        let mapped = crate::apple::services::paths::host_path_c(path);
        libc::remove(mapped.as_ptr())
    }
}

extern "C" fn rewind_stream(stream: *mut AppleFile) {
    let Some(host) = (unsafe { apple_files::host_stream(stream) }) else {
        return;
    };
    unsafe {
        let _lock = apple_files::HostLock::acquire(host);
        host_rewind(host);
        apple_files::clear_flags(stream, true);
    }
}

extern "C" fn set_stream_buffer(stream: *mut AppleFile, buffer: *mut c_char, mode: i32, size: usize) -> i32 {
    if stream.is_null() {
        crate::apple_system::set_host_errno(libc::EINVAL);
        return -1;
    }
    let Some(host) = (unsafe { apple_files::host_stream(stream) }) else {
        crate::apple_system::set_host_errno(libc::EBADF);
        return -1;
    };
    let host_mode = match mode {
        APPLE_IOFBF => libc::_IOFBF,
        APPLE_IOLBF => libc::_IOLBF,
        APPLE_IONBF => libc::_IONBF,
        _ => {
            crate::apple_system::set_host_errno(libc::EINVAL);
            return -1;
        }
    };
    let _lock = unsafe { apple_files::HostLock::acquire(host) };
    let result = unsafe { libc::setvbuf(host, buffer, host_mode, size) };
    if result == 0 {
        unsafe { apple_files::note_buffering(stream, host_mode) };
    }
    result
}

extern "C" fn unget_character(character: i32, stream: *mut AppleFile) -> i32 {
    if stream.is_null() {
        crate::apple_system::set_host_errno(libc::EINVAL);
        return libc::EOF;
    }
    let Some(host) = (unsafe { apple_files::host_stream(stream) }) else {
        crate::apple_system::set_host_errno(libc::EBADF);
        return libc::EOF;
    };
    let _lock = unsafe { apple_files::HostLock::acquire(host) };
    unsafe { apple_files::reconcile_guest_flags_unlocked(stream, host) };
    let result = unsafe { libc::ungetc(character, host) };
    if result != libc::EOF {
        unsafe { apple_files::clear_flags(stream, false) };
    }
    result
}
