//! ARKit's vectors and matrices, and the arithmetic between them.
//!
//! Used by the whole of `augmented_reality`. A `simd_float4x4` arrives in and leaves through the vector
//! registers: a method that takes one names its four columns, one that gives one is registered through
//! `gives_vectors!` (see `apple::shared::vector_groups`).
//!
//! Main parts, in order: the types, to and from registers, and the arithmetic.

use std::arch::aarch64::float32x4_t;

/// A 4 by 4 matrix, its four columns one after the other.
pub(super) type Matrix = [[f32; 4]; 4];

pub(super) const IDENTITY: Matrix = [
    [1.0, 0.0, 0.0, 0.0],
    [0.0, 1.0, 0.0, 0.0],
    [0.0, 0.0, 1.0, 0.0],
    [0.0, 0.0, 0.0, 1.0],
];

/// A `simd_float4x4` to answer with.
#[repr(C)]
pub(super) struct Float4x4(pub [float32x4_t; 4]);

/// A `simd_float3x3` to answer with.
#[repr(C)]
pub(super) struct Float3x3(pub [float32x4_t; 3]);

// ----- To and from registers -----

pub(super) fn vector(numbers: [f32; 4]) -> float32x4_t {
    // SAFETY: both are sixteen bytes of four floats.
    unsafe { std::mem::transmute(numbers) }
}

pub(super) fn vector3([x, y, z]: [f32; 3]) -> float32x4_t {
    vector([x, y, z, 0.0])
}

pub(super) fn numbers(vector: float32x4_t) -> [f32; 4] {
    // SAFETY: both are sixteen bytes of four floats.
    unsafe { std::mem::transmute(vector) }
}

pub(super) fn numbers3(vector: float32x4_t) -> [f32; 3] {
    let [x, y, z, _] = numbers(vector);
    [x, y, z]
}

pub(super) fn matrix_in(first: float32x4_t, second: float32x4_t, third: float32x4_t, fourth: float32x4_t) -> Matrix {
    [numbers(first), numbers(second), numbers(third), numbers(fourth)]
}

pub(super) fn matrix_out(matrix: Matrix) -> Float4x4 {
    Float4x4(matrix.map(vector))
}

// ----- Arithmetic -----

/// `left` times `right`: `right` is applied first.
pub(super) fn multiply(left: &Matrix, right: &Matrix) -> Matrix {
    std::array::from_fn(|column| std::array::from_fn(|row| (0..4).map(|i| left[i][row] * right[column][i]).sum()))
}

/// A matrix times a point (`w` 1) or a direction (`w` 0).
pub(super) fn apply(matrix: &Matrix, [x, y, z]: [f32; 3], w: f32) -> [f32; 4] {
    std::array::from_fn(|row| matrix[0][row] * x + matrix[1][row] * y + matrix[2][row] * z + matrix[3][row] * w)
}

pub(super) fn apply_point(matrix: &Matrix, point: [f32; 3]) -> [f32; 3] {
    let [x, y, z, _] = apply(matrix, point, 1.0);
    [x, y, z]
}

pub(super) fn apply_direction(matrix: &Matrix, direction: [f32; 3]) -> [f32; 3] {
    let [x, y, z, _] = apply(matrix, direction, 0.0);
    [x, y, z]
}

/// The inverse of a turn and a move, without stretching.
pub(super) fn rigid_inverse(matrix: &Matrix) -> Matrix {
    let mut inverse = IDENTITY;
    for column in 0..3 {
        for row in 0..3 {
            inverse[column][row] = matrix[row][column];
        }
    }
    let place = [matrix[3][0], matrix[3][1], matrix[3][2]];
    let back = apply_direction(&inverse, place);
    inverse[3] = [-back[0], -back[1], -back[2], 1.0];
    inverse
}

pub(super) fn dot(first: [f32; 3], second: [f32; 3]) -> f32 {
    first.iter().zip(second).map(|(a, b)| a * b).sum()
}

pub(super) fn normalized(direction: [f32; 3]) -> [f32; 3] {
    let length = dot(direction, direction).sqrt();
    if length > f32::EPSILON {
        direction.map(|part| part / length)
    } else {
        direction
    }
}

/// The turn a quaternion `[x, y, z, w]` stands for.
pub(super) fn from_quaternion([x, y, z, w]: [f64; 4]) -> Matrix {
    let length = (x * x + y * y + z * z + w * w).sqrt();
    if length < 1e-9 {
        return IDENTITY;
    }
    let [x, y, z, w] = [x / length, y / length, z / length, w / length];
    let columns = [
        [
            1.0 - 2.0 * (y * y + z * z),
            2.0 * (x * y + w * z),
            2.0 * (x * z - w * y),
        ],
        [
            2.0 * (x * y - w * z),
            1.0 - 2.0 * (x * x + z * z),
            2.0 * (y * z + w * x),
        ],
        [
            2.0 * (x * z + w * y),
            2.0 * (y * z - w * x),
            1.0 - 2.0 * (x * x + y * y),
        ],
    ];
    let mut matrix = IDENTITY;
    for (column, parts) in columns.iter().enumerate() {
        for (row, &part) in parts.iter().enumerate() {
            matrix[column][row] = part as f32;
        }
    }
    matrix
}

/// The sixteen numbers of a matrix, column after column, as `SCNMatrix4` has them.
pub(super) fn flat(matrix: &Matrix) -> [f32; 16] {
    std::array::from_fn(|i| matrix[i / 4][i % 4])
}

pub(super) fn from_flat(numbers: [f32; 16]) -> Matrix {
    std::array::from_fn(|column| std::array::from_fn(|row| numbers[column * 4 + row]))
}
