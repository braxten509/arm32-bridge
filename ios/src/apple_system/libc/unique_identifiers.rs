//! The C `uuid_*` functions of `libSystem` (`uuid_t` is 16 plain bytes).
//!
//! Used by `super::register`. Uses `crate::apple::services::extras` (shared with `NSUUID`)
//! and `crate::loader::{symbols, varargs}`.
//!
//! Apple's `uuid_unparse` writes capital letters; other systems write small ones.
//!
//! Main parts, in order: text layout, `register`, generating, parsing, and writing out.

use crate::apple::services::extras::{random_uuid_bytes, uuid_text};
use crate::loader::symbols::Registry;
use crate::loader::varargs;
use libc::c_char;

const UUID_BYTES: usize = 16;
/// The 32 hexadecimal digits and 4 hyphens of `8-4-4-4-12`.
const TEXT_LENGTH: usize = 36;
const HYPHEN_PLACES: [usize; 4] = [8, 13, 18, 23];

pub(super) fn register(registry: &mut Registry) {
    registry.function("uuid_generate_random", generate as usize);
    registry.function("uuid_generate", generate as usize);
    registry.function("uuid_generate_time", generate as usize);
    registry.function("uuid_clear", clear as usize);
    registry.function("uuid_copy", copy as usize);
    registry.function("uuid_compare", compare as usize);
    registry.function("uuid_is_null", is_empty as usize);
    registry.function("uuid_unparse_upper", write_capitals as usize);
    registry.data("UUID_NULL", crate::loader::symbols::leak([0u8; UUID_BYTES]));
    registry.function("uuid_parse", parse as usize);
    registry.function("uuid_unparse", write_capitals as usize);
    registry.function("uuid_unparse_lower", write_small_letters as usize);
}

unsafe extern "C" fn generate(out: *mut [u8; UUID_BYTES]) {
    out.write(random_uuid_bytes());
}

unsafe extern "C" fn clear(out: *mut [u8; UUID_BYTES]) {
    out.write([0; UUID_BYTES]);
}

unsafe extern "C" fn copy(out: *mut [u8; UUID_BYTES], from: *const [u8; UUID_BYTES]) {
    out.write(from.read());
}

/// Below, equal to or above zero, byte by byte.
unsafe extern "C" fn compare(first: *const [u8; UUID_BYTES], second: *const [u8; UUID_BYTES]) -> i32 {
    (*first).cmp(&*second) as i32
}

unsafe extern "C" fn is_empty(uuid: *const [u8; UUID_BYTES]) -> i32 {
    i32::from(*uuid == [0; UUID_BYTES])
}

/// Returns 0, or -1 (leaving `out` alone) when the text is not exactly a UUID.
unsafe extern "C" fn parse(text: *const c_char, out: *mut [u8; UUID_BYTES]) -> i32 {
    match bytes_from_text(varargs::null_terminated_bytes(text)) {
        Some(bytes) => {
            out.write(bytes);
            0
        }
        None => -1,
    }
}

unsafe extern "C" fn write_capitals(uuid: *const [u8; UUID_BYTES], out: *mut u8) {
    write_text(&uuid_text(&*uuid), out);
}

unsafe extern "C" fn write_small_letters(uuid: *const [u8; UUID_BYTES], out: *mut u8) {
    write_text(&uuid_text(&*uuid).to_ascii_lowercase(), out);
}

/// Writes the text and its ending zero (`uuid_string_t`, 37 bytes).
unsafe fn write_text(text: &str, out: *mut u8) {
    std::ptr::copy_nonoverlapping(text.as_ptr(), out, text.len());
    out.add(text.len()).write(0);
}

fn bytes_from_text(text: &[u8]) -> Option<[u8; UUID_BYTES]> {
    if text.len() != TEXT_LENGTH || HYPHEN_PLACES.iter().any(|&place| text[place] != b'-') {
        return None;
    }
    let mut digits = text
        .iter()
        .enumerate()
        .filter(|(place, _)| !HYPHEN_PLACES.contains(place))
        .map(|(_, &digit)| char::from(digit).to_digit(16));
    let mut bytes = [0u8; UUID_BYTES];
    for byte in &mut bytes {
        let high = digits.next()??;
        let low = digits.next()??;
        *byte = (high * 16 + low) as u8;
    }
    Some(bytes)
}
