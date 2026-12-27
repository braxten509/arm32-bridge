//! 2D affine transforms (`CGAffineTransform`) and Core Graphics transform C functions.
//!
//! Used by `super` re-exports, `graphics::{drawing, layers, bezier}`, `fw::{uikit, touch, gestures}`,
//! and `super::register`. Uses `super::{rectangles, Point, Rect, Size}` and `crate::loader::symbols`.
//!
//! Main parts, in order: `IDENTITY` and tidy threshold constants, `Transform` struct, public Rust
//! math helpers (`apply`, `invert`, `tidy`, `concat`), `register`, and `CGAffineTransform*` C exports.

use super::rectangles::is_null;
use super::{Point, Rect, Size};
use crate::loader::symbols::{leak, Registry};

/// Identity 2D affine transform (`CGAffineTransformIdentity`).
pub const IDENTITY: Transform = Transform {
    a: 1.0,
    b: 0.0,
    c: 0.0,
    d: 1.0,
    tx: 0.0,
    ty: 0.0,
};

const TIDY_EPSILON: f64 = 1e-12;

/// Core Graphics 2D affine transform matrix (`CGAffineTransform`).
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Transform {
    pub a: f64,
    pub b: f64,
    pub c: f64,
    pub d: f64,
    pub tx: f64,
    pub ty: f64,
}

impl Default for Transform {
    /// Leaves everything where it is.
    fn default() -> Self {
        IDENTITY
    }
}

/// Moves the point `(x, y)` by `transform`.
pub fn apply(transform: Transform, x: f64, y: f64) -> (f64, f64) {
    (
        transform.a * x + transform.c * y + transform.tx,
        transform.b * x + transform.d * y + transform.ty,
    )
}

/// Returns the transform that undoes `transform`, or `None` when `transform` flattens the plane.
pub fn invert(transform: Transform) -> Option<Transform> {
    let determinant = transform.a * transform.d - transform.b * transform.c;
    if determinant == 0.0 || !determinant.is_finite() {
        return None;
    }
    Some(Transform {
        a: transform.d / determinant,
        b: -transform.b / determinant,
        c: -transform.c / determinant,
        d: transform.a / determinant,
        tx: (transform.c * transform.ty - transform.d * transform.tx) / determinant,
        ty: (transform.b * transform.tx - transform.a * transform.ty) / determinant,
    })
}

/// Returns `transform` with rounding leftovers zeroed so straight and quarter-turned drawing stays fast.
///
/// Any linear component smaller than `1e-12` of the largest component (such as `sin(pi)` from a turn)
/// becomes `0.0`, while genuine extreme scales stay untouched if zeroing would make the matrix singular.
pub fn tidy(transform: Transform) -> Transform {
    let largest = transform
        .a
        .abs()
        .max(transform.b.abs())
        .max(transform.c.abs())
        .max(transform.d.abs());
    let clean = |value: f64| {
        if value.abs() <= largest * TIDY_EPSILON {
            0.0
        } else {
            value
        }
    };
    let tidied = Transform {
        a: clean(transform.a),
        b: clean(transform.b),
        c: clean(transform.c),
        d: clean(transform.d),
        ..transform
    };
    // A real but extreme squash (a scale of 1e-13 on one side) stays as it
    // is: tidying must never leave a transform that can't be undone.
    if tidied.a * tidied.d - tidied.b * tidied.c == 0.0 && transform.a * transform.d - transform.b * transform.c != 0.0
    {
        return transform;
    }
    tidied
}

/// Concatenates `first` followed by `second`.
pub fn concat(first: Transform, second: Transform) -> Transform {
    Transform {
        a: first.a * second.a + first.b * second.c,
        b: first.a * second.b + first.b * second.d,
        c: first.c * second.a + first.d * second.c,
        d: first.c * second.b + first.d * second.d,
        tx: first.tx * second.a + first.ty * second.c + second.tx,
        ty: first.tx * second.b + first.ty * second.d + second.ty,
    }
}

/// Registers `CGAffineTransform*`, `CG*ApplyAffineTransform`, and `CGAffineTransformIdentity`.
pub(super) fn register(registry: &mut Registry) {
    registry.function("CGRectApplyAffineTransform", rect_apply_affine_transform as usize);
    registry.function("CGPointApplyAffineTransform", point_apply_affine_transform as usize);
    registry.function("CGSizeApplyAffineTransform", size_apply_affine_transform as usize);
    registry.function("CGAffineTransformMake", transform_make as usize);
    registry.function("CGAffineTransformEqualToTransform", transform_equal as usize);
    registry.function("CGAffineTransformMakeRotation", transform_make_rotation as usize);
    registry.function("CGAffineTransformMakeScale", transform_make_scale as usize);
    registry.function("CGAffineTransformMakeTranslation", transform_make_translation as usize);
    registry.function("CGAffineTransformRotate", transform_rotate as usize);
    registry.function("CGAffineTransformScale", transform_scale as usize);
    registry.function("CGAffineTransformTranslate", transform_translate as usize);
    registry.function("CGAffineTransformConcat", transform_concat as usize);
    registry.function("CGAffineTransformIsIdentity", transform_is_identity as usize);
    registry.function("CGAffineTransformInvert", transform_invert as usize);
    registry.data("CGAffineTransformIdentity", leak(IDENTITY));
}

extern "C" fn transform_make(
    scale_x: f64,
    skew_y: f64,
    skew_x: f64,
    scale_y: f64,
    translate_x: f64,
    translate_y: f64,
) -> Transform {
    Transform {
        a: scale_x,
        b: skew_y,
        c: skew_x,
        d: scale_y,
        tx: translate_x,
        ty: translate_y,
    }
}

extern "C" fn transform_equal(first: Transform, second: Transform) -> bool {
    first == second
}

extern "C" fn transform_make_rotation(angle: f64) -> Transform {
    let (sine, cosine) = angle.sin_cos();
    Transform {
        a: cosine,
        b: sine,
        c: -sine,
        d: cosine,
        tx: 0.0,
        ty: 0.0,
    }
}

extern "C" fn transform_make_scale(scale_x: f64, scale_y: f64) -> Transform {
    Transform {
        a: scale_x,
        b: 0.0,
        c: 0.0,
        d: scale_y,
        tx: 0.0,
        ty: 0.0,
    }
}

extern "C" fn transform_make_translation(translate_x: f64, translate_y: f64) -> Transform {
    Transform {
        a: 1.0,
        b: 0.0,
        c: 0.0,
        d: 1.0,
        tx: translate_x,
        ty: translate_y,
    }
}

extern "C" fn transform_rotate(transform: Transform, angle: f64) -> Transform {
    concat(transform_make_rotation(angle), transform)
}

extern "C" fn transform_scale(transform: Transform, scale_x: f64, scale_y: f64) -> Transform {
    concat(transform_make_scale(scale_x, scale_y), transform)
}

extern "C" fn transform_translate(transform: Transform, translate_x: f64, translate_y: f64) -> Transform {
    concat(transform_make_translation(translate_x, translate_y), transform)
}

extern "C" fn transform_concat(first: Transform, second: Transform) -> Transform {
    concat(first, second)
}

extern "C" fn transform_is_identity(transform: Transform) -> bool {
    transform == IDENTITY
}

/// Apple hands a transform that can't be undone back unchanged.
extern "C" fn transform_invert(transform: Transform) -> Transform {
    invert(transform).unwrap_or(transform)
}

/// The smallest rectangle holding the transformed rectangle (a null one stays null).
extern "C" fn rect_apply_affine_transform(rect: Rect, transform: Transform) -> Rect {
    if is_null(rect) {
        return rect;
    }
    let standard = rect.standard();
    let corners = [(0.0, 0.0), (1.0, 0.0), (0.0, 1.0), (1.0, 1.0)].map(|(factor_x, factor_y)| {
        apply(
            transform,
            standard.origin.x + factor_x * standard.size.width,
            standard.origin.y + factor_y * standard.size.height,
        )
    });
    let (min_x, max_x) = corners
        .iter()
        .fold((f64::INFINITY, f64::NEG_INFINITY), |(low, high), corner| {
            (low.min(corner.0), high.max(corner.0))
        });
    let (min_y, max_y) = corners
        .iter()
        .fold((f64::INFINITY, f64::NEG_INFINITY), |(low, high), corner| {
            (low.min(corner.1), high.max(corner.1))
        });
    Rect::new(min_x, min_y, max_x - min_x, max_y - min_y)
}

extern "C" fn point_apply_affine_transform(point: Point, transform: Transform) -> Point {
    let (x, y) = apply(transform, point.x, point.y);
    Point { x, y }
}

extern "C" fn size_apply_affine_transform(size: Size, transform: Transform) -> Size {
    Size {
        width: transform.a * size.width + transform.c * size.height,
        height: transform.b * size.width + transform.d * size.height,
    }
}
