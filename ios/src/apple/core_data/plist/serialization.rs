//! `NSPropertyListSerialization` Objective-C class methods and format validation.
//!
//! Used by `super::register` (re-exported to `crate::apple::register`) so iPhone apps can serialize
//! and deserialize XML and binary property lists via both modern and legacy Foundation selectors.
//! Uses `super` (also for reading and refusals), sibling `collections`, `data`, and `string`,
//! `apple::shared::{counted, object}`, `apple_objects::runtime`, and `loader::symbols`.
//!
//! Main parts, in order: format and error constants, `register`, conversion helpers (`to_data`,
//! `from_data`), and Objective-C class methods.

use super::super::{collections, data, string};
use super::refusals::Refusal;
use super::{bytes_to_save, to_object, value_read};
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, define_class};
use crate::apple_objects::runtime::{Class, Id, Sel};
use crate::loader::symbols::Registry;

const OBJECT_INSTANCE_SIZE: usize = 8;
/// `NSPropertyListOpenStepFormat` format constant, which can be read but not written.
pub(super) const OPENSTEP_FORMAT: usize = 1;
/// `NSPropertyListXMLFormat_v1_0` format constant.
pub(super) const XML_FORMAT: usize = 100;
/// `NSPropertyListBinaryFormat_v1_0` format constant.
pub(super) const BINARY_FORMAT: usize = 200;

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

/// Gives an older call's caller the refusal as a string.
fn tell(description: *mut Id, refusal: &Refusal) {
    if let Some(words) = refusal.description() {
        put(description, string::make(words));
    }
}

/// Serializes `list` to autoreleased `NSData` in `XML_FORMAT` or `BINARY_FORMAT`.
fn to_data(list: Id, format: usize) -> Result<Id, Refusal> {
    let bytes = bytes_to_save(list, format)?;
    Ok(counted::autorelease(data::make(&bytes)))
}

fn from_data(source_data: Id, format: *mut usize) -> Result<Id, Refusal> {
    let bytes = if source_data != 0 && data::is_data(source_data) {
        data::bytes(source_data)
    } else {
        Vec::new()
    };
    let (value, read_format) = value_read(&bytes)?;
    put(format, read_format);
    Ok(to_object(&value))
}

extern "C" fn serialize(_: Class, _: Sel, list: Id, format: usize, _options: usize, error: *mut Id) -> Id {
    to_data(list, format).unwrap_or_else(|refusal| {
        refusal.report(error);
        0
    })
}

extern "C" fn serialize_old(_: Class, _: Sel, list: Id, format: usize, description: *mut Id) -> Id {
    to_data(list, format).unwrap_or_else(|refusal| {
        tell(description, &refusal);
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
    if source_data == 0 {
        collections::raise_named("NSInvalidArgumentException", "data parameter is nil".into());
        return 0;
    }
    from_data(source_data, format).unwrap_or_else(|refusal| {
        refusal.report(error);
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
    from_data(source_data, format).unwrap_or_else(|refusal| {
        tell(description, &refusal);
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
