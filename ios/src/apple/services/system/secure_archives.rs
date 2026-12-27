//! The newer names for keyed archives: "secure coding" and errors instead of exceptions.
//!
//! Reading with a list of wanted classes checks each object's class before it is made.
//!
//! Used by `super::register`. Uses `super::{archiver, unarchiver}` through their methods,
//! `crate::apple::core_data::{data, collections}`, `crate::apple::services::extras`,
//! `crate::apple::shared::{object, properties, stored_settings}` and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: error codes, `register_careful_classes`, `register`, the archiver's methods, and the unarchiver's.

use super::{archiver, unarchiver};
use crate::apple::core_data::{collections, data, plist, string};
use crate::apple::services::extras;
use crate::apple::shared::counted;
use crate::apple::shared::game_objects::is_game_class;
use crate::apple::shared::object::{class_methods, methods};
use crate::apple::shared::properties::{property_get, property_set_object};
use crate::apple::shared::stored_settings::{stored_settings, Setting};
use crate::apple::shared::stubs;
use crate::apple_objects::runtime::{self, Class, Id, Sel};

/// `NSDecodingFailurePolicySetErrorAndReturn`.
const SET_ERROR_AND_RETURN: usize = 1;
/// `NSCoderReadCorruptError`, which also covers a root of another class than asked for.
pub(super) const READ_CORRUPT_ERROR: isize = 4864;
/// `NSCoderValueNotFoundError`.
const VALUE_NOT_FOUND_ERROR: isize = 4865;
/// `NSCoderInvalidValueError`.
const INVALID_VALUE_ERROR: isize = 4866;
/// Where an archiver made with `-initRequiringSecureCoding:` keeps its own output.
const OUTPUT: &str = "archiveOutput";

/// Classes that say they can be saved carefully, besides those that say so where they are made.
/// The classes below each one inherit the answer.
const CAREFUL_CLASSES: [&str; 58] = [
    "NSCharacterSet",
    "NSCalendar",
    "NSDateComponents",
    "NSDate",
    "NSData",
    "NSError",
    "NSNull",
    "NSOrderedSet",
    "NSPredicate",
    "NSSortDescriptor",
    "NSURLRequest",
    "NSURLResponse",
    "NSValue",
    "NSString",
    "NSArray",
    "NSDictionary",
    "NSSet",
    "NSRegularExpression",
    "NSHTTPCookie",
    "NSTextAttachment",
    "NSParagraphStyle",
    "UIImage",
    "UIBezierPath",
    "CALayer",
    "CAAnimation",
    "CAMediaTimingFunction",
    "CLLocation",
    "SKNode",
    "SKAction",
    "SKTexture",
    "SKPhysicsBody",
    "SKTileSet",
    "SKTileGroup",
    "SKTileDefinition",
    "SKTileGroupRule",
    "SKShader",
    "SKUniform",
    "SKRange",
    "SKConstraint",
    "SKPhysicsWorld",
    "SKTextureAtlas",
    "SCNNode",
    "SCNScene",
    "SCNGeometry",
    "SCNMaterial",
    "SCNLight",
    "SCNCamera",
    "SCNAction",
    "SCNGeometrySource",
    "SCNGeometryElement",
    "SCNMaterialProperty",
    "SCNPhysicsBody",
    "SCNPhysicsShape",
    "GKEntity",
    "GKComponent",
    "GKGraph",
    "GKGraphNode",
    "GKScene",
];

/// Classes that adopt `NSCoding` without `NSSecureCoding`.
const CODED_ONLY_CLASSES: [&str; 2] = ["NSDateFormatter", "NSNumberFormatter"];

/// Default `-initWithCoder:` for built-in classes that decode through `NSKeyedUnarchiver`.
extern "C" fn fallback_init_with_coder(this: Id, _: Sel, _coder: Id) -> Id {
    runtime::send(this, "init", &[])
}

/// Lets the kit's classes answer `supportsSecureCoding` and `-initWithCoder:`, once all exist.
pub(crate) fn register_careful_classes() {
    let init_with_coder = runtime::sel("initWithCoder:");
    for name in CAREFUL_CLASSES {
        let class = runtime::class_named(name);
        if class != 0 {
            class_methods(class, &[("supportsSecureCoding", stubs::return_true as usize)]);
            if runtime::lock().lookup(class, init_with_coder).is_none() {
                methods(class, &[("initWithCoder:", fallback_init_with_coder as usize)]);
            }
        }
    }
    for name in CODED_ONLY_CLASSES {
        let class = runtime::class_named(name);
        if class != 0 && runtime::lock().lookup(class, init_with_coder).is_none() {
            methods(class, &[("initWithCoder:", fallback_init_with_coder as usize)]);
        }
    }
}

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
            ("error", decoding_error as usize),
            ("failWithError:", fail_with_error as usize),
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

pub(super) fn requires_secure_coding(coder: Id) -> bool {
    runtime::send(coder, "requiresSecureCoding", &[]) & 0xFF != 0
}

/// Reports whether objects of `class` may go into a careful archive.
///
/// The iPhone's own classes that can be saved at all nearly all may, so only a game's class that says
/// nothing, right under `NSObject`, may not.
pub(super) fn supports_secure_coding(class: Class) -> bool {
    if runtime::responds(class, "supportsSecureCoding") {
        return runtime::send(class, "supportsSecureCoding", &[]) & 0xFF != 0;
    }
    let mut kit_class = class;
    while is_game_class(kit_class) {
        kit_class = runtime::send(kit_class, "superclass", &[]);
    }
    kit_class == class || kit_class != runtime::class_named("NSObject")
}

pub(super) fn class_list(coder: Id, classes: Id) -> Vec<Class> {
    if !requires_secure_coding(coder) {
        return Vec::new();
    }
    collections::array_items(runtime::send(classes, "allObjects", &[]))
}

extern "C" fn decoding_error(this: Id, _: Sel) -> Id {
    unarchiver::decoding_error(this)
}

extern "C" fn fail_with_error(this: Id, _: Sel, error: Id) {
    let reason = string::get(runtime::send(error, "localizedDescription", &[]));
    unarchiver::remember_error(this, error, &reason);
}

fn fail(error: *mut Id, code: isize, text: &str) -> Id {
    if !error.is_null() {
        unsafe { *error = extras::error_autoreleased("NSCocoaErrorDomain", code, text) };
    }
    0
}

extern "C" fn archived_data(_: Class, _: Sel, root: Id, secure: u8, error: *mut Id) -> Id {
    match archiver::archive_with_security(root, secure != 0) {
        None => fail(error, INVALID_VALUE_ERROR, "The data couldn’t be written."),
        Some(value) => counted::autorelease(data::make(&plist::to_binary(&value))),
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
    if archiver::failed(this) {
        0
    } else {
        output
    }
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
    let next = unarchiver::read_entry(this, None);
    if next.is_none() && !unarchiver::failed(this) {
        return fail(error, VALUE_NOT_FOUND_ERROR, "The data is missing.");
    }
    let made = unarchiver::returning_error(this, || unarchiver::entry_object(this, next));
    decoded(this, made, error)
}

extern "C" fn decode_named(this: Id, _: Sel, key: Id, error: *mut Id) -> Id {
    decode_key(this, None, key, error)
}

fn decoded(this: Id, made: Id, error: *mut Id) -> Id {
    if !unarchiver::failed(this) {
        return made;
    }
    if !error.is_null() {
        unsafe { *error = unarchiver::decoding_error(this) };
    }
    0
}

fn decode_key(this: Id, allowed: Option<Vec<Class>>, key: Id, error: *mut Id) -> Id {
    if unarchiver::failed(this) {
        return decoded(this, 0, error);
    }
    if runtime::send(this, "containsValueForKey:", &[key]) & 0xFF == 0 {
        return fail(error, VALUE_NOT_FOUND_ERROR, "The data is missing.");
    }
    let made = unarchiver::returning_error(this, || match allowed {
        Some(classes) => unarchiver::decode_with_classes(this, classes, key),
        None => runtime::send(this, "decodeObjectForKey:", &[key]),
    });
    decoded(this, made, error)
}

extern "C" fn decode_of_class(this: Id, _: Sel, wanted: Class, key: Id, error: *mut Id) -> Id {
    decode_key(this, Some(vec![wanted]), key, error)
}

extern "C" fn decode_of_classes(this: Id, _: Sel, wanted: Id, key: Id, error: *mut Id) -> Id {
    decode_key(this, Some(class_list(this, wanted)), key, error)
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
fn unarchived(class: Class, allowed: Vec<Class>, source: Id, error: *mut Id) -> Id {
    let coder = runtime::send(class, "alloc", &[]);
    let coder = runtime::send(coder, "initForReadingFromData:error:", &[source, error as usize]);
    if coder == 0 {
        return 0;
    }
    let made = decode_key(coder, Some(allowed), string::make("root"), error);
    runtime::send(coder, "finishDecoding", &[]);
    counted::release(coder);
    made
}

extern "C" fn unarchived_of_class(class: Class, _: Sel, wanted: Class, source: Id, error: *mut Id) -> Id {
    unarchived(class, vec![wanted], source, error)
}

extern "C" fn unarchived_of_classes(class: Class, _: Sel, wanted: Id, source: Id, error: *mut Id) -> Id {
    let wanted = collections::array_items(runtime::send(wanted, "allObjects", &[]));
    unarchived(class, wanted, source, error)
}
