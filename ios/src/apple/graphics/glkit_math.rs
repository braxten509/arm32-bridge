//! `GLKit` column-major matrix, quaternion, and projection math types and C symbols.
//!
//! Used by `super::glkit` to register `GLKMatrix4Identity`, `GLKMatrix3Identity`, matrix inversion,
//! quaternion spherical linear interpolation, and window-to-world projection entry points.
//!
//! Uses `crate::loader::symbols::{leak, Registry}`.
//!
//! Main parts, in order: identity constants, C-layout math types (`Matrix4`, `Matrix3`, `Vector4`,
//! `Vector3`), public `register_math_symbols` and `matrix3_invert_and_transpose` helpers, and
//! `extern "C"` math functions.

use crate::loader::symbols::{leak, Registry};

const SINGULAR_EPSILON: f64 = 1e-12;
const CLIP_EPSILON: f32 = 1e-12;
const LINEAR_SLERP_THRESHOLD: f32 = 0.9995;

/// Identity 4x4 column-major matrix (`GLKMatrix4Identity`).
pub const IDENTITY_4: Matrix4 = Matrix4 {
    values: [
        1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0,
    ],
};

/// Identity 3x3 column-major matrix (`GLKMatrix3Identity`).
pub const IDENTITY_3: Matrix3 = Matrix3 {
    values: [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0],
};

/// Column-major 4x4 single-precision matrix matching Apple's `GLKMatrix4`.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Matrix4 {
    pub values: [f32; 16],
}

/// Column-major 3x3 single-precision matrix matching Apple's `GLKMatrix3`.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Matrix3 {
    pub values: [f32; 9],
}

/// Four-float quaternion or vector matching Apple's `GLKVector4` and `GLKQuaternion`.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Vector4 {
    pub values: [f32; 4],
}

/// Three-float vector matching Apple's `GLKVector3`.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Vector3 {
    pub values: [f32; 3],
}

/// Registers exported `GLKit` matrix constants and C math functions in `registry`.
pub(super) fn register_math_symbols(registry: &mut Registry) {
    registry.data("GLKMatrix4Identity", leak(IDENTITY_4));
    registry.data("GLKMatrix3Identity", leak(IDENTITY_3));
    registry.function("GLKMatrix4Invert", matrix4_invert as usize);
    registry.function("GLKMatrix4InvertAndTranspose", matrix4_invert_and_transpose as usize);
    registry.function("GLKMatrix3Invert", matrix3_invert as usize);
    registry.function("GLKMatrix3InvertAndTranspose", matrix3_invert_and_transpose as usize);
    registry.function("GLKQuaternionSlerp", quaternion_slerp as usize);
    registry.function("GLKMathProject", math_project as usize);
    registry.function("GLKMathUnproject", math_unproject as usize);
}

/// Inverts and transposes a 3x3 column-major matrix, returning `IDENTITY_3` when singular.
pub extern "C" fn matrix3_invert_and_transpose(matrix: Matrix3, invertible: *mut u8) -> Matrix3 {
    let inverse = matrix3_invert(matrix, invertible).values;
    Matrix3 {
        values: [
            inverse[0], inverse[3], inverse[6], inverse[1], inverse[4], inverse[7], inverse[2], inverse[5], inverse[8],
        ],
    }
}

/// Inverts a 4x4 column-major matrix via partial-pivot Gauss-Jordan elimination.
pub extern "C" fn matrix4_invert(matrix: Matrix4, invertible: *mut u8) -> Matrix4 {
    let mut augmented = [[0.0f64; 8]; 4];
    for column in 0..4 {
        for (row, target_row) in augmented.iter_mut().enumerate() {
            target_row[column] = matrix.values[column * 4 + row] as f64;
        }
        augmented[column][column + 4] = 1.0;
    }
    for pivot in 0..4 {
        let mut best = pivot;
        for (row, candidate) in augmented.iter().enumerate().skip(pivot + 1) {
            if candidate[pivot].abs() > augmented[best][pivot].abs() {
                best = row;
            }
        }
        if augmented[best][pivot].abs() <= SINGULAR_EPSILON {
            if !invertible.is_null() {
                unsafe { *invertible = 0 };
            }
            return IDENTITY_4;
        }
        augmented.swap(pivot, best);
        let divisor = augmented[pivot][pivot];
        for cell in &mut augmented[pivot] {
            *cell /= divisor;
        }
        let pivot_row = augmented[pivot];
        for (row, current_row) in augmented.iter_mut().enumerate() {
            if row != pivot {
                let factor = current_row[pivot];
                for (cell, pivot_cell) in current_row.iter_mut().zip(pivot_row.iter()) {
                    *cell -= factor * pivot_cell;
                }
            }
        }
    }
    if !invertible.is_null() {
        unsafe { *invertible = 1 };
    }
    let mut values = [0.0f32; 16];
    for column in 0..4 {
        for (row, source_row) in augmented.iter().enumerate() {
            values[column * 4 + row] = source_row[column + 4] as f32;
        }
    }
    Matrix4 { values }
}

/// Projects an object-space point into window coordinates using `model`, `projection`, and `viewport`.
pub extern "C" fn math_project(object: Vector3, model: Matrix4, projection: Matrix4, viewport: *const i32) -> Vector3 {
    let eye = multiply_matrix4_vector4(model, [object.values[0], object.values[1], object.values[2], 1.0]);
    let clip = multiply_matrix4_vector4(projection, eye);
    if clip[3].abs() <= CLIP_EPSILON || viewport.is_null() {
        return Vector3 {
            values: [0.0, 0.0, 0.0],
        };
    }
    let view = unsafe { std::slice::from_raw_parts(viewport, 4) };
    let x = view[0] as f32 + (clip[0] / clip[3] * 0.5 + 0.5) * view[2] as f32;
    let y = view[1] as f32 + (clip[1] / clip[3] * 0.5 + 0.5) * view[3] as f32;
    let z = clip[2] / clip[3] * 0.5 + 0.5;
    Vector3 { values: [x, y, z] }
}

/// Unprojects a window-space point back into object coordinates, writing `1` to `success` when valid.
pub extern "C" fn math_unproject(
    window: Vector3,
    model: Matrix4,
    projection: Matrix4,
    viewport: *const i32,
    success: *mut u8,
) -> Vector3 {
    let mut combined = [0.0f32; 16];
    for column in 0..4 {
        for row in 0..4 {
            combined[column * 4 + row] = (0..4)
                .map(|step| projection.values[step * 4 + row] * model.values[column * 4 + step])
                .sum();
        }
    }
    let mut ok = 0u8;
    let inverse = matrix4_invert(Matrix4 { values: combined }, &mut ok);
    if ok == 0 || viewport.is_null() {
        if !success.is_null() {
            unsafe { *success = 0 };
        }
        return Vector3 {
            values: [0.0, 0.0, 0.0],
        };
    }
    let view = unsafe { std::slice::from_raw_parts(viewport, 4) };
    if view[2] == 0 || view[3] == 0 {
        if !success.is_null() {
            unsafe { *success = 0 };
        }
        return Vector3 {
            values: [0.0, 0.0, 0.0],
        };
    }
    let normalized = [
        (window.values[0] - view[0] as f32) / view[2] as f32 * 2.0 - 1.0,
        (window.values[1] - view[1] as f32) / view[3] as f32 * 2.0 - 1.0,
        window.values[2] * 2.0 - 1.0,
        1.0,
    ];
    let world = multiply_matrix4_vector4(inverse, normalized);
    let valid = world[3].abs() > CLIP_EPSILON;
    if !success.is_null() {
        unsafe { *success = u8::from(valid) };
    }
    if !valid {
        return Vector3 {
            values: [0.0, 0.0, 0.0],
        };
    }
    Vector3 {
        values: [world[0] / world[3], world[1] / world[3], world[2] / world[3]],
    }
}

extern "C" fn matrix3_invert(matrix: Matrix3, invertible: *mut u8) -> Matrix3 {
    let entries = matrix.values.map(f64::from);
    let max_entry = entries.iter().fold(0.0f64, |peak, value| peak.max(value.abs()));
    let cofactor_zero = entries[4] * entries[8] - entries[7] * entries[5];
    let cofactor_one = entries[7] * entries[2] - entries[1] * entries[8];
    let cofactor_two = entries[1] * entries[5] - entries[4] * entries[2];
    let determinant = entries[0] * cofactor_zero + entries[3] * cofactor_one + entries[6] * cofactor_two;
    let threshold = SINGULAR_EPSILON * max_entry * max_entry * max_entry;
    let ok = max_entry > 0.0 && determinant.is_finite() && determinant.abs() > threshold;
    if !invertible.is_null() {
        unsafe { *invertible = u8::from(ok) };
    }
    if !ok {
        return IDENTITY_3;
    }
    let scale = 1.0 / determinant;
    Matrix3 {
        values: [
            (cofactor_zero * scale) as f32,
            (cofactor_one * scale) as f32,
            (cofactor_two * scale) as f32,
            ((entries[6] * entries[5] - entries[3] * entries[8]) * scale) as f32,
            ((entries[0] * entries[8] - entries[6] * entries[2]) * scale) as f32,
            ((entries[3] * entries[2] - entries[0] * entries[5]) * scale) as f32,
            ((entries[3] * entries[7] - entries[6] * entries[4]) * scale) as f32,
            ((entries[6] * entries[1] - entries[0] * entries[7]) * scale) as f32,
            ((entries[0] * entries[4] - entries[3] * entries[1]) * scale) as f32,
        ],
    }
}

extern "C" fn matrix4_invert_and_transpose(matrix: Matrix4, invertible: *mut u8) -> Matrix4 {
    let source = matrix4_invert(matrix, invertible).values;
    let mut values = [0.0f32; 16];
    for column in 0..4 {
        for row in 0..4 {
            values[column * 4 + row] = source[row * 4 + column];
        }
    }
    Matrix4 { values }
}

extern "C" fn quaternion_slerp(start: Vector4, end: Vector4, fraction: f32) -> Vector4 {
    let mut dot: f32 = (0..4).map(|i| start.values[i] * end.values[i]).sum();
    let mut target = end.values;
    if dot < 0.0 {
        dot = -dot;
        for component in &mut target {
            *component = -*component;
        }
    }
    let mut values = [0.0f32; 4];
    if dot > LINEAR_SLERP_THRESHOLD {
        for (slot, (&from, &to)) in values.iter_mut().zip(start.values.iter().zip(target.iter())) {
            *slot = from + fraction * (to - from);
        }
        let magnitude = values.iter().map(|component| component * component).sum::<f32>().sqrt();
        if magnitude > CLIP_EPSILON {
            for component in &mut values {
                *component /= magnitude;
            }
        }
        return Vector4 { values };
    }
    let theta = dot.clamp(-1.0, 1.0).acos();
    let sine = theta.sin();
    let scale_start = ((1.0 - fraction) * theta).sin() / sine;
    let scale_end = (fraction * theta).sin() / sine;
    for (slot, (&from, &to)) in values.iter_mut().zip(start.values.iter().zip(target.iter())) {
        *slot = from * scale_start + to * scale_end;
    }
    Vector4 { values }
}

fn multiply_matrix4_vector4(matrix: Matrix4, vector: [f32; 4]) -> [f32; 4] {
    let mut result = [0.0f32; 4];
    for (row, slot) in result.iter_mut().enumerate() {
        *slot = (0..4)
            .map(|column| matrix.values[column * 4 + row] * vector[column])
            .sum();
    }
    result
}
