//! `SKShader`, and what a game hands it: `SKUniform`, `SKAttribute` and `SKAttributeValue`.
//!
//! Used by `sprite_kit::register`; `super::shading` reads the values, `super::state` forgets them. Uses
//! `shared::{described, object, properties, counted}`, `core_data::{collections, string}` and `apple_objects::runtime`.
//!
//! Vectors come in vector registers (`simd`), or as single floats in the older calls (`GLKVector`).
//!
//! Main parts, in order: `ValueKind` and the kept numbers, the tables, `register`, shaders, values made and read.

#![allow(improper_ctypes_definitions)]

use std::arch::aarch64::{float32x2_t, float32x4_t};
use std::collections::HashMap;
use std::sync::Mutex;

use crate::apple::core_data::{collections, string};
use crate::apple::shared::counted;
use crate::apple::shared::described::Answer::{Fill, Make};
use crate::apple::shared::described::Kind::{Copied, Strong, Whole};
use crate::apple::shared::described::{describe, Described, BARE};
use crate::apple::shared::object::{class_methods, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::loader::app_folder;

/// `SKUniformType`; `SKAttributeType` counts the first four the same way.
pub(super) const FLOAT: isize = 1;
pub(super) const VECTOR_2: isize = 2;
pub(super) const VECTOR_3: isize = 3;
pub(super) const VECTOR_4: isize = 4;
pub(super) const MATRIX_2: isize = 5;
pub(super) const MATRIX_3: isize = 6;
pub(super) const MATRIX_4: isize = 7;
pub(super) const TEXTURE: isize = 8;

/// Up to four columns of four numbers.
pub(super) type Numbers = [[f32; 4]; 4];

static NUMBERS: Mutex<Option<HashMap<Id, Numbers>>> = Mutex::new(None);

pub(super) fn numbers_of(value: Id) -> Numbers {
    let known = NUMBERS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let found = known.as_ref().and_then(|known| known.get(&value));
    found.copied().unwrap_or_default()
}

fn set_numbers(value: Id, numbers: Numbers) {
    let mut known = NUMBERS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    known.get_or_insert_with(HashMap::new).insert(value, numbers);
}

pub(super) fn forget_numbers(value: Id) {
    let mut known = NUMBERS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(known) = known.as_mut() {
        known.remove(&value);
    }
}

pub(super) fn kind_of(value: Id) -> isize {
    property_get(value, "uniformType").unwrap_or(0) as isize
}

pub(super) fn held(object: Id, key: &'static str) -> Id {
    property_get(object, key).unwrap_or(0) as Id
}

const CLASSES: &[Described] = &[
    Described {
        name: "SKShader",
        properties: &[("source", Copied), ("uniforms", Copied), ("attributes", Copied)],
        of_class: &[
            ("shader", Make(&[])),
            ("shaderWithSource:", Make(&["source"])),
            ("shaderWithSource:uniforms:", Make(&["source", "uniforms"])),
        ],
        of_object: &[
            ("initWithSource:", Fill(&["source"])),
            ("initWithSource:uniforms:", Fill(&["source", "uniforms"])),
        ],
        ..BARE
    },
    Described {
        name: "SKUniform",
        properties: &[("name", Copied), ("uniformType", Whole(0)), ("textureValue", Strong)],
        of_class: &[("uniformWithName:", Make(&["name"]))],
        of_object: &[("initWithName:", Fill(&["name"]))],
        ..BARE
    },
    Described {
        name: "SKAttribute",
        properties: &[("name", Copied), ("type", Whole(0))],
        of_class: &[("attributeWithName:type:", Make(&["name", "type"]))],
        of_object: &[("initWithName:type:", Fill(&["name", "type"]))],
        ..BARE
    },
    Described {
        name: "SKAttributeValue",
        properties: &[("uniformType", Whole(0))],
        ..BARE
    },
];

pub(super) fn register() {
    describe(CLASSES);
    let shader = runtime::class_named("SKShader");
    class_methods(shader, &[("shaderWithFileNamed:", shader_with_file as usize)]);
    methods(
        shader,
        &[
            ("addUniform:", add_uniform as usize),
            ("uniformNamed:", uniform_named as usize),
            ("removeUniformNamed:", remove_uniform as usize),
        ],
    );
    let uniform = runtime::class_named("SKUniform");
    class_methods(
        uniform,
        &[
            ("uniformWithName:texture:", with_texture as usize),
            ("uniformWithName:float:", with_float as usize),
            ("uniformWithName:vectorFloat2:", with_vector_2 as usize),
            ("uniformWithName:vectorFloat3:", with_vector_3 as usize),
            ("uniformWithName:vectorFloat4:", with_vector_4 as usize),
            ("uniformWithName:matrixFloat2x2:", with_matrix_2 as usize),
            ("uniformWithName:matrixFloat3x3:", with_matrix_3 as usize),
            ("uniformWithName:matrixFloat4x4:", with_matrix_4 as usize),
            ("uniformWithName:floatVector2:", with_floats_2 as usize),
            ("uniformWithName:floatVector3:", with_floats_3 as usize),
            ("uniformWithName:floatVector4:", with_floats_4 as usize),
        ],
    );
    methods(
        uniform,
        &[
            ("initWithName:texture:", init_texture as usize),
            ("initWithName:float:", init_float as usize),
            ("initWithName:vectorFloat2:", init_vector_2 as usize),
            ("initWithName:vectorFloat3:", init_vector_3 as usize),
            ("initWithName:vectorFloat4:", init_vector_4 as usize),
            ("initWithName:matrixFloat2x2:", init_matrix_2 as usize),
            ("initWithName:matrixFloat3x3:", init_matrix_3 as usize),
            ("initWithName:matrixFloat4x4:", init_matrix_4 as usize),
            ("setTextureValue:", set_texture as usize),
            ("matrixFloat2x2Value", matrix_2 as usize),
            ("matrixFloat3x3Value", matrix_3 as usize),
            ("matrixFloat4x4Value", matrix_4 as usize),
            ("setMatrixFloat2x2Value:", set_matrix_2 as usize),
            ("setMatrixFloat3x3Value:", set_matrix_3 as usize),
            ("setMatrixFloat4x4Value:", set_matrix_4 as usize),
            ("floatVector2Value", floats_2 as usize),
            ("setFloatVector2Value:", set_floats_2 as usize),
            ("floatVector3Value", floats_3 as usize),
            ("setFloatVector3Value:", set_floats_3 as usize),
            ("floatVector4Value", floats_4 as usize),
            ("setFloatVector4Value:", set_floats_4 as usize),
        ],
    );
    let attribute = runtime::class_named("SKAttributeValue");
    class_methods(
        attribute,
        &[
            ("valueWithFloat:", value_float as usize),
            ("valueWithVectorFloat2:", value_vector_2 as usize),
            ("valueWithVectorFloat3:", value_vector_3 as usize),
            ("valueWithVectorFloat4:", value_vector_4 as usize),
        ],
    );
    for class in [uniform, attribute] {
        methods(
            class,
            &[
                ("copyWithZone:", copy as usize),
                ("floatValue", float as usize),
                ("setFloatValue:", set_float as usize),
                ("vectorFloat2Value", vector_2 as usize),
                ("setVectorFloat2Value:", set_vector_2 as usize),
                ("vectorFloat3Value", vector_4 as usize),
                ("setVectorFloat3Value:", set_vector_3 as usize),
                ("vectorFloat4Value", vector_4 as usize),
                ("setVectorFloat4Value:", set_vector_4 as usize),
            ],
        );
    }
}

// ----- Shaders -----

/// Reads a file of the app; a name without an ending stands for `name.fsh`.
extern "C" fn shader_with_file(class: Class, _: Sel, name: Id) -> Id {
    let name = string::get(name);
    let folder = app_folder();
    let text = ["", ".fsh"]
        .iter()
        .find_map(|ending| std::fs::read_to_string(std::path::Path::new(&folder).join(format!("{name}{ending}"))).ok());
    if text.is_none() {
        crate::log!("SpriteKit: no shader file \"{name}\"");
    }
    let shader = counted::autorelease(runtime::alloc_instance(class));
    let source = string::make(&text.unwrap_or_default());
    property_set_object(shader, "source", source);
    counted::release(source);
    shader
}

pub(super) fn uniforms_of(shader: Id) -> Vec<Id> {
    collections::array_items(held(shader, "uniforms"))
}

fn set_uniforms(shader: Id, uniforms: &[Id]) {
    let list = collections::array_from(uniforms);
    property_set_object(shader, "uniforms", list);
    counted::release(list);
}

fn is_named(object: Id, name: &str) -> bool {
    string::get(held(object, "name")) == name
}

extern "C" fn add_uniform(this: Id, _: Sel, uniform: Id) {
    let mut uniforms = uniforms_of(this);
    uniforms.extend((uniform != 0).then_some(uniform));
    set_uniforms(this, &uniforms);
}

extern "C" fn uniform_named(this: Id, _: Sel, name: Id) -> Id {
    let name = string::get(name);
    let found = uniforms_of(this).into_iter().find(|uniform| is_named(*uniform, &name));
    found.unwrap_or(0)
}

extern "C" fn remove_uniform(this: Id, _: Sel, name: Id) {
    let name = string::get(name);
    let mut uniforms = uniforms_of(this);
    uniforms.retain(|uniform| !is_named(*uniform, &name));
    set_uniforms(this, &uniforms);
}

// ----- Values -----

fn new(class: Class) -> Id {
    counted::autorelease(runtime::alloc_instance(class))
}

fn set(value: Id, kind: isize, columns: &[[f32; 4]]) {
    let mut numbers = Numbers::default();
    numbers[..columns.len()].copy_from_slice(columns);
    property_set(value, "uniformType", kind as u64);
    set_numbers(value, numbers);
}

fn four(vector: float32x4_t) -> [f32; 4] {
    unsafe { std::mem::transmute(vector) }
}

/// Of three numbers in a register the fourth means nothing.
fn three(vector: float32x4_t) -> [f32; 4] {
    let [x, y, z, _] = four(vector);
    [x, y, z, 0.0]
}

fn two(vector: float32x2_t) -> [f32; 4] {
    let [x, y]: [f32; 2] = unsafe { std::mem::transmute(vector) };
    [x, y, 0.0, 0.0]
}

/// Declares the setter, `init…` and class method of one kind of uniform.
macro_rules! uniform_kind {
    ($kind:expr, $set:ident, $init:ident, $with:ident, ($($argument:ident: $type:ty),+) => $columns:expr) => {
        extern "C" fn $set(this: Id, _: Sel, $($argument: $type),+) {
            set(this, $kind, &$columns);
        }
        extern "C" fn $init(this: Id, selector: Sel, name: Id, $($argument: $type),+) -> Id {
            runtime::send(this, "setName:", &[name]);
            $set(this, selector, $($argument),+);
            this
        }
        extern "C" fn $with(class: Class, selector: Sel, name: Id, $($argument: $type),+) -> Id {
            $init(new(class), selector, name, $($argument),+)
        }
    };
}

uniform_kind!(FLOAT, set_float, init_float, with_float, (x: f32) => [[x, 0.0, 0.0, 0.0]]);
uniform_kind!(VECTOR_2, set_vector_2, init_vector_2, with_vector_2, (all: float32x2_t) => [two(all)]);
uniform_kind!(VECTOR_3, set_vector_3, init_vector_3, with_vector_3, (all: float32x4_t) => [three(all)]);
uniform_kind!(VECTOR_4, set_vector_4, init_vector_4, with_vector_4, (all: float32x4_t) => [four(all)]);
uniform_kind!(MATRIX_2, set_matrix_2, init_matrix_2, with_matrix_2, (a: float32x2_t, b: float32x2_t) => [two(a), two(b)]);
uniform_kind!(MATRIX_3, set_matrix_3, init_matrix_3, with_matrix_3,
    (a: float32x4_t, b: float32x4_t, c: float32x4_t) => [three(a), three(b), three(c)]);
uniform_kind!(MATRIX_4, set_matrix_4, init_matrix_4, with_matrix_4,
    (a: float32x4_t, b: float32x4_t, c: float32x4_t, d: float32x4_t) => [four(a), four(b), four(c), four(d)]);
uniform_kind!(VECTOR_2, set_floats_2, init_floats_2, with_floats_2, (x: f32, y: f32) => [[x, y, 0.0, 0.0]]);
uniform_kind!(VECTOR_3, set_floats_3, init_floats_3, with_floats_3, (x: f32, y: f32, z: f32) => [[x, y, z, 0.0]]);
uniform_kind!(VECTOR_4, set_floats_4, init_floats_4, with_floats_4, (x: f32, y: f32, z: f32, w: f32) => [[x, y, z, w]]);

pub(super) fn uniform_of_number(class: Class, name: Id, value: f64) -> Id {
    with_float(class, 0, name, value as f32)
}

extern "C" fn set_texture(this: Id, _: Sel, texture: Id) {
    property_set(this, "uniformType", TEXTURE as u64);
    property_set_object(this, "textureValue", texture);
}

extern "C" fn init_texture(this: Id, selector: Sel, name: Id, texture: Id) -> Id {
    runtime::send(this, "setName:", &[name]);
    set_texture(this, selector, texture);
    this
}

extern "C" fn with_texture(class: Class, selector: Sel, name: Id, texture: Id) -> Id {
    init_texture(new(class), selector, name, texture)
}

extern "C" fn value_float(class: Class, selector: Sel, x: f32) -> Id {
    let value = new(class);
    set_float(value, selector, x);
    value
}

extern "C" fn value_vector_2(class: Class, selector: Sel, all: float32x2_t) -> Id {
    let value = new(class);
    set_vector_2(value, selector, all);
    value
}

extern "C" fn value_vector_3(class: Class, selector: Sel, all: float32x4_t) -> Id {
    let value = new(class);
    set_vector_3(value, selector, all);
    value
}

extern "C" fn value_vector_4(class: Class, selector: Sel, all: float32x4_t) -> Id {
    let value = new(class);
    set_vector_4(value, selector, all);
    value
}

extern "C" fn float(this: Id, _: Sel) -> f32 {
    numbers_of(this)[0][0]
}

extern "C" fn vector_2(this: Id, _: Sel) -> float32x2_t {
    let [x, y, _, _] = numbers_of(this)[0];
    unsafe { std::mem::transmute([x, y]) }
}

extern "C" fn vector_4(this: Id, _: Sel) -> float32x4_t {
    unsafe { std::mem::transmute(numbers_of(this)[0]) }
}

/// The columns of a matrix, each in a register of its own.
#[repr(C)]
struct Columns<Column, const COUNT: usize>([Column; COUNT]);

extern "C" fn matrix_2(this: Id, _: Sel) -> Columns<float32x2_t, 2> {
    let [first, second, ..] = numbers_of(this).map(|[x, y, ..]| unsafe { std::mem::transmute([x, y]) });
    Columns([first, second])
}

extern "C" fn matrix_3(this: Id, _: Sel) -> Columns<float32x4_t, 3> {
    let [first, second, third, _] = numbers_of(this).map(|column| unsafe { std::mem::transmute(column) });
    Columns([first, second, third])
}

extern "C" fn matrix_4(this: Id, _: Sel) -> Columns<float32x4_t, 4> {
    Columns(numbers_of(this).map(|column| unsafe { std::mem::transmute(column) }))
}

/// A copy has the same numbers.
extern "C" fn copy(this: Id, _: Sel, _zone: usize) -> Id {
    let made = runtime::alloc_instance(runtime::send(this, "class", &[]));
    property_set_object(made, "name", held(this, "name"));
    property_set_object(made, "textureValue", held(this, "textureValue"));
    property_set(made, "uniformType", kind_of(this) as u64);
    set_numbers(made, numbers_of(this));
    made
}

/// So many floats, as `GLKVector2` and its kin are returned.
#[repr(C)]
struct Floats<const COUNT: usize>([f32; COUNT]);

extern "C" fn floats_2(this: Id, _: Sel) -> Floats<2> {
    let [x, y, _, _] = numbers_of(this)[0];
    Floats([x, y])
}

extern "C" fn floats_3(this: Id, _: Sel) -> Floats<3> {
    let [x, y, z, _] = numbers_of(this)[0];
    Floats([x, y, z])
}

extern "C" fn floats_4(this: Id, _: Sel) -> Floats<4> {
    Floats(numbers_of(this)[0])
}
