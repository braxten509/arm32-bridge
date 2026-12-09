//! Checked formatting, pattern fills, Darwin error strings, and assertion failure for 32-bit games.
//!
//! Used by `super::register` and `super::process` (`darwin_strerror`), and tested by
//! `crate::iphone_32bit::darwin_abi_tests`. Uses `arm32_bridge::{android::system_calls::printf,
//! engine::runtime, iphone_32bit::linux_errno_from_darwin}`.
//!
//! Main parts, in order: error constant, `register` (`__*printf_chk`, `__str*_chk`,
//! `memset_pattern*`, `bcopy`, `strerror`/`strerror_r`, `__assert_rtn`), `darwin_strerror`, and
//! private buffer-writing helpers.

use arm32_bridge::android::system_calls::printf;
use arm32_bridge::engine::runtime::{mem, shared, stop_with_fault, ArgSource, Args, Handler, Ret, Uc, VaList};
use arm32_bridge::handler;
use arm32_bridge::iphone_32bit::linux_errno_from_darwin;

use super::super::function;
use super::{bionic, forward, host_cstring};

const DARWIN_ERANGE: u32 = 34;

/// Registers fortified formatting/string functions, pattern fills, `strerror*`, and `__assert_rtn`.
pub(super) fn register() {
    function(
        "malloc_printf",
        handler!(|_engine, arguments| {
            let format = arguments.u32();
            let text = printf::format(mem(), format, arguments);
            use std::io::Write;
            let _ = std::io::stderr().lock().write_all(&text);
            Ret::Void
        })
        .unwrap(),
    );
    // __sprintf_chk(buffer, flags, object_size, format, ...)
    function(
        "__sprintf_chk",
        handler!(|uc, args| {
            let (buffer, _flags, object_size, format) = (args.u32(), args.u32(), args.u32(), args.u32());
            let text = printf::format(mem(), format, args);
            write_checked_text(uc, buffer, None, object_size, &text)
        })
        .unwrap(),
    );
    // __snprintf_chk(buffer, size, flags, object_size, format, ...)
    function(
        "__snprintf_chk",
        handler!(|uc, args| {
            let (buffer, size, _flags, object_size, format) =
                (args.u32(), args.u32(), args.u32(), args.u32(), args.u32());
            let text = printf::format(mem(), format, args);
            write_checked_text(uc, buffer, Some(size), object_size, &text)
        })
        .unwrap(),
    );
    function(
        "__vsprintf_chk",
        handler!(|uc, args| {
            let (buffer, _flags, object_size, format, list) =
                (args.u32(), args.u32(), args.u32(), args.u32(), args.u32());
            let text = printf::format(mem(), format, &mut VaList { pointer: list });
            write_checked_text(uc, buffer, None, object_size, &text)
        })
        .unwrap(),
    );
    function(
        "__vsnprintf_chk",
        handler!(|uc, args| {
            let (buffer, size, _flags, object_size, format, list) =
                (args.u32(), args.u32(), args.u32(), args.u32(), args.u32(), args.u32());
            let text = printf::format(mem(), format, &mut VaList { pointer: list });
            write_checked_text(uc, buffer, Some(size), object_size, &text)
        })
        .unwrap(),
    );
    function(
        "__strcat_chk",
        handler!(|uc, args| {
            let (destination, source, _size) = (args.u32(), args.u32(), args.u32());
            unsafe { libc::strcat(host_cstring(destination), host_cstring(source)) };
            Ret::U32(destination)
        })
        .unwrap(),
    );
    function(
        "__strncpy_chk",
        handler!(|uc, args| {
            let (destination, source, length, _size) = (args.u32(), args.u32(), args.u32(), args.u32());
            unsafe { libc::strncpy(host_cstring(destination), host_cstring(source), length as usize) };
            Ret::U32(destination)
        })
        .unwrap(),
    );
    function(
        "__strncat_chk",
        handler!(|uc, args| {
            let (destination, source, length, _size) = (args.u32(), args.u32(), args.u32(), args.u32());
            unsafe { libc::strncat(host_cstring(destination), host_cstring(source), length as usize) };
            Ret::U32(destination)
        })
        .unwrap(),
    );
    for (name, width) in [
        ("memset_pattern4", 4u32),
        ("memset_pattern8", 8),
        ("memset_pattern16", 16),
    ] {
        let handler: Handler = match width {
            4 => |_uc, args| memset_pattern(args, 4),
            8 => |_uc, args| memset_pattern(args, 8),
            _ => |_uc, args| memset_pattern(args, 16),
        };
        function(name, handler);
    }
    // bcopy(source, destination, length): memmove with the first two arguments swapped.
    function(
        "bcopy",
        handler!(|uc, args| {
            let (source, destination, length) = (args.u32(), args.u32(), args.u32());
            forward(uc, bionic!("memmove"), [destination, source, length, 0]);
            Ret::Void
        })
        .unwrap(),
    );
    function(
        "strerror",
        handler!(|uc, args| {
            let number = args.i32();
            Ret::U32(shared().cached_cstr(format!("darwin-strerror:{number}"), &darwin_strerror(number)))
        })
        .unwrap(),
    );
    // POSIX strerror_r(darwin_number, buffer, length): returns 0, or ERANGE (34) if truncated.
    function(
        "strerror_r",
        handler!(|uc, args| {
            let (number, buffer, length) = (args.i32(), args.u32(), args.u32());
            let text = darwin_strerror(number);
            if length == 0 {
                return Ret::U32(DARWIN_ERANGE);
            }
            let copy = text.len().min(length as usize - 1);
            mem().write_bytes(buffer, &text.as_bytes()[..copy]);
            mem().write_u8(buffer + copy as u32, 0);
            Ret::U32(if copy < text.len() { DARWIN_ERANGE } else { 0 })
        })
        .unwrap(),
    );
    // __assert_rtn(function_name, file, line, expression)
    function(
        "__assert_rtn",
        handler!(|uc, args| {
            let (function_name, file, line, expression) = (args.u32(), args.u32(), args.u32(), args.u32());
            let memory = mem();
            let text = format!(
                "game assertion failed: {} in {} at {}:{}",
                memory.string(expression),
                memory.string(function_name),
                memory.string(file),
                line
            );
            stop_with_fault(uc, text);
            Ret::Void
        })
        .unwrap(),
    );
}

/// Returns the human-readable error string for a Darwin errno number.
pub(super) fn darwin_strerror(darwin: i32) -> String {
    let linux = linux_errno_from_darwin(darwin).unwrap_or(darwin);
    let text = std::io::Error::from_raw_os_error(linux).to_string();
    text.split(" (os error").next().unwrap_or("").to_string()
}

fn write_text(buffer: u32, size: Option<u32>, text: &[u8]) -> Ret {
    let copy = match size {
        Some(0) => return Ret::U32(text.len() as u32),
        Some(size) => text.len().min(size as usize - 1),
        None => text.len(),
    };
    mem().write_bytes(buffer, &text[..copy]);
    mem().write_u8(buffer + copy as u32, 0);
    Ret::U32(text.len() as u32)
}

/// Writes fortified `printf` output, stopping execution on overflow like Apple's `__chk_fail`.
///
/// An `object_size` of `u32::MAX` means the compiler did not know the destination buffer size.
fn write_checked_text(uc: &mut Uc, buffer: u32, size: Option<u32>, object_size: u32, text: &[u8]) -> Ret {
    let overflows = match size {
        Some(size) => size > object_size,
        None => text.len() as u64 + 1 > u64::from(object_size),
    };
    if object_size != u32::MAX && overflows {
        stop_with_fault(
            uc,
            format!(
                "buffer overflow detected ({}: object of {object_size} bytes)",
                uc.get_data().current_call
            ),
        );
        return Ret::Void;
    }
    write_text(buffer, size, text)
}

fn memset_pattern(args: &mut Args, width: u32) -> Ret {
    let (destination, pattern, length) = (args.u32(), args.u32(), args.u32());
    let memory = mem();
    let pattern = memory.bytes(pattern, width as usize).to_vec();
    let mut offset = 0;
    while offset < length {
        let count = (length - offset).min(width);
        memory.write_bytes(destination + offset, &pattern[..count as usize]);
        offset += count;
    }
    Ret::Void
}
