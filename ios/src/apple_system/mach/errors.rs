//! Mach error texts (`mach_error_string`).
//!
//! Used by `super::register`. Uses `crate::loader::symbols`.
//!
//! Main parts, in order: the kernel's error texts, `register`, and `error_string`.

use crate::loader::symbols::Registry;
use std::ffi::CStr;

const UNKNOWN_ERROR: &CStr = c"unknown error code";

/// `kern_return_t` 0 upward, as XNU words them.
const KERNEL_ERRORS: [&CStr; 50] = [
    c"(os/kern) successful",
    c"(os/kern) invalid address",
    c"(os/kern) protection failure",
    c"(os/kern) no space available",
    c"(os/kern) invalid argument",
    c"(os/kern) failure",
    c"(os/kern) resource shortage",
    c"(os/kern) not receiver",
    c"(os/kern) no access",
    c"(os/kern) memory failure",
    c"(os/kern) memory error",
    c"(os/kern) already in set",
    c"(os/kern) not in set",
    c"(os/kern) name exists",
    c"(os/kern) aborted",
    c"(os/kern) invalid name",
    c"(os/kern) invalid task",
    c"(os/kern) invalid right",
    c"(os/kern) invalid value",
    c"(os/kern) urefs overflow",
    c"(os/kern) invalid capability",
    c"(os/kern) right exists",
    c"(os/kern) invalid host",
    c"(os/kern) memory present",
    c"(os/kern) memory data moved",
    c"(os/kern) memory restart copy",
    c"(os/kern) invalid processor set",
    c"(os/kern) policy limit",
    c"(os/kern) invalid policy",
    c"(os/kern) invalid object",
    c"(os/kern) already waiting",
    c"(os/kern) default set",
    c"(os/kern) exception protected",
    c"(os/kern) invalid ledger",
    c"(os/kern) invalid memory control",
    c"(os/kern) invalid security",
    c"(os/kern) not depressed",
    c"(os/kern) object terminated",
    c"(os/kern) lock set destroyed",
    c"(os/kern) lock unstable",
    c"(os/kern) lock owned by another thread",
    c"(os/kern) lock owned by self",
    c"(os/kern) semaphore destroyed",
    c"(os/kern) RPC terminated",
    c"(os/kern) terminate orphan",
    c"(os/kern) let orphan live",
    c"(os/kern) not supported",
    c"(os/kern) remote node is down",
    c"(os/kern) thread is not waiting",
    c"(os/kern) operation timed out",
];

pub(super) fn register(registry: &mut Registry) {
    registry.function("mach_error_string", error_string as usize);
}

/// Only the kernel's own errors have texts here: they are all this layer returns.
extern "C" fn error_string(code: i32) -> *const libc::c_char {
    usize::try_from(code)
        .ok()
        .and_then(|index| KERNEL_ERRORS.get(index).copied())
        .unwrap_or(UNKNOWN_ERROR)
        .as_ptr()
}
