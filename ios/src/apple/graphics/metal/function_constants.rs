//! `MTLFunctionConstantValues` and `MTLFunctionConstant`: the switches a game sets in a shader.
//!
//! A game sets them before it asks for the function, as in "with fog" or "four lights".
//!
//! Used by `libraries.rs`, which hands the values to `metal_shaders` and lists what a function
//! takes. Uses `metal_shaders::{ConstantValues, FunctionConstant}`, `core_data::{collections,
//! string}` and `shared::{counted, object, properties}`.
//!
//! Main parts, in order: the table of values, `register`, `given_values`, `constants_dictionary`,
//! the sizes of Metal's data types, and the Objective-C methods.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use super::{alloc_tracked, define_metal_class, MetalRange};
use crate::apple::core_data::{collections, string};
use crate::apple::graphics::metal_shaders::{ConstantValues, FunctionConstant};
use crate::apple::shared::counted;
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};

/// Metal's number for the first of each family of types, its name, and the bytes of one number.
///
/// Each family has four types in a row: one number, then vectors of two, three and four.
const TYPE_FAMILIES: [(usize, &str, usize); 11] = [
    (3, "float", 4),
    (16, "half", 2),
    (29, "int", 4),
    (33, "uint", 4),
    (37, "short", 2),
    (41, "ushort", 2),
    (45, "char", 1),
    (49, "uchar", 1),
    (53, "bool", 1),
    (81, "long", 8),
    (85, "ulong", 8),
];
const FAMILY_SIZE: usize = 4;
/// The first number of each family of matrices, and the family of its columns.
const MATRIX_FAMILIES: [(usize, usize); 2] = [(7, 3), (20, 16)];
const MATRICES: usize = 9;

static VALUES: OnceLock<Mutex<HashMap<Id, ConstantValues>>> = OnceLock::new();

fn values() -> &'static Mutex<HashMap<Id, ConstantValues>> {
    VALUES.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Registers both classes.
pub(super) fn register() {
    let constants = define_metal_class("MTLFunctionConstantValues", "NSObject", &[]);
    methods(
        constants,
        &[
            ("init", values_init as usize),
            ("setConstantValue:type:atIndex:", values_set_at_index as usize),
            ("setConstantValues:type:withRange:", values_set_range as usize),
            ("setConstantValue:type:withName:", values_set_named as usize),
            ("reset", values_reset as usize),
            ("copyWithZone:", values_copy as usize),
        ],
    );
    let constant = define_metal_class("MTLFunctionConstant", "NSObject", &[]);
    methods(
        constant,
        &[
            ("name", constant_name as usize),
            ("type", constant_type as usize),
            ("index", constant_index as usize),
            ("required", constant_required as usize),
        ],
    );
}

/// The values a game put in an `MTLFunctionConstantValues`.
pub(super) fn given_values(object: Id) -> ConstantValues {
    values().lock().unwrap().get(&object).cloned().unwrap_or_default()
}

/// `functionConstantsDictionary`: what a function lets a game set, by name.
pub(super) fn constants_dictionary(constants: &[FunctionConstant]) -> Id {
    let pairs: Vec<(Id, Id)> = constants
        .iter()
        .map(|constant| {
            let name = string::hand_out(&constant.name);
            let item = alloc_tracked("MTLFunctionConstant");
            property_set_object(item, "name", name);
            property_set(item, "type", type_number(&constant.type_name) as u64);
            property_set(item, "index", u64::from(constant.index));
            (name, counted::autorelease(item))
        })
        .collect();
    collections::dictionary_from(&pairs)
}

/// The number Metal gives a type name such as `float3`, or 0 for none it knows.
fn type_number(name: &str) -> usize {
    let (family, lanes) = match name.char_indices().last() {
        Some((end, digit @ '2'..='4')) => (&name[..end], digit as usize - '0' as usize),
        _ => (name, 1),
    };
    TYPE_FAMILIES
        .iter()
        .find(|(_, known, _)| *known == family)
        .map_or(0, |(first, ..)| first + lanes - 1)
}

/// The bytes a value of a type takes, and the step to the next one in a list.
pub(super) fn type_size(kind: usize) -> Option<(usize, usize)> {
    let (first, _, bytes) = TYPE_FAMILIES
        .iter()
        .find(|(first, ..)| (*first..first + FAMILY_SIZE).contains(&kind))?;
    let lanes = kind - first + 1;
    // Vectors of three take the room of four.
    let step = if lanes == 3 { FAMILY_SIZE } else { lanes };
    Some((lanes * bytes, step * bytes))
}

/// The bytes a type takes in a buffer, and what its place must be a multiple of.
pub(super) fn type_room(kind: usize) -> Option<(usize, usize)> {
    let matrix = MATRIX_FAMILIES
        .iter()
        .find(|(first, _)| (*first..first + MATRICES).contains(&kind));
    let Some((first, column_family)) = matrix else {
        return type_size(kind).map(|(_, step)| (step, step));
    };
    // From 2 columns of 2 numbers to 4 of 4, the length of a column changing first.
    let (columns, rows) = ((kind - first) / 3 + 2, (kind - first) % 3 + 2);
    let (_, column) = type_size(column_family + rows - 1)?;
    Some((columns * column, column))
}

fn read_value(value: *const u8, kind: usize) -> Option<Vec<u8>> {
    let (size, _) = type_size(kind)?;
    (!value.is_null()).then(|| unsafe { std::slice::from_raw_parts(value, size) }.to_vec())
}

extern "C" fn values_init(this: Id, _: Sel) -> Id {
    values().lock().unwrap().insert(this, ConstantValues::default());
    counted::track(this, |dead| {
        values().lock().unwrap().remove(&dead);
    });
    this
}

extern "C" fn values_set_at_index(this: Id, _: Sel, value: *const u8, kind: usize, index: usize) {
    if let Some(bytes) = read_value(value, kind) {
        let mut table = values().lock().unwrap();
        table.entry(this).or_default().by_index.insert(index as u32, bytes);
    }
}

extern "C" fn values_set_range(this: Id, _: Sel, first: *const u8, kind: usize, range: MetalRange) {
    let Some((_, step)) = type_size(kind).filter(|_| !first.is_null()) else {
        return;
    };
    for position in 0..range.length {
        let value = first.wrapping_add(position * step);
        values_set_at_index(this, 0, value, kind, range.location + position);
    }
}

extern "C" fn values_set_named(this: Id, _: Sel, value: *const u8, kind: usize, name: Id) {
    if name == 0 {
        return;
    }
    let name = string::get(name);
    if let Some(bytes) = read_value(value, kind) {
        values()
            .lock()
            .unwrap()
            .entry(this)
            .or_default()
            .by_name
            .insert(name, bytes);
    }
}

extern "C" fn values_reset(this: Id, _: Sel) {
    values().lock().unwrap().insert(this, ConstantValues::default());
}

extern "C" fn values_copy(this: Id, _: Sel, _zone: usize) -> Id {
    let copied = given_values(this);
    let object = values_init(
        runtime::alloc_instance(runtime::class_named("MTLFunctionConstantValues")),
        0,
    );
    values().lock().unwrap().insert(object, copied);
    object
}

extern "C" fn constant_name(this: Id, _: Sel) -> Id {
    property_get(this, "name").unwrap_or(0) as Id
}
extern "C" fn constant_type(this: Id, _: Sel) -> usize {
    property_get(this, "type").unwrap_or(0) as usize
}
extern "C" fn constant_index(this: Id, _: Sel) -> usize {
    property_get(this, "index").unwrap_or(0) as usize
}
extern "C" fn constant_required(_this: Id, _: Sel) -> bool {
    true
}
