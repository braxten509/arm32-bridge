//! Objective-C type-encoding layout, 32-bit guest memory translation, and raw value coding.
//!
//! Used by `super::{archiver, unarchiver}`, `crate::apple::shared::object`,
//! `crate::apple::core_data::collections`, and `crate::iphone_32bit::objects::wire`.
//!
//! Uses `super::{archiver, unarchiver}`, `crate::apple::shared::object::type_codes`,
//! `crate::apple_objects::runtime::Id`, and `crate::apple::core_data::plist::Value`.
//!
//! Main parts, in order: `GUEST_MEMORY` hook, `GuestMemory` struct, public guest-memory
//! accessors and `type_size`, `read_value`/`write_value`, and type-string parsers.

use std::sync::RwLock;

use super::archiver::encode_object;
use super::unarchiver::{entry_integer, entry_object, entry_real};
use crate::apple::core_data::plist::Value;
use crate::apple::shared::object::type_codes;
use crate::apple_objects::runtime::Id;

const HOST_WORD_BYTES: usize = 8;
const GUEST_WORD_BYTES: usize = 4;

static GUEST_MEMORY: RwLock<Option<GuestMemory>> = RwLock::new(None);

/// Memory layout callbacks for a 32-bit guest process during Objective-C value coding.
///
/// Covers 4-byte pointers and longs, 4-byte alignment for 8-byte values, and
/// translation between 32-bit guest object handles and 64-bit host `Id`s.
#[derive(Clone, Copy)]
pub struct GuestMemory {
    pub owns: fn(usize) -> bool,
    pub object_to_host: fn(u32) -> Id,
    pub object_to_guest: fn(Id) -> u32,
}

/// Installs the active 32-bit guest memory translation callbacks.
pub fn set_guest_memory(memory: GuestMemory) {
    *GUEST_MEMORY.write().unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(memory);
}

/// Returns the installed 32-bit guest memory rules when a 32-bit game is running.
pub fn guest_memory() -> Option<GuestMemory> {
    *GUEST_MEMORY.read().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Returns the 32-bit guest memory rules if `address` belongs to guest memory.
pub(crate) fn guest_memory_at(address: usize) -> Option<GuestMemory> {
    GUEST_MEMORY
        .read()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .filter(|memory| (memory.owns)(address))
}

/// Computes `(size, alignment)` for an Objective-C type encoding in host or 32-bit guest layout.
pub(crate) fn type_size(code: &str, guest: bool) -> (usize, usize) {
    let word = if guest { GUEST_WORD_BYTES } else { HOST_WORD_BYTES };
    let wide_align = if guest { GUEST_WORD_BYTES } else { HOST_WORD_BYTES };
    match code.as_bytes().first() {
        Some(b'c' | b'C' | b'B') => (1, 1),
        Some(b's' | b'S') => (2, 2),
        Some(b'i' | b'I' | b'f') => (4, 4),
        Some(b'l' | b'L') => (word, word),
        Some(b'q' | b'Q' | b'd') => (8, wide_align),
        Some(b'{') => {
            let (mut size, mut align) = (0usize, 1usize);
            for field in struct_fields(code) {
                let (field_size, field_align) = type_size(&field, guest);
                size = size.next_multiple_of(field_align) + field_size;
                align = align.max(field_align);
            }
            (size.next_multiple_of(align), align)
        }
        Some(b'[') => {
            let (count, element) = array_parts(code);
            let (element_size, element_align) = type_size(&element, guest);
            (element_size * count, element_align)
        }
        _ => (word, word),
    }
}

/// Reads a value encoded by `code` from memory at `at` into a property-list `Value`.
pub(super) fn read_value(coder: Id, code: &str, at: usize, guest: Option<GuestMemory>) -> Value {
    unsafe {
        let read = |address: usize| address as *const u8;
        match code.as_bytes().first() {
            Some(b'c') => Value::Integer(*read(at) as i8 as i64),
            Some(b'C') => Value::Integer(*read(at) as i64),
            Some(b'B') => Value::Bool(*read(at) != 0),
            Some(b's') => Value::Integer(std::ptr::read_unaligned(at as *const i16) as i64),
            Some(b'S') => Value::Integer(std::ptr::read_unaligned(at as *const u16) as i64),
            Some(b'i') => Value::Integer(std::ptr::read_unaligned(at as *const i32) as i64),
            Some(b'I') => Value::Integer(std::ptr::read_unaligned(at as *const u32) as i64),
            Some(b'l') if guest.is_some() => Value::Integer(std::ptr::read_unaligned(at as *const i32) as i64),
            Some(b'L') if guest.is_some() => Value::Integer(std::ptr::read_unaligned(at as *const u32) as i64),
            Some(b'q' | b'l') => Value::Integer(std::ptr::read_unaligned(at as *const i64)),
            Some(b'Q' | b'L') => {
                let value = std::ptr::read_unaligned(at as *const u64);
                match i64::try_from(value) {
                    Ok(value) => Value::Integer(value),
                    Err(_) => Value::Unsigned(value),
                }
            }
            Some(b'f') => Value::Real(std::ptr::read_unaligned(at as *const f32) as f64),
            Some(b'd') => Value::Real(std::ptr::read_unaligned(at as *const f64)),
            Some(b'@') => {
                let object = match guest {
                    Some(memory) => (memory.object_to_host)(std::ptr::read_unaligned(at as *const u32)),
                    None => std::ptr::read_unaligned(at as *const usize),
                };
                Value::Uid(encode_object(coder, object))
            }
            Some(b'{') => {
                let mut offset = 0usize;
                let mut fields = Vec::new();
                for field in struct_fields(code) {
                    let (field_size, field_align) = type_size(&field, guest.is_some());
                    offset = offset.next_multiple_of(field_align);
                    fields.push(read_value(coder, &field, at + offset, guest));
                    offset += field_size;
                }
                Value::Array(fields)
            }
            Some(b'[') => {
                let (count, element) = array_parts(code);
                let (element_size, _) = type_size(&element, guest.is_some());
                Value::Array(
                    (0..count)
                        .map(|i| read_value(coder, &element, at + i * element_size, guest))
                        .collect(),
                )
            }
            _ => {
                // A pointer, C string, selector or class means nothing in another run.
                crate::log!("NSKeyedArchiver: a {code} value can't be saved; nil kept");
                Value::Integer(0)
            }
        }
    }
}

/// Writes a decoded property-list `value` into memory at `at` according to `code`.
pub(super) fn write_value(coder: Id, code: &str, at: usize, value: Option<&Value>, guest: Option<GuestMemory>) {
    let integer = || entry_integer(value.cloned());
    let real = || entry_real(value.cloned());
    unsafe {
        match code.as_bytes().first() {
            Some(b'c' | b'C' | b'B') => *(at as *mut u8) = integer() as u8,
            Some(b's' | b'S') => std::ptr::write_unaligned(at as *mut u16, integer() as u16),
            Some(b'i' | b'I') => std::ptr::write_unaligned(at as *mut u32, integer() as u32),
            Some(b'l' | b'L') if guest.is_some() => std::ptr::write_unaligned(at as *mut u32, integer() as u32),
            Some(b'q' | b'Q' | b'l' | b'L') => std::ptr::write_unaligned(at as *mut i64, integer()),
            Some(b'f') => std::ptr::write_unaligned(at as *mut f32, real() as f32),
            Some(b'd') => std::ptr::write_unaligned(at as *mut f64, real()),
            Some(b'@') => {
                let object = entry_object(coder, value.cloned());
                match guest {
                    Some(memory) => std::ptr::write_unaligned(at as *mut u32, (memory.object_to_guest)(object)),
                    None => std::ptr::write_unaligned(at as *mut usize, object),
                }
            }
            Some(b'{') => {
                let parts = match value {
                    Some(Value::Array(parts)) => parts.as_slice(),
                    _ => &[],
                };
                let mut offset = 0usize;
                for (i, field) in struct_fields(code).iter().enumerate() {
                    let (field_size, field_align) = type_size(field, guest.is_some());
                    offset = offset.next_multiple_of(field_align);
                    write_value(coder, field, at + offset, parts.get(i), guest);
                    offset += field_size;
                }
            }
            Some(b'[') => {
                let parts = match value {
                    Some(Value::Array(parts)) => parts.as_slice(),
                    _ => &[],
                };
                let (count, element) = array_parts(code);
                let (element_size, _) = type_size(&element, guest.is_some());
                for i in 0..count {
                    write_value(coder, &element, at + i * element_size, parts.get(i), guest);
                }
            }
            _ => {
                let (size, _) = type_size(code, guest.is_some());
                std::ptr::write_bytes(at as *mut u8, 0, size);
            }
        }
    }
}

/// Extracts the field type codes of `"{Name=fields}"`, stripping quoted field names.
fn struct_fields(code: &str) -> Vec<String> {
    let inner = code
        .strip_prefix('{')
        .and_then(|trimmed| trimmed.strip_suffix('}'))
        .unwrap_or("");
    let Some((_, fields)) = inner.split_once('=') else {
        return Vec::new();
    };
    let mut plain = String::new();
    let mut quoted = false;
    for character in fields.chars() {
        if character == '"' && (quoted || !plain.ends_with('@')) {
            quoted = !quoted;
        } else if !quoted {
            plain.push(character);
        }
    }
    type_codes(&plain)
}

/// Splits an array type encoding such as `"[4f]"` into `(4, "f")`.
fn array_parts(code: &str) -> (usize, String) {
    let inner = code.trim_start_matches('[').trim_end_matches(']');
    let digits = inner.chars().take_while(char::is_ascii_digit).count();
    (inner[..digits].parse().unwrap_or(0), inner[digits..].to_string())
}
