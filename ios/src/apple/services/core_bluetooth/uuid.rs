//! `CBUUID`: 16-bit, 32-bit and 128-bit Bluetooth identifiers, with Apple's checks and names.
//!
//! Used by `super::register` and the other parts, which compare and write identifiers in full length. Uses
//! `apple::core_data::{data, string}` and `apple::shared`.
//!
//! Main parts, in order: `register`, making one, what it answers, and reading and writing the text.

use crate::apple::core_data::{collections, data, string};
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{property_get, property_set_object};
use crate::apple::shared::sweeper;
use crate::apple_objects::runtime::{self, Class, Id, Sel};

/// What every short identifier stands on: `0000xxxx-0000-1000-8000-00805F9B34FB`.
const BASE: [u8; 16] = [0, 0, 0, 0, 0, 0, 0x10, 0, 0x80, 0, 0, 0x80, 0x5F, 0x9B, 0x34, 0xFB];
/// The names Core Bluetooth gives some assigned numbers instead of their digits.
const NAMES: [(u16, &str); 7] = [
    (0x1800, "Generic Access Profile"),
    (0x1801, "Generic Attribute Profile"),
    (0x1805, "Current Time"),
    (0x1809, "Health Thermometer"),
    (0x180A, "Device Information"),
    (0x180D, "Heart Rate"),
    (0x180F, "Battery"),
];

pub(super) fn register() {
    let class = define_class("CBUUID", "NSObject", 8);
    class_methods(
        class,
        &[
            ("UUIDWithString:", with_string as usize),
            ("UUIDWithData:", with_data as usize),
            ("UUIDWithCFUUID:", with_uuid as usize),
            ("UUIDWithNSUUID:", with_uuid as usize),
        ],
    );
    methods(
        class,
        &[
            ("data", own_data as usize),
            ("UUIDString", uuid_string as usize),
            ("isEqual:", equal as usize),
            ("hash", hash as usize),
            ("description", description as usize),
            ("copyWithZone:", copy as usize),
        ],
    );
    sweeper::sweep_releasing_class(class, |_| {});
}

// ----- Making one -----

/// A new `CBUUID` of 2, 4 or 16 bytes, owned by the caller.
fn make(bytes: &[u8]) -> Id {
    let object = runtime::alloc_instance(runtime::class_named("CBUUID"));
    let kept = data::make(bytes);
    property_set_object(object, "data", kept);
    counted::release(kept);
    object
}

/// The autoreleased `CBUUID` of a text the phone gave, nil when it is none.
pub(super) fn of_text(text: &str) -> Id {
    parse(text).map_or(0, |bytes| {
        // As a game compares them, an assigned number is told short.
        let short = bytes.len() == 16 && bytes[4..] == BASE[4..] && bytes[..2] == [0, 0];
        counted::autorelease(make(if short { &bytes[2..4] } else { &bytes }))
    })
}

extern "C" fn with_string(_this: Class, _: Sel, text: Id) -> Id {
    let text = if text == 0 { String::new() } else { string::get(text) };
    match parse(&text) {
        Some(bytes) => counted::autorelease(make(&bytes)),
        None => {
            collections::raise_named(
                "NSInternalInconsistencyException",
                format!("String {text} does not represent a valid UUID"),
            );
            0
        }
    }
}

extern "C" fn with_data(_this: Class, _: Sel, raw: Id) -> Id {
    let bytes = data::bytes(raw);
    if !matches!(bytes.len(), 2 | 4 | 16) {
        collections::raise_named(
            "NSInternalInconsistencyException",
            format!(
                "Data {{length = {}, bytes = 0x{}}} does not represent a valid UUID",
                bytes.len(),
                super::hex(&bytes)
            ),
        );
        return 0;
    }
    counted::autorelease(make(&bytes))
}

/// From a `CFUUID` or an `NSUUID`, both of which write themselves.
extern "C" fn with_uuid(this: Class, selector: Sel, uuid: Id) -> Id {
    if uuid == 0 {
        return 0;
    }
    with_string(this, selector, runtime::send(uuid, "UUIDString", &[]))
}

// ----- What it answers -----

extern "C" fn own_data(this: Id, _: Sel) -> Id {
    property_get(this, "data").unwrap_or(0) as Id
}

fn bytes_of(uuid: Id) -> Vec<u8> {
    data::bytes(own_data(uuid, 0))
}

/// All sixteen bytes.
fn full(bytes: &[u8]) -> [u8; 16] {
    let mut full = BASE;
    match bytes.len() {
        2 => full[2..4].copy_from_slice(bytes),
        4 => full[..4].copy_from_slice(bytes),
        16 => full.copy_from_slice(bytes),
        _ => {}
    }
    full
}

/// The long text of an identifier object, as Android reads it.
pub(super) fn long_text(uuid: Id) -> String {
    if uuid == 0 {
        String::new()
    } else {
        written(&full(&bytes_of(uuid)))
    }
}

extern "C" fn uuid_string(this: Id, _: Sel) -> Id {
    string::hand_out(&written(&bytes_of(this)))
}

extern "C" fn equal(this: Id, _: Sel, other: Id) -> bool {
    let class = runtime::class_named("CBUUID");
    other != 0
        && (this == other || runtime::send(other, "isKindOfClass:", &[class]) & 0xFF != 0)
        && full(&bytes_of(this)) == full(&bytes_of(other))
}

extern "C" fn hash(this: Id, _: Sel) -> usize {
    full(&bytes_of(this)).iter().fold(5381, |hash, &byte| {
        hash.wrapping_mul(33).wrapping_add(usize::from(byte))
    })
}

extern "C" fn description(this: Id, selector: Sel) -> Id {
    let bytes = bytes_of(this);
    let name = <[u8; 2]>::try_from(bytes.as_slice()).ok().and_then(|short| {
        let number = u16::from_be_bytes(short);
        NAMES.iter().find(|&&(known, _)| known == number)
    });
    match name {
        Some(&(_, name)) => string::hand_out(name),
        None => uuid_string(this, selector),
    }
}

extern "C" fn copy(this: Id, _: Sel, _zone: usize) -> Id {
    counted::retain(this)
}

// ----- Text -----

/// `XXXX`, `0xXXXX`, `XXXXXXXX` or `8-4-4-4-12`.
fn parse(text: &str) -> Option<Vec<u8>> {
    let short = text.strip_prefix("0x").filter(|rest| rest.len() == 4).unwrap_or(text);
    let digits = match short.len() {
        4 | 8 => short.to_string(),
        36 if [8, 13, 18, 23].iter().all(|&place| short.as_bytes()[place] == b'-') => short.replace('-', ""),
        _ => return None,
    };
    if !matches!(digits.len(), 4 | 8 | 32) || !digits.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return None;
    }
    Some(super::unhex(&digits))
}

fn written(bytes: &[u8]) -> String {
    let mut text = super::hex(bytes).to_uppercase();
    if bytes.len() == 16 {
        for place in [20, 16, 12, 8] {
            text.insert(place, '-');
        }
    }
    text
}
