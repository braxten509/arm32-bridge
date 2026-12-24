//! `os_signpost`: timing marks for Apple's Instruments tool.
//!
//! Registered by `super::register`. Uses `super::os_log::write_pack_header` and
//! `crate::loader::symbols`.
//!
//! Nothing here collects signposts, so they are switched off: `os_signpost_enabled` says no,
//! both id functions give `OS_SIGNPOST_ID_NULL` as Apple documents for that case, and a mark
//! sent anyway records nothing.
//!
//! Animation intervals need nothing of their own: Apple's macro sends them through the same
//! calls with a tag in the format.
//!
//! Main parts, in order: the null id, `register`, the enabled answer and the ids, and the two
//! ways of sending a mark.

use super::os_log::write_pack_header;
use crate::loader::symbols::Registry;

/// `OS_SIGNPOST_ID_NULL`.
const ID_NULL: u64 = 0;

pub(super) fn register(registry: &mut Registry) {
    registry.function("os_signpost_enabled", signpost_enabled as usize);
    registry.function("os_signpost_id_generate", id_generate as usize);
    registry.function("os_signpost_id_make_with_pointer", id_make_with_pointer as usize);
    registry.function("_os_signpost_emit_with_name_impl", emit_with_name as usize);
    registry.function("_os_signpost_pack_fill", pack_fill as usize);
    registry.function("_os_signpost_pack_send", pack_send as usize);
}

extern "C" fn signpost_enabled(_log: usize) -> bool {
    false
}

extern "C" fn id_generate(_log: usize) -> u64 {
    ID_NULL
}

extern "C" fn id_make_with_pointer(_log: usize, _pointer: usize) -> u64 {
    ID_NULL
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
