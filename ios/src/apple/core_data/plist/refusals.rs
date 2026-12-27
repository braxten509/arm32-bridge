//! The errors for things that can't be saved in a property list, and for data that is none.
//!
//! Used by `super` (object conversion), `super::reading`, `super::serialization`, `core_data::collections`
//! (saving lists and maps) and `core_data::core_foundation::property_lists`, so all of them say the same.
//!
//! Main parts, in order: the `Refusal` type, saving, and the reasons for one wrong object.

use super::serialization::{BINARY_FORMAT, OPENSTEP_FORMAT, XML_FORMAT};
use super::{collections, data, to_binary, to_xml, value_of};
use crate::apple::services::extras;
use crate::apple_objects::runtime::{self, Id};

const READ_CORRUPT_ERROR: isize = 3840;
const WRITE_STREAM_ERROR: isize = 3851;

/// Why a property list was not saved or read, to be handed to the caller as an `NSError`.
pub(crate) struct Refusal {
    /// `None` where Apple's refuses without giving any error.
    code: Option<isize>,
    /// NSDebugDescription, only where Apple's words for the case are known.
    description: Option<String>,
}

impl Refusal {
    pub(super) fn reading(description: Option<String>) -> Self {
        Self {
            code: Some(READ_CORRUPT_ERROR),
            description,
        }
    }

    /// Apple's words for the case, which the older calls give as a string.
    pub(crate) fn description(&self) -> Option<&str> {
        self.description.as_deref()
    }

    /// Puts the error where the caller asked for it, if anywhere.
    pub(crate) fn report(self, error: *mut Id) {
        let Some(code) = self.code.filter(|_| !error.is_null()) else {
            return;
        };
        let made = extras::error_with_debug_description("NSCocoaErrorDomain", code, self.description.as_deref());
        unsafe { *error = made };
    }
}

/// The bytes of `object` as a property list in the XML or binary format.
pub(crate) fn bytes_to_save(object: Id, format: usize) -> Result<Vec<u8>, Refusal> {
    if format != XML_FORMAT && format != BINARY_FORMAT {
        if format == OPENSTEP_FORMAT {
            crate::log!("Property list format kCFPropertyListOpenStepFormat not supported for writing");
        } else {
            crate::log!("Unknown format option");
        }
        return Err(Refusal {
            code: None,
            description: None,
        });
    }
    let value = value_of(object, 0).map_err(|reason| Refusal {
        code: Some(WRITE_STREAM_ERROR),
        description: reason.map(|reason| format!("Property list invalid for format: {format} ({reason})")),
    })?;
    Ok(if format == BINARY_FORMAT {
        to_binary(&value)
    } else {
        to_xml(&value).into_bytes()
    })
}

/// Why `object` can't be a value in a property list.
pub(super) fn wrong_value(object: Id) -> String {
    let name = core_foundation_name(object);
    format!("property lists cannot contain objects of type '{name}'")
}

/// Why `key` can't be a key in a property list.
pub(super) fn wrong_key(key: Id) -> String {
    let name = core_foundation_name(key);
    format!("property list dictionaries may only have keys which are CFStrings, not '{name}'")
}

/// The name Core Foundation has for the type of `object`; plain objects are all "CFType".
fn core_foundation_name(object: Id) -> &'static str {
    if collections::is_number(object) {
        return if collections::number_is_bool(object) {
            "CFBoolean"
        } else {
            "CFNumber"
        };
    }
    if data::is_data(object) {
        return "CFData";
    }
    if collections::is_array(object) {
        return "CFArray";
    }
    if collections::is_dictionary(object) {
        return "CFDictionary";
    }
    let others = [
        ("NSNull", "CFNull"),
        ("NSDate", "CFDate"),
        ("NSSet", "CFSet"),
        ("NSURL", "CFURL"),
    ];
    let is_one = |class: &str| {
        let class = runtime::class_named(class);
        class != 0 && runtime::is_kind_of(object, class)
    };
    others
        .into_iter()
        .find(|(class, _)| is_one(class))
        .map_or("CFType", |(_, name)| name)
}
