//! `<stdio_ext.h>`, 64-bit `fpos64_t`/`funopen64`, and `fmemopen` `FILE*` handlers.
//!
//! Used by `super::handler` and `super::stdio_streams` (forced error tracking). Uses
//! `super::stdio_streams` (`host_file`, `register_file`), `super::memory_streams`, `super`
//! errno helpers, `super::super::HostFile`, and `crate::engine::runtime`.
//!
//! Main parts, in order: constants, types, forced-error state, host FFI declarations, `handler`
//! dispatch, forced-error helpers, and `funopen64` custom-stream backends.

use std::collections::HashSet;
use std::ffi::{c_char, c_int, c_void};
use std::sync::Mutex;

use super::super::HostFile;
use super::memory_streams::sync_all_memory_streams;
use super::stdio_header::{reconcile_guest_clearerr, sync_all_open_file_flags, sync_file_flags};
use super::stdio_streams::{host_file, register_file};
use super::{checked, host_text, set_errno, sync_errno};
use crate::engine::runtime::{self, call_guest, call_guest_with, engine, mem, Arg, ArgSource, Handler, Ret};
use crate::handler;

const DEFAULT_DESCRIPTOR_BUFFER_SIZE: u32 = 1024;
const LOCKING_INTERNAL: i32 = 1;

struct CustomStream64Callbacks {
    cookie: u32,
    read_function: u32,
    write_function: u32,
    seek_function: u32,
    close_function: u32,
}

#[cfg(not(target_os = "android"))]
#[repr(C)]
struct CookieIoFunctions {
    read: Option<extern "C" fn(*mut c_void, *mut c_char, usize) -> isize>,
    write: Option<extern "C" fn(*mut c_void, *const c_char, usize) -> isize>,
    seek: Option<extern "C" fn(*mut c_void, *mut i64, c_int) -> c_int>,
    close: Option<extern "C" fn(*mut c_void) -> c_int>,
}

static FORCED_STREAM_ERRORS: Mutex<Option<HashSet<u32>>> = Mutex::new(None);

extern "C" {
    fn __fbufsize(stream: *mut libc::FILE) -> usize;
    fn __flbf(stream: *mut libc::FILE) -> c_int;
    fn __fpending(stream: *mut libc::FILE) -> usize;
    fn __freadable(stream: *mut libc::FILE) -> c_int;
    fn __freading(stream: *mut libc::FILE) -> c_int;
    fn __fsetlocking(stream: *mut libc::FILE, locking_type: c_int) -> c_int;
    fn __fwritable(stream: *mut libc::FILE) -> c_int;
    fn __fwriting(stream: *mut libc::FILE) -> c_int;
    fn _flushlbf();
    fn fmemopen(buffer: *mut c_void, size: usize, mode: *const c_char) -> *mut libc::FILE;
}

#[cfg(target_os = "android")]
extern "C" {
    fn fpurge(stream: *mut libc::FILE) -> c_int;
    fn __fseterr(stream: *mut libc::FILE);
    fn funopen(
        cookie: *const c_void,
        read_function: Option<extern "C" fn(*mut c_void, *mut c_char, c_int) -> c_int>,
        write_function: Option<extern "C" fn(*mut c_void, *const c_char, c_int) -> c_int>,
        seek_function: Option<extern "C" fn(*mut c_void, libc::off_t, c_int) -> libc::off_t>,
        close_function: Option<extern "C" fn(*mut c_void) -> c_int>,
    ) -> *mut libc::FILE;
}

#[cfg(not(target_os = "android"))]
extern "C" {
    fn __fpurge(stream: *mut libc::FILE);
    fn fopencookie(cookie: *mut c_void, mode: *const c_char, functions: CookieIoFunctions) -> *mut libc::FILE;
}

/// Dispatches `<stdio_ext.h>`, 64-bit `fgetpos64`/`fsetpos64`/`funopen64`, and `fmemopen`.
pub(super) fn handler(name: &str) -> Option<Handler> {
    match name {
        "__fbufsize" => handler!(|uc, args| {
            Ret::U32(match host_file(args.u32()) {
                Some(HostFile::Stream(stream)) => unsafe { __fbufsize(stream as *mut libc::FILE) as u32 },
                Some(HostFile::Descriptor(_)) => DEFAULT_DESCRIPTOR_BUFFER_SIZE,
                None => 0,
            })
        }),
        "__flbf" => handler!(|uc, args| {
            Ret::U32(match host_file(args.u32()) {
                Some(HostFile::Stream(stream)) => unsafe { __flbf(stream as *mut libc::FILE) as u32 },
                Some(HostFile::Descriptor(fd)) => u32::from(fd == 1),
                None => 0,
            })
        }),
        "__fpending" => handler!(|uc, args| {
            Ret::U32(match host_file(args.u32()) {
                Some(HostFile::Stream(stream)) => unsafe { __fpending(stream as *mut libc::FILE) as u32 },
                _ => 0,
            })
        }),
        "__fpurge" => handler!(|uc, args| {
            if let Some(HostFile::Stream(stream)) = host_file(args.u32()) {
                #[cfg(target_os = "android")]
                unsafe {
                    fpurge(stream as *mut libc::FILE);
                }
                #[cfg(not(target_os = "android"))]
                unsafe {
                    __fpurge(stream as *mut libc::FILE);
                }
            }
            Ret::Void
        }),
        "__freadable" => handler!(|uc, args| {
            Ret::U32(match host_file(args.u32()) {
                Some(HostFile::Stream(stream)) => unsafe { __freadable(stream as *mut libc::FILE) as u32 },
                Some(HostFile::Descriptor(fd)) => u32::from(fd == 0),
                None => 0,
            })
        }),
        "__freading" => handler!(|uc, args| {
            Ret::U32(match host_file(args.u32()) {
                Some(HostFile::Stream(stream)) => unsafe { __freading(stream as *mut libc::FILE) as u32 },
                Some(HostFile::Descriptor(fd)) => u32::from(fd == 0),
                None => 0,
            })
        }),
        "__fwritable" => handler!(|uc, args| {
            Ret::U32(match host_file(args.u32()) {
                Some(HostFile::Stream(stream)) => unsafe { __fwritable(stream as *mut libc::FILE) as u32 },
                Some(HostFile::Descriptor(fd)) => u32::from(fd == 1 || fd == 2),
                None => 0,
            })
        }),
        "__fwriting" => handler!(|uc, args| {
            Ret::U32(match host_file(args.u32()) {
                Some(HostFile::Stream(stream)) => unsafe { __fwriting(stream as *mut libc::FILE) as u32 },
                Some(HostFile::Descriptor(fd)) => u32::from(fd == 1 || fd == 2),
                None => 0,
            })
        }),
        "__fsetlocking" => handler!(|uc, args| {
            let (file, locking_type) = (args.u32(), args.i32());
            Ret::U32(match host_file(file) {
                Some(HostFile::Stream(stream)) => unsafe {
                    __fsetlocking(stream as *mut libc::FILE, locking_type) as u32
                },
                _ => LOCKING_INTERNAL as u32,
            })
        }),
        "__fseterr" => handler!(|uc, args| {
            let file = args.u32();
            #[cfg(target_os = "android")]
            if let Some(HostFile::Stream(stream)) = host_file(file) {
                unsafe { __fseterr(stream as *mut libc::FILE) };
            } else if file != 0 {
                mark_forced_error(file);
            }
            #[cfg(not(target_os = "android"))]
            if file != 0 {
                mark_forced_error(file);
            }
            sync_file_flags(file);
            Ret::Void
        }),
        "_flushlbf" => handler!(|uc, args| {
            unsafe { _flushlbf() };
            let _ = sync_all_memory_streams();
            sync_all_open_file_flags();
            Ret::Void
        }),
        "fgetpos64" => handler!(|uc, args| {
            let (file, position_out) = (args.u32(), args.u32());
            let Some(HostFile::Stream(stream)) = host_file(file) else {
                set_errno(uc, libc::EBADF);
                return Ret::U32(u32::MAX);
            };
            let position = unsafe { libc::ftello(stream as *mut libc::FILE) } as i64;
            if position < 0 {
                sync_errno(uc);
                return Ret::U32(u32::MAX);
            }
            if position_out != 0 {
                mem().write_u64(position_out, position as u64);
            }
            Ret::U32(0)
        }),
        "fsetpos64" => {
            handler!(|uc, args| {
                let (file, position_in) = (args.u32(), args.u32());
                let Some(HostFile::Stream(stream)) = host_file(file) else {
                    set_errno(uc, libc::EBADF);
                    return Ret::U32(u32::MAX);
                };
                reconcile_guest_clearerr(file);
                let position = mem().read_u64(position_in) as i64;
                let reply = checked(uc, unsafe {
                    libc::fseeko(stream as *mut libc::FILE, position as libc::off_t, libc::SEEK_SET)
                } as i64);
                sync_file_flags(file);
                reply
            })
        }
        "funopen64" => handler!(|uc, args| {
            let (cookie, read_function, write_function, seek_function, close_function) =
                (args.u32(), args.u32(), args.u32(), args.u32(), args.u32());
            if read_function == 0 && write_function == 0 {
                set_errno(uc, libc::EINVAL);
                return Ret::U32(0);
            }
            let raw = Box::into_raw(Box::new(CustomStream64Callbacks {
                cookie,
                read_function,
                write_function,
                seek_function,
                close_function,
            }));
            let stream = open_custom_stream64(raw, read_function != 0, write_function != 0, seek_function != 0);
            if stream.is_null() {
                drop(unsafe { Box::from_raw(raw) });
                sync_errno(uc);
                return Ret::U32(0);
            }
            Ret::U32(register_file(uc, stream))
        }),
        "fmemopen" => handler!(|uc, args| {
            let (buffer, size, mode) = (args.u32(), args.u32(), args.u32());
            let host_buffer = mem().host_or_null(buffer).cast::<c_void>();
            let stream = unsafe { fmemopen(host_buffer, size as usize, host_text(mode)) };
            Ret::U32(register_file(uc, stream))
        }),
        _ => None,
    }
}

/// Returns whether `__fseterr` explicitly forced the error flag on guest stream `file`.
pub(super) fn has_forced_error(file: u32) -> bool {
    FORCED_STREAM_ERRORS
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .as_ref()
        .is_some_and(|set| set.contains(&file))
}

/// Clears any forced error flag tracked for guest stream `file`.
pub(super) fn clear_forced_error(file: u32) {
    if let Some(set) = FORCED_STREAM_ERRORS
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .as_mut()
    {
        set.remove(&file);
    }
}

fn mark_forced_error(file: u32) {
    FORCED_STREAM_ERRORS
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .get_or_insert_with(HashSet::new)
        .insert(file);
}

fn invoke_custom_read64(callbacks: &CustomStream64Callbacks, host_buffer: *mut c_char, length: usize) -> isize {
    if callbacks.read_function == 0 || !runtime::gil_held() {
        return -1;
    }
    let chunk = length.min(i32::MAX as usize) as u32;
    let scratch = runtime::heap().malloc(chunk.max(1));
    if scratch == 0 {
        return -1;
    }
    let got = call_guest(engine(), callbacks.read_function, &[callbacks.cookie, scratch, chunk])
        .map_or(-1, |value| value as i32);
    let result = if got > 0 {
        let copy = (got as usize).min(length);
        unsafe { std::ptr::copy_nonoverlapping(mem().host(scratch), host_buffer as *mut u8, copy) };
        copy as isize
    } else {
        got as isize
    };
    runtime::heap().free(scratch);
    result
}

fn invoke_custom_write64(callbacks: &CustomStream64Callbacks, host_buffer: *const c_char, length: usize) -> isize {
    if callbacks.write_function == 0 || !runtime::gil_held() {
        return -1;
    }
    let chunk = length.min(i32::MAX as usize) as u32;
    let scratch = runtime::heap().malloc(chunk.max(1));
    if scratch == 0 {
        return -1;
    }
    if chunk > 0 {
        unsafe { std::ptr::copy_nonoverlapping(host_buffer as *const u8, mem().host(scratch), chunk as usize) };
    }
    let wrote = call_guest(engine(), callbacks.write_function, &[callbacks.cookie, scratch, chunk])
        .map_or(-1, |value| value as i32);
    runtime::heap().free(scratch);
    if wrote > 0 {
        (wrote as usize).min(length) as isize
    } else {
        wrote as isize
    }
}

fn invoke_custom_seek64(callbacks: &CustomStream64Callbacks, offset: i64, whence: c_int) -> i64 {
    if callbacks.seek_function == 0 || !runtime::gil_held() {
        return -1;
    }
    let arguments = [
        Arg::Word(callbacks.cookie),
        Arg::Pair(offset as u64),
        Arg::Word(whence as u32),
    ];
    call_guest_with(engine(), callbacks.seek_function, &arguments).map_or(-1, |value| value as i64)
}

#[cfg(target_os = "android")]
fn open_custom_stream64(
    raw: *mut CustomStream64Callbacks,
    can_read: bool,
    can_write: bool,
    can_seek: bool,
) -> *mut libc::FILE {
    extern "C" fn read_trampoline(cookie: *mut c_void, buffer: *mut c_char, size: c_int) -> c_int {
        let callbacks = unsafe { &*(cookie as *const CustomStream64Callbacks) };
        invoke_custom_read64(callbacks, buffer, size.max(0) as usize) as c_int
    }
    extern "C" fn write_trampoline(cookie: *mut c_void, buffer: *const c_char, size: c_int) -> c_int {
        let callbacks = unsafe { &*(cookie as *const CustomStream64Callbacks) };
        invoke_custom_write64(callbacks, buffer, size.max(0) as usize) as c_int
    }
    extern "C" fn seek_trampoline(cookie: *mut c_void, offset: libc::off_t, whence: c_int) -> libc::off_t {
        let callbacks = unsafe { &*(cookie as *const CustomStream64Callbacks) };
        invoke_custom_seek64(callbacks, offset as i64, whence) as libc::off_t
    }
    extern "C" fn close_trampoline(cookie: *mut c_void) -> c_int {
        let callbacks = unsafe { Box::from_raw(cookie as *mut CustomStream64Callbacks) };
        if callbacks.close_function == 0 || !runtime::gil_held() {
            return 0;
        }
        call_guest(engine(), callbacks.close_function, &[callbacks.cookie]).map_or(-1, |value| value as i32)
    }
    unsafe {
        funopen(
            raw.cast(),
            can_read.then_some(read_trampoline),
            can_write.then_some(write_trampoline),
            can_seek.then_some(seek_trampoline),
            Some(close_trampoline),
        )
    }
}

#[cfg(not(target_os = "android"))]
fn open_custom_stream64(
    raw: *mut CustomStream64Callbacks,
    can_read: bool,
    can_write: bool,
    can_seek: bool,
) -> *mut libc::FILE {
    extern "C" fn read_trampoline(cookie: *mut c_void, buffer: *mut c_char, size: usize) -> isize {
        let callbacks = unsafe { &*(cookie as *const CustomStream64Callbacks) };
        invoke_custom_read64(callbacks, buffer, size)
    }
    extern "C" fn write_trampoline(cookie: *mut c_void, buffer: *const c_char, size: usize) -> isize {
        let callbacks = unsafe { &*(cookie as *const CustomStream64Callbacks) };
        invoke_custom_write64(callbacks, buffer, size).max(0)
    }
    extern "C" fn seek_trampoline(cookie: *mut c_void, offset: *mut i64, whence: c_int) -> c_int {
        let callbacks = unsafe { &*(cookie as *const CustomStream64Callbacks) };
        let position = invoke_custom_seek64(callbacks, unsafe { *offset }, whence);
        if position < 0 {
            return -1;
        }
        unsafe { *offset = position };
        0
    }
    extern "C" fn close_trampoline(cookie: *mut c_void) -> c_int {
        let callbacks = unsafe { Box::from_raw(cookie as *mut CustomStream64Callbacks) };
        if callbacks.close_function == 0 || !runtime::gil_held() {
            return 0;
        }
        call_guest(engine(), callbacks.close_function, &[callbacks.cookie]).map_or(-1, |value| value as i32)
    }
    let mode = match (can_read, can_write) {
        (true, true) => c"r+",
        (true, false) => c"r",
        (false, true) => c"w",
        (false, false) => c"r",
    };
    let functions = CookieIoFunctions {
        read: can_read.then_some(read_trampoline),
        write: can_write.then_some(write_trampoline),
        seek: can_seek.then_some(seek_trampoline),
        close: Some(close_trampoline),
    };
    unsafe { fopencookie(raw.cast(), mode.as_ptr(), functions) }
}
