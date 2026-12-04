//! Objective-C method type encodings and direct instance-variable (ivar) field access for KVC.
//!
//! Used by `super` (re-exported for the 32-bit bridge, archivers, and framework callers) and by
//! `super::coding` to box getter results, unbox setter arguments, and fall back to ivars. Uses
//! `crate::apple_objects::{reflect, runtime}` and `crate::fw::{collections, invocation, string, system}`.
//!
//! The 32-bit bridge registers hooks via `set_extra_method_types` and `set_extra_fields` so guest
//! methods and 32-bit ivar layouts (4-byte pointers and `long`s) work transparently alongside host
//! runtime metadata.
//!
//! Main parts, in order: imports and constants, `Field` and hook types, global hook storage,
//! public encoding/hook functions, submodule ivar helpers, and private scanning/lookup helpers.

use std::ffi::{CStr, CString};
use std::ptr::{read_unaligned, write_unaligned};
use std::sync::RwLock;

use crate::apple::core_data::collections::{
    is_number, number_as_f64, number_as_i64, number_bool, number_float, number_int,
};
use crate::apple_objects::reflect;
use crate::apple_objects::runtime::{self, lock, Class, Id, Sel};

/// Byte offset of the type-encoding pointer inside an Objective-C `ivar_t` record.
const IVAR_TYPE_OFFSET: usize = 16;
/// Bitmask extracting an Objective-C `BOOL` byte from a register return value.
const BOOL_BYTE_MASK: usize = 0xFF;
/// Objective-C parameter/return type qualifiers stripped before splitting type codes.
const TYPE_QUALIFIERS: &[u8] = b"rnNoORV";

/// Address and type encoding of one object instance variable, for host or 32-bit guest layouts.
pub struct Field {
    pub at: usize,
    pub kind: String,
    pub guest: bool,
}

/// Callback supplying Objective-C method type encodings for classes outside the host's own tables.
type TypesHook = fn(Class, Sel) -> Option<String>;

/// Callback supplying instance-variable descriptors for objects outside the host's class tables.
pub(super) type FieldsHook = fn(Id, &str) -> Option<Field>;

static EXTRA_TYPES: RwLock<Option<TypesHook>> = RwLock::new(None);
pub(super) static EXTRA_FIELDS: RwLock<Option<FieldsHook>> = RwLock::new(None);

/// Registers the extra method-type lookup hook (used by the 32-bit bridge for guest classes).
pub fn set_extra_method_types(hook: TypesHook) {
    *EXTRA_TYPES.write().unwrap() = Some(hook);
}

/// Registers the extra instance-variable lookup hook (used by the 32-bit bridge for guest objects).
pub fn set_extra_fields(hook: FieldsHook) {
    *EXTRA_FIELDS.write().unwrap() = Some(hook);
}

/// Splits an Objective-C method type encoding into individual type codes without qualifiers or offsets.
///
/// Return type comes first, followed by `self`, `_cmd`, and each parameter; for example
/// `"v24@0:8q16"` becomes `["v", "@", ":", "q"]`.
pub fn type_codes(types: &str) -> Vec<String> {
    let bytes = types.as_bytes();
    let mut codes = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        while i < bytes.len() && TYPE_QUALIFIERS.contains(&bytes[i]) {
            i += 1;
        }
        if i >= bytes.len() {
            break;
        }
        let start = i;
        i = skip_type_code(bytes, i).min(bytes.len());
        codes.push(types[start..i].to_string());
        while i < bytes.len() && (bytes[i].is_ascii_digit() || bytes[i] == b'-') {
            i += 1;
        }
    }
    codes
}

/// Rewrites every float code (`f`) to double (`d`) while keeping struct and quoted field names intact.
pub fn float_as_double(types: &str) -> String {
    let mut result = String::with_capacity(types.len());
    let mut chars = types.chars().peekable();
    while let Some(character) = chars.next() {
        result.push(match character {
            'f' => 'd',
            _ => character,
        });
        let end = match character {
            '{' | '(' => '=',
            '"' => '"',
            _ => continue,
        };
        // Copy struct/union/field names literally up to their closing delimiter.
        for next_character in chars.by_ref() {
            result.push(next_character);
            if next_character == end || (end == '=' && matches!(next_character, '}' | ')')) {
                break;
            }
        }
    }
    result
}

/// Looks up the Objective-C type encoding of `selector` on `receiver` (extra hook first, then host tables).
pub(super) fn types_of(receiver: Id, selector: Sel) -> Option<String> {
    let class = lock().class_of(receiver);
    let owner = lock().owner_of(class, selector)?;
    let hook = *EXTRA_TYPES.read().unwrap();
    hook.and_then(|lookup| lookup(owner, selector))
        .or_else(|| crate::apple::core_data::invocation::method_types(class, selector))
}

/// Finds the ivar backing `key` when the class's `+accessInstanceVariablesDirectly` returns YES.
pub(super) fn ivar_for(this: Id, key: &str) -> Option<Field> {
    let class = lock().class_of(this);
    if runtime::send(class, "accessInstanceVariablesDirectly", &[]) & BOOL_BYTE_MASK == 0 {
        return None;
    }
    field_for(this, key)
}

/// Reads and boxes the value stored at `field` (handling both host and 32-bit guest layouts).
pub(super) fn read_field(field: &Field) -> Option<Id> {
    let address = field.at;
    let guest_memory = field.guest.then(crate::apple::services::system::guest_memory).flatten();
    unsafe {
        Some(match field.kind.as_bytes().first()? {
            b'@' | b'#' => match guest_memory {
                Some(memory) => (memory.object_to_host)(read_unaligned(address as *const u32)),
                None if field.guest => return None,
                None => read_unaligned(address as *const Id),
            },
            b'c' => number_int(read_unaligned(address as *const i8) as i64),
            b'C' => number_int(read_unaligned(address as *const u8) as i64),
            b'B' => number_bool(read_unaligned(address as *const u8) != 0),
            b's' => number_int(read_unaligned(address as *const i16) as i64),
            b'S' => number_int(read_unaligned(address as *const u16) as i64),
            b'i' => number_int(read_unaligned(address as *const i32) as i64),
            b'I' => number_int(read_unaligned(address as *const u32) as i64),
            // A 32-bit game's `long` is 4 bytes wide.
            b'l' if field.guest => number_int(read_unaligned(address as *const i32) as i64),
            b'L' if field.guest => number_int(read_unaligned(address as *const u32) as i64),
            b'l' | b'q' | b'L' | b'Q' => number_int(read_unaligned(address as *const i64)),
            b'f' => number_float(read_unaligned(address as *const f32) as f64),
            b'd' => number_float(read_unaligned(address as *const f64)),
            _ => return None,
        })
    }
}

/// Writes `value` into `field` (retaining/releasing objects and unboxing numbers); returns false if unsupported.
pub(super) fn write_field(field: &Field, value: Id) -> bool {
    let address = field.at;
    let integer = || {
        if is_number(value) {
            number_as_i64(value)
        } else {
            crate::apple::core_data::string::get(value).trim().parse().unwrap_or(0)
        }
    };
    let real = || {
        if is_number(value) {
            number_as_f64(value)
        } else {
            crate::apple::core_data::string::get(value)
                .trim()
                .parse()
                .unwrap_or(0.0)
        }
    };
    let guest_memory = field.guest.then(crate::apple::services::system::guest_memory).flatten();
    unsafe {
        match field.kind.as_bytes().first() {
            Some(b'@') => {
                let retained = if value == 0 {
                    0
                } else {
                    runtime::send(value, "retain", &[])
                };
                let old_value = match guest_memory {
                    Some(memory) => {
                        let old_value = (memory.object_to_host)(read_unaligned(address as *const u32));
                        write_unaligned(address as *mut u32, (memory.object_to_guest)(retained));
                        old_value
                    }
                    None if field.guest => return false,
                    None => {
                        let old_value = read_unaligned(address as *const Id);
                        write_unaligned(address as *mut Id, retained);
                        old_value
                    }
                };
                if old_value != 0 {
                    runtime::send(old_value, "release", &[]);
                }
            }
            Some(b'c' | b'C' | b'B') => write_unaligned(address as *mut u8, integer() as u8),
            Some(b's' | b'S') => write_unaligned(address as *mut u16, integer() as u16),
            Some(b'i' | b'I') => write_unaligned(address as *mut u32, integer() as u32),
            Some(b'l' | b'L') if field.guest => write_unaligned(address as *mut u32, integer() as u32),
            Some(b'l' | b'q' | b'L' | b'Q') => write_unaligned(address as *mut i64, integer()),
            Some(b'f') => write_unaligned(address as *mut f32, real() as f32),
            Some(b'd') => write_unaligned(address as *mut f64, real()),
            _ => return false,
        }
    }
    true
}

/// Reports whether `write_field` supports storing a KVC value into `field`.
pub(super) fn field_writable(field: &Field) -> bool {
    match field.kind.as_bytes().first() {
        Some(b'@') => !field.guest || crate::apple::services::system::guest_memory().is_some(),
        Some(b'c' | b'C' | b'B' | b's' | b'S' | b'i' | b'I' | b'l' | b'L' | b'q' | b'Q' | b'f' | b'd') => true,
        _ => false,
    }
}

/// Advances past one Objective-C type code starting at `i` in `bytes`.
fn skip_type_code(bytes: &[u8], i: usize) -> usize {
    match bytes.get(i) {
        None => i,
        Some(b'^') => skip_type_code(bytes, i + 1),
        Some(b'@') => match bytes.get(i + 1) {
            Some(b'?') => i + 2,
            Some(b'"') => bytes[i + 2..]
                .iter()
                .position(|&byte| byte == b'"')
                .map_or(bytes.len(), |end| i + 3 + end),
            _ => i + 1,
        },
        Some(b'{' | b'(' | b'[') => {
            let mut depth = 0;
            let mut j = i;
            while j < bytes.len() {
                match bytes[j] {
                    b'{' | b'(' | b'[' => depth += 1,
                    b'}' | b')' | b']' => {
                        depth -= 1;
                        if depth == 0 {
                            return j + 1;
                        }
                    }
                    b'"' => {
                        j += bytes[j + 1..]
                            .iter()
                            .position(|&byte| byte == b'"')
                            .map_or(bytes.len(), |end| end + 1);
                    }
                    _ => {}
                }
                j += 1;
            }
            bytes.len()
        }
        Some(b'b') => i + 1 + bytes[i + 1..].iter().take_while(|byte| byte.is_ascii_digit()).count(),
        Some(_) => i + 1,
    }
}

/// Searches `receiver` for an ivar matching Apple's KVC fallback order (`_key`, `_isKey`, `key`, `isKey`).
fn field_for(receiver: Id, key: &str) -> Option<Field> {
    let class = lock().class_of(receiver);
    let capitalized_key = super::capitalized(key);
    let hook = *EXTRA_FIELDS.read().unwrap();
    for name in [
        format!("_{key}"),
        format!("_is{capitalized_key}"),
        key.to_string(),
        format!("is{capitalized_key}"),
    ] {
        if let Some(field) = hook.and_then(|lookup| lookup(receiver, &name)) {
            return Some(field);
        }
        let Ok(ivar_name) = CString::new(name) else {
            continue;
        };
        let ivar = reflect::get_instance_variable(class, ivar_name.as_ptr());
        if ivar == 0 {
            continue;
        }
        // `ivar_t { int32_t *offset; const char *name; const char *type; ... }`
        unsafe {
            let offset_cell = *(ivar as *const usize);
            let offset = if offset_cell == 0 {
                0
            } else {
                *(offset_cell as *const i32) as isize
            };
            let types = *((ivar + IVAR_TYPE_OFFSET) as *const *const libc::c_char);
            let kind = if types.is_null() {
                "@".to_string()
            } else {
                CStr::from_ptr(types).to_string_lossy().into_owned()
            };
            return Some(Field {
                at: (receiver as isize + offset) as usize,
                kind,
                guest: false,
            });
        }
    }
    None
}
