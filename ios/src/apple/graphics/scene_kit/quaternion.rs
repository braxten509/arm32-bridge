//! `SceneKit` quaternion, axis-angle, Euler angle, and rotation matrix conversions.
//!
//! Used through `super::math` (which re-exports these) by node transforms, actions, and physics.
//! Follows Apple's Euler order and the row-vector `SCNMatrix4` layout.
//!
//! Uses `super::math`.
//!
//! Main parts, in order: interpolation thresholds, then quaternion normalize, multiply,
//! axis-angle, Euler, slerp, and matrix conversions.

use super::math::{
    vector3_length, vector3_normalize, ScnMatrix4, ScnVector3, ScnVector4, LENGTH_EPSILON, QUATERNION_IDENTITY,
};

const SLERP_DOT_THRESHOLD: f32 = 0.9995;
const GIMBAL_LOCK_SINE: f32 = 0.999999;

/// Normalizes a quaternion, returning `QUATERNION_IDENTITY` when its norm is near zero.
pub fn quaternion_normalize(quaternion: ScnVector4) -> ScnVector4 {
    let norm = (quaternion.x * quaternion.x
        + quaternion.y * quaternion.y
        + quaternion.z * quaternion.z
        + quaternion.w * quaternion.w)
        .sqrt();
    if norm > LENGTH_EPSILON {
        ScnVector4 {
            x: quaternion.x / norm,
            y: quaternion.y / norm,
            z: quaternion.z / norm,
            w: quaternion.w / norm,
        }
    } else {
        QUATERNION_IDENTITY
    }
}

/// Multiplies two quaternions (`first * second`).
pub fn quaternion_multiply(first: ScnVector4, second: ScnVector4) -> ScnVector4 {
    ScnVector4 {
        x: first.w * second.x + first.x * second.w + first.y * second.z - first.z * second.y,
        y: first.w * second.y - first.x * second.z + first.y * second.w + first.z * second.x,
        z: first.w * second.z + first.x * second.y - first.y * second.x + first.z * second.w,
        w: first.w * second.w - first.x * second.x - first.y * second.y - first.z * second.z,
    }
}

/// Converts an axis-angle `(x, y, z, angle_radians)` rotation into a unit quaternion.
pub fn quaternion_from_axis_angle(rotation: ScnVector4) -> ScnVector4 {
    let axis = vector3_normalize(ScnVector3 {
        x: rotation.x,
        y: rotation.y,
        z: rotation.z,
    });
    if vector3_length(axis) <= LENGTH_EPSILON || rotation.w.abs() <= LENGTH_EPSILON {
        return QUATERNION_IDENTITY;
    }
    let half = rotation.w * 0.5;
    let sine = half.sin();
    quaternion_normalize(ScnVector4 {
        x: axis.x * sine,
        y: axis.y * sine,
        z: axis.z * sine,
        w: half.cos(),
    })
}

/// Converts a quaternion into an axis-angle `(x, y, z, angle_radians)` vector.
pub fn quaternion_to_axis_angle(quaternion: ScnVector4) -> ScnVector4 {
    let angle = 2.0 * quaternion.w.acos();
    let sine_half = (1.0 - quaternion.w * quaternion.w).sqrt();
    if sine_half > LENGTH_EPSILON {
        ScnVector4 {
            x: quaternion.x / sine_half,
            y: quaternion.y / sine_half,
            z: quaternion.z / sine_half,
            w: angle,
        }
    } else {
        ScnVector4 {
            x: quaternion.x,
            y: quaternion.y,
            z: quaternion.z,
            w: angle,
        }
    }
}

/// Converts SceneKit Euler angles `(pitch_x, yaw_y, roll_z)` into a unit quaternion.
///
/// Apple turns around X first, then Y, then Z (`q_z * q_y * q_x`).
pub fn quaternion_from_euler(euler: ScnVector3) -> ScnVector4 {
    let (half_x, half_y, half_z) = (euler.x * 0.5, euler.y * 0.5, euler.z * 0.5);
    let (sin_x, cos_x) = half_x.sin_cos();
    let (sin_y, cos_y) = half_y.sin_cos();
    let (sin_z, cos_z) = half_z.sin_cos();
    quaternion_normalize(ScnVector4 {
        x: sin_x * cos_y * cos_z - cos_x * sin_y * sin_z,
        y: cos_x * sin_y * cos_z + sin_x * cos_y * sin_z,
        z: cos_x * cos_y * sin_z - sin_x * sin_y * cos_z,
        w: cos_x * cos_y * cos_z + sin_x * sin_y * sin_z,
    })
}

/// Extracts SceneKit Euler angles `(pitch_x, yaw_y, roll_z)` from a unit quaternion.
///
/// A quarter turn sideways, pitch and roll turn around the same axis, so all of it is given as pitch.
pub fn quaternion_to_euler(quaternion: ScnVector4) -> ScnVector3 {
    let ScnVector4 { x, y, z, w } = quaternion_normalize(quaternion);
    let sin_yaw = (2.0 * (w * y - x * z)).clamp(-1.0, 1.0);
    if sin_yaw.abs() >= GIMBAL_LOCK_SINE {
        return ScnVector3 {
            x: (-2.0 * (x * y - w * z)).atan2(1.0 - 2.0 * (x * x + z * z)),
            y: -sin_yaw.asin(),
            z: 0.0,
        };
    }
    ScnVector3 {
        x: (2.0 * (w * x + y * z)).atan2(1.0 - 2.0 * (x * x + y * y)),
        y: sin_yaw.asin(),
        z: (2.0 * (w * z + x * y)).atan2(1.0 - 2.0 * (y * y + z * z)),
    }
}

/// The turn that undoes a unit quaternion.
pub fn quaternion_inverse(quaternion: ScnVector4) -> ScnVector4 {
    ScnVector4 {
        x: -quaternion.x,
        y: -quaternion.y,
        z: -quaternion.z,
        w: quaternion.w,
    }
}

/// Turns a direction by a unit quaternion.
pub fn quaternion_rotate(quaternion: ScnVector4, vector: ScnVector3) -> ScnVector3 {
    super::math::matrix4_transform_direction(matrix4_from_quaternion(quaternion), vector)
}

/// Spherically interpolates between two unit quaternions along the shortest arc.
pub fn quaternion_slerp(start: ScnVector4, end: ScnVector4, fraction: f32) -> ScnVector4 {
    let first = quaternion_normalize(start);
    let mut second = quaternion_normalize(end);
    let mut dot = first.x * second.x + first.y * second.y + first.z * second.z + first.w * second.w;
    if dot < 0.0 {
        dot = -dot;
        second = ScnVector4 {
            x: -second.x,
            y: -second.y,
            z: -second.z,
            w: -second.w,
        };
    }
    if dot > SLERP_DOT_THRESHOLD {
        return quaternion_normalize(ScnVector4 {
            x: first.x + (second.x - first.x) * fraction,
            y: first.y + (second.y - first.y) * fraction,
            z: first.z + (second.z - first.z) * fraction,
            w: first.w + (second.w - first.w) * fraction,
        });
    }
    let theta = dot.clamp(-1.0, 1.0).acos();
    let sine = theta.sin();
    let scale_first = ((1.0 - fraction) * theta).sin() / sine;
    let scale_second = (fraction * theta).sin() / sine;
    quaternion_normalize(ScnVector4 {
        x: first.x * scale_first + second.x * scale_second,
        y: first.y * scale_first + second.y * scale_second,
        z: first.z * scale_first + second.z * scale_second,
        w: first.w * scale_first + second.w * scale_second,
    })
}

/// Converts a quaternion to a SceneKit 4x4 rotation matrix without forcing unit length.
pub fn matrix4_from_quaternion(quaternion: ScnVector4) -> ScnMatrix4 {
    let (xx, yy, zz) = (
        quaternion.x * quaternion.x,
        quaternion.y * quaternion.y,
        quaternion.z * quaternion.z,
    );
    let (xy, xz, yz) = (
        quaternion.x * quaternion.y,
        quaternion.x * quaternion.z,
        quaternion.y * quaternion.z,
    );
    let (wx, wy, wz) = (
        quaternion.w * quaternion.x,
        quaternion.w * quaternion.y,
        quaternion.w * quaternion.z,
    );
    ScnMatrix4 {
        values: [
            1.0 - 2.0 * (yy + zz),
            2.0 * (xy + wz),
            2.0 * (xz - wy),
            0.0,
            2.0 * (xy - wz),
            1.0 - 2.0 * (xx + zz),
            2.0 * (yz + wx),
            0.0,
            2.0 * (xz + wy),
            2.0 * (yz - wx),
            1.0 - 2.0 * (xx + yy),
            0.0,
            0.0,
            0.0,
            0.0,
            1.0,
        ],
    }
}

/// Extracts a unit quaternion from the orthonormalized upper-left 3x3 basis of `matrix`.
pub fn quaternion_from_matrix4(matrix: ScnMatrix4) -> ScnVector4 {
    let basis_x = vector3_normalize(ScnVector3 {
        x: matrix.values[0],
        y: matrix.values[1],
        z: matrix.values[2],
    });
    let basis_y = vector3_normalize(ScnVector3 {
        x: matrix.values[4],
        y: matrix.values[5],
        z: matrix.values[6],
    });
    let basis_z = vector3_normalize(ScnVector3 {
        x: matrix.values[8],
        y: matrix.values[9],
        z: matrix.values[10],
    });
    let (row0_col0, row0_col1, row0_col2) = (basis_x.x, basis_y.x, basis_z.x);
    let (row1_col0, row1_col1, row1_col2) = (basis_x.y, basis_y.y, basis_z.y);
    let (row2_col0, row2_col1, row2_col2) = (basis_x.z, basis_y.z, basis_z.z);
    let trace = row0_col0 + row1_col1 + row2_col2;
    if trace > 0.0 {
        let factor = (trace + 1.0).sqrt() * 2.0;
        ScnVector4 {
            x: (row2_col1 - row1_col2) / factor,
            y: (row0_col2 - row2_col0) / factor,
            z: (row1_col0 - row0_col1) / factor,
            w: 0.25 * factor,
        }
    } else if row0_col0 > row1_col1 && row0_col0 > row2_col2 {
        let factor = (1.0 + row0_col0 - row1_col1 - row2_col2).max(0.0).sqrt() * 2.0;
        ScnVector4 {
            x: 0.25 * factor,
            y: (row0_col1 + row1_col0) / factor,
            z: (row0_col2 + row2_col0) / factor,
            w: (row2_col1 - row1_col2) / factor,
        }
    } else if row1_col1 > row2_col2 {
        let factor = (1.0 + row1_col1 - row0_col0 - row2_col2).max(0.0).sqrt() * 2.0;
        ScnVector4 {
            x: (row0_col1 + row1_col0) / factor,
            y: 0.25 * factor,
            z: (row1_col2 + row2_col1) / factor,
            w: (row0_col2 - row2_col0) / factor,
        }
    } else {
        let factor = (1.0 + row2_col2 - row0_col0 - row1_col1).max(0.0).sqrt() * 2.0;
        ScnVector4 {
            x: (row0_col2 + row2_col0) / factor,
            y: (row1_col2 + row2_col1) / factor,
            z: 0.25 * factor,
            w: (row1_col0 - row0_col1) / factor,
        }
    }
}
