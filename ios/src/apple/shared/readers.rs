//! Short ways to read what an object keeps: its properties, its kind and its text.
//!
//! Used by the fonts, pictures and controls that keep their settings as properties. Uses
//! `super::properties`, `crate::apple::core_data::string` and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: `OBJECT_INSTANCE_SIZE`, the property readers, `class_is` and `text_of`.

use crate::apple::core_data::string;
use crate::apple::shared::properties::{property_get, property_set};
use crate::apple_objects::runtime::{self, lock, Id};

/// Instance size in bytes for plain `NSObject` subclasses.
pub const OBJECT_INSTANCE_SIZE: usize = 8;

/// Reads an object identifier property, defaulting to nil (`0`).
pub fn get_id(this: Id, key: &'static str) -> Id {
    property_get(this, key).unwrap_or(0) as Id
}

/// Reads an `f64` property stored as raw IEEE-754 bits, or `default` if unset.
pub fn get_float(this: Id, key: &'static str, default: f64) -> f64 {
    property_get(this, key).map(f64::from_bits).unwrap_or(default)
}

/// Stores an `f64` property as raw IEEE-754 bits.
pub fn set_float(this: Id, key: &'static str, value: f64) {
    property_set(this, key, value.to_bits());
}

/// Reads a boolean property, or `default` if unset.
pub fn get_flag(this: Id, key: &'static str, default: bool) -> bool {
    property_get(this, key).map(|value| value != 0).unwrap_or(default)
}

/// Reports whether `object` is an instance of `name` or a subclass of it.
pub fn class_is(object: Id, name: &str) -> bool {
    let class = runtime::class_named(name);
    object != 0 && class != 0 && {
        let runtime_table = lock();
        runtime_table.is_subclass(runtime_table.class_of(object), class)
    }
}

/// Extracts the Rust string from an `NSString`, or an empty string for nil.
pub fn text_of(object: Id) -> String {
    if object == 0 {
        String::new()
    } else {
        string::get(object)
    }
}
