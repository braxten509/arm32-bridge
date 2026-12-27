//! `NSSecureCoding` for classes whose values are all described properties.
//!
//! Used by the framework classes whose documentation says they can be archived. Uses `super`'s list of
//! properties, `shared::{counted, object, properties}` and the archiver's coder methods.
//!
//! Main parts, in order: `add_coding`, and the two coding methods.

use super::{all_properties, Kind};
use crate::apple::core_data::string;
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};

/// Lets a class and those built on it be saved in an archive and read back.
pub(crate) fn add_coding(class_name: &str) {
    let class = runtime::class_named(class_name);
    methods(
        class,
        &[
            ("encodeWithCoder:", encode as usize),
            ("initWithCoder:", decode as usize),
        ],
    );
    class_methods(class, &[("supportsSecureCoding", yes as usize)]);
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
                let value = runtime::send(coder, "decodeObjectForKey:", &[name]) as Id;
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
