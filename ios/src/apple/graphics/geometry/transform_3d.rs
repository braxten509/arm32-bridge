//! Core Animation 4x4 3D transforms (`CATransform3D`) and their C builders.
//!
//! Used by `super` re-exports, `super::decompose`, `graphics::{animation, layers, pictures}`, and
//! `super::register`. Uses `super::Transform` and `crate::loader::symbols`.
//!
//! Main parts, in order: `IDENTITY_MATRIX` constant, `Transform3D` struct, public Rust helpers
//! (`concat_3d`, `transform_3d_make_rotation`), `register`, and `CATransform3D*` C exports.

use super::decompose::invert_4x4;
use super::Transform;
use crate::loader::symbols::{leak, Registry};

/// Identity 4x4 transform (`CATransform3DIdentity`, re-exported as `IDENTITY_3D`).
pub const IDENTITY_MATRIX: Transform3D = Transform3D([
    1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0,
]);

/// Core Animation's 4x4 row-major transform (`m11`, `m12`, ..., `m44`).
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Transform3D(pub [f64; 16]);

/// Concatenates `first` then `second` as the row-vector product `first * second`.
pub fn concat_3d(first: Transform3D, second: Transform3D) -> Transform3D {
    let mut matrix = [0.0; 16];
    for row in 0..4 {
        for column in 0..4 {
            matrix[row * 4 + column] = (0..4)
                .map(|term| first.0[row * 4 + term] * second.0[term * 4 + column])
                .sum();
        }
    }
    Transform3D(matrix)
}

/// Builds a turn by `angle` radians about the axis `(x, y, z)`; a zero axis returns identity.
#[rustfmt::skip]
pub(crate) extern "C" fn transform_3d_make_rotation(angle: f64, x: f64, y: f64, z: f64) -> Transform3D {
    let length = (x * x + y * y + z * z).sqrt();
    if length == 0.0 || !length.is_finite() {
        return IDENTITY_MATRIX;
    }
    let (x, y, z) = (x / length, y / length, z / length);
    let (sine, cosine) = angle.sin_cos();
    let one_minus_cosine = 1.0 - cosine;
    Transform3D([
        one_minus_cosine * x * x + cosine, one_minus_cosine * x * y + sine * z, one_minus_cosine * x * z - sine * y, 0.0,
        one_minus_cosine * x * y - sine * z, one_minus_cosine * y * y + cosine, one_minus_cosine * y * z + sine * x, 0.0,
        one_minus_cosine * x * z + sine * y, one_minus_cosine * y * z - sine * x, one_minus_cosine * z * z + cosine, 0.0,
        0.0, 0.0, 0.0, 1.0,
    ])
}

/// Registers `CATransform3D*` C functions and `CATransform3DIdentity`.
pub(super) fn register(registry: &mut Registry) {
    registry.function("CATransform3DMakeScale", transform_3d_make_scale as usize);
    registry.function("CATransform3DMakeTranslation", transform_3d_make_translation as usize);
    registry.function("CATransform3DMakeRotation", transform_3d_make_rotation as usize);
    registry.function(
        "CATransform3DMakeAffineTransform",
        transform_3d_make_affine_transform as usize,
    );
    registry.function("CATransform3DRotate", transform_3d_rotate as usize);
    registry.function("CATransform3DScale", transform_3d_scale as usize);
    registry.function("CATransform3DTranslate", transform_3d_translate as usize);
    registry.function("CATransform3DConcat", transform_3d_concat as usize);
    registry.function("CATransform3DInvert", transform_3d_invert as usize);
    registry.function("CATransform3DIsIdentity", transform_3d_is_identity as usize);
    registry.function(
        "CATransform3DGetAffineTransform",
        transform_3d_get_affine_transform as usize,
    );
    registry.data("CATransform3DIdentity", leak(IDENTITY_MATRIX));
}

extern "C" fn transform_3d_make_scale(scale_x: f64, scale_y: f64, scale_z: f64) -> Transform3D {
    let mut matrix = IDENTITY_MATRIX;
    (matrix.0[0], matrix.0[5], matrix.0[10]) = (scale_x, scale_y, scale_z);
    matrix
}

extern "C" fn transform_3d_make_translation(translate_x: f64, translate_y: f64, translate_z: f64) -> Transform3D {
    let mut matrix = IDENTITY_MATRIX;
    (matrix.0[12], matrix.0[13], matrix.0[14]) = (translate_x, translate_y, translate_z);
    matrix
}

// Each step comes before `transform` (in the layer's own space), matching Core Animation.
extern "C" fn transform_3d_rotate(transform: Transform3D, angle: f64, x: f64, y: f64, z: f64) -> Transform3D {
    concat_3d(transform_3d_make_rotation(angle, x, y, z), transform)
}

extern "C" fn transform_3d_scale(transform: Transform3D, scale_x: f64, scale_y: f64, scale_z: f64) -> Transform3D {
    concat_3d(transform_3d_make_scale(scale_x, scale_y, scale_z), transform)
}

extern "C" fn transform_3d_translate(
    transform: Transform3D,
    translate_x: f64,
    translate_y: f64,
    translate_z: f64,
) -> Transform3D {
    concat_3d(
        transform_3d_make_translation(translate_x, translate_y, translate_z),
        transform,
    )
}

extern "C" fn transform_3d_concat(first: Transform3D, second: Transform3D) -> Transform3D {
    concat_3d(first, second)
}

/// The way back; a matrix that has none is given back as it is.
extern "C" fn transform_3d_invert(transform: Transform3D) -> Transform3D {
    invert_4x4(&transform.0).map_or(transform, Transform3D)
}

extern "C" fn transform_3d_is_identity(transform: Transform3D) -> bool {
    transform == IDENTITY_MATRIX
}

/// The flat part of `matrix` (undefined on iOS too when the matrix is not an affine one).
extern "C" fn transform_3d_get_affine_transform(matrix: Transform3D) -> Transform {
    Transform {
        a: matrix.0[0],
        b: matrix.0[1],
        c: matrix.0[4],
        d: matrix.0[5],
        tx: matrix.0[12],
        ty: matrix.0[13],
    }
}

extern "C" fn transform_3d_make_affine_transform(transform: Transform) -> Transform3D {
    let mut matrix = IDENTITY_MATRIX;
    (
        matrix.0[0],
        matrix.0[1],
        matrix.0[4],
        matrix.0[5],
        matrix.0[12],
        matrix.0[13],
    ) = (
        transform.a,
        transform.b,
        transform.c,
        transform.d,
        transform.tx,
        transform.ty,
    );
    matrix
}
