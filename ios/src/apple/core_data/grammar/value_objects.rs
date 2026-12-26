//! Objects that are nothing but their values: equal by value, copied whole, and saved by name.
//!
//! Used by the classes of this folder, which name their values once with `register_values`. Uses the
//! shared property table for the values.
//!
//! Main parts, in order: the kinds of values, `register_values`, and the methods all of them share.

use std::collections::HashMap;
use std::sync::Mutex;

use crate::apple::core_data::string;
use crate::apple::shared::object::{class_methods, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple::shared::stubs;
use crate::apple_objects::runtime::{self, Class, Id, Sel};

const BOOL_MASK: usize = 0xFF;
const HASH_MULTIPLIER: usize = 31;

/// What a value is, for comparing and saving it.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Kind {
    Number,
    Object,
}

/// A class's values: their names in the property table and in archives.
pub(super) type Values = &'static [(&'static str, Kind)];

static CLASSES: Mutex<Option<HashMap<Class, Values>>> = Mutex::new(None);

/// Gives `class` comparing, copying and saving by its `values`.
pub(super) fn register_values(class: Class, values: Values) {
    let mut classes = CLASSES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    classes.get_or_insert_with(HashMap::new).insert(class, values);
    class_methods(class, &[("supportsSecureCoding", stubs::return_true as usize)]);
    methods(
        class,
        &[
            ("isEqual:", is_equal as usize),
            ("hash", hash as usize),
            ("copyWithZone:", copy as usize),
            ("encodeWithCoder:", encode as usize),
            ("initWithCoder:", decode as usize),
        ],
    );
}

/// The values of an object's class, or of the nearest class above it that has some.
fn values_of(object: Id) -> Values {
    let classes = CLASSES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let Some(classes) = classes.as_ref() else { return &[] };
    let runtime_state = runtime::lock();
    let class = runtime_state.class_of(object);
    let fitting = classes
        .iter()
        .filter(|&(&known, _)| runtime_state.is_subclass(class, known));
    let nearest = fitting.reduce(|best, next| {
        if runtime_state.is_subclass(*next.0, *best.0) {
            next
        } else {
            best
        }
    });
    nearest.map_or(&[], |(_, values)| values)
}

fn stored(object: Id, name: &'static str) -> u64 {
    property_get(object, name).unwrap_or(0)
}

/// Makes an object of `class_name` with these values.
pub(super) fn make(class_name: &str, values: &[(&'static str, Kind, u64)]) -> Id {
    let made = runtime::alloc_instance(runtime::class_named(class_name));
    fill(made, values);
    made
}

pub(super) fn fill(object: Id, values: &[(&'static str, Kind, u64)]) {
    for &(name, kind, value) in values {
        match kind {
            Kind::Number => property_set(object, name, value),
            Kind::Object => property_set_object(object, name, value as Id),
        }
    }
}

extern "C" fn is_equal(this: Id, _: Sel, other: Id) -> bool {
    if this == other {
        return true;
    }
    if other == 0 {
        return false;
    }
    let same_class = {
        let runtime_state = runtime::lock();
        runtime_state.class_of(this) == runtime_state.class_of(other)
    };
    same_class
        && values_of(this).iter().all(|&(name, kind)| {
            let (first, second) = (stored(this, name), stored(other, name));
            let equal_objects = || runtime::send(first as Id, "isEqual:", &[second as Id]) & BOOL_MASK != 0;
            first == second || (kind == Kind::Object && first != 0 && second != 0 && equal_objects())
        })
}

extern "C" fn hash(this: Id, _: Sel) -> usize {
    values_of(this).iter().fold(1, |total, &(name, kind)| {
        let value = stored(this, name);
        let part = match kind {
            Kind::Object if value != 0 => runtime::send(value as Id, "hash", &[]),
            _ => value as usize,
        };
        total.wrapping_mul(HASH_MULTIPLIER).wrapping_add(part)
    })
}

extern "C" fn copy(this: Id, _: Sel, _zone: usize) -> Id {
    let class = runtime::lock().class_of(this);
    let copied = runtime::alloc_instance(class);
    for &(name, kind) in values_of(this) {
        fill(copied, &[(name, kind, stored(this, name))]);
    }
    copied
}

extern "C" fn encode(this: Id, _: Sel, coder: Id) {
    for &(name, kind) in values_of(this) {
        let selector = match kind {
            Kind::Number => "encodeInteger:forKey:",
            Kind::Object => "encodeObject:forKey:",
        };
        runtime::send(coder, selector, &[stored(this, name) as usize, string::make(name)]);
    }
}

extern "C" fn decode(this: Id, _: Sel, coder: Id) -> Id {
    for &(name, kind) in values_of(this) {
        let selector = match kind {
            Kind::Number => "decodeIntegerForKey:",
            Kind::Object => "decodeObjectForKey:",
        };
        let value = runtime::send(coder, selector, &[string::make(name)]);
        fill(this, &[(name, kind, value as u64)]);
    }
    this
}
