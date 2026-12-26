//! Colors, places and matrices that GLKit's effect objects keep.
//!
//! Used by `super::{effect, effect_parts, skybox}`. Uses `crate::apple_objects::runtime`.
//!
//! Main parts, in order: the table, `read`, `write`, `forget`, and `number_property!`, which makes
//! the getter and setter of one property.

use std::collections::HashMap;
use std::sync::Mutex;

use crate::apple_objects::runtime::Id;

/// Enough for a four by four matrix; smaller values use the first ones.
type Numbers = [f32; 16];

static NUMBERS: Mutex<Option<HashMap<Id, HashMap<&'static str, Numbers>>>> = Mutex::new(None);

/// The numbers kept under `key`, or `start` when none were set.
pub(super) fn read<const COUNT: usize>(object: Id, key: &'static str, start: [f32; COUNT]) -> [f32; COUNT] {
    NUMBERS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|table| table.get(&object)?.get(key))
        .map_or(start, |kept| std::array::from_fn(|index| kept[index]))
}

pub(super) fn write<const COUNT: usize>(object: Id, key: &'static str, values: [f32; COUNT]) {
    let mut kept = [0.0; 16];
    kept[..COUNT].copy_from_slice(&values);
    NUMBERS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_or_insert_with(HashMap::new)
        .entry(object)
        .or_default()
        .insert(key, kept);
}

/// Drops everything kept for an object that ends.
pub(super) fn forget(object: Id) {
    if let Some(table) = NUMBERS.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).as_mut() {
        table.remove(&object);
    }
}

/// Defines the getter and setter of a property that is a color, a place or a matrix.
macro_rules! number_property {
    ($get:ident, $set:ident, $key:literal, $kind:ident, $start:expr) => {
        extern "C" fn $get(this: Id, _: Sel) -> $kind {
            $kind {
                values: numbers::read(this, $key, $start),
            }
        }

        extern "C" fn $set(this: Id, _: Sel, value: $kind) {
            numbers::write(this, $key, value.values);
        }
    };
}
pub(super) use number_property;
