//! Matrices from scale, rotation and translation.
//!
//! Used by `super` (`transforms`), which registers the classes. Uses what `super` imports.
//!
//! Main parts: the functions below, in the order the parent names them.

use super::*;

/// Composes a 4x4 column-major matrix from translation, XYZ Euler rotation (radians), shear, and scale.
pub(crate) fn compose_srt_matrix(
    translation: [f64; 3],
    rotation: [f64; 3],
    shear: [f64; 3],
    scale: [f64; 3],
) -> [[f64; 4]; 4] {
    let rotation_matrix = euler_matrix(rotation, ORDER_XYZ);
    let shear_matrix = [
        [1.0, 0.0, 0.0, 0.0],
        [shear[0], 1.0, 0.0, 0.0],
        [shear[1], shear[2], 1.0, 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ];
    let scale_matrix = [
        [scale[0], 0.0, 0.0, 0.0],
        [0.0, scale[1], 0.0, 0.0],
        [0.0, 0.0, scale[2], 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ];
    let mut combined = multiply_double4x4(rotation_matrix, multiply_double4x4(shear_matrix, scale_matrix));
    combined[3][0] = translation[0];
    combined[3][1] = translation[1];
    combined[3][2] = translation[2];
    combined
}

pub(super) fn decompose_srt_matrix(matrix: [[f64; 4]; 4]) -> TransformSample {
    let translation = [matrix[3][0], matrix[3][1], matrix[3][2]];
    let mut column0 = [matrix[0][0], matrix[0][1], matrix[0][2]];
    let mut column1 = [matrix[1][0], matrix[1][1], matrix[1][2]];
    let mut column2 = [matrix[2][0], matrix[2][1], matrix[2][2]];
    let scale_x = vector_length(column0).max(1e-12);
    for lane in &mut column0 {
        *lane /= scale_x;
    }
    let shear_xy = vector_dot(column0, column1);
    for axis in 0..3 {
        column1[axis] -= shear_xy * column0[axis];
    }
    let scale_y = vector_length(column1).max(1e-12);
    for lane in &mut column1 {
        *lane /= scale_y;
    }
    let shear_xz = vector_dot(column0, column2);
    let shear_yz = vector_dot(column1, column2);
    for axis in 0..3 {
        column2[axis] -= shear_xz * column0[axis] + shear_yz * column1[axis];
    }
    let mut scale_z = vector_length(column2).max(1e-12);
    for lane in &mut column2 {
        *lane /= scale_z;
    }
    if vector_dot(column0, vector_cross(column1, column2)) < 0.0 {
        scale_z = -scale_z;
        for lane in &mut column2 {
            *lane = -*lane;
        }
    }
    let rot_y = (-column0[2]).clamp(-1.0, 1.0).asin();
    let (rot_x, rot_z) = if rot_y.cos().abs() > 1e-6 {
        (column1[2].atan2(column2[2]), column0[1].atan2(column0[0]))
    } else {
        ((-column2[1]).atan2(column1[1]), 0.0)
    };
    TransformSample {
        translation,
        rotation: [rot_x, rot_y, rot_z],
        scale: [scale_x, scale_y, scale_z],
        shear: [shear_xy / scale_y, shear_xz / scale_z, shear_yz / scale_z],
    }
}

pub(super) fn euler_matrix(angles: [f64; 3], order: usize) -> [[f64; 4]; 4] {
    let rotate_x = axis_rotation_x(angles[0]);
    let rotate_y = axis_rotation_y(angles[1]);
    let rotate_z = axis_rotation_z(angles[2]);
    match order {
        ORDER_XZY => multiply_double4x4(rotate_y, multiply_double4x4(rotate_z, rotate_x)),
        ORDER_YXZ => multiply_double4x4(rotate_z, multiply_double4x4(rotate_x, rotate_y)),
        ORDER_YZX => multiply_double4x4(rotate_x, multiply_double4x4(rotate_z, rotate_y)),
        ORDER_ZXY => multiply_double4x4(rotate_y, multiply_double4x4(rotate_x, rotate_z)),
        ORDER_ZYX => multiply_double4x4(rotate_x, multiply_double4x4(rotate_y, rotate_z)),
        _ => multiply_double4x4(rotate_z, multiply_double4x4(rotate_y, rotate_x)),
    }
}

pub(super) fn axis_rotation_x(angle: f64) -> [[f64; 4]; 4] {
    let (sin_value, cos_value) = angle.sin_cos();
    [
        [1.0, 0.0, 0.0, 0.0],
        [0.0, cos_value, sin_value, 0.0],
        [0.0, -sin_value, cos_value, 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ]
}

pub(super) fn axis_rotation_y(angle: f64) -> [[f64; 4]; 4] {
    let (sin_value, cos_value) = angle.sin_cos();
    [
        [cos_value, 0.0, -sin_value, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [sin_value, 0.0, cos_value, 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ]
}

pub(super) fn axis_rotation_z(angle: f64) -> [[f64; 4]; 4] {
    let (sin_value, cos_value) = angle.sin_cos();
    [
        [cos_value, sin_value, 0.0, 0.0],
        [-sin_value, cos_value, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ]
}

pub(super) fn quaternion_matrix(quaternion: [f64; 4]) -> [[f64; 4]; 4] {
    let [x, y, z, w] = quaternion;
    [
        [
            1.0 - 2.0 * (y * y + z * z),
            2.0 * (x * y + z * w),
            2.0 * (x * z - y * w),
            0.0,
        ],
        [
            2.0 * (x * y - z * w),
            1.0 - 2.0 * (x * x + z * z),
            2.0 * (y * z + x * w),
            0.0,
        ],
        [
            2.0 * (x * z + y * w),
            2.0 * (y * z - x * w),
            1.0 - 2.0 * (x * x + y * y),
            0.0,
        ],
        [0.0, 0.0, 0.0, 1.0],
    ]
}

pub(super) fn vector_dot(first: [f64; 3], second: [f64; 3]) -> f64 {
    first[0] * second[0] + first[1] * second[1] + first[2] * second[2]
}

pub(super) fn vector_length(vector: [f64; 3]) -> f64 {
    vector_dot(vector, vector).sqrt()
}

pub(super) fn vector_cross(first: [f64; 3], second: [f64; 3]) -> [f64; 3] {
    [
        first[1] * second[2] - first[2] * second[1],
        first[2] * second[0] - first[0] * second[2],
        first[0] * second[1] - first[1] * second[0],
    ]
}

pub(super) fn sample_transform_at(this: Id, time: f64) -> TransformSample {
    TRANSFORMS
        .read(this, |state| {
            if state.times.is_empty() {
                return TransformSample::default();
            }
            if time <= state.times[0] || state.times.len() == 1 {
                return state.samples[0].clone();
            }
            let last = state.times.len() - 1;
            if time >= state.times[last] {
                return state.samples[last].clone();
            }
            let upper = state.times.partition_point(|&entry| entry <= time).min(last);
            let lower = upper.saturating_sub(1);
            let span = state.times[upper] - state.times[lower];
            let fraction = if span > 0.0 {
                (time - state.times[lower]) / span
            } else {
                0.0
            };
            let first = &state.samples[lower];
            let second = &state.samples[upper];
            let mix = |start: [f64; 3], end: [f64; 3]| {
                [
                    start[0] + (end[0] - start[0]) * fraction,
                    start[1] + (end[1] - start[1]) * fraction,
                    start[2] + (end[2] - start[2]) * fraction,
                ]
            };
            TransformSample {
                translation: mix(first.translation, second.translation),
                rotation: mix(first.rotation, second.rotation),
                scale: mix(first.scale, second.scale),
                shear: mix(first.shear, second.shear),
            }
        })
        .unwrap_or_default()
}

pub(super) fn edit_transform_sample(this: Id, time: f64, edit: impl FnOnce(&mut TransformSample)) {
    TRANSFORMS.with(this, |state| {
        match state.times.binary_search_by(|existing| existing.total_cmp(&time)) {
            Ok(slot) => edit(&mut state.samples[slot]),
            Err(slot) => {
                let mut sample = state.samples.get(slot.saturating_sub(1)).cloned().unwrap_or_default();
                edit(&mut sample);
                state.times.insert(slot, time);
                state.samples.insert(slot, sample);
            }
        }
    });
}

// ----- MDLTransform handlers -----
