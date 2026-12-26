//! `UICoordinateSpace`: turns places in a view into places on the screen or in another view.
//!
//! Every `UIView` and the `UIScreen` are such a space. The screen's own one, a window scene's
//! too, uses screen points. Unity asks the screen where a finger is this way.
//!
//! Used by `super`. Uses `super::hierarchy`, `crate::apple::screens::touch`, and
//! `crate::apple::graphics::geometry`.
//!
//! Main parts, in order: `register` and the four conversions.

use super::hierarchy::{convert_point, convert_rect};
use crate::apple::graphics::geometry::{self, Point, Rect, Transform, IDENTITY};
use crate::apple::screens::touch;
use crate::apple::shared::object::methods;
use crate::apple_objects::runtime::{self, lock, Id, Sel};

/// Adds the conversions to `UIView` and `UIScreen`.
pub(super) fn register() {
    for class in ["UIView", "UIScreen"] {
        methods(
            runtime::class_named(class),
            &[
                ("convertPoint:toCoordinateSpace:", convert_point_to as usize),
                ("convertPoint:fromCoordinateSpace:", convert_point_from as usize),
                ("convertRect:toCoordinateSpace:", convert_rect_to as usize),
                ("convertRect:fromCoordinateSpace:", convert_rect_from as usize),
            ],
        );
    }
}

extern "C" fn convert_point_to(this: Id, _: Sel, point: Point, other: Id) -> Point {
    convert_point(between(this, other), point)
}

extern "C" fn convert_point_from(this: Id, _: Sel, point: Point, other: Id) -> Point {
    convert_point(between(other, this), point)
}

extern "C" fn convert_rect_to(this: Id, _: Sel, rect: Rect, other: Id) -> Rect {
    convert_rect(between(this, other), rect)
}

extern "C" fn convert_rect_from(this: Id, _: Sel, rect: Rect, other: Id) -> Rect {
    convert_rect(between(other, this), rect)
}

fn between(from: Id, to: Id) -> Transform {
    let back = geometry::invert(to_screen(to)).unwrap_or(IDENTITY);
    geometry::concat(to_screen(from), back)
}

/// How places in `space` become screen points; anything but a view uses those already.
fn to_screen(space: Id) -> Transform {
    let is_view = space != 0 && {
        let class = lock().class_of(space);
        let view_class = runtime::class_named("UIView");
        lock().is_subclass(class, view_class)
    };
    if is_view {
        touch::view_to_screen(space)
    } else {
        IDENTITY
    }
}
