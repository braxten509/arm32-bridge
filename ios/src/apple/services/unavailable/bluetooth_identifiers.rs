//! CoreBluetooth `CBUUID`: 16-bit, 32-bit, and 128-bit Bluetooth UUID parsing and formatting.
//!
//! Used by `super::register`. Supports `+UUIDWithString:`, `+UUIDWithData:`, `+UUIDWithCFUUID:`,
//! `+UUIDWithNSUUID:`, `-data`, `-UUIDString`, `-isEqual:`, `-hash`, `-description`, and
//! `-copyWithZone:`.
//!
//! Uses `crate::apple::core_data::{data, string}`, `crate::apple::shared::{counted, object,
//! properties}`, and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: constants, `register`, factory class methods, instance methods, and
//! hex/UUID parsing and formatting helpers.

use crate::apple::core_data::{data, string};
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{property_get, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

const OBJECT_SIZE: usize = 8;
const UUID_16_BYTES: usize = 2;
const UUID_32_BYTES: usize = 4;
const UUID_128_BYTES: usize = 16;

/// Registers the `CBUUID` class and all its standard CoreBluetooth methods.
pub(super) fn register() {
    let class = define_class("CBUUID", "NSObject", OBJECT_SIZE);
    class_methods(
        class,
        &[
            ("UUIDWithString:", uuid_with_string as usize),
            ("UUIDWithData:", uuid_with_data as usize),
            ("UUIDWithCFUUID:", uuid_with_cfuuid as usize),
            ("UUIDWithNSUUID:", uuid_with_nsuuid as usize),
        ],
    );
    methods(
        class,
        &[
            ("data", uuid_data as usize),
            ("UUIDString", uuid_string as usize),
            ("isEqual:", uuid_is_equal as usize),
            ("hash", uuid_hash as usize),
            ("description", uuid_description as usize),
            ("copyWithZone:", uuid_copy as usize),
        ],
    );
}

fn make_uuid(class: Class, raw_bytes: &[u8]) -> Id {
    let object = runtime::alloc_instance(class);
    let data_object = data::make(raw_bytes);
    property_set_object(object, "data", data_object);
    counted::release(data_object);
    counted::autorelease(object)
}

extern "C" fn uuid_with_string(class: Class, _: Sel, text: Id) -> Id {
    if text == 0 || !string::is_string(text) {
        return 0;
    }
    let Some(bytes) = parse_uuid_string(&string::get(text)) else {
        return 0;
    };
    make_uuid(class, &bytes)
}

extern "C" fn uuid_with_data(class: Class, _: Sel, raw: Id) -> Id {
    if raw == 0 {
        return 0;
    }
    let bytes = data::bytes(raw);
    if !matches!(bytes.len(), UUID_16_BYTES | UUID_32_BYTES | UUID_128_BYTES) {
        return 0;
    }
    make_uuid(class, &bytes)
}

extern "C" fn uuid_with_cfuuid(class: Class, _: Sel, cf_uuid: Id) -> Id {
    if cf_uuid == 0 {
        return 0;
    }
    if runtime::responds(cf_uuid, "getUUIDBytes:") {
        let mut bytes = [0u8; UUID_128_BYTES];
        runtime::send(cf_uuid, "getUUIDBytes:", &[bytes.as_mut_ptr() as usize]);
        return make_uuid(class, &bytes);
    }
    let text = runtime::send(cf_uuid, "UUIDString", &[]);
    uuid_with_string(class, 0, text)
}

extern "C" fn uuid_with_nsuuid(class: Class, _: Sel, ns_uuid: Id) -> Id {
    if ns_uuid == 0 {
        return 0;
    }
    let mut bytes = [0u8; UUID_128_BYTES];
    runtime::send(ns_uuid, "getUUIDBytes:", &[bytes.as_mut_ptr() as usize]);
    make_uuid(class, &bytes)
}

extern "C" fn uuid_data(this: Id, _: Sel) -> Id {
    property_get(this, "data").unwrap_or(0) as Id
}

extern "C" fn uuid_string(this: Id, _: Sel) -> Id {
    let raw = uuid_data(this, 0);
    if raw == 0 {
        return string::hand_out("");
    }
    let bytes = data::bytes(raw);
    string::hand_out(&format_uuid_bytes(&bytes))
}

extern "C" fn uuid_is_equal(this: Id, _: Sel, other: Id) -> bool {
    if this == other {
        return true;
    }
    if other == 0 {
        return false;
    }
    let uuid_class = runtime::class_named("CBUUID");
    if runtime::send(other, "isKindOfClass:", &[uuid_class]) & 0xFF == 0 {
        return false;
    }
    let first = uuid_data(this, 0);
    let second = uuid_data(other, 0);
    if first == 0 || second == 0 {
        return first == second;
    }
    data::bytes(first) == data::bytes(second)
}

extern "C" fn uuid_hash(this: Id, _: Sel) -> usize {
    let raw = uuid_data(this, 0);
    if raw == 0 {
        return 0;
    }
    let mut hash: usize = 5381;
    for byte in data::bytes(raw) {
        hash = hash.wrapping_mul(33).wrapping_add(usize::from(byte));
    }
    hash
}

extern "C" fn uuid_description(this: Id, selector: Sel) -> Id {
    uuid_string(this, selector)
}

extern "C" fn uuid_copy(this: Id, _: Sel, _zone: usize) -> Id {
    counted::retain(this)
}

/// Parses 16-bit (`XXXX`), 32-bit (`XXXXXXXX`), or 128-bit (`8-4-4-4-12`) Bluetooth UUID strings.
fn parse_uuid_string(text: &str) -> Option<Vec<u8>> {
    let trimmed = text.trim();
    match trimmed.len() {
        4 => decode_hex(trimmed),
        8 => decode_hex(trimmed),
        36 => {
            let bytes = trimmed.as_bytes();
            if bytes[8] != b'-' || bytes[13] != b'-' || bytes[18] != b'-' || bytes[23] != b'-' {
                return None;
            }
            let compact: String = trimmed.chars().filter(|&character| character != '-').collect();
            if compact.len() != 32 {
                return None;
            }
            decode_hex(&compact)
        }
        _ => None,
    }
}

fn decode_hex(hex: &str) -> Option<Vec<u8>> {
    if !hex.len().is_multiple_of(2) {
        return None;
    }
    let mut out = Vec::with_capacity(hex.len() / 2);
    let bytes = hex.as_bytes();
    let mut index = 0;
    while index < bytes.len() {
        let high = hex_nibble(bytes[index])?;
        let low = hex_nibble(bytes[index + 1])?;
        out.push((high << 4) | low);
        index += 2;
    }
    Some(out)
}

fn hex_nibble(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

fn format_uuid_bytes(bytes: &[u8]) -> String {
    match bytes.len() {
        UUID_16_BYTES => format!("{:02X}{:02X}", bytes[0], bytes[1]),
        UUID_32_BYTES => format!("{:02X}{:02X}{:02X}{:02X}", bytes[0], bytes[1], bytes[2], bytes[3]),
        UUID_128_BYTES => format!(
            "{:02X}{:02X}{:02X}{:02X}-{:02X}{:02X}-{:02X}{:02X}-{:02X}{:02X}-{:02X}{:02X}{:02X}{:02X}{:02X}{:02X}",
            bytes[0],
            bytes[1],
            bytes[2],
            bytes[3],
            bytes[4],
            bytes[5],
            bytes[6],
            bytes[7],
            bytes[8],
            bytes[9],
            bytes[10],
            bytes[11],
            bytes[12],
            bytes[13],
            bytes[14],
            bytes[15]
        ),
        _ => String::new(),
    }
}
