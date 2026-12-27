//! `NSPropertyListSerialization` Objective-C class methods and format validation.
//!
//! Used by `super::register` (re-exported to `crate::apple::register`) so iPhone apps can serialize
//! and deserialize XML and binary property lists via both modern and legacy Foundation selectors.
//! Uses `super`, sibling `collections`, `data`, and `string`, `apple::services::extras`,
//! `apple::shared::{counted, object}`, `apple_objects::runtime`, and `loader::symbols`.
//!
//! Main parts, in order: format and error constants, `register`, conversion helpers (`to_data`,
//! `from_data`), and Objective-C class methods.

use super::super::{collections, data, string};
use super::{from_object, parse, to_binary, to_object, to_xml};
use crate::apple::services::extras;
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, define_class};
use crate::apple_objects::runtime::{Class, Id, Sel};
use crate::loader::symbols::Registry;

const OBJECT_INSTANCE_SIZE: usize = 8;
/// `NSPropertyListXMLFormat_v1_0` format constant.
pub(super) const XML_FORMAT: usize = 100;
/// `NSPropertyListBinaryFormat_v1_0` format constant.
pub(super) const BINARY_FORMAT: usize = 200;
const COCOA_READ_CORRUPT_ERROR: isize = 3840;
const COCOA_WRITE_STREAM_ERROR: isize = 3851;

/// Registers the `NSPropertyListSerialization` class and its serialization class methods.
pub fn register(_registry: &mut Registry) {
    let class = define_class("NSPropertyListSerialization", "NSObject", OBJECT_INSTANCE_SIZE);
    class_methods(
        class,
        &[
            ("dataWithPropertyList:format:options:error:", serialize as usize),
            ("dataFromPropertyList:format:errorDescription:", serialize_old as usize),
            ("propertyListWithData:options:format:error:", deserialize as usize),
            (
                "propertyListFromData:mutabilityOption:format:errorDescription:",
                deserialize_old as usize,
            ),
            ("propertyList:isValidForFormat:", is_valid as usize),
        ],
    );
}

fn put<T>(output: *mut T, value: T) {
    if !output.is_null() {
        unsafe { *output = value };
    }
}

/// Serializes `list` to autoreleased `NSData` in `XML_FORMAT` or `BINARY_FORMAT`.
fn to_data(list: Id, format: usize) -> Option<Id> {
    let value = from_object(list)?;
    let bytes = match format {
        XML_FORMAT => to_xml(&value).into_bytes(),
        BINARY_FORMAT => to_binary(&value),
        _ => return None,
    };
    Some(counted::autorelease(data::make(&bytes)))
}

fn from_data(source_data: Id, format: *mut usize) -> Option<Id> {
    if source_data == 0 || !data::is_data(source_data) {
        return None;
    }
    let bytes = data::bytes(source_data);
    let value = parse(&bytes)?;
    put(
        format,
        if bytes.starts_with(b"bplist") {
            BINARY_FORMAT
        } else {
            XML_FORMAT
        },
    );
    Some(to_object(&value))
}

extern "C" fn serialize(_: Class, _: Sel, list: Id, format: usize, _options: usize, error: *mut Id) -> Id {
    to_data(list, format).unwrap_or_else(|| {
        put(
            error,
            extras::error_autoreleased(
                "NSCocoaErrorDomain",
                COCOA_WRITE_STREAM_ERROR,
                "The property list can't be written.",
            ),
        );
        0
    })
}

extern "C" fn serialize_old(_: Class, _: Sel, list: Id, format: usize, description: *mut Id) -> Id {
    to_data(list, format).unwrap_or_else(|| {
        put(description, string::make("Property list invalid for format"));
        0
    })
}

extern "C" fn deserialize(
    _: Class,
    _: Sel,
    source_data: Id,
    _options: usize,
    format: *mut usize,
    error: *mut Id,
) -> Id {
    from_data(source_data, format).unwrap_or_else(|| {
        put(
            error,
            extras::error_autoreleased(
                "NSCocoaErrorDomain",
                COCOA_READ_CORRUPT_ERROR,
                "The data couldn't be read because it isn't in the correct format.",
            ),
        );
        0
    })
}

extern "C" fn deserialize_old(
    _: Class,
    _: Sel,
    source_data: Id,
    _mutability: usize,
    format: *mut usize,
    description: *mut Id,
) -> Id {
    from_data(source_data, format).unwrap_or_else(|| {
        put(description, string::make("Unexpected character at line 1"));
        0
    })
}

/// Reports whether every nested value in `list` is a valid property-list type.
extern "C" fn is_valid(_: Class, _: Sel, list: Id, _format: usize) -> bool {
    fn valid(object: Id) -> bool {
        if collections::is_dictionary(object) {
            collections::dictionary_pairs(object)
                .into_iter()
                .all(|(key, value)| string::is_string(key) && valid(value))
        } else if collections::is_array(object) {
            collections::array_items(object).into_iter().all(valid)
        } else {
            string::is_string(object) || collections::is_number(object) || data::is_data(object)
        }
    }
    list != 0 && valid(list)
}
