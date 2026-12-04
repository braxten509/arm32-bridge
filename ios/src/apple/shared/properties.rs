//! Shared per-object property storage and Objective-C getter/setter macros.
//!
//! Used across Apple framework modules (`screens`, `graphics`, `media`, `services`, `core_data`)
//! so objects store keyed values in one fast table and generate typed Objective-C property
//! accessors without copying boilerplate macros. Uses `apple_objects::runtime`, `counted`, and
//! `changes`.
//!
//! Main parts, in order: content-stamp constants and property map, `define_property!` macro,
//! public read/write/stamp functions, and private compositing-key helpers.

use crate::apple_objects::runtime::Id;
use rustc_hash::FxHashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;

/// Property key that holds an object's drawing-content version stamp.
const CONTENT_STAMP_KEY: &str = "~content";

/// Global per-object property map keyed by `(object_id, property_name)`.
static PROPERTIES: Mutex<Option<FxHashMap<(Id, &'static str), u64>>> = Mutex::new(None);

/// Defines an Objective-C getter/setter pair backed by the shared property table.
macro_rules! define_property {
    ($get:ident, $set:ident, $key:literal, id, $default:expr) => {
        extern "C" fn $get(
            this: $crate::apple_objects::runtime::Id,
            _: $crate::apple_objects::runtime::Sel,
        ) -> $crate::apple_objects::runtime::Id {
            $crate::apple::shared::properties::property_get(this, $key)
                .map(|value| value as $crate::apple_objects::runtime::Id)
                .unwrap_or($default)
        }
        extern "C" fn $set(
            this: $crate::apple_objects::runtime::Id,
            _: $crate::apple_objects::runtime::Sel,
            value: $crate::apple_objects::runtime::Id,
        ) {
            $crate::apple::shared::properties::property_set_object(this, $key, value);
        }
    };
    ($get:ident, pub $set:ident, $key:literal, id, $default:expr) => {
        extern "C" fn $get(
            this: $crate::apple_objects::runtime::Id,
            _: $crate::apple_objects::runtime::Sel,
        ) -> $crate::apple_objects::runtime::Id {
            $crate::apple::shared::properties::property_get(this, $key)
                .map(|value| value as $crate::apple_objects::runtime::Id)
                .unwrap_or($default)
        }
        pub extern "C" fn $set(
            this: $crate::apple_objects::runtime::Id,
            _: $crate::apple_objects::runtime::Sel,
            value: $crate::apple_objects::runtime::Id,
        ) {
            $crate::apple::shared::properties::property_set_object(this, $key, value);
        }
    };
    // Assign (unretained) object references such as delegates, data sources, and targets.
    ($get:ident, $set:ident, $key:literal, assign, $default:expr) => {
        extern "C" fn $get(
            this: $crate::apple_objects::runtime::Id,
            _: $crate::apple_objects::runtime::Sel,
        ) -> $crate::apple_objects::runtime::Id {
            $crate::apple::shared::properties::property_get(this, $key)
                .map(|value| value as $crate::apple_objects::runtime::Id)
                .unwrap_or($default)
        }
        extern "C" fn $set(
            this: $crate::apple_objects::runtime::Id,
            _: $crate::apple_objects::runtime::Sel,
            value: $crate::apple_objects::runtime::Id,
        ) {
            $crate::apple::shared::properties::property_set(this, $key, value as u64);
        }
    };
    // Copied object properties (retained): caller mutations after setting do not alter the stored copy.
    ($get:ident, $set:ident, $key:literal, copy, $default:expr) => {
        extern "C" fn $get(
            this: $crate::apple_objects::runtime::Id,
            _: $crate::apple_objects::runtime::Sel,
        ) -> $crate::apple_objects::runtime::Id {
            $crate::apple::shared::properties::property_get(this, $key)
                .map(|value| value as $crate::apple_objects::runtime::Id)
                .unwrap_or($default)
        }
        extern "C" fn $set(
            this: $crate::apple_objects::runtime::Id,
            _: $crate::apple_objects::runtime::Sel,
            value: $crate::apple_objects::runtime::Id,
        ) {
            let copied = if value == 0 {
                0
            } else {
                $crate::apple_objects::runtime::send(value, "copy", &[])
            };
            $crate::apple::shared::properties::property_set_object(this, $key, copied);
        }
    };
    ($get:ident, $set:ident, $key:literal, bool, $default:expr) => {
        extern "C" fn $get(this: $crate::apple_objects::runtime::Id, _: $crate::apple_objects::runtime::Sel) -> bool {
            $crate::apple::shared::properties::property_get(this, $key)
                .map(|value| value != 0)
                .unwrap_or($default)
        }
        extern "C" fn $set(
            this: $crate::apple_objects::runtime::Id,
            _: $crate::apple_objects::runtime::Sel,
            value: u8,
        ) {
            $crate::apple::shared::properties::property_set(this, $key, (value != 0) as u64);
        }
    };
    ($get:ident, $set:ident, $key:literal, f32, $default:expr) => {
        extern "C" fn $get(this: $crate::apple_objects::runtime::Id, _: $crate::apple_objects::runtime::Sel) -> f32 {
            $crate::apple::shared::properties::property_get(this, $key)
                .map(f64::from_bits)
                .unwrap_or($default) as f32
        }
        extern "C" fn $set(
            this: $crate::apple_objects::runtime::Id,
            _: $crate::apple_objects::runtime::Sel,
            value: f32,
        ) {
            $crate::apple::shared::properties::property_set(this, $key, (value as f64).to_bits());
        }
    };
    ($get:ident, $set:ident, $key:literal, f64, $default:expr) => {
        extern "C" fn $get(this: $crate::apple_objects::runtime::Id, _: $crate::apple_objects::runtime::Sel) -> f64 {
            $crate::apple::shared::properties::property_get(this, $key)
                .map(f64::from_bits)
                .unwrap_or($default)
        }
        extern "C" fn $set(
            this: $crate::apple_objects::runtime::Id,
            _: $crate::apple_objects::runtime::Sel,
            value: f64,
        ) {
            $crate::apple::shared::properties::property_set(this, $key, value.to_bits());
        }
    };
    ($get:ident, $set:ident, $key:literal, isize, $default:expr) => {
        extern "C" fn $get(this: $crate::apple_objects::runtime::Id, _: $crate::apple_objects::runtime::Sel) -> isize {
            $crate::apple::shared::properties::property_get(this, $key)
                .map(|value| value as isize)
                .unwrap_or($default)
        }
        extern "C" fn $set(
            this: $crate::apple_objects::runtime::Id,
            _: $crate::apple_objects::runtime::Sel,
            value: isize,
        ) {
            $crate::apple::shared::properties::property_set(this, $key, value as u64);
        }
    };
}

pub(crate) use define_property;

/// Reads a raw 64-bit stored property value for `object` and `key`, if set.
pub fn property_get(object: Id, key: &'static str) -> Option<u64> {
    PROPERTIES
        .lock()
        .unwrap()
        .as_ref()
        .and_then(|table| table.get(&(object, key)).copied())
}

/// Stores a raw 64-bit property value, updates content stamps when needed, and marks changes.
pub fn property_set(object: Id, key: &'static str, value: u64) {
    let mut properties = PROPERTIES.lock().unwrap();
    let properties = properties.get_or_insert_with(FxHashMap::default);
    properties.insert((object, key), value);
    stamp_content(properties, object, key);
    crate::apple::core_data::changes::changed(object);
}

/// Returns the drawing-content version stamp for `object`, or `0` if never updated.
pub fn content_stamp(object: Id) -> u64 {
    property_get(object, CONTENT_STAMP_KEY).unwrap_or(0)
}

/// Stores an object property while updating reference counts and marking the object changed.
pub fn property_set_object(object: Id, key: &'static str, value: Id) {
    let previous = {
        let mut properties = PROPERTIES.lock().unwrap();
        let properties = properties.get_or_insert_with(FxHashMap::default);
        let previous = properties.insert((object, key), value as u64);
        stamp_content(properties, object, key);
        previous
    };
    super::counted::replace(previous.unwrap_or(0) as Id, value);
    crate::apple::core_data::changes::changed(object);
}

/// Reports whether `key` only affects view compositing and not its rendered contents.
fn compositing_only(key: &str) -> bool {
    matches!(
        key,
        "alpha"
            | "hidden"
            | "opacity"
            | "userInteraction"
            | "multipleTouch"
            | "exclusiveTouch"
            | "tag"
            | "autoresizing"
            | "autoresizes"
            | "delegate"
            | "viewController"
    )
}

/// Assigns a fresh monotonic content stamp when `key` changes what `object` draws.
fn stamp_content(properties: &mut FxHashMap<(Id, &'static str), u64>, object: Id, key: &'static str) {
    static STAMPS: AtomicU64 = AtomicU64::new(0);
    if !compositing_only(key) {
        properties.insert((object, CONTENT_STAMP_KEY), STAMPS.fetch_add(1, Ordering::Relaxed) + 1);
    }
}
