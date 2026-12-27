//! `CMTag`: a small labelled value saying what a track or picture is, such as which eye it is for.
//!
//! Used by `super::register`, `super::tag_collections` and `super::tagged_groups`. Uses
//! `crate::apple::core_data::{collections, string}`.
//!
//! Main parts, in order: the tag, its numbers, dictionaries, `register`, the C functions, and the
//! constant tags.

use crate::apple::core_data::{collections, string};
use crate::apple_objects::runtime::Id;
use crate::loader::symbols::{leak, Registry};

/// The `CMTagDataType` numbers.
pub(super) const SIGNED: u32 = 2;
pub(super) const FLOAT: u32 = 3;
pub(super) const CODE: u32 = 5;
pub(super) const FLAGS: u32 = 7;

/// `CMTag`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(super) struct Tag {
    pub(super) category: u32,
    pub(super) data_type: u32,
    pub(super) value: u64,
}

pub(super) const fn code(text: &[u8; 4]) -> u32 {
    u32::from_be_bytes(*text)
}

impl Tag {
    pub(super) const fn new(category: &[u8; 4], data_type: u32, value: u64) -> Tag {
        Tag {
            category: code(category),
            data_type,
            value,
        }
    }

    pub(super) fn is_valid(&self) -> bool {
        matches!(self.data_type, SIGNED | FLOAT | CODE | FLAGS)
    }

    /// The tag as a property-list dictionary.
    pub(super) fn dictionary(&self) -> Id {
        let value = if self.data_type == FLOAT {
            collections::number_float(f64::from_bits(self.value))
        } else {
            collections::number_int(self.value as i64)
        };
        collections::dictionary_from(&[
            (
                string::hand_out("category"),
                collections::number_int(i64::from(self.category)),
            ),
            (
                string::hand_out("flags"),
                collections::number_int(i64::from(self.data_type)),
            ),
            (string::hand_out("value"), value),
        ])
    }

    pub(super) fn from_dictionary(dictionary: Id) -> Option<Tag> {
        if !collections::is_dictionary(dictionary) {
            return None;
        }
        let entry = |name: &str| {
            let number = collections::dictionary_named(dictionary, name);
            collections::is_number(number).then_some(number)
        };
        let data_type = u32::try_from(collections::number_as_i64(entry("flags")?)).ok()?;
        let value = entry("value")?;
        let value = if data_type == FLOAT {
            collections::number_as_f64(value).to_bits()
        } else {
            collections::number_as_i64(value) as u64
        };
        let category = u32::try_from(collections::number_as_i64(entry("category")?)).ok()?;
        Some(Tag {
            category,
            data_type,
            value,
        })
    }

    pub(super) fn description(&self) -> String {
        let category: String = self
            .category
            .to_be_bytes()
            .iter()
            .map(|&byte| char::from(byte))
            .collect();
        let value = match self.data_type {
            SIGNED => format!("{}", self.value as i64),
            FLOAT => format!("{}", f64::from_bits(self.value)),
            CODE => (self.value as u32)
                .to_be_bytes()
                .iter()
                .map(|&byte| char::from(byte))
                .collect(),
            FLAGS => format!("{:#x}", self.value),
            _ => return "{INVALID}".into(),
        };
        format!("{{category:'{category}' value:{value}}}")
    }
}

/// Registers the tag functions and constant tags.
pub(super) fn register(registry: &mut Registry) {
    for (name, function) in [
        ("CMTagMakeWithSInt64Value", make_signed as usize),
        ("CMTagMakeWithFloat64Value", make_float as usize),
        ("CMTagMakeWithOSTypeValue", make_code as usize),
        ("CMTagMakeWithFlagsValue", make_flags as usize),
        ("CMTagGetCategory", category as usize),
        ("CMTagGetValueDataType", data_type as usize),
        ("CMTagHasSInt64Value", has_signed as usize),
        ("CMTagHasFloat64Value", has_float as usize),
        ("CMTagHasOSTypeValue", has_code as usize),
        ("CMTagHasFlagsValue", has_flags as usize),
        ("CMTagGetSInt64Value", signed_value as usize),
        ("CMTagGetFloat64Value", float_value as usize),
        ("CMTagGetOSTypeValue", code_value as usize),
        ("CMTagGetFlagsValue", flags_value as usize),
        ("CMTagIsValid", is_valid as usize),
        ("CMTagEqualToTag", equal as usize),
        ("CMTagCompare", compare as usize),
        ("CMTagHash", hash as usize),
        ("CMTagCopyAsDictionary", copy_dictionary as usize),
        ("CMTagMakeFromDictionary", from_dictionary as usize),
        ("CMTagCopyDescription", copy_description as usize),
    ] {
        registry.function(name, function);
    }
    for (name, tag) in CONSTANTS {
        registry.data(name, leak(*tag));
    }
}

fn with_category(category: u32, data_type: u32, value: u64) -> Tag {
    Tag {
        category,
        data_type,
        value,
    }
}

extern "C" fn make_signed(category: u32, value: i64) -> Tag {
    with_category(category, SIGNED, value as u64)
}

extern "C" fn make_float(category: u32, value: f64) -> Tag {
    with_category(category, FLOAT, value.to_bits())
}

extern "C" fn make_code(category: u32, value: u32) -> Tag {
    with_category(category, CODE, u64::from(value))
}

extern "C" fn make_flags(category: u32, value: u64) -> Tag {
    with_category(category, FLAGS, value)
}

extern "C" fn category(tag: Tag) -> u32 {
    tag.category
}

extern "C" fn data_type(tag: Tag) -> u32 {
    tag.data_type
}

extern "C" fn has_signed(tag: Tag) -> u8 {
    u8::from(tag.data_type == SIGNED)
}

extern "C" fn has_float(tag: Tag) -> u8 {
    u8::from(tag.data_type == FLOAT)
}

extern "C" fn has_code(tag: Tag) -> u8 {
    u8::from(tag.data_type == CODE)
}

extern "C" fn has_flags(tag: Tag) -> u8 {
    u8::from(tag.data_type == FLAGS)
}

extern "C" fn signed_value(tag: Tag) -> i64 {
    if tag.data_type == SIGNED {
        tag.value as i64
    } else {
        0
    }
}

extern "C" fn float_value(tag: Tag) -> f64 {
    if tag.data_type == FLOAT {
        f64::from_bits(tag.value)
    } else {
        0.0
    }
}

extern "C" fn code_value(tag: Tag) -> u32 {
    if tag.data_type == CODE {
        tag.value as u32
    } else {
        0
    }
}

extern "C" fn flags_value(tag: Tag) -> u64 {
    if tag.data_type == FLAGS {
        tag.value
    } else {
        0
    }
}

extern "C" fn is_valid(tag: Tag) -> u8 {
    u8::from(tag.is_valid())
}

extern "C" fn equal(one: Tag, other: Tag) -> u8 {
    u8::from(one == other)
}

/// `CFComparisonResult`: by category, then kind of value, then value.
extern "C" fn compare(one: Tag, other: Tag) -> isize {
    one.cmp(&other) as isize
}

extern "C" fn hash(tag: Tag) -> usize {
    let mixed = (u64::from(tag.category) << 32 | u64::from(tag.data_type)) ^ tag.value.rotate_left(17);
    mixed as usize
}

extern "C" fn copy_dictionary(tag: Tag, _allocator: usize) -> Id {
    tag.dictionary()
}

extern "C" fn from_dictionary(dictionary: Id) -> Tag {
    Tag::from_dictionary(dictionary).unwrap_or_default()
}

extern "C" fn copy_description(_allocator: usize, tag: Tag) -> Id {
    string::make(&tag.description())
}

/// The tags Core Media exports by name; eyes are flags, kinds of picture are four-letter codes.
const CONSTANTS: &[(&str, Tag)] = &[
    (
        "kCMTagInvalid",
        Tag {
            category: 0,
            data_type: 0,
            value: 0,
        },
    ),
    ("kCMTagMediaTypeVideo", Tag::new(b"mdia", CODE, code(b"vide") as u64)),
    ("kCMTagMediaSubTypeHEVC", Tag::new(b"msub", CODE, code(b"hvc1") as u64)),
    ("kCMTagPackingTypeNone", Tag::new(b"pack", CODE, code(b"none") as u64)),
    (
        "kCMTagPackingTypeSideBySide",
        Tag::new(b"pack", CODE, code(b"side") as u64),
    ),
    (
        "kCMTagPackingTypeOverUnder",
        Tag::new(b"pack", CODE, code(b"over") as u64),
    ),
    (
        "kCMTagProjectionTypeRectangular",
        Tag::new(b"proj", CODE, code(b"rect") as u64),
    ),
    (
        "kCMTagProjectionTypeEquirectangular",
        Tag::new(b"proj", CODE, code(b"equi") as u64),
    ),
    (
        "kCMTagProjectionTypeHalfEquirectangular",
        Tag::new(b"proj", CODE, code(b"hequ") as u64),
    ),
    (
        "kCMTagProjectionTypeFisheye",
        Tag::new(b"proj", CODE, code(b"fish") as u64),
    ),
    ("kCMTagStereoNone", Tag::new(b"eyes", FLAGS, 0)),
    ("kCMTagStereoLeftEye", Tag::new(b"eyes", FLAGS, 1)),
    ("kCMTagStereoRightEye", Tag::new(b"eyes", FLAGS, 2)),
    ("kCMTagStereoLeftAndRightEye", Tag::new(b"eyes", FLAGS, 3)),
    ("kCMTagStereoInterpretationOrderReversed", Tag::new(b"eyei", FLAGS, 1)),
];
