//! Core Graphics and Core Animation geometry types, transforms, and C helpers.
//!
//! Used by `crate::apple::screens::views`, `crate::apple::graphics::{animation, bezier, drawing, layers,
//! pictures}`, `crate::apple::core_data::collections`, `crate::apple::media`, `crate::apple::services`,
//! and 32-bit guest bridges. Uses `crate::apple::core_data::{collections, string}`,
//! `crate::apple_objects::runtime`, and `crate::loader::symbols`.
//!
//! Main parts, in order: submodule declarations and re-exports, ABI geometry structs (`Point`, `Size`,
//! `Rect`), and `register` for shared zero constants and submodule C exports.

pub mod affine;
pub mod decompose;
pub mod rectangles;
mod small_calls;
pub mod text;
pub mod transform_3d;

use crate::loader::symbols::{leak, Registry};

pub use affine::{apply, concat, invert, tidy, Transform, IDENTITY};
pub use decompose::{decompose, recompose, Decomposed};
pub use rectangles::NULL_RECT;
pub use text::{numbers, pair_text, rect_text};
#[cfg(feature = "own_tests")]
pub use transform_3d::transform_3d_make_rotation;
pub use transform_3d::{concat_3d, Transform3D, IDENTITY_MATRIX as IDENTITY_3D};

/// A 2D point passed in floating-point registers (`CGPoint`).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Point {
    pub x: f64,
    pub y: f64,
}

/// A 2D size passed in floating-point registers (`CGSize`).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Size {
    pub width: f64,
    pub height: f64,
}

/// A 2D rectangle passed as origin and size (`CGRect`).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub origin: Point,
    pub size: Size,
}

impl Rect {
    /// Builds a rectangle from its origin `(x, y)` and dimensions `(width, height)`.
    pub fn new(x: f64, y: f64, width: f64, height: f64) -> Rect {
        Rect {
            origin: Point { x, y },
            size: Size { width, height },
        }
    }

    /// Returns an equivalent rectangle with non-negative width and height.
    pub fn standard(self) -> Rect {
        let mut rect = self;
        if rect.size.width < 0.0 {
            rect.origin.x += rect.size.width;
            rect.size.width = -rect.size.width;
        }
        if rect.size.height < 0.0 {
            rect.origin.y += rect.size.height;
            rect.size.height = -rect.size.height;
        }
        rect
    }
}

/// `UIEdgeInsets` layout padding around a view or button part.
#[repr(C)]
#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub struct Insets {
    pub top: f64,
    pub left: f64,
    pub bottom: f64,
    pub right: f64,
}

/// Registers Core Graphics and Core Animation geometry C functions and constants.
pub fn register(registry: &mut Registry) {
    affine::register(registry);
    transform_3d::register(registry);
    rectangles::register(registry);
    text::register(registry);
    small_calls::register(registry);
    registry.data("CGRectZero", leak(Rect::default()));
    registry.data("CGPointZero", leak(Point::default()));
    registry.data("CGSizeZero", leak(Size::default()));
    // UIEdgeInsets: top, left, bottom, right.
    registry.data("UIEdgeInsetsZero", leak([0.0f64; 4]));
    // UIOffset: horizontal, vertical.
    registry.data("UIOffsetZero", leak([0.0f64; 2]));
}
