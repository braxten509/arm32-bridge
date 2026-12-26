//! Foundation `NSUUID` and Core Foundation `CFUUID` stand-ins.
//!
//! Used by `super::register`, `crate::apple::screens::views` (`identifierForVendor`), and
//! `crate::apple::services::unavailable` (`ASIdentifierManager`) via `uuid_from_string`, and
//! `crate::apple_system::libc` (`uuid_*`) via `random_uuid_bytes` and `uuid_text`.
//!
//! Uses `crate::apple::shared::object`, `crate::apple_objects::runtime`,
//! `crate::apple::core_data::string`, and `crate::loader::symbols::Registry`.
//!
//! Main parts, in order: UUID byte constants, `UuidBytes` ABI struct, public `uuid_from_string`
//! and `random_uuid_bytes`, `register`, Objective-C `NSUUID` methods, and Core Foundation `CFUUID` C functions.

use crate::apple::core_data::string;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::loader::symbols::Registry;

const PAYLOAD_OFFSET: usize = 8;
const UUID_BYTES: usize = 16;
const UUID_HEX_DIGITS: usize = 32;
const UUID_VERSION_BYTE: usize = 6;
const UUID_VERSION_MASK: u8 = 0x0F;
const UUID_VERSION_FOUR: u8 = 0x40;
const UUID_VARIANT_BYTE: usize = 8;
const UUID_VARIANT_MASK: u8 = 0x3F;
const UUID_VARIANT_RFC: u8 = 0x80;

/// C-compatible 16-byte UUID value returned by `CFUUIDGetUUIDBytes`.
#[repr(C)]
pub struct UuidBytes([u8; UUID_BYTES]);

/// Parses a hyphenated or bare hexadecimal UUID string into a new `NSUUID` object.
pub fn uuid_from_string(text: &str) -> Id {
    let hex: String = text.chars().filter(|character| character.is_ascii_hexdigit()).collect();
    if hex.len() != UUID_HEX_DIGITS {
        return 0;
    }
    let object = runtime::alloc_instance(runtime::class_named("NSUUID"));
    let bytes = unsafe { &mut *((object + PAYLOAD_OFFSET) as *mut [u8; UUID_BYTES]) };
    for i in 0..UUID_BYTES {
        bytes[i] = u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16).unwrap_or(0);
    }
    object
}

/// A new random (version 4) UUID.
pub fn random_uuid_bytes() -> [u8; UUID_BYTES] {
    let mut bytes = [0u8; UUID_BYTES];
    unsafe { libc::getrandom(bytes.as_mut_ptr() as *mut _, UUID_BYTES, 0) };
    bytes[UUID_VERSION_BYTE] = (bytes[UUID_VERSION_BYTE] & UUID_VERSION_MASK) | UUID_VERSION_FOUR;
    bytes[UUID_VARIANT_BYTE] = (bytes[UUID_VARIANT_BYTE] & UUID_VARIANT_MASK) | UUID_VARIANT_RFC;
    bytes
}

/// Registers `NSUUID` methods and `CFUUID` C functions.
pub(super) fn register(registry: &mut Registry) {
    let uuid = define_class("NSUUID", "NSObject", 24);
    class_methods(
        uuid,
        &[
            ("UUID", uuid_new as usize),
            (
                "supportsSecureCoding",
                crate::apple::shared::stubs::return_true as usize,
            ),
        ],
    );
    methods(
        uuid,
        &[
            ("init", uuid_init as usize),
            ("initWithUUIDString:", uuid_init_with_string as usize),
            ("initWithUUIDBytes:", uuid_init_with_bytes as usize),
            ("encodeWithCoder:", uuid_encode as usize),
            ("initWithCoder:", uuid_decode as usize),
            ("UUIDString", uuid_string as usize),
            ("getUUIDBytes:", uuid_get_bytes as usize),
            ("description", uuid_string as usize),
        ],
    );
    registry.function("CFUUIDCreate", cf_uuid_create as usize);
    registry.function("CFUUIDCreateString", cf_uuid_create_string as usize);
    registry.function("CFUUIDCreateFromString", cf_uuid_create_from_string as usize);
    registry.function("CFUUIDGetUUIDBytes", cf_uuid_get_bytes as usize);
}

extern "C" fn uuid_encode(this: Id, _: Sel, coder: Id) {
    runtime::send(
        coder,
        "encodeBytes:length:forKey:",
        &[this + PAYLOAD_OFFSET, UUID_BYTES, string::make("NS.uuidbytes")],
    );
}

extern "C" fn uuid_decode(this: Id, selector: Sel, coder: Id) -> Id {
    let mut length = 0usize;
    let bytes = runtime::send(
        coder,
        "decodeBytesForKey:returnedLength:",
        &[string::make("NS.uuidbytes"), (&mut length as *mut usize) as usize],
    );
    if length != UUID_BYTES || bytes == 0 {
        return 0;
    }
    uuid_init_with_bytes(this, selector, bytes as *const [u8; UUID_BYTES])
}

// ----- NSUUID: { isa, [u8; 16] } -----

/// The 36-character `8-4-4-4-12` form in capitals, as Apple writes it.
pub fn uuid_text(bytes: &[u8; UUID_BYTES]) -> String {
    let hex: Vec<String> = bytes.iter().map(|byte| format!("{byte:02X}")).collect();
    format!(
        "{}-{}-{}-{}-{}",
        hex[0..4].concat(),
        hex[4..6].concat(),
        hex[6..8].concat(),
        hex[8..10].concat(),
        hex[10..16].concat()
    )
}

extern "C" fn uuid_new(class: Class, _: Sel) -> Id {
    let object = runtime::alloc_instance(class);
    uuid_init(object, 0)
}

extern "C" fn uuid_init(this: Id, _: Sel) -> Id {
    unsafe { *((this + PAYLOAD_OFFSET) as *mut [u8; UUID_BYTES]) = random_uuid_bytes() };
    this
}

extern "C" fn uuid_init_with_string(_this: Id, _: Sel, text: Id) -> Id {
    uuid_from_string(&string::get(text))
}

extern "C" fn uuid_init_with_bytes(this: Id, _: Sel, bytes: *const [u8; UUID_BYTES]) -> Id {
    unsafe {
        *((this + PAYLOAD_OFFSET) as *mut [u8; UUID_BYTES]) = if bytes.is_null() { [0; UUID_BYTES] } else { *bytes }
    };
    this
}

extern "C" fn uuid_string(this: Id, _: Sel) -> Id {
    string::make(&uuid_text(unsafe {
        &*((this + PAYLOAD_OFFSET) as *const [u8; UUID_BYTES])
    }))
}

extern "C" fn uuid_get_bytes(this: Id, _: Sel, output: *mut [u8; UUID_BYTES]) {
    unsafe { *output = *((this + PAYLOAD_OFFSET) as *const [u8; UUID_BYTES]) };
}

// CFUUID: the same object as NSUUID here (the game only uses CF functions on it).

extern "C" fn cf_uuid_create(_allocator: usize) -> Id {
    uuid_new(runtime::class_named("NSUUID"), 0)
}

extern "C" fn cf_uuid_create_string(_allocator: usize, uuid: Id) -> Id {
    if uuid == 0 {
        return 0;
    }
    uuid_string(uuid, 0)
}

extern "C" fn cf_uuid_create_from_string(_allocator: usize, text: Id) -> Id {
    if text == 0 {
        return 0;
    }
    uuid_from_string(&string::get(text))
}

extern "C" fn cf_uuid_get_bytes(uuid: Id) -> UuidBytes {
    if uuid == 0 {
        return UuidBytes([0; UUID_BYTES]);
    }
    UuidBytes(unsafe { *((uuid + PAYLOAD_OFFSET) as *const [u8; UUID_BYTES]) })
}
