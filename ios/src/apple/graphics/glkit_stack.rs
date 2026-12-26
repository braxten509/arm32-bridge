//! GLKit's matrix stack, the quaternion functions that are not inlined, and the matrix texts.
//!
//! Used by `super::glkit::register`. Uses `super::glkit_math` types and inverses,
//! `crate::apple::shared::{held, type_ids}`, and `crate::apple::core_data`.
//!
//! Main parts, in order: `register`, the stack's functions, quaternions, and texts.

use std::sync::{Mutex, MutexGuard};

use super::glkit_math::{
    matrix3_invert, matrix3_invert_and_transpose, matrix4_invert, matrix4_invert_and_transpose, Matrix3, Matrix4,
    Vector3, Vector4, IDENTITY_3, IDENTITY_4,
};
use crate::apple::core_data::{collections, string};
use crate::apple::shared::held::Kind;
use crate::apple::shared::type_ids;
use crate::apple_objects::runtime::Id;
use crate::loader::symbols::{leak, Registry};

/// Digits of a number in GLKit's texts.
const TEXT_DIGITS: i32 = 6;

/// Matrices, the newest last; never empty.
type Stack = Mutex<Vec<Matrix4>>;

static STACKS: Kind<Stack> = Kind::new("GLKMatrixStack");

/// Registers the matrix stack, quaternion, and text functions.
pub(super) fn register(registry: &mut Registry) {
    STACKS.define();
    for (name, function) in [
        ("GLKMatrixStackGetTypeID", stack_type as usize),
        ("GLKMatrixStackCreate", stack_create as usize),
        ("GLKMatrixStackPush", stack_push as usize),
        ("GLKMatrixStackPop", stack_pop as usize),
        ("GLKMatrixStackSize", stack_size as usize),
        ("GLKMatrixStackLoadMatrix4", stack_load as usize),
        ("GLKMatrixStackGetMatrix4", stack_matrix4 as usize),
        ("GLKMatrixStackGetMatrix3", stack_matrix3 as usize),
        ("GLKMatrixStackGetMatrix2", stack_matrix2 as usize),
        ("GLKMatrixStackGetMatrix4Inverse", stack_matrix4_back as usize),
        (
            "GLKMatrixStackGetMatrix4InverseTranspose",
            stack_matrix4_back_turned as usize,
        ),
        ("GLKMatrixStackGetMatrix3Inverse", stack_matrix3_back as usize),
        (
            "GLKMatrixStackGetMatrix3InverseTranspose",
            stack_matrix3_back_turned as usize,
        ),
        ("GLKMatrixStackMultiplyMatrix4", stack_multiply as usize),
        ("GLKMatrixStackMultiplyMatrixStack", stack_multiply_stack as usize),
        ("GLKMatrixStackTranslate", stack_move as usize),
        ("GLKMatrixStackTranslateWithVector3", stack_move_by3 as usize),
        ("GLKMatrixStackTranslateWithVector4", stack_move_by4 as usize),
        ("GLKMatrixStackScale", stack_scale as usize),
        ("GLKMatrixStackScaleWithVector3", stack_scale_by3 as usize),
        ("GLKMatrixStackScaleWithVector4", stack_scale_by4 as usize),
        ("GLKMatrixStackRotate", stack_turn as usize),
        ("GLKMatrixStackRotateWithVector3", stack_turn_about3 as usize),
        ("GLKMatrixStackRotateWithVector4", stack_turn_about4 as usize),
        ("GLKMatrixStackRotateX", stack_turn_x as usize),
        ("GLKMatrixStackRotateY", stack_turn_y as usize),
        ("GLKMatrixStackRotateZ", stack_turn_z as usize),
        ("GLKQuaternionAngle", quaternion_angle as usize),
        ("GLKQuaternionAxis", quaternion_axis as usize),
        ("GLKQuaternionMakeWithMatrix3", quaternion_from_matrix3 as usize),
        ("GLKQuaternionMakeWithMatrix4", quaternion_from_matrix4 as usize),
        ("GLKQuaternionRotateVector3Array", turn_vectors3 as usize),
        ("GLKQuaternionRotateVector4Array", turn_vectors4 as usize),
        ("NSStringFromGLKMatrix2", matrix2_text as usize),
        ("NSStringFromGLKMatrix3", matrix3_text as usize),
        ("NSStringFromGLKMatrix4", matrix4_text as usize),
        ("NSStringFromGLKVector2", vector2_text as usize),
        ("NSStringFromGLKVector3", vector3_text as usize),
        ("NSStringFromGLKVector4", vector4_text as usize),
        ("NSStringFromGLKQuaternion", quaternion_text as usize),
    ] {
        registry.function(name, function);
    }
    registry.data("GLKQuaternionIdentity", leak([0.0f32, 0.0, 0.0, 1.0]));
}

extern "C" fn stack_type() -> usize {
    type_ids::register(STACKS.class())
}

extern "C" fn stack_create(_allocator: usize) -> Id {
    STACKS.make(Mutex::new(vec![IDENTITY_4]))
}

fn locked(stack: Id) -> Option<MutexGuard<'static, Vec<Matrix4>>> {
    let held = STACKS.value(stack)?;
    Some(held.lock().unwrap_or_else(|poisoned| poisoned.into_inner()))
}

fn top(stack: Id) -> Matrix4 {
    locked(stack)
        .and_then(|matrices| matrices.last().copied())
        .unwrap_or(IDENTITY_4)
}

/// Replaces the top matrix by itself times `matrix`.
fn apply(stack: Id, matrix: Matrix4) {
    if let Some(last) = locked(stack).as_mut().and_then(|matrices| matrices.last_mut()) {
        *last = multiply(last, &matrix);
    }
}

/// `first * second`, columns first.
fn multiply(first: &Matrix4, second: &Matrix4) -> Matrix4 {
    let mut values = [0.0f32; 16];
    for (index, value) in values.iter_mut().enumerate() {
        let (column, row) = (index / 4, index % 4);
        *value = (0..4)
            .map(|step| first.values[step * 4 + row] * second.values[column * 4 + step])
            .sum();
    }
    Matrix4 { values }
}

fn upper_three(matrix: &Matrix4) -> Matrix3 {
    Matrix3 {
        values: std::array::from_fn(|index| matrix.values[index / 3 * 4 + index % 3]),
    }
}

extern "C" fn stack_push(stack: Id) {
    if let Some(mut matrices) = locked(stack) {
        let last = matrices.last().copied().unwrap_or(IDENTITY_4);
        matrices.push(last);
    }
}

/// The last matrix can't be taken off.
extern "C" fn stack_pop(stack: Id) {
    if let Some(mut matrices) = locked(stack) {
        if matrices.len() > 1 {
            matrices.pop();
        }
    }
}

extern "C" fn stack_size(stack: Id) -> i32 {
    locked(stack).map_or(0, |matrices| matrices.len() as i32)
}

extern "C" fn stack_load(stack: Id, matrix: Matrix4) {
    if let Some(last) = locked(stack).as_mut().and_then(|matrices| matrices.last_mut()) {
        *last = matrix;
    }
}

extern "C" fn stack_matrix4(stack: Id) -> Matrix4 {
    top(stack)
}

extern "C" fn stack_matrix3(stack: Id) -> Matrix3 {
    upper_three(&top(stack))
}

/// The upper left two by two numbers, in a layout like four floats.
extern "C" fn stack_matrix2(stack: Id) -> Vector4 {
    let matrix = top(stack).values;
    Vector4 {
        values: [matrix[0], matrix[1], matrix[4], matrix[5]],
    }
}

extern "C" fn stack_matrix4_back(stack: Id) -> Matrix4 {
    matrix4_invert(top(stack), std::ptr::null_mut())
}

extern "C" fn stack_matrix4_back_turned(stack: Id) -> Matrix4 {
    matrix4_invert_and_transpose(top(stack), std::ptr::null_mut())
}

extern "C" fn stack_matrix3_back(stack: Id) -> Matrix3 {
    matrix3_invert(stack_matrix3(stack), std::ptr::null_mut())
}

extern "C" fn stack_matrix3_back_turned(stack: Id) -> Matrix3 {
    matrix3_invert_and_transpose(stack_matrix3(stack), std::ptr::null_mut())
}

extern "C" fn stack_multiply(stack: Id, matrix: Matrix4) {
    apply(stack, matrix);
}

extern "C" fn stack_multiply_stack(stack: Id, other: Id) {
    let matrix = top(other);
    apply(stack, matrix);
}

extern "C" fn stack_move(stack: Id, x: f32, y: f32, z: f32) {
    let mut matrix = IDENTITY_4;
    matrix.values[12..15].copy_from_slice(&[x, y, z]);
    apply(stack, matrix);
}

extern "C" fn stack_move_by3(stack: Id, by: Vector3) {
    stack_move(stack, by.values[0], by.values[1], by.values[2]);
}

extern "C" fn stack_move_by4(stack: Id, by: Vector4) {
    stack_move(stack, by.values[0], by.values[1], by.values[2]);
}

extern "C" fn stack_scale(stack: Id, x: f32, y: f32, z: f32) {
    let mut matrix = IDENTITY_4;
    (matrix.values[0], matrix.values[5], matrix.values[10]) = (x, y, z);
    apply(stack, matrix);
}

extern "C" fn stack_scale_by3(stack: Id, by: Vector3) {
    stack_scale(stack, by.values[0], by.values[1], by.values[2]);
}

extern "C" fn stack_scale_by4(stack: Id, by: Vector4) {
    stack_scale(stack, by.values[0], by.values[1], by.values[2]);
}

/// Turns about the axis `(x, y, z)` of any length.
extern "C" fn stack_turn(stack: Id, angle: f32, x: f32, y: f32, z: f32) {
    let length = (x * x + y * y + z * z).sqrt();
    if length == 0.0 {
        return;
    }
    let axis = [x / length, y / length, z / length];
    let (sine, cosine) = angle.sin_cos();
    let mut values = IDENTITY_3.values;
    for column in 0..3 {
        for row in 0..3 {
            let same = if row == column { cosine } else { 0.0 };
            // The axis that is neither of the two; its sign follows the order x, y, z.
            let cross = match (row + 3 - column) % 3 {
                1 => axis[(column + 2) % 3] * sine,
                2 => -axis[(column + 1) % 3] * sine,
                _ => 0.0,
            };
            values[column * 3 + row] = axis[row] * axis[column] * (1.0 - cosine) + same + cross;
        }
    }
    let mut matrix = IDENTITY_4;
    for (index, value) in values.into_iter().enumerate() {
        matrix.values[index / 3 * 4 + index % 3] = value;
    }
    apply(stack, matrix);
}

extern "C" fn stack_turn_about3(stack: Id, angle: f32, axis: Vector3) {
    stack_turn(stack, angle, axis.values[0], axis.values[1], axis.values[2]);
}

extern "C" fn stack_turn_about4(stack: Id, angle: f32, axis: Vector4) {
    stack_turn(stack, angle, axis.values[0], axis.values[1], axis.values[2]);
}

extern "C" fn stack_turn_x(stack: Id, angle: f32) {
    stack_turn(stack, angle, 1.0, 0.0, 0.0);
}

extern "C" fn stack_turn_y(stack: Id, angle: f32) {
    stack_turn(stack, angle, 0.0, 1.0, 0.0);
}

extern "C" fn stack_turn_z(stack: Id, angle: f32) {
    stack_turn(stack, angle, 0.0, 0.0, 1.0);
}

extern "C" fn quaternion_angle(quaternion: Vector4) -> f32 {
    let [x, y, z, real] = quaternion.values;
    2.0 * (x * x + y * y + z * z).sqrt().atan2(real)
}

extern "C" fn quaternion_axis(quaternion: Vector4) -> Vector3 {
    let [x, y, z, _] = quaternion.values;
    let length = (x * x + y * y + z * z).sqrt();
    let part = |value: f32| if length == 0.0 { 0.0 } else { value / length };
    Vector3 {
        values: [part(x), part(y), part(z)],
    }
}

/// Starts from the biggest of the four parts, so that nothing is divided by nearly zero.
extern "C" fn quaternion_from_matrix3(matrix: Matrix3) -> Vector4 {
    let cell = |column: usize, row: usize| matrix.values[column * 3 + row];
    let trace = cell(0, 0) + cell(1, 1) + cell(2, 2);
    if trace > 0.0 {
        let double = 2.0 * (trace + 1.0).sqrt();
        return Vector4 {
            values: [
                (cell(1, 2) - cell(2, 1)) / double,
                (cell(2, 0) - cell(0, 2)) / double,
                (cell(0, 1) - cell(1, 0)) / double,
                double / 4.0,
            ],
        };
    }
    let first = (0..3).fold(0, |best, axis| {
        if cell(axis, axis) > cell(best, best) {
            axis
        } else {
            best
        }
    });
    let (second, third) = ((first + 1) % 3, (first + 2) % 3);
    let double = 2.0 * (1.0 + cell(first, first) - cell(second, second) - cell(third, third)).sqrt();
    let mut values = [0.0f32; 4];
    values[first] = double / 4.0;
    values[second] = (cell(first, second) + cell(second, first)) / double;
    values[third] = (cell(first, third) + cell(third, first)) / double;
    values[3] = (cell(second, third) - cell(third, second)) / double;
    Vector4 { values }
}

extern "C" fn quaternion_from_matrix4(matrix: Matrix4) -> Vector4 {
    quaternion_from_matrix3(upper_three(&matrix))
}

fn turned(quaternion: &Vector4, vector: [f32; 3]) -> [f32; 3] {
    let [x, y, z, real] = quaternion.values;
    let cross = |first: [f32; 3], second: [f32; 3]| {
        [
            first[1] * second[2] - first[2] * second[1],
            first[2] * second[0] - first[0] * second[2],
            first[0] * second[1] - first[1] * second[0],
        ]
    };
    let once = cross([x, y, z], vector).map(|value| 2.0 * value);
    let twice = cross([x, y, z], once);
    std::array::from_fn(|index| vector[index] + real * once[index] + twice[index])
}

unsafe extern "C" fn turn_vectors3(quaternion: Vector4, vectors: *mut Vector3, count: usize) {
    if vectors.is_null() {
        return;
    }
    for vector in std::slice::from_raw_parts_mut(vectors, count) {
        vector.values = turned(&quaternion, vector.values);
    }
}

unsafe extern "C" fn turn_vectors4(quaternion: Vector4, vectors: *mut Vector4, count: usize) {
    if vectors.is_null() {
        return;
    }
    for vector in std::slice::from_raw_parts_mut(vectors, count) {
        let [x, y, z, last] = vector.values;
        let [x, y, z] = turned(&quaternion, [x, y, z]);
        vector.values = [x, y, z, last];
    }
}

/// `{1, 2.5}`.
fn list_text(values: &[f32]) -> String {
    let parts: Vec<String> = values
        .iter()
        .map(|&value| collections::general_text(f64::from(value), TEXT_DIGITS))
        .collect();
    format!("{{{}}}", parts.join(", "))
}

/// The lists of `size` numbers each in one more pair of braces.
fn lists_text(values: &[f32], size: usize) -> Id {
    let lists: Vec<String> = values.chunks(size).map(list_text).collect();
    string::make(&format!("{{{}}}", lists.join(", ")))
}

extern "C" fn matrix2_text(matrix: Vector4) -> Id {
    lists_text(&matrix.values, 2)
}

extern "C" fn matrix3_text(matrix: Matrix3) -> Id {
    lists_text(&matrix.values, 3)
}

extern "C" fn matrix4_text(matrix: Matrix4) -> Id {
    lists_text(&matrix.values, 4)
}

extern "C" fn vector2_text(x: f32, y: f32) -> Id {
    string::make(&list_text(&[x, y]))
}

extern "C" fn vector3_text(vector: Vector3) -> Id {
    string::make(&list_text(&vector.values))
}

extern "C" fn vector4_text(vector: Vector4) -> Id {
    string::make(&list_text(&vector.values))
}

extern "C" fn quaternion_text(quaternion: Vector4) -> Id {
    let real = collections::general_text(f64::from(quaternion.values[3]), TEXT_DIGITS);
    string::make(&format!("{{{}, {real}}}", list_text(&quaternion.values[..3])))
}
