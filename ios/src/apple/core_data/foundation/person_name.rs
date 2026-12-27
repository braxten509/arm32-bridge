//! Foundation `NSPersonNameComponents`: the separate parts of a person's name.
//!
//! Used by `super::register`. Uses `crate::apple::core_data::string`,
//! `crate::apple::shared::{object, properties}`, and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: the archive keys, `register`, the copied properties, and comparing,
//! copying, and coding.

use crate::apple::core_data::string;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{define_property, property_get, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

const INSTANCE_SIZE: usize = 8;
const BOOL_MASK: usize = 0xFF;
const CLASS_NAME: &str = "NSPersonNameComponents";
/// The six text parts, as their property and archive names.
const TEXT_KEYS: [&str; 6] = [
    "namePrefix",
    "givenName",
    "middleName",
    "familyName",
    "nameSuffix",
    "nickname",
];
const PHONETIC: &str = "phoneticRepresentation";

/// Registers `NSPersonNameComponents`.
pub(super) fn register() {
    let class = define_class(CLASS_NAME, "NSObject", INSTANCE_SIZE);
    class_methods(class, &[("supportsSecureCoding", supports_coding as usize)]);
    methods(
        class,
        &[
            ("namePrefix", name_prefix as usize),
            ("setNamePrefix:", set_name_prefix as usize),
            ("givenName", given_name as usize),
            ("setGivenName:", set_given_name as usize),
            ("middleName", middle_name as usize),
            ("setMiddleName:", set_middle_name as usize),
            ("familyName", family_name as usize),
            ("setFamilyName:", set_family_name as usize),
            ("nameSuffix", name_suffix as usize),
            ("setNameSuffix:", set_name_suffix as usize),
            ("nickname", nickname as usize),
            ("setNickname:", set_nickname as usize),
            ("phoneticRepresentation", phonetic as usize),
            ("setPhoneticRepresentation:", set_phonetic as usize),
            ("isEqual:", is_equal as usize),
            ("hash", hash as usize),
            ("description", describe as usize),
            ("copyWithZone:", copy as usize),
            ("encodeWithCoder:", encode as usize),
            ("initWithCoder:", decode as usize),
        ],
    );
}

define_property!(name_prefix, set_name_prefix, "namePrefix", copy, 0);
define_property!(given_name, set_given_name, "givenName", copy, 0);
define_property!(middle_name, set_middle_name, "middleName", copy, 0);
define_property!(family_name, set_family_name, "familyName", copy, 0);
define_property!(name_suffix, set_name_suffix, "nameSuffix", copy, 0);
define_property!(nickname, set_nickname, "nickname", copy, 0);
define_property!(phonetic, set_phonetic, "phoneticRepresentation", copy, 0);

fn stored(this: Id, key: &'static str) -> Id {
    property_get(this, key).unwrap_or(0) as Id
}

fn texts(this: Id) -> [Option<String>; 6] {
    TEXT_KEYS.map(|key| {
        let value = stored(this, key);
        (value != 0).then(|| string::get(value))
    })
}

fn same(first: Id, second: Id) -> bool {
    let (first_phonetic, second_phonetic) = (stored(first, PHONETIC), stored(second, PHONETIC));
    let phonetics_match = match (first_phonetic, second_phonetic) {
        (0, 0) => true,
        (0, _) | (_, 0) => false,
        (first, second) => same(first, second),
    };
    texts(first) == texts(second) && phonetics_match
}

extern "C" fn supports_coding(_: Class, _: Sel) -> bool {
    true
}

extern "C" fn is_equal(this: Id, _: Sel, other: Id) -> bool {
    let class = runtime::class_named(CLASS_NAME);
    other != 0 && runtime::send(other, "isKindOfClass:", &[class]) & BOOL_MASK != 0 && same(this, other)
}

extern "C" fn hash(this: Id, _: Sel) -> usize {
    TEXT_KEYS
        .iter()
        .map(|&key| stored(this, key))
        .filter(|&value| value != 0)
        .fold(0, |total, value| {
            total.wrapping_mul(31).wrapping_add(string::cf_hash(value) as usize)
        })
}

const DESCRIPTION_KEYS: [&str; 6] = [
    "givenName",
    "familyName",
    "middleName",
    "namePrefix",
    "nameSuffix",
    "nickname",
];

extern "C" fn describe(this: Id, _: Sel) -> Id {
    let parts: Vec<String> = DESCRIPTION_KEYS
        .iter()
        .map(|&key| {
            let value = stored(this, key);
            let text = if value != 0 {
                string::get(value)
            } else {
                "(null)".into()
            };
            format!("{key} = {text}")
        })
        .collect();
    let phonetic_value = stored(this, PHONETIC);
    let phonetic_text = if phonetic_value != 0 {
        string::get(runtime::send(phonetic_value, "description", &[]))
    } else {
        "(null)".into()
    };
    string::make(&format!(
        "<{CLASS_NAME}: {this:#x}> {{{} {PHONETIC} = {phonetic_text} }}",
        parts.join(", ")
    ))
}

extern "C" fn copy(this: Id, _: Sel, _zone: usize) -> Id {
    let copied = runtime::alloc_instance(runtime::class_named(CLASS_NAME));
    for key in TEXT_KEYS.into_iter().chain([PHONETIC]) {
        property_set_object(copied, key, stored(this, key));
    }
    copied
}

extern "C" fn encode(this: Id, _: Sel, coder: Id) {
    for key in TEXT_KEYS.into_iter().chain([PHONETIC]) {
        let archived = string::make(&format!("NS.{key}"));
        runtime::send(coder, "encodeObject:forKey:", &[stored(this, key), archived]);
    }
}

extern "C" fn decode(this: Id, _: Sel, coder: Id) -> Id {
    for key in TEXT_KEYS.into_iter().chain([PHONETIC]) {
        let archived = string::make(&format!("NS.{key}"));
        let value = runtime::send(coder, "decodeObjectForKey:", &[archived]);
        property_set_object(this, key, value);
    }
    this
}
