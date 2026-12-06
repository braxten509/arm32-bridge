//! Extended narrow `stdio`, stream locking, line reading, and `funopen` handlers.
//!
//! Used by `super::handler` and `super::wide_stdio_errors` (`read_line_bytes`, `stdin_handle`).
//! Uses `super` helpers (`guest_string_in_heap`, `set_errno`, `sync_errno`), `super::stdio_streams`
//! (`host_file`, `register_file`, `write_to_file`), `super::super::{printf, scanf, HostFile}`,
//! and `crate::engine::runtime`.
//!
//! Main parts, in order: `funopen` host callback bridge, `handler` dispatch (stream locking,
//! unlocked I/O, line reading, `funopen`, narrow `asprintf`/`dprintf`/`scanf`), and stream
//! helper functions.

use std::collections::HashMap;
use std::ffi::{c_char, c_int, c_void};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Mutex;

use super::super::{data_import, printf, scanf, HostFile};
use super::stdio_header::{read_descriptor_byte, reconcile_guest_clearerr, sync_file_flags};
use super::stdio_streams::{host_file, register_file, write_to_file};
use super::{guest_string_in_heap, last_errno, set_errno, sync_errno};
use crate::engine::runtime::{self, call_guest, engine, mem, without_gil, ArgSource, Handler, Ret, Uc, VaList};
use crate::handler;

static FGETLN_SCRATCH: Mutex<Option<HashMap<u32, (u32, u32)>>> = Mutex::new(None);
static STREAM_ORIENTATION: Mutex<Option<HashMap<u32, i32>>> = Mutex::new(None);

/// Frees per-stream `fgetln` and `fwide` tracking entries when a stream is closed.
pub(super) fn forget_stream_state(file: u32) {
    if let Some((buffer, _)) = FGETLN_SCRATCH
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .as_mut()
        .and_then(|map| map.remove(&file))
    {
        if buffer != 0 {
            runtime::heap().free(buffer);
        }
    }
    if let Some(map) = STREAM_ORIENTATION
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .as_mut()
    {
        map.remove(&file);
    }
}

struct CustomStreamCallbacks {
    cookie: u32,
    read_function: u32,
    write_function: u32,
    seek_function: u32,
    close_function: u32,
}

extern "C" {
    fn flockfile(stream: *mut libc::FILE);
    fn ftrylockfile(stream: *mut libc::FILE) -> c_int;
    fn funlockfile(stream: *mut libc::FILE);
}

#[cfg(target_os = "android")]
extern "C" {
    fn funopen(
        cookie: *const c_void,
        read_function: Option<extern "C" fn(*mut c_void, *mut c_char, c_int) -> c_int>,
        write_function: Option<extern "C" fn(*mut c_void, *const c_char, c_int) -> c_int>,
        seek_function: Option<extern "C" fn(*mut c_void, libc::off_t, c_int) -> libc::off_t>,
        close_function: Option<extern "C" fn(*mut c_void) -> c_int>,
    ) -> *mut libc::FILE;
    fn fpurge(stream: *mut libc::FILE) -> c_int;
}

#[cfg(not(target_os = "android"))]
#[repr(C)]
struct CookieIoFunctions {
    read: Option<extern "C" fn(*mut c_void, *mut c_char, usize) -> isize>,
    write: Option<extern "C" fn(*mut c_void, *const c_char, usize) -> isize>,
    seek: Option<extern "C" fn(*mut c_void, *mut i64, c_int) -> c_int>,
    close: Option<extern "C" fn(*mut c_void) -> c_int>,
}

#[cfg(not(target_os = "android"))]
extern "C" {
    fn fopencookie(cookie: *mut c_void, mode: *const c_char, functions: CookieIoFunctions) -> *mut libc::FILE;
    fn __fpurge(stream: *mut libc::FILE);
}

pub(super) fn handler(name: &str) -> Option<Handler> {
    match name {
        // ---- stream locking, unlocked char I/O, and line reading ----
        "flockfile" => handler!(|uc, args| {
            if let Some(HostFile::Stream(stream)) = host_file(args.u32()) {
                without_gil(move || unsafe { flockfile(stream as *mut libc::FILE) });
            }
            Ret::Void
        }),
        "ftrylockfile" => handler!(|uc, args| {
            let status = match host_file(args.u32()) {
                Some(HostFile::Stream(stream)) => unsafe { ftrylockfile(stream as *mut libc::FILE) },
                _ => 0,
            };
            Ret::U32(status as u32)
        }),
        "funlockfile" => handler!(|uc, args| {
            if let Some(HostFile::Stream(stream)) = host_file(args.u32()) {
                unsafe { funlockfile(stream as *mut libc::FILE) };
            }
            Ret::Void
        }),
        "getc_unlocked" => handler!(|uc, args| Ret::U32(read_byte_from_file(args.u32()) as u32)),
        "getchar" | "getchar_unlocked" => handler!(|uc, args| {
            let mut byte = 0u8;
            let got = unsafe { libc::read(0, (&mut byte as *mut u8).cast(), 1) };
            Ret::U32(if got == 1 { byte as u32 } else { u32::MAX })
        }),
        "putc_unlocked" => handler!(|uc, args| {
            let (byte, file) = (args.u32(), args.u32());
            let wrote = write_to_file(file, &[byte as u8]);
            Ret::U32(if wrote == 1 { byte & 0xFF } else { u32::MAX })
        }),
        "putchar_unlocked" => handler!(|uc, args| {
            let byte = args.u32();
            let wrote = unsafe { libc::write(1, [byte as u8].as_ptr().cast(), 1) };
            Ret::U32(if wrote == 1 { byte & 0xFF } else { u32::MAX })
        }),
        "putw" => handler!(|uc, args| {
            let (word, file) = (args.i32(), args.u32());
            let bytes = word.to_le_bytes();
            let written = write_to_file(file, &bytes);
            Ret::U32(if written == 4 { 0 } else { u32::MAX })
        }),
        "fpurge" => handler!(|uc, args| {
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
            Ret::U32(0)
        }),
        "setbuffer" | "setlinebuf" => handler!(|uc, args| Ret::Void),
        "fwide" => handler!(|uc, args| {
            let (file, mode) = (args.u32(), args.i32());
            let mut guard = STREAM_ORIENTATION.lock().unwrap_or_else(|poison| poison.into_inner());
            let map = guard.get_or_insert_with(HashMap::new);
            let current = map.get(&file).copied().unwrap_or(0);
            let result = if current != 0 || mode == 0 {
                current
            } else {
                let chosen = mode.signum();
                map.insert(file, chosen);
                chosen
            };
            Ret::U32(result as u32)
        }),
        "gets" => handler!(|uc, args| {
            let buffer = args.u32();
            if buffer == 0 {
                return Ret::U32(0);
            }
            let mut offset = 0u32;
            loop {
                let mut byte = 0u8;
                let got = unsafe { libc::read(0, (&mut byte as *mut u8).cast(), 1) };
                if got <= 0 {
                    if offset == 0 {
                        return Ret::U32(0);
                    }
                    break;
                }
                if byte == b'\n' {
                    break;
                }
                mem().write_u8(buffer + offset, byte);
                offset += 1;
            }
            mem().write_u8(buffer + offset, 0);
            Ret::U32(buffer)
        }),
        "getdelim" => handler!(|uc, args| {
            let (line_out, cap_out, delimiter, file) = (args.u32(), args.u32(), args.i32(), args.u32());
            read_delimited_line(uc, line_out, cap_out, delimiter as u8, file)
        }),
        "getline" => handler!(|uc, args| {
            let (line_out, cap_out, file) = (args.u32(), args.u32(), args.u32());
            read_delimited_line(uc, line_out, cap_out, b'\n', file)
        }),
        "fgetln" => handler!(|uc, args| {
            let (file, length_out) = (args.u32(), args.u32());
            let Some(line) = read_line_bytes(file) else {
                if length_out != 0 {
                    mem().write_u32(length_out, 0);
                }
                return Ret::U32(0);
            };
            let needed = line.len() as u32;
            let mut guard = FGETLN_SCRATCH.lock().unwrap_or_else(|poison| poison.into_inner());
            let map = guard.get_or_insert_with(HashMap::new);
            let pointer = match map.get(&file).copied() {
                Some((existing, capacity)) if capacity >= needed => existing,
                Some((existing, _)) => {
                    let resized = runtime::heap().realloc(existing, needed);
                    if resized != 0 {
                        map.insert(file, (resized, needed));
                    }
                    resized
                }
                None => {
                    let fresh = runtime::heap().malloc(needed);
                    if fresh != 0 {
                        map.insert(file, (fresh, needed));
                    }
                    fresh
                }
            };
            if pointer == 0 {
                set_errno(uc, libc::ENOMEM);
                return Ret::U32(0);
            }
            mem().write_bytes(pointer, &line);
            if length_out != 0 {
                mem().write_u32(length_out, needed);
            }
            Ret::U32(pointer)
        }),
        "tempnam" => handler!(|uc, args| {
            let (directory, prefix) = (args.u32(), args.u32());
            static COUNTER: AtomicU32 = AtomicU32::new(0);
            let directory_text = if directory != 0 {
                mem().string(directory)
            } else {
                std::env::temp_dir().to_string_lossy().into_owned()
            };
            let prefix_text = if prefix != 0 {
                mem().string(prefix)
            } else {
                String::from("tmp")
            };
            let sequence = COUNTER.fetch_add(1, Ordering::Relaxed);
            let path = format!(
                "{}/{}.{}.{sequence}",
                directory_text.trim_end_matches('/'),
                prefix_text,
                unsafe { libc::getpid() }
            );
            Ret::U32(guest_string_in_heap(path.as_bytes()))
        }),
        "funopen" => handler!(|uc, args| {
            let (cookie, read_function, write_function, seek_function, close_function) =
                (args.u32(), args.u32(), args.u32(), args.u32(), args.u32());
            if read_function == 0 && write_function == 0 {
                set_errno(uc, libc::EINVAL);
                return Ret::U32(0);
            }
            let boxed = Box::new(CustomStreamCallbacks {
                cookie,
                read_function,
                write_function,
                seek_function,
                close_function,
            });
            let raw = Box::into_raw(boxed);
            let stream = open_custom_stream(raw, read_function != 0, write_function != 0, seek_function != 0);
            if stream.is_null() {
                drop(unsafe { Box::from_raw(raw) });
                sync_errno(uc);
                return Ret::U32(0);
            }
            Ret::U32(register_file(uc, stream))
        }),

        // ---- extra narrow formatting and scanning ----
        "asprintf" => handler!(|uc, args| {
            let (out, format) = (args.u32(), args.u32());
            if out == 0 {
                set_errno(uc, libc::EINVAL);
                return Ret::U32(u32::MAX);
            }
            let text = printf::format(mem(), format, args);
            let copy = guest_string_in_heap(&text);
            if copy == 0 {
                set_errno(uc, libc::ENOMEM);
                return Ret::U32(u32::MAX);
            }
            mem().write_u32(out, copy);
            Ret::U32(text.len() as u32)
        }),
        "dprintf" | "fdprintf" => handler!(|uc, args| {
            let (fd, format) = (args.i32(), args.u32());
            let text = printf::format(mem(), format, args);
            write_all_fd(uc, fd, &text)
        }),
        "vdprintf" | "vfdprintf" => handler!(|uc, args| {
            let (fd, format, list) = (args.i32(), args.u32(), args.u32());
            let mut list = VaList { pointer: list };
            let text = printf::format(mem(), format, &mut list);
            write_all_fd(uc, fd, &text)
        }),
        "scanf" => handler!(|uc, args| {
            let format = args.u32();
            scan_stdin(format, args)
        }),
        "vscanf" => handler!(|uc, args| {
            let (format, list) = (args.u32(), args.u32());
            let mut list = VaList { pointer: list };
            scan_stdin(format, &mut list)
        }),
        "vfscanf" => handler!(|uc, args| {
            let (file, format, list) = (args.u32(), args.u32(), args.u32());
            let mut list = VaList { pointer: list };
            scan_stream(file, format, &mut list)
        }),
        _ => None,
    }
}

pub(super) fn stdin_handle() -> u32 {
    data_import("__sF")
}

pub(super) fn push_back_bytes(file: u32, bytes: &[u8]) {
    if let Some(HostFile::Stream(stream)) = host_file(file) {
        reconcile_guest_clearerr(file);
        for &byte in bytes.iter().rev() {
            unsafe { libc::ungetc(byte as i32, stream as *mut libc::FILE) };
        }
        sync_file_flags(file);
    }
}

fn read_byte_from_file(file: u32) -> i32 {
    match host_file(file) {
        Some(HostFile::Stream(stream)) => {
            reconcile_guest_clearerr(file);
            let byte = unsafe { libc::fgetc(stream as *mut libc::FILE) };
            sync_file_flags(file);
            byte
        }
        Some(HostFile::Descriptor(fd)) => read_descriptor_byte(file, fd),
        None => -1,
    }
}

pub(super) fn read_line_bytes(file: u32) -> Option<Vec<u8>> {
    let mut line = Vec::new();
    loop {
        let byte = read_byte_from_file(file);
        if byte < 0 {
            break;
        }
        line.push(byte as u8);
        if byte as u8 == b'\n' {
            break;
        }
    }
    if line.is_empty() {
        None
    } else {
        Some(line)
    }
}

fn read_delimited_line(uc: &Uc, line_out: u32, cap_out: u32, delimiter: u8, file: u32) -> Ret {
    if line_out == 0 || cap_out == 0 {
        set_errno(uc, libc::EINVAL);
        return Ret::U32(u32::MAX);
    }
    let mut bytes = Vec::new();
    loop {
        let byte = read_byte_from_file(file);
        if byte < 0 {
            break;
        }
        bytes.push(byte as u8);
        if byte as u8 == delimiter {
            break;
        }
    }
    if bytes.is_empty() {
        return Ret::U32(u32::MAX);
    }
    let needed = bytes.len() as u32 + 1;
    let mut buffer = mem().read_u32(line_out);
    let mut capacity = mem().read_u32(cap_out);
    if buffer == 0 || capacity < needed {
        let grown = needed.max(128);
        buffer = if buffer == 0 {
            runtime::heap().malloc(grown)
        } else {
            runtime::heap().realloc(buffer, grown)
        };
        if buffer == 0 {
            set_errno(uc, libc::ENOMEM);
            return Ret::U32(u32::MAX);
        }
        capacity = grown;
        mem().write_u32(line_out, buffer);
        mem().write_u32(cap_out, capacity);
    }
    mem().write_bytes(buffer, &bytes);
    mem().write_u8(buffer + bytes.len() as u32, 0);
    Ret::U32(bytes.len() as u32)
}

fn write_all_fd(uc: &Uc, fd: i32, bytes: &[u8]) -> Ret {
    let mut written = 0usize;
    while written < bytes.len() {
        let wrote = unsafe { libc::write(fd, bytes[written..].as_ptr().cast(), bytes.len() - written) };
        if wrote < 0 {
            if last_errno() == libc::EINTR {
                continue;
            }
            sync_errno(uc);
            return Ret::U32(u32::MAX);
        }
        if wrote == 0 {
            break;
        }
        written += wrote as usize;
    }
    Ret::U32(written as u32)
}

fn scan_stdin(format: u32, args: &mut dyn ArgSource) -> Ret {
    let mut line = Vec::new();
    loop {
        let mut byte = 0u8;
        if unsafe { libc::read(0, (&mut byte as *mut u8).cast(), 1) } <= 0 {
            break;
        }
        line.push(byte);
        if byte == b'\n' {
            break;
        }
    }
    if line.is_empty() {
        return Ret::U32(u32::MAX);
    }
    let format_bytes = mem().null_terminated(format).to_bytes().to_vec();
    Ret::U32(scanf::scan_text(mem(), &line, &format_bytes, args) as u32)
}

fn scan_stream(file: u32, format: u32, args: &mut dyn ArgSource) -> Ret {
    let Some(line) = read_line_bytes(file) else {
        return Ret::U32(u32::MAX);
    };
    let format_bytes = mem().null_terminated(format).to_bytes().to_vec();
    let (stored, consumed) = scanf::scan_text_consumed(mem(), &line, &format_bytes, args);
    if consumed < line.len() {
        push_back_bytes(file, &line[consumed..]);
    }
    Ret::U32(stored as u32)
}

fn invoke_custom_read(callbacks: &CustomStreamCallbacks, host_buffer: *mut c_char, length: usize) -> isize {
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

fn invoke_custom_write(callbacks: &CustomStreamCallbacks, host_buffer: *const c_char, length: usize) -> isize {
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

#[cfg(target_os = "android")]
fn open_custom_stream(
    raw: *mut CustomStreamCallbacks,
    can_read: bool,
    can_write: bool,
    can_seek: bool,
) -> *mut libc::FILE {
    extern "C" fn read_trampoline(cookie: *mut c_void, buffer: *mut c_char, size: c_int) -> c_int {
        let callbacks = unsafe { &*(cookie as *const CustomStreamCallbacks) };
        invoke_custom_read(callbacks, buffer, size.max(0) as usize) as c_int
    }
    extern "C" fn write_trampoline(cookie: *mut c_void, buffer: *const c_char, size: c_int) -> c_int {
        let callbacks = unsafe { &*(cookie as *const CustomStreamCallbacks) };
        invoke_custom_write(callbacks, buffer, size.max(0) as usize) as c_int
    }
    extern "C" fn seek_trampoline(cookie: *mut c_void, offset: libc::off_t, whence: c_int) -> libc::off_t {
        if !runtime::gil_held() {
            return -1;
        }
        let Ok(offset_32) = i32::try_from(offset) else {
            return -1;
        };
        let callbacks = unsafe { &*(cookie as *const CustomStreamCallbacks) };
        let args = [callbacks.cookie, offset_32 as u32, whence as u32];
        call_guest(engine(), callbacks.seek_function, &args).map_or(-1, |value| value as i32 as libc::off_t)
    }
    extern "C" fn close_trampoline(cookie: *mut c_void) -> c_int {
        let callbacks = unsafe { Box::from_raw(cookie as *mut CustomStreamCallbacks) };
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
fn open_custom_stream(
    raw: *mut CustomStreamCallbacks,
    can_read: bool,
    can_write: bool,
    can_seek: bool,
) -> *mut libc::FILE {
    extern "C" fn read_trampoline(cookie: *mut c_void, buffer: *mut c_char, size: usize) -> isize {
        let callbacks = unsafe { &*(cookie as *const CustomStreamCallbacks) };
        invoke_custom_read(callbacks, buffer, size)
    }
    extern "C" fn write_trampoline(cookie: *mut c_void, buffer: *const c_char, size: usize) -> isize {
        let callbacks = unsafe { &*(cookie as *const CustomStreamCallbacks) };
        // glibc `fopencookie` write callbacks must return `0` on error, never negative.
        invoke_custom_write(callbacks, buffer, size).max(0)
    }
    extern "C" fn seek_trampoline(cookie: *mut c_void, offset: *mut i64, whence: c_int) -> c_int {
        if !runtime::gil_held() {
            return -1;
        }
        let Ok(offset_32) = i32::try_from(unsafe { *offset }) else {
            return -1;
        };
        let callbacks = unsafe { &*(cookie as *const CustomStreamCallbacks) };
        let args = [callbacks.cookie, offset_32 as u32, whence as u32];
        match call_guest(engine(), callbacks.seek_function, &args) {
            Ok(value) if (value as i32) >= 0 => {
                unsafe { *offset = (value as i32) as i64 };
                0
            }
            _ => -1,
        }
    }
    extern "C" fn close_trampoline(cookie: *mut c_void) -> c_int {
        let callbacks = unsafe { Box::from_raw(cookie as *mut CustomStreamCallbacks) };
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
