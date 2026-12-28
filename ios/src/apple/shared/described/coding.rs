//! `NSSecureCoding` for classes whose values are all described properties.
//!
//! Used by the framework classes whose documentation says they can be archived. Uses `super`'s list of
//! properties, `shared::{counted, object, properties}` and the archiver's coder methods.
//!
//! Main parts, in order: `add_coding`, `decode_part`, and the two coding methods.

use std::sync::Mutex;

use super::{all_properties, Kind};
use crate::apple::core_data::{collections, string};
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

/// The classes given coding here; any of them may be a part of another's archive.
static CODED: Mutex<Vec<Class>> = Mutex::new(Vec::new());
/// Foundation's and Core Location's values that an archived object may be made of.
const VALUE_CLASSES: [&str; 7] = [
    "NSArray",
    "NSDictionary",
    "NSSet",
    "NSDate",
    "NSURL",
    "NSUUID",
    "CLLocation",
];

/// Lets a class and those built on it be saved in an archive and read back.
pub fn add_coding(class_name: &str) {
    let class = runtime::class_named(class_name);
    methods(
        class,
        &[
            ("encodeWithCoder:", encode as usize),
            ("initWithCoder:", decode as usize),
        ],
    );
    class_methods(class, &[("supportsSecureCoding", yes as usize)]);
    CODED
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .push(class);
}

/// Reads one part of an archived object.
///
/// A careful reader only makes the classes it was told of, so the parts' classes are named here, as
/// Apple's classes name theirs, besides those the game allowed.
pub fn decode_part(coder: Id, name: Id) -> Id {
    let asks = runtime::sel("decodeObjectOfClasses:forKey:") as usize;
    if runtime::send(coder, "respondsToSelector:", &[asks]) & 0xFF == 0 {
        return runtime::send(coder, "decodeObjectForKey:", &[name]);
    }
    let mut allowed: Vec<Id> = VALUE_CLASSES.map(runtime::class_named).to_vec();
    allowed.extend(CODED.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).iter());
    if runtime::responds(coder, "allowedClasses") {
        let known = runtime::send(coder, "allowedClasses", &[]);
        if known != 0 {
            allowed.extend(collections::array_items(runtime::send(known, "allObjects", &[])));
        }
    }
    allowed.retain(|&class| class != 0);
    let listed = collections::array_from(&allowed);
    let classes = runtime::send(runtime::class_named("NSSet"), "setWithArray:", &[listed]);
    counted::release(listed);
    runtime::send(coder, "decodeObjectOfClasses:forKey:", &[classes, name])
}

extern "C" fn yes(_this: Id, _: Sel) -> bool {
    true
}

fn holds_object(kind: Kind) -> bool {
    matches!(kind, Kind::Strong | Kind::Copied | Kind::Weak | Kind::Text(_))
}

/// Numbers with fractions travel in their own registers, so the coder's methods are called directly.
fn encode_real(coder: Id, value: f64, name: Id) {
    let selector = runtime::sel("encodeDouble:forKey:");
    if let Some(found) = runtime::imp_for(coder, selector) {
        let write: extern "C" fn(Id, Sel, f64, Id) = unsafe { std::mem::transmute(found) };
        write(coder, selector, value, name);
    }
}

fn decode_real(coder: Id, name: Id) -> f64 {
    let selector = runtime::sel("decodeDoubleForKey:");
    match runtime::imp_for(coder, selector) {
        Some(found) => {
            let read: extern "C" fn(Id, Sel, Id) -> f64 = unsafe { std::mem::transmute(found) };
            read(coder, selector, name)
        }
        None => 0.0,
    }
}

extern "C" fn encode(this: Id, _: Sel, coder: Id) {
    for (key, kind) in all_properties(this) {
        // A request's provider is not saved: whoever reads the request back sets their own.
        if key == "provider" {
            continue;
        }
        let Some(value) = property_get(this, key) else {
            continue;
        };
        let name = string::make(key);
        if holds_object(kind) {
            runtime::send(coder, "encodeObject:forKey:", &[value as Id, name]);
        } else if matches!(kind, Kind::Real(_) | Kind::Single(_)) {
            encode_real(coder, f64::from_bits(value), name);
        } else {
            runtime::send(coder, "encodeInteger:forKey:", &[value as usize, name]);
        }
        counted::release(name);
    }
}

/// Reads back what `encode` saved; a coder that holds nothing gives an object with its usual values.
extern "C" fn decode(this: Id, _: Sel, coder: Id) -> Id {
    let asks = runtime::sel("containsValueForKey:") as usize;
    if coder == 0 || runtime::send(coder, "respondsToSelector:", &[asks]) & 0xFF == 0 {
        return this;
    }
    for (key, kind) in all_properties(this) {
        let name = string::make(key);
        if runtime::send(coder, "containsValueForKey:", &[name]) & 0xFF != 0 {
            if holds_object(kind) {
                let value = decode_part(coder, name);
                property_set_object(this, key, value);
            } else if matches!(kind, Kind::Real(_) | Kind::Single(_)) {
                property_set(this, key, decode_real(coder, name).to_bits());
            } else {
                let value = runtime::send(coder, "decodeIntegerForKey:", &[name]);
                property_set(this, key, value as u64);
            }
        }
        counted::release(name);
    }
    this
}
