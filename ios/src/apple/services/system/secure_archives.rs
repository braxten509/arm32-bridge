//! The newer names for keyed archives: "secure coding" and errors instead of exceptions.
//!
//! Apple refuses, while reading, a class the caller did not name. Here every class our archives
//! can hold is safe to read, so the setting is remembered and the class of the root is checked.
//!
//! Used by `super::register`. Uses `super::{archiver, unarchiver}` through their methods,
//! `crate::apple::core_data::{data, collections}`, `crate::apple::services::extras`,
//! `crate::apple::shared::{object, properties, stored_settings}` and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: error codes, `register`, the archiver's methods, and the unarchiver's.

use crate::apple::core_data::{collections, data};
use crate::apple::services::extras;
use crate::apple::shared::object::{class_methods, methods};
use crate::apple::shared::properties::{property_get, property_set_object};
use crate::apple::shared::stored_settings::{stored_settings, Setting};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

/// `NSCoderReadCorruptError`, which also covers a root of another class than asked for.
/// `NSDecodingFailurePolicySetErrorAndReturn`.
const SET_ERROR_AND_RETURN: usize = 1;
const READ_CORRUPT_ERROR: isize = 4864;
/// `NSCoderValueNotFoundError`.
const VALUE_NOT_FOUND_ERROR: isize = 4865;
/// `NSCoderInvalidValueError`.
const INVALID_VALUE_ERROR: isize = 4866;
/// Where an archiver made with `-initRequiringSecureCoding:` keeps its own output.
const OUTPUT: &str = "archiveOutput";

/// Adds the methods to `NSKeyedArchiver` and `NSKeyedUnarchiver`.
pub(super) fn register() {
    let archiver = runtime::class_named("NSKeyedArchiver");
    class_methods(
        archiver,
        &[(
            "archivedDataWithRootObject:requiringSecureCoding:error:",
            archived_data as usize,
        )],
    );
    methods(
        archiver,
        &[
            ("initRequiringSecureCoding:", init_requiring as usize),
            ("encodedData", encoded_data as usize),
        ],
    );
    let unarchiver = runtime::class_named("NSKeyedUnarchiver");
    class_methods(
        unarchiver,
        &[
            ("unarchivedObjectOfClass:fromData:error:", unarchived_of_class as usize),
            (
                "unarchivedObjectOfClasses:fromData:error:",
                unarchived_of_classes as usize,
            ),
            (
                "unarchiveTopLevelObjectWithData:error:",
                unarchived_of_any_class as usize,
            ),
        ],
    );
    methods(
        unarchiver,
        &[
            ("initForReadingFromData:error:", init_for_reading as usize),
            ("decodeTopLevelObjectAndReturnError:", decode_next as usize),
            ("decodeTopLevelObjectForKey:error:", decode_named as usize),
            ("decodeTopLevelObjectOfClass:forKey:error:", decode_of_class as usize),
            (
                "decodeTopLevelObjectOfClasses:forKey:error:",
                decode_of_classes as usize,
            ),
        ],
    );
    stored_settings(archiver, &[("requiresSecureCoding", Setting::Flag(false))]);
    stored_settings(
        unarchiver,
        &[
            // True for one made with `-initForReadingFromData:error:`, the only way that asks.
            ("requiresSecureCoding", Setting::Flag(false)),
            ("decodingFailurePolicy", Setting::Integer(0)),
        ],
    );
}

fn fail(error: *mut Id, code: isize, text: &str) -> Id {
    if !error.is_null() {
        unsafe { *error = extras::error("NSCocoaErrorDomain", code, text) };
    }
    0
}

extern "C" fn archived_data(class: Class, _: Sel, root: Id, _secure: u8, error: *mut Id) -> Id {
    match runtime::send(class, "archivedDataWithRootObject:", &[root]) {
        0 => fail(error, INVALID_VALUE_ERROR, "The data couldn’t be written."),
        made => made,
    }
}

extern "C" fn init_requiring(this: Id, _: Sel, secure: u8) -> Id {
    let output = data::make_mutable(0);
    let made = runtime::send(this, "initForWritingWithMutableData:", &[output]);
    if made != 0 {
        property_set_object(made, OUTPUT, output);
        runtime::send(made, "setRequiresSecureCoding:", &[secure as usize]);
    }
    made
}

/// The finished archive; asking for it finishes the archiver, unless the game did.
extern "C" fn encoded_data(this: Id, _: Sel) -> Id {
    let output = property_get(this, OUTPUT).unwrap_or(0) as Id;
    if output != 0 && runtime::send(output, "length", &[]) == 0 {
        runtime::send(this, "finishEncoding", &[]);
    }
    property_get(this, OUTPUT).unwrap_or(0) as Id
}

extern "C" fn init_for_reading(this: Id, _: Sel, source: Id, error: *mut Id) -> Id {
    let made = match source {
        0 => 0,
        _ => runtime::send(this, "initForReadingWithData:", &[source]),
    };
    if made != 0 {
        runtime::send(made, "setRequiresSecureCoding:", &[1]);
        runtime::send(made, "setDecodingFailurePolicy:", &[SET_ERROR_AND_RETURN]);
        return made;
    }
    fail(error, READ_CORRUPT_ERROR, "The data isn’t in the correct format.")
}

extern "C" fn decode_next(this: Id, _: Sel, error: *mut Id) -> Id {
    match runtime::send(this, "decodeObject", &[]) {
        0 => fail(error, VALUE_NOT_FOUND_ERROR, "The data is missing."),
        object => object,
    }
}

extern "C" fn decode_named(this: Id, _: Sel, key: Id, error: *mut Id) -> Id {
    if runtime::send(this, "containsValueForKey:", &[key]) & 0xFF == 0 {
        return fail(error, VALUE_NOT_FOUND_ERROR, "The data is missing.");
    }
    runtime::send(this, "decodeObjectForKey:", &[key])
}

/// The object under `key`. Only a careful unarchiver cares whether it is one of `allowed`.
fn decode_allowed(this: Id, allowed: &[Class], key: Id, error: *mut Id) -> Id {
    let object = decode_named(this, 0, key, error);
    let careful = runtime::send(this, "requiresSecureCoding", &[]) & 0xFF != 0;
    if object == 0 || !careful || allowed.iter().any(|&one| runtime::is_kind_of(object, one)) {
        return object;
    }
    fail(error, READ_CORRUPT_ERROR, "The data holds an object of another class.")
}

extern "C" fn decode_of_class(this: Id, _: Sel, wanted: Class, key: Id, error: *mut Id) -> Id {
    decode_allowed(this, &[wanted], key, error)
}

extern "C" fn decode_of_classes(this: Id, _: Sel, wanted: Id, key: Id, error: *mut Id) -> Id {
    let wanted = collections::array_items(runtime::send(wanted, "allObjects", &[]));
    decode_allowed(this, &wanted, key, error)
}

extern "C" fn unarchived_of_any_class(class: Class, _: Sel, source: Id, error: *mut Id) -> Id {
    let root = if source == 0 {
        0
    } else {
        runtime::send(class, "unarchiveObjectWithData:", &[source])
    };
    if root == 0 {
        return fail(error, READ_CORRUPT_ERROR, "The data isn’t in the correct format.");
    }
    root
}

/// The root, if it is one of `allowed` or a subclass of one.
fn unarchived(class: Class, selector: Sel, allowed: &[Class], source: Id, error: *mut Id) -> Id {
    let root = unarchived_of_any_class(class, selector, source, error);
    if root == 0 || allowed.iter().any(|&one| runtime::is_kind_of(root, one)) {
        return root;
    }
    fail(error, READ_CORRUPT_ERROR, "The data holds an object of another class.")
}

extern "C" fn unarchived_of_class(class: Class, selector: Sel, wanted: Class, source: Id, error: *mut Id) -> Id {
    unarchived(class, selector, &[wanted], source, error)
}

extern "C" fn unarchived_of_classes(class: Class, selector: Sel, wanted: Id, source: Id, error: *mut Id) -> Id {
    let wanted = collections::array_items(runtime::send(wanted, "allObjects", &[]));
    unarchived(class, selector, &wanted, source, error)
}
