//! Apple's error message texts and `strerror_r` for 64-bit games.
//!
//! Used by `super::register`. Uses `crate::apple_system::io::apple_errno` and
//! `crate::loader::symbols::Registry`.
//!
//! The texts are Apple's own, indexed by Apple's error numbers, so nothing is looked up in the
//! host system: its numbers and wording differ. `strerror_r` returns an `int` and never
//! touches `errno`.
//!
//! Main parts, in order: the message table, `register` and `strerror_r`.

use std::borrow::Cow;

use libc::c_char;

use crate::apple_system::io::apple_errno;
use crate::loader::symbols::Registry;

/// Apple's `sys_errlist`, from number 0 to `ELAST` (106).
const DARWIN_ERROR_MESSAGES: [&str; 107] = [
    "Undefined error: 0",
    "Operation not permitted",
    "No such file or directory",
    "No such process",
    "Interrupted system call",
    "Input/output error",
    "Device not configured",
    "Argument list too long",
    "Exec format error",
    "Bad file descriptor",
    "No child processes",
    "Resource deadlock avoided",
    "Cannot allocate memory",
    "Permission denied",
    "Bad address",
    "Block device required",
    "Resource busy",
    "File exists",
    "Cross-device link",
    "Operation not supported by device",
    "Not a directory",
    "Is a directory",
    "Invalid argument",
    "Too many open files in system",
    "Too many open files",
    "Inappropriate ioctl for device",
    "Text file busy",
    "File too large",
    "No space left on device",
    "Illegal seek",
    "Read-only file system",
    "Too many links",
    "Broken pipe",
    "Numerical argument out of domain",
    "Result too large",
    "Resource temporarily unavailable",
    "Operation now in progress",
    "Operation already in progress",
    "Socket operation on non-socket",
    "Destination address required",
    "Message too long",
    "Protocol wrong type for socket",
    "Protocol not available",
    "Protocol not supported",
    "Socket type not supported",
    "Operation not supported",
    "Protocol family not supported",
    "Address family not supported by protocol family",
    "Address already in use",
    "Can't assign requested address",
    "Network is down",
    "Network is unreachable",
    "Network dropped connection on reset",
    "Software caused connection abort",
    "Connection reset by peer",
    "No buffer space available",
    "Socket is already connected",
    "Socket is not connected",
    "Can't send after socket shutdown",
    "Too many references: can't splice",
    "Operation timed out",
    "Connection refused",
    "Too many levels of symbolic links",
    "File name too long",
    "Host is down",
    "No route to host",
    "Directory not empty",
    "Too many processes",
    "Too many users",
    "Disc quota exceeded",
    "Stale NFS file handle",
    "Too many levels of remote in path",
    "RPC struct is bad",
    "RPC version wrong",
    "RPC prog. not avail",
    "Program version wrong",
    "Bad procedure for program",
    "No locks available",
    "Function not implemented",
    "Inappropriate file type or format",
    "Authentication error",
    "Need authenticator",
    "Device power is off",
    "Device error",
    "Value too large to be stored in data type",
    "Bad executable (or shared library)",
    "Bad CPU type in executable",
    "Shared library version mismatch",
    "Malformed Mach-o file",
    "Operation canceled",
    "Identifier removed",
    "No message of desired type",
    "Illegal byte sequence",
    "Attribute not found",
    "Bad message",
    "EMULTIHOP (Reserved)",
    "No message available on STREAM",
    "ENOLINK (Reserved)",
    "No STREAM resources",
    "Not a STREAM",
    "Protocol error",
    "STREAM ioctl timeout",
    "Operation not supported on socket",
    "Policy not found",
    "State not recoverable",
    "Previous owner died",
    "Interface output queue is full",
];

pub(super) fn register(registry: &mut Registry) {
    registry.function("strerror_r", error_string_reentrant as usize);
}

/// Apple's `strerror_r`: writes as much of the error text as fits.
///
/// Returns Apple's `EINVAL` for an unknown number (after writing `"Unknown error: N"`), else
/// Apple's `ERANGE` when the text was cut or the buffer has no room, else 0.
extern "C" fn error_string_reentrant(error_number: i32, buffer: *mut c_char, length: usize) -> i32 {
    if buffer.is_null() && length > 0 {
        return apple_errno(libc::EINVAL);
    }
    let known = usize::try_from(error_number)
        .ok()
        .and_then(|index| DARWIN_ERROR_MESSAGES.get(index));
    let message = match known {
        Some(&text) => Cow::Borrowed(text),
        None => Cow::Owned(format!("Unknown error: {error_number}")),
    };
    if length > 0 {
        let copy_length = message.len().min(length - 1);
        unsafe {
            std::ptr::copy_nonoverlapping(message.as_ptr(), buffer.cast(), copy_length);
            *buffer.add(copy_length) = 0;
        }
    }
    if known.is_none() {
        apple_errno(libc::EINVAL)
    } else if message.len() >= length {
        apple_errno(libc::ERANGE)
    } else {
        0
    }
}
