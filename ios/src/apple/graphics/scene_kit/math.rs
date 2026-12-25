//! `SceneKit` 3D vector, quaternion, and 4x4 matrix math types and Rust algebra helpers.
//!
//! Used by `super::math_symbols` and every `scene_kit` submodule for node transforms, camera
//! projections, geometry bounds, ray casting, and physics integration. Matches Apple's ARM64 ABI
//! for `SCNVector3`, `SCNVector4`, and `SCNMatrix4`.
//!
//! Uses `super::quaternion`, whose rotation conversions are re-exported here.
//!
//! Main parts, in order: epsilon and identity constants, ABI structs (`ScnVector3`, `ScnVector4`,
//! `ScnMatrix4`, `ScnBoundingBox`, `ScnBoundingSphere`), vector algebra, matrix
//! composition/projection/inversion, and exported `extern "C"` core matrix transforms.

pub use super::quaternion::{
    matrix4_from_quaternion, quaternion_from_axis_angle, quaternion_from_euler, quaternion_from_matrix4,
    quaternion_inverse, quaternion_multiply, quaternion_normalize, quaternion_rotate, quaternion_slerp,
    quaternion_to_axis_angle, quaternion_to_euler,
};

const SINGULAR_EPSILON: f64 = 1e-12;
pub const LENGTH_EPSILON: f32 = 1e-6;

/// Objective-C struct type encoding for `SCNVector3`.
pub const VECTOR3_TYPE: &str = "{SCNVector3=fff}";
/// Objective-C struct type encoding for `SCNVector4`.
pub const VECTOR4_TYPE: &str = "{SCNVector4=ffff}";
/// Objective-C struct type encoding for `SCNMatrix4`.
pub const MATRIX4_TYPE: &str = "{SCNMatrix4=ffffffffffffffff}";

/// Zero 3D vector (`SCNVector3Zero`).
pub const VECTOR3_ZERO: ScnVector3 = ScnVector3 { x: 0.0, y: 0.0, z: 0.0 };
/// Unit scale 3D vector `(1, 1, 1)`.
pub const VECTOR3_ONE: ScnVector3 = ScnVector3 { x: 1.0, y: 1.0, z: 1.0 };
/// Zero 4D vector (`SCNVector4Zero`).
pub const VECTOR4_ZERO: ScnVector4 = ScnVector4 {
    x: 0.0,
    y: 0.0,
    z: 0.0,
    w: 0.0,
};
/// Identity unit quaternion `(0, 0, 0, 1)`.
pub const QUATERNION_IDENTITY: ScnVector4 = ScnVector4 {
    x: 0.0,
    y: 0.0,
    z: 0.0,
    w: 1.0,
};
/// Identity 4x4 matrix (`SCNMatrix4Identity`).
pub const MATRIX4_IDENTITY: ScnMatrix4 = ScnMatrix4 {
    values: [
        1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0,
    ],
};

/// Three-float 3D vector matching Apple's `SCNVector3` (12-byte ARM64 HFA in `s0..s2`).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ScnVector3 {
    pub x: f32,
    pub y: f32,
    pub z: f32,
}

/// Four-float 4D vector, axis-angle, or quaternion matching Apple's `SCNVector4` (`s0..s3`).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ScnVector4 {
    pub x: f32,
    pub y: f32,
    pub z: f32,
    pub w: f32,
}

/// Sixteen-float 4x4 matrix matching Apple's `SCNMatrix4` (64 bytes, indirect `x8` return on ARM64).
///
/// Layout stores `m11..m14`, `m21..m24`, `m31..m34`, `m41..m44` consecutively with translation in
/// slots 12, 13, and 14, matching both SceneKit row-vector math and `GLKMatrix4` memory layout.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ScnMatrix4 {
    pub values: [f32; 16],
}

impl Default for ScnMatrix4 {
    fn default() -> Self {
        MATRIX4_IDENTITY
    }
}

/// Axis-aligned bounding box defined by minimum and maximum corners.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ScnBoundingBox {
    pub minimum: ScnVector3,
    pub maximum: ScnVector3,
}

/// Bounding sphere defined by center and radius.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ScnBoundingSphere {
    pub center: ScnVector3,
    pub radius: f32,
}

/// Adds two 3D vectors component-wise.
pub fn vector3_add(first: ScnVector3, second: ScnVector3) -> ScnVector3 {
    ScnVector3 {
        x: first.x + second.x,
        y: first.y + second.y,
        z: first.z + second.z,
    }
}

/// Subtracts `second` from `first` component-wise.
pub fn vector3_sub(first: ScnVector3, second: ScnVector3) -> ScnVector3 {
    ScnVector3 {
        x: first.x - second.x,
        y: first.y - second.y,
        z: first.z - second.z,
    }
}

/// Multiplies a 3D vector by a scalar factor.
pub fn vector3_scale(vector: ScnVector3, factor: f32) -> ScnVector3 {
    ScnVector3 {
        x: vector.x * factor,
        y: vector.y * factor,
        z: vector.z * factor,
    }
}

/// Computes the dot product of two 3D vectors.
pub fn vector3_dot(first: ScnVector3, second: ScnVector3) -> f32 {
    first.x * second.x + first.y * second.y + first.z * second.z
}

/// Computes the cross product of two 3D vectors.
pub fn vector3_cross(first: ScnVector3, second: ScnVector3) -> ScnVector3 {
    ScnVector3 {
        x: first.y * second.z - first.z * second.y,
        y: first.z * second.x - first.x * second.z,
        z: first.x * second.y - first.y * second.x,
    }
}

/// Returns the Euclidean length of `vector`.
pub fn vector3_length(vector: ScnVector3) -> f32 {
    vector3_dot(vector, vector).sqrt()
}

/// Returns a unit-length vector in the direction of `vector`, or `VECTOR3_ZERO` when degenerate.
pub fn vector3_normalize(vector: ScnVector3) -> ScnVector3 {
    let length = vector3_length(vector);
    if length > LENGTH_EPSILON {
        vector3_scale(vector, 1.0 / length)
    } else {
        VECTOR3_ZERO
    }
}

/// Linearly interpolates between `start` and `end` by `fraction`.
pub fn vector3_lerp(start: ScnVector3, end: ScnVector3, fraction: f32) -> ScnVector3 {
    ScnVector3 {
        x: start.x + (end.x - start.x) * fraction,
        y: start.y + (end.y - start.y) * fraction,
        z: start.z + (end.z - start.z) * fraction,
    }
}

/// Composes a local transform matrix from `position`, `orientation` quaternion, and `scale`.
pub fn matrix4_compose(position: ScnVector3, orientation: ScnVector4, scale: ScnVector3) -> ScnMatrix4 {
    let mut values = matrix4_from_quaternion(orientation).values;
    values[0] *= scale.x;
    values[1] *= scale.x;
    values[2] *= scale.x;
    values[4] *= scale.y;
    values[5] *= scale.y;
    values[6] *= scale.y;
    values[8] *= scale.z;
    values[9] *= scale.z;
    values[10] *= scale.z;
    values[12] = position.x;
    values[13] = position.y;
    values[14] = position.z;
    values[15] = 1.0;
    ScnMatrix4 { values }
}

/// Decomposes a transform matrix into `(position, orientation, scale)`.
pub fn matrix4_decompose(matrix: ScnMatrix4) -> (ScnVector3, ScnVector4, ScnVector3) {
    let position = ScnVector3 {
        x: matrix.values[12],
        y: matrix.values[13],
        z: matrix.values[14],
    };
    let basis_x = ScnVector3 {
        x: matrix.values[0],
        y: matrix.values[1],
        z: matrix.values[2],
    };
    let basis_y = ScnVector3 {
        x: matrix.values[4],
        y: matrix.values[5],
        z: matrix.values[6],
    };
    let basis_z = ScnVector3 {
        x: matrix.values[8],
        y: matrix.values[9],
        z: matrix.values[10],
    };
    let mut scale = ScnVector3 {
        x: vector3_length(basis_x),
        y: vector3_length(basis_y),
        z: vector3_length(basis_z),
    };
    let mut rotation_only = matrix;
    if vector3_dot(vector3_cross(basis_x, basis_y), basis_z) < 0.0 {
        // Apple calls a mirrored node one that is mirrored along all three sides, and turned.
        scale = vector3_scale(scale, -1.0);
        for row in rotation_only.values[..12].chunks_mut(4) {
            row[..3].iter_mut().for_each(|value| *value = -*value);
        }
    }
    (position, quaternion_from_matrix4(rotation_only), scale)
}

/// Transforms a 3D point `(x, y, z, 1)` by `matrix` with perspective divide when `w != 1`.
pub fn matrix4_transform_point(matrix: ScnMatrix4, point: ScnVector3) -> ScnVector3 {
    let [x, y, z, w] = matrix4_transform_vector4(matrix, [point.x, point.y, point.z, 1.0]);
    if w.abs() > LENGTH_EPSILON && (w - 1.0).abs() > LENGTH_EPSILON {
        ScnVector3 {
            x: x / w,
            y: y / w,
            z: z / w,
        }
    } else {
        ScnVector3 { x, y, z }
    }
}

/// Transforms a 3D direction vector `(x, y, z, 0)` by the linear 3x3 part of `matrix`.
pub fn matrix4_transform_direction(matrix: ScnMatrix4, direction: ScnVector3) -> ScnVector3 {
    let values = matrix.values;
    ScnVector3 {
        x: direction.x * values[0] + direction.y * values[4] + direction.z * values[8],
        y: direction.x * values[1] + direction.y * values[5] + direction.z * values[9],
        z: direction.x * values[2] + direction.y * values[6] + direction.z * values[10],
    }
}

/// Multiplies a 4D row vector `[x, y, z, w]` by `matrix`.
pub fn matrix4_transform_vector4(matrix: ScnMatrix4, vector: [f32; 4]) -> [f32; 4] {
    let values = matrix.values;
    [
        vector[0] * values[0] + vector[1] * values[4] + vector[2] * values[8] + vector[3] * values[12],
        vector[0] * values[1] + vector[1] * values[5] + vector[2] * values[9] + vector[3] * values[13],
        vector[0] * values[2] + vector[1] * values[6] + vector[2] * values[10] + vector[3] * values[14],
        vector[0] * values[3] + vector[1] * values[7] + vector[2] * values[11] + vector[3] * values[15],
    ]
}

/// Builds a right-handed perspective projection matrix matching OpenGL / SceneKit NDC (`[-1, 1]`).
pub fn matrix4_perspective(vertical_fov_radians: f32, aspect: f32, near: f32, far: f32) -> ScnMatrix4 {
    let safe_aspect = if aspect > LENGTH_EPSILON { aspect } else { 1.0 };
    let safe_near = near.max(0.001);
    let safe_far = far.max(safe_near + 0.001);
    let focal = 1.0 / (vertical_fov_radians.clamp(0.01, std::f32::consts::PI - 0.01) * 0.5).tan();
    let depth_span = safe_near - safe_far;
    ScnMatrix4 {
        values: [
            focal / safe_aspect,
            0.0,
            0.0,
            0.0,
            0.0,
            focal,
            0.0,
            0.0,
            0.0,
            0.0,
            (safe_far + safe_near) / depth_span,
            -1.0,
            0.0,
            0.0,
            (2.0 * safe_far * safe_near) / depth_span,
            0.0,
        ],
    }
}

/// Builds a right-handed orthographic projection matrix for half-extent `orthographic_scale`.
pub fn matrix4_orthographic(orthographic_scale: f32, aspect: f32, near: f32, far: f32) -> ScnMatrix4 {
    let half_height = orthographic_scale.max(0.001);
    let half_width = half_height * aspect.max(0.001);
    let safe_far = if (far - near).abs() < 0.001 { near + 1.0 } else { far };
    ScnMatrix4 {
        values: [
            1.0 / half_width,
            0.0,
            0.0,
            0.0,
            0.0,
            1.0 / half_height,
            0.0,
            0.0,
            0.0,
            0.0,
            -2.0 / (safe_far - near),
            0.0,
            0.0,
            0.0,
            -(safe_far + near) / (safe_far - near),
            1.0,
        ],
    }
}

/// Reports whether `matrix` turns things into their mirror image (a negative 3x3 determinant).
pub fn matrix4_mirrors(matrix: ScnMatrix4) -> bool {
    let [first, second, third] = [0, 4, 8].map(|row| ScnVector3 {
        x: matrix.values[row],
        y: matrix.values[row + 1],
        z: matrix.values[row + 2],
    });
    vector3_dot(vector3_cross(first, second), third) < 0.0
}

/// Returns the transpose of `matrix`.
pub fn matrix4_transpose(matrix: ScnMatrix4) -> ScnMatrix4 {
    let mut values = [0.0f32; 16];
    for row in 0..4 {
        for column in 0..4 {
            values[row * 4 + column] = matrix.values[column * 4 + row];
        }
    }
    ScnMatrix4 { values }
}

/// Computes `first * second` in SceneKit's row-vector convention (`v' = (v * first) * second`).
pub extern "C" fn matrix4_multiply(first: ScnMatrix4, second: ScnMatrix4) -> ScnMatrix4 {
    let mut values = [0.0f32; 16];
    for row in 0..4 {
        for column in 0..4 {
            let mut sum = 0.0f32;
            for step in 0..4 {
                sum += first.values[row * 4 + step] * second.values[step * 4 + column];
            }
            values[row * 4 + column] = sum;
        }
    }
    ScnMatrix4 { values }
}

/// Inverts a 4x4 matrix, giving identity when it has no inverse.
pub fn matrix4_invert(matrix: ScnMatrix4) -> ScnMatrix4 {
    matrix4_try_invert(matrix).unwrap_or(MATRIX4_IDENTITY)
}

/// Inverts a 4x4 matrix via partial-pivot Gauss-Jordan elimination, or `None` if singular.
pub fn matrix4_try_invert(matrix: ScnMatrix4) -> Option<ScnMatrix4> {
    let mut augmented = [[0.0f64; 8]; 4];
    for (row, target_row) in augmented.iter_mut().enumerate() {
        for (column, cell) in target_row.iter_mut().enumerate().take(4) {
            *cell = matrix.values[row * 4 + column] as f64;
        }
        target_row[row + 4] = 1.0;
    }
    for pivot in 0..4 {
        let mut best = pivot;
        for (row, candidate) in augmented.iter().enumerate().skip(pivot + 1) {
            if candidate[pivot].abs() > augmented[best][pivot].abs() {
                best = row;
            }
        }
        if augmented[best][pivot].abs() <= SINGULAR_EPSILON {
            return None;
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
    let mut values = [0.0f32; 16];
    for row in 0..4 {
        for column in 0..4 {
            values[row * 4 + column] = augmented[row][column + 4] as f32;
        }
    }
    Some(ScnMatrix4 { values })
}

/// Creates a translation matrix `(tx, ty, tz)`.
pub extern "C" fn matrix4_make_translation(x: f32, y: f32, z: f32) -> ScnMatrix4 {
    let mut matrix = MATRIX4_IDENTITY;
    matrix.values[12] = x;
    matrix.values[13] = y;
    matrix.values[14] = z;
    matrix
}

/// Creates a scaling matrix `(sx, sy, sz)`.
pub extern "C" fn matrix4_make_scale(x: f32, y: f32, z: f32) -> ScnMatrix4 {
    let mut matrix = MATRIX4_IDENTITY;
    matrix.values[0] = x;
    matrix.values[5] = y;
    matrix.values[10] = z;
    matrix
}

/// Creates a rotation matrix for `angle` radians around `(x, y, z)`.
pub extern "C" fn matrix4_make_rotation(angle: f32, x: f32, y: f32, z: f32) -> ScnMatrix4 {
    let axis = vector3_normalize(ScnVector3 { x, y, z });
    if vector3_length(axis) <= LENGTH_EPSILON {
        return MATRIX4_IDENTITY;
    }
    let (sine, cosine) = angle.sin_cos();
    let complement = 1.0 - cosine;
    let (axis_x, axis_y, axis_z) = (axis.x, axis.y, axis.z);
    ScnMatrix4 {
        values: [
            cosine + axis_x * axis_x * complement,
            axis_y * axis_x * complement + axis_z * sine,
            axis_z * axis_x * complement - axis_y * sine,
            0.0,
            axis_x * axis_y * complement - axis_z * sine,
            cosine + axis_y * axis_y * complement,
            axis_z * axis_y * complement + axis_x * sine,
            0.0,
            axis_x * axis_z * complement + axis_y * sine,
            axis_y * axis_z * complement - axis_x * sine,
            cosine + axis_z * axis_z * complement,
            0.0,
            0.0,
            0.0,
            0.0,
            1.0,
        ],
    }
}
