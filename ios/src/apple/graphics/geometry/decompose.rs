//! 4x4 matrix decomposition, recomposition, Euler angles, and quaternion interpolation.
//!
//! Used by `super` re-exports and `crate::apple::graphics::animation` when interpolating 3D
//! transforms or reading/writing `transform.scale`, `transform.rotation`, and `transform.translation`
//! key paths. Uses `super::transform_3d::{concat_3d, transform_3d_make_rotation, Transform3D,
//! IDENTITY_MATRIX}`.
//!
//! Main parts, in order: numeric tolerance constants, `Decomposed` type and methods, public
//! `decompose` and `recompose` functions, and private vector, 4x4 inverse, and quaternion helpers.

use super::transform_3d::{concat_3d, transform_3d_make_rotation, Transform3D, IDENTITY_MATRIX};

const SINGULAR_EPSILON: f64 = 1e-12;
const SLERP_LINEAR_THRESHOLD: f64 = 0.9995;
const AXIS_ALIGNMENT_LIMIT: f64 = 0.9;

type Vector3 = [f64; 3];

/// A `CATransform3D` split into scale, skew, rotation (unit quaternion), translation, and perspective.
///
/// Applied in that order with row vectors on the left (`S * K * R * T * P`), matching Core Animation
/// so a card turned about `y` turns about `y` the whole way instead of interpolating raw matrix cells.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Decomposed {
    pub translate: [f64; 3],
    pub scale: [f64; 3],
    /// `xy`, `xz`, `yz`.
    pub skew: [f64; 3],
    /// The matrix's last column once the rest is taken out.
    pub perspective: [f64; 4],
    /// `x`, `y`, `z`, `w`.
    pub quaternion: [f64; 4],
}

impl Decomposed {
    /// Interpolates `fraction` of the way from `self` to `other`, taking the shortest turn.
    pub fn lerp(&self, other: &Decomposed, fraction: f64) -> Decomposed {
        let mix = |first: f64, second: f64| first + (second - first) * fraction;
        Decomposed {
            translate: std::array::from_fn(|i| mix(self.translate[i], other.translate[i])),
            scale: std::array::from_fn(|i| mix(self.scale[i], other.scale[i])),
            skew: std::array::from_fn(|i| mix(self.skew[i], other.skew[i])),
            perspective: std::array::from_fn(|i| mix(self.perspective[i], other.perspective[i])),
            quaternion: slerp(self.quaternion, other.quaternion, fraction),
        }
    }

    /// Returns the rotation as Euler angles about `x`, then `y`, then `z` (in radians).
    pub fn angles(&self) -> [f64; 3] {
        let rows = quaternion_rows(self.quaternion);
        [
            rows[1][2].atan2(rows[2][2]),
            (-rows[0][2]).clamp(-1.0, 1.0).asin(),
            rows[0][1].atan2(rows[0][0]),
        ]
    }

    /// Sets the rotation from Euler angles about `x`, then `y`, then `z` (in radians).
    pub fn set_angles(&mut self, [x, y, z]: [f64; 3]) {
        let turn = concat_3d(
            concat_3d(
                transform_3d_make_rotation(x, 1.0, 0.0, 0.0),
                transform_3d_make_rotation(y, 0.0, 1.0, 0.0),
            ),
            transform_3d_make_rotation(z, 0.0, 0.0, 1.0),
        );
        let row = |i: usize| [turn.0[i * 4], turn.0[i * 4 + 1], turn.0[i * 4 + 2]];
        self.quaternion = rows_quaternion([row(0), row(1), row(2)]);
    }

    /// Repeats this transform `count` times for cumulative animation laps.
    pub fn times(&self, count: f64) -> Decomposed {
        let [x, y, z, w] = self.quaternion;
        let half = w.clamp(-1.0, 1.0).acos();
        let sine = half.sin();
        let quaternion = if sine.abs() < SINGULAR_EPSILON {
            [0.0, 0.0, 0.0, 1.0]
        } else {
            let factor = (half * count).sin() / sine;
            [x * factor, y * factor, z * factor, (half * count).cos()]
        };
        Decomposed {
            translate: self.translate.map(|value| value * count),
            scale: self.scale.map(|value| value.signum() * value.abs().powf(count)),
            skew: self.skew.map(|value| value * count),
            perspective: self.perspective,
            quaternion,
        }
    }
}

/// Takes a 4x4 transform apart into its components, or returns `None` when `m44` is zero.
pub fn decompose(transform: Transform3D) -> Option<Decomposed> {
    let scale_w = transform.0[15];
    if scale_w.abs() < SINGULAR_EPSILON {
        return None;
    }
    let normalized = transform.0.map(|value| value / scale_w);
    let mut affine = normalized;
    (affine[3], affine[7], affine[11], affine[15]) = (0.0, 0.0, 0.0, 1.0);
    let column = [normalized[3], normalized[7], normalized[11], normalized[15]];
    let perspective = if column[..3].iter().all(|value| value.abs() < SINGULAR_EPSILON) {
        [0.0, 0.0, 0.0, 1.0]
    } else {
        match invert_4x4(&affine) {
            Some(inverse) => std::array::from_fn(|i| (0..4).map(|j| inverse[i * 4 + j] * column[j]).sum()),
            None => column,
        }
    };
    let row = |i: usize| [normalized[i * 4], normalized[i * 4 + 1], normalized[i * 4 + 2]];
    let scale_x = length3(row(0));
    let row_zero = (scale_x > SINGULAR_EPSILON).then(|| scaled3(row(0), 1.0 / scale_x));
    let mut skew_xy = row_zero.map_or(0.0, |axis| dot3(axis, row(1)));
    let row_one = row_zero.map_or(row(1), |axis| minus3(row(1), scaled3(axis, skew_xy)));
    let scale_y = length3(row_one);
    let row_one = (scale_y > SINGULAR_EPSILON).then(|| scaled3(row_one, 1.0 / scale_y));
    skew_xy = if scale_y > SINGULAR_EPSILON {
        skew_xy / scale_y
    } else {
        0.0
    };
    let mut skew_xz = row_zero.map_or(0.0, |axis| dot3(axis, row(2)));
    let row_two = row_zero.map_or(row(2), |axis| minus3(row(2), scaled3(axis, skew_xz)));
    let mut skew_yz = row_one.map_or(0.0, |axis| dot3(axis, row_two));
    let row_two = row_one.map_or(row_two, |axis| minus3(row_two, scaled3(axis, skew_yz)));
    let scale_z = length3(row_two);
    let row_two = (scale_z > SINGULAR_EPSILON).then(|| scaled3(row_two, 1.0 / scale_z));
    (skew_xz, skew_yz) = if scale_z > SINGULAR_EPSILON {
        (skew_xz / scale_z, skew_yz / scale_z)
    } else {
        (0.0, 0.0)
    };
    let mut rows = fill_axes([row_zero, row_one, row_two]);
    let mut scale = [scale_x, scale_y, scale_z];
    // Mirrored: the scale takes the sign, so the rows are a proper rotation.
    if dot3(rows[0], cross3(rows[1], rows[2])) < 0.0 {
        scale = scale.map(|value| -value);
        rows = rows.map(|axis| scaled3(axis, -1.0));
    }
    Some(Decomposed {
        translate: [normalized[12], normalized[13], normalized[14]],
        scale,
        skew: [skew_xy, skew_xz, skew_yz],
        perspective,
        quaternion: rows_quaternion(rows),
    })
}

/// Puts a decomposed transform back together into a 4x4 matrix.
pub fn recompose(decomposed: &Decomposed) -> Transform3D {
    let rotation = quaternion_rows(decomposed.quaternion);
    let [skew_xy, skew_xz, skew_yz] = decomposed.skew;
    let add = |first: Vector3, second: Vector3| [first[0] + second[0], first[1] + second[1], first[2] + second[2]];
    let rows = [
        scaled3(rotation[0], decomposed.scale[0]),
        scaled3(add(rotation[1], scaled3(rotation[0], skew_xy)), decomposed.scale[1]),
        scaled3(
            add(
                add(rotation[2], scaled3(rotation[0], skew_xz)),
                scaled3(rotation[1], skew_yz),
            ),
            decomposed.scale[2],
        ),
    ];
    let perspective = decomposed.perspective;
    let mut matrix = [0.0; 16];
    for (i, row) in rows.iter().enumerate() {
        matrix[i * 4..i * 4 + 3].copy_from_slice(row);
        matrix[i * 4 + 3] = dot3(*row, [perspective[0], perspective[1], perspective[2]]);
    }
    matrix[12..15].copy_from_slice(&decomposed.translate);
    matrix[15] = dot3(decomposed.translate, [perspective[0], perspective[1], perspective[2]]) + perspective[3];
    Transform3D(matrix)
}

fn dot3(first: Vector3, second: Vector3) -> f64 {
    first[0] * second[0] + first[1] * second[1] + first[2] * second[2]
}

fn cross3(first: Vector3, second: Vector3) -> Vector3 {
    [
        first[1] * second[2] - first[2] * second[1],
        first[2] * second[0] - first[0] * second[2],
        first[0] * second[1] - first[1] * second[0],
    ]
}

fn length3(vector: Vector3) -> f64 {
    dot3(vector, vector).sqrt()
}

fn scaled3(vector: Vector3, factor: f64) -> Vector3 {
    [vector[0] * factor, vector[1] * factor, vector[2] * factor]
}

fn minus3(first: Vector3, second: Vector3) -> Vector3 {
    [first[0] - second[0], first[1] - second[1], first[2] - second[2]]
}

/// Computes the inverse of a 4x4 row-major matrix, returning `None` if singular.
pub(super) fn invert_4x4(matrix: &[f64; 16]) -> Option<[f64; 16]> {
    let mut working = *matrix;
    let mut inverse = IDENTITY_MATRIX.0;
    for column in 0..4 {
        let pivot =
            (column..4).max_by(|&i, &j| working[i * 4 + column].abs().total_cmp(&working[j * 4 + column].abs()))?;
        if working[pivot * 4 + column].abs() < SINGULAR_EPSILON {
            return None;
        }
        for index in 0..4 {
            working.swap(column * 4 + index, pivot * 4 + index);
            inverse.swap(column * 4 + index, pivot * 4 + index);
        }
        let divisor = working[column * 4 + column];
        for index in 0..4 {
            working[column * 4 + index] /= divisor;
            inverse[column * 4 + index] /= divisor;
        }
        for row in (0..4).filter(|&row| row != column) {
            let factor = working[row * 4 + column];
            for index in 0..4 {
                working[row * 4 + index] -= factor * working[column * 4 + index];
                inverse[row * 4 + index] -= factor * inverse[column * 4 + index];
            }
        }
    }
    Some(inverse)
}

/// Returns the rotation matrix rows for a unit quaternion.
fn quaternion_rows([x, y, z, w]: [f64; 4]) -> [Vector3; 3] {
    // The usual column matrix; a row-vector turn is its transpose.
    let columns = [
        [
            1.0 - 2.0 * (y * y + z * z),
            2.0 * (x * y - z * w),
            2.0 * (x * z + y * w),
        ],
        [
            2.0 * (x * y + z * w),
            1.0 - 2.0 * (x * x + z * z),
            2.0 * (y * z - x * w),
        ],
        [
            2.0 * (x * z - y * w),
            2.0 * (y * z + x * w),
            1.0 - 2.0 * (x * x + y * y),
        ],
    ];
    [
        [columns[0][0], columns[1][0], columns[2][0]],
        [columns[0][1], columns[1][1], columns[2][1]],
        [columns[0][2], columns[1][2], columns[2][2]],
    ]
}

/// Converts orthonormal right-handed rotation rows into a unit quaternion.
fn rows_quaternion(rows: [Vector3; 3]) -> [f64; 4] {
    let entry = |i: usize, j: usize| rows[j][i];
    let sign = |value: f64| if value < 0.0 { -1.0 } else { 1.0 };
    let half_root = |value: f64| 0.5 * value.max(0.0).sqrt();
    let quaternion = [
        half_root(1.0 + entry(0, 0) - entry(1, 1) - entry(2, 2)) * sign(entry(2, 1) - entry(1, 2)),
        half_root(1.0 - entry(0, 0) + entry(1, 1) - entry(2, 2)) * sign(entry(0, 2) - entry(2, 0)),
        half_root(1.0 - entry(0, 0) - entry(1, 1) + entry(2, 2)) * sign(entry(1, 0) - entry(0, 1)),
        half_root(1.0 + entry(0, 0) + entry(1, 1) + entry(2, 2)),
    ];
    let norm = quaternion.iter().map(|value| value * value).sum::<f64>().sqrt();
    if norm > 0.0 {
        quaternion.map(|value| value / norm)
    } else {
        [0.0, 0.0, 0.0, 1.0]
    }
}

/// Fills missing unit axes when a zero scale collapses one or more directions.
fn fill_axes(rows: [Option<Vector3>; 3]) -> [Vector3; 3] {
    let unit = |vector: Vector3| scaled3(vector, 1.0 / length3(vector));
    let any_across = |vector: Vector3| {
        let pick = if vector[0].abs() < AXIS_ALIGNMENT_LIMIT {
            [1.0, 0.0, 0.0]
        } else {
            [0.0, 1.0, 0.0]
        };
        unit(minus3(pick, scaled3(vector, dot3(pick, vector))))
    };
    match rows {
        [Some(first), Some(second), Some(third)] => [first, second, third],
        [None, Some(second), Some(third)] => [cross3(second, third), second, third],
        [Some(first), None, Some(third)] => [first, cross3(third, first), third],
        [Some(first), Some(second), None] => [first, second, cross3(first, second)],
        [Some(first), None, None] => {
            let second = any_across(first);
            [first, second, cross3(first, second)]
        }
        [None, Some(second), None] => {
            let third = any_across(second);
            [cross3(second, third), second, third]
        }
        [None, None, Some(third)] => {
            let first = any_across(third);
            [first, cross3(third, first), third]
        }
        [None, None, None] => [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
    }
}

/// Spherical interpolation of unit quaternions along the shortest arc.
fn slerp(first: [f64; 4], second: [f64; 4], fraction: f64) -> [f64; 4] {
    let mut dot: f64 = (0..4).map(|i| first[i] * second[i]).sum();
    let second = if dot < 0.0 {
        dot = -dot;
        second.map(|value| -value)
    } else {
        second
    };
    let (weight_first, weight_second) = if dot > SLERP_LINEAR_THRESHOLD {
        (1.0 - fraction, fraction)
    } else {
        let angle = dot.min(1.0).acos();
        let sine = angle.sin();
        (((1.0 - fraction) * angle).sin() / sine, (fraction * angle).sin() / sine)
    };
    let quaternion: [f64; 4] = std::array::from_fn(|i| first[i] * weight_first + second[i] * weight_second);
    let norm = quaternion.iter().map(|value| value * value).sum::<f64>().sqrt();
    quaternion.map(|value| value / norm)
}
