//! `os_signpost`: timing marks and unique signpost identifiers for Apple's Instruments tool.
//!
//! Registered by `super::register`. Uses `super::os_log::{is_disabled, write_pack_header}` and
//! `crate::loader::symbols`.
//!
//! Active log handles generate unique non-null signpost identifiers and deterministic pointer
//! identifiers, while disabled or null logs return `OS_SIGNPOST_ID_NULL`.
//!
//! Main parts, in order: reserved id constants and counter, `register`, enabled and identifier
//! functions, and the two ways of sending a mark.

use std::sync::atomic::{AtomicU64, Ordering};

use super::os_log::{is_disabled, write_pack_header};
use crate::loader::symbols::Registry;

/// `OS_SIGNPOST_ID_NULL`.
const ID_NULL: u64 = 0;
/// `OS_SIGNPOST_ID_INVALID`.
const ID_INVALID: u64 = u64::MAX;
/// `OS_SIGNPOST_ID_EXCLUSIVE`.
const ID_EXCLUSIVE: u64 = 0xEEEE_B0B5_B2B2_EEEE;

static NEXT_SIGNPOST_ID: AtomicU64 = AtomicU64::new(1);

pub(super) fn register(registry: &mut Registry) {
    registry.function("os_signpost_enabled", signpost_enabled as usize);
    registry.function("os_signpost_id_generate", id_generate as usize);
    registry.function("os_signpost_id_make_with_pointer", id_make_with_pointer as usize);
    registry.function("_os_signpost_emit_with_name_impl", emit_with_name as usize);
    registry.function("_os_signpost_pack_fill", pack_fill as usize);
    registry.function("_os_signpost_pack_send", pack_send as usize);
}

fn is_reserved(identifier: u64) -> bool {
    matches!(identifier, ID_NULL | ID_INVALID | ID_EXCLUSIVE)
}

extern "C" fn signpost_enabled(log: usize) -> bool {
    log != 0 && !is_disabled(log)
}

extern "C" fn id_generate(log: usize) -> u64 {
    if !signpost_enabled(log) {
        return ID_NULL;
    }
    loop {
        let candidate = NEXT_SIGNPOST_ID.fetch_add(1, Ordering::Relaxed);
        if !is_reserved(candidate) {
            return candidate;
        }
    }
}

extern "C" fn id_make_with_pointer(log: usize, pointer: usize) -> u64 {
    if !signpost_enabled(log) || pointer == 0 {
        return ID_NULL;
    }
    let raw = pointer as u64;
    if is_reserved(raw) {
        raw ^ 1
    } else {
        raw
    }
}

#[allow(clippy::too_many_arguments)]
extern "C" fn emit_with_name(
    _dso: usize,
    _log: usize,
    _kind: u8,
    _id: u64,
    _name: *const libc::c_char,
    _format: *const libc::c_char,
    _buffer: *const u8,
    _size: u32,
) {
}

/// The log pack's fill with the signpost's name and id as well, which nothing here records.
extern "C" fn pack_fill(
    pack: *mut u8,
    size: usize,
    _saved_errno: i32,
    dso: usize,
    format: *const libc::c_char,
    _name: *const libc::c_char,
    _id: u64,
) -> *mut u8 {
    write_pack_header(pack, size, dso, format)
}

extern "C" fn pack_send(_pack: *const u8, _log: usize, _kind: u8) {}
