//! Exported `SceneKit` C math symbols, `GLKit` conversions, and `NSValue` boxing category.
//!
//! Used by `super::register` to expose `SCNVector3Zero`, `SCNVector4Zero`, `SCNMatrix4Identity`,
//! `SCNMatrix4*` / `SCNVector*` C functions, and `NSValue(SCNExtensions)` Objective-C methods.
//!
//! Uses `super::math`, `crate::apple::core_data::collections`, `crate::apple::graphics::glkit::math`,
//! `crate::apple::shared::object`, `crate::apple_objects::runtime`, and `crate::loader::symbols`.
//!
//! Main parts, in order: `register`, exported C comparison/transform/GLKit functions, and `NSValue`
//! boxing and unboxing methods.

use super::math::{
    matrix4_make_rotation, matrix4_make_scale, matrix4_make_translation, matrix4_multiply, matrix4_try_invert,
    ScnMatrix4, ScnVector3, ScnVector4, MATRIX4_IDENTITY, MATRIX4_TYPE, VECTOR3_TYPE, VECTOR3_ZERO, VECTOR4_TYPE,
    VECTOR4_ZERO,
};
use crate::apple::core_data::collections::{value_struct, value_with_bytes};
use crate::apple::graphics::glkit::math::{Matrix4 as GlkMatrix4, Vector3 as GlkVector3, Vector4 as GlkVector4};
use crate::apple::shared::object::{class_methods, methods};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::loader::symbols::{leak, Registry};

/// Registers `SceneKit` math constants, C functions, and `NSValue` category methods.
pub(super) fn register(registry: &mut Registry) {
    registry.data("SCNVector3Zero", leak(VECTOR3_ZERO));
    registry.data("SCNVector4Zero", leak(VECTOR4_ZERO));
    registry.data("SCNMatrix4Identity", leak(MATRIX4_IDENTITY));
    registry.function("SCNVector3EqualToVector3", vector3_equal as usize);
    registry.function("SCNVector4EqualToVector4", vector4_equal as usize);
    registry.function("SCNMatrix4IsIdentity", matrix4_is_identity as usize);
    registry.function("SCNMatrix4EqualToMatrix4", matrix4_equal as usize);
    registry.function("SCNMatrix4MakeTranslation", matrix4_make_translation as usize);
    registry.function("SCNMatrix4MakeScale", matrix4_make_scale as usize);
    registry.function("SCNMatrix4MakeRotation", matrix4_make_rotation as usize);
    registry.function("SCNMatrix4Translate", matrix4_translate as usize);
    registry.function("SCNMatrix4Scale", matrix4_scale as usize);
    registry.function("SCNMatrix4Rotate", matrix4_rotate as usize);
    registry.function("SCNMatrix4Invert", matrix4_invert_or_same as usize);
    registry.function("SCNMatrix4Mult", matrix4_multiply as usize);
    registry.function("SCNMatrix4FromGLKMatrix4", matrix4_from_glk as usize);
    registry.function("SCNMatrix4ToGLKMatrix4", matrix4_to_glk as usize);
    registry.function("SCNVector3FromGLKVector3", vector3_from_glk as usize);
    registry.function("SCNVector3ToGLKVector3", vector3_to_glk as usize);
    registry.function("SCNVector4FromGLKVector4", vector4_from_glk as usize);
    registry.function("SCNVector4ToGLKVector4", vector4_to_glk as usize);

    let value_class = runtime::class_named("NSValue");
    class_methods(
        value_class,
        &[
            ("valueWithSCNVector3:", value_with_vector3 as usize),
            ("valueWithSCNVector4:", value_with_vector4 as usize),
            ("valueWithSCNMatrix4:", value_with_matrix4 as usize),
        ],
    );
    methods(
        value_class,
        &[
            ("SCNVector3Value", value_vector3 as usize),
            ("SCNVector4Value", value_vector4 as usize),
            ("SCNMatrix4Value", value_matrix4 as usize),
        ],
    );
}

extern "C" fn vector3_equal(first: ScnVector3, second: ScnVector3) -> bool {
    first.x == second.x && first.y == second.y && first.z == second.z
}

extern "C" fn vector4_equal(first: ScnVector4, second: ScnVector4) -> bool {
    first.x == second.x && first.y == second.y && first.z == second.z && first.w == second.w
}

extern "C" fn matrix4_is_identity(matrix: ScnMatrix4) -> bool {
    matrix.values == MATRIX4_IDENTITY.values
}

extern "C" fn matrix4_equal(first: ScnMatrix4, second: ScnMatrix4) -> bool {
    first.values == second.values
}

/// `SCNMatrix4Invert` gives a matrix without an inverse back unchanged.
extern "C" fn matrix4_invert_or_same(matrix: ScnMatrix4) -> ScnMatrix4 {
    matrix4_try_invert(matrix).unwrap_or(matrix)
}

extern "C" fn matrix4_translate(matrix: ScnMatrix4, x: f32, y: f32, z: f32) -> ScnMatrix4 {
    matrix4_multiply(matrix4_make_translation(x, y, z), matrix)
}

extern "C" fn matrix4_scale(matrix: ScnMatrix4, x: f32, y: f32, z: f32) -> ScnMatrix4 {
    matrix4_multiply(matrix4_make_scale(x, y, z), matrix)
}

extern "C" fn matrix4_rotate(matrix: ScnMatrix4, angle: f32, x: f32, y: f32, z: f32) -> ScnMatrix4 {
    matrix4_multiply(matrix4_make_rotation(angle, x, y, z), matrix)
}

extern "C" fn matrix4_from_glk(matrix: GlkMatrix4) -> ScnMatrix4 {
    ScnMatrix4 { values: matrix.values }
}

extern "C" fn matrix4_to_glk(matrix: ScnMatrix4) -> GlkMatrix4 {
    GlkMatrix4 { values: matrix.values }
}

extern "C" fn vector3_from_glk(vector: GlkVector3) -> ScnVector3 {
    ScnVector3 {
        x: vector.values[0],
        y: vector.values[1],
        z: vector.values[2],
    }
}

extern "C" fn vector3_to_glk(vector: ScnVector3) -> GlkVector3 {
    GlkVector3 {
        values: [vector.x, vector.y, vector.z],
    }
}

extern "C" fn vector4_from_glk(vector: GlkVector4) -> ScnVector4 {
    ScnVector4 {
        x: vector.values[0],
        y: vector.values[1],
        z: vector.values[2],
        w: vector.values[3],
    }
}

extern "C" fn vector4_to_glk(vector: ScnVector4) -> GlkVector4 {
    GlkVector4 {
        values: [vector.x, vector.y, vector.z, vector.w],
    }
}

fn raw_bytes<ValueType>(value: &ValueType) -> &[u8] {
    unsafe { std::slice::from_raw_parts(value as *const ValueType as *const u8, std::mem::size_of::<ValueType>()) }
}

extern "C" fn value_with_vector3(class: Class, _: Sel, value: ScnVector3) -> Id {
    value_with_bytes(class, VECTOR3_TYPE, raw_bytes(&value))
}

extern "C" fn value_with_vector4(class: Class, _: Sel, value: ScnVector4) -> Id {
    value_with_bytes(class, VECTOR4_TYPE, raw_bytes(&value))
}

extern "C" fn value_with_matrix4(class: Class, _: Sel, value: ScnMatrix4) -> Id {
    value_with_bytes(class, MATRIX4_TYPE, raw_bytes(&value))
}

extern "C" fn value_vector3(this: Id, _: Sel) -> ScnVector3 {
    value_struct(this)
}

extern "C" fn value_vector4(this: Id, _: Sel) -> ScnVector4 {
    value_struct(this)
}

extern "C" fn value_matrix4(this: Id, _: Sel) -> ScnMatrix4 {
    value_struct(this)
}
