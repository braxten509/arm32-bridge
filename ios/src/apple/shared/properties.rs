//! Shared per-object property storage and Objective-C getter/setter macros.
//!
//! Used across Apple framework modules (`screens`, `graphics`, `media`, `services`, `core_data`)
//! so objects store keyed values in one fast table and generate typed Objective-C property
//! accessors without copying boilerplate macros. Uses `apple_objects::runtime`, `counted`, and
//! `changes`.
//!
//! Main parts, in order: content-stamp constants and property table, `define_property!` macro,
//! public read/write/stamp/forget functions, and private compositing-key helpers.

use super::game_objects::unless_ended;
use crate::apple_objects::runtime::Id;
use rustc_hash::FxHashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;

/// Property key that holds an object's drawing-content version stamp.
const CONTENT_STAMP_KEY: &str = "~content";

/// Global per-object property map.
static PROPERTIES: Mutex<Option<Table>> = Mutex::new(None);

/// The stored properties, and which keys each object has so that its end finds them.
#[derive(Default)]
struct Table {
    /// `(object, key)` to the value, and whether `property_set_object` stored it (a reference held).
    values: FxHashMap<(Owner, &'static str), (u64, bool)>,
    keys: FxHashMap<Owner, Vec<&'static str>>,
}

/// The object that has a property, with its address turned around: its own properties are no
/// sign that something still uses it (`super::sweeper` looks for addresses).
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct Owner(usize);

impl Owner {
    fn of(object: Id) -> Owner {
        Owner(!object)
    }
}

impl Table {
    /// Stores one value and gives the one it replaced.
    fn insert(&mut self, object: Id, key: &'static str, value: u64, retained: bool) -> Option<u64> {
        let previous = self.values.insert((Owner::of(object), key), (value, retained));
        if previous.is_none() {
            self.keys.entry(Owner::of(object)).or_default().push(key);
        }
        previous.map(|(value, _)| value)
    }
}

/// Defines an Objective-C getter/setter pair backed by the shared property table.
#[macro_export]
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
            $crate::apple::shared::counted::release_extra_copy(copied);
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
    // A C enum or int: the upper half of its register may hold anything.
    ($get:ident, $set:ident, $key:literal, i32, $default:expr) => {
        extern "C" fn $get(this: $crate::apple_objects::runtime::Id, _: $crate::apple_objects::runtime::Sel) -> i32 {
            $crate::apple::shared::properties::property_get(this, $key)
                .map(|value| value as i32)
                .unwrap_or($default)
        }
        extern "C" fn $set(
            this: $crate::apple_objects::runtime::Id,
            _: $crate::apple_objects::runtime::Sel,
            value: i32,
        ) {
            $crate::apple::shared::properties::property_set(this, $key, value as i64 as u64);
        }
    };
}

pub use define_property;

/// Reads a raw 64-bit stored property value for `object` and `key`, if set.
pub fn property_get(object: Id, key: &'static str) -> Option<u64> {
    PROPERTIES
        .lock()
        .unwrap()
        .as_ref()
        .and_then(|table| table.values.get(&(Owner::of(object), key)).map(|&(value, _)| value))
        // As Apple's weak properties, one that names an ended object reads nil.
        .map(|value| unless_ended(value as Id) as u64)
}

/// Stores a raw 64-bit property value, updates content stamps when needed, and marks changes.
///
/// An object stored this way is only named, not kept (a delegate).
pub fn property_set(object: Id, key: &'static str, value: u64) {
    super::game_objects::note_named(value as Id);
    store(object, key, value, false);
    crate::apple::core_data::changes::changed(object);
}

/// Stores an object property like `property_set`, for objects that are never let go.
///
/// Most objects need no keeping, since they never end. Those that count for themselves are kept
/// for good, and the game's other counted ones until something else takes the place.
pub fn property_set_held(object: Id, key: &'static str, value: Id) {
    let counted_here =
        |held: Id| super::counted::game_count(held).is_some() && !super::self_counted::counts_itself(held);
    let previous = kept_value(object, key).filter(|&held| counted_here(held));
    if counted_here(value) {
        super::counted::retain(value);
        store(object, key, value as u64, true);
        crate::apple::core_data::changes::changed(object);
    } else {
        super::self_counted::hold(value);
        property_set(object, key, value as u64);
    }
    if let Some(previous) = previous {
        super::counted::release(previous);
    }
}

/// The object a property holds a reference to, if it does.
fn kept_value(object: Id, key: &'static str) -> Option<Id> {
    let properties = PROPERTIES.lock().unwrap();
    let &(value, retained) = properties.as_ref()?.values.get(&(Owner::of(object), key))?;
    retained.then_some(value as Id)
}

/// Stores one value, marks the change, and gives the value it replaced.
fn store(object: Id, key: &'static str, value: u64, retained: bool) -> Option<u64> {
    let mut properties = PROPERTIES.lock().unwrap();
    let properties = properties.get_or_insert_with(Table::default);
    let previous = properties.insert(object, key, value, retained);
    stamp_content(properties, object, key);
    previous
}

/// Returns the drawing-content version stamp for `object`, or `0` if never updated.
pub fn content_stamp(object: Id) -> u64 {
    property_get(object, CONTENT_STAMP_KEY).unwrap_or(0)
}

/// Stores an object property while updating reference counts and marking the object changed.
pub fn property_set_object(object: Id, key: &'static str, value: Id) {
    let previous = store(object, key, value as u64, true);
    super::counted::replace(previous.unwrap_or(0) as Id, value);
    crate::apple::core_data::changes::changed(object);
}

/// Stores an object its maker just made: from here on the property holds it, not the maker.
pub fn property_set_new(object: Id, key: &'static str, made: Id) {
    property_set_object(object, key, made);
    if made != 0 {
        super::counted::release(made);
    }
}

/// Stores what `-copy` or `-mutableCopy` of `original` handed over.
pub fn property_set_copy(object: Id, key: &'static str, original: Id, copy: Id) {
    property_set_object(object, key, copy);
    if copy != 0 {
        super::counted::release_new_copy(original, copy);
    }
}

/// All of an object's properties: key, value, and whether the value is an object held by it.
pub fn stored_properties(object: Id) -> Vec<(&'static str, u64, bool)> {
    let properties = PROPERTIES.lock().unwrap();
    let Some(table) = properties.as_ref() else {
        return Vec::new();
    };
    let keys = table.keys.get(&Owner::of(object)).into_iter().flatten();
    keys.filter(|&&key| key != CONTENT_STAMP_KEY)
        .filter_map(|&key| {
            let &(value, held) = table.values.get(&(Owner::of(object), key))?;
            Some((key, value, held))
        })
        .collect()
}

/// Removes every property of an object that has ended, releasing the references held.
///
/// A new object at the same address then starts with none.
pub fn forget(object: Id) {
    let mut released = Vec::new();
    if let Some(table) = PROPERTIES.lock().unwrap().as_mut() {
        for key in table.keys.remove(&Owner::of(object)).unwrap_or_default() {
            if let Some((value, true)) = table.values.remove(&(Owner::of(object), key)) {
                released.push(value);
            }
        }
    }
    // Outside the lock: releasing may run clean-up that stores or forgets properties.
    for value in released {
        super::counted::release(value as Id);
    }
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
fn stamp_content(properties: &mut Table, object: Id, key: &'static str) {
    static STAMPS: AtomicU64 = AtomicU64::new(0);
    if !compositing_only(key) {
        let stamp = STAMPS.fetch_add(1, Ordering::Relaxed) + 1;
        properties.insert(object, CONTENT_STAMP_KEY, stamp, false);
    }
}
