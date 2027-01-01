//! `UICoordinateSpace`: turns places in a view into places on the screen or in another view.
//!
//! Every `UIView` and the `UIScreen` are such a space; a view asked for its `coordinateSpace`
//! answers itself. The screen's own one, a window scene's too, uses screen points. Unity asks
//! the screen where a finger is this way.
//!
//! Used by `super`. Uses `super::hierarchy`, `crate::apple::screens::touch`, and
//! `crate::apple::graphics::geometry`.
//!
//! Main parts, in order: `register` and the four conversions.

use super::hierarchy::convert_point;
use super::state::convert_rect;
use crate::apple::graphics::geometry::{self, Point, Rect, Transform, IDENTITY};
use crate::apple::screens::touch;
use crate::apple::shared::object::methods;
use crate::apple_objects::runtime::{self, lock, Id, Sel};

/// Adds the conversions to `UIView` and `UIScreen`, and a view's own space.
pub(super) fn register() {
    methods(
        runtime::class_named("UIView"),
        &[("coordinateSpace", own_space as usize)],
    );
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

/// Compose's keyboard insets ask a view for this.
extern "C" fn own_space(this: Id, _: Sel) -> Id {
    this
}

extern "C" fn convert_point_to(this: Id, _: Sel, point: Point, other: Id) -> Point {
    convert_point(between(this, this, other), point)
}

extern "C" fn convert_point_from(this: Id, _: Sel, point: Point, other: Id) -> Point {
    convert_point(between(this, other, this), point)
}

extern "C" fn convert_rect_to(this: Id, _: Sel, rect: Rect, other: Id) -> Rect {
    convert_rect(between(this, this, other), rect)
}

extern "C" fn convert_rect_from(this: Id, _: Sel, rect: Rect, other: Id) -> Rect {
    convert_rect(between(this, other, this), rect)
}

fn between(receiver: Id, from: Id, to: Id) -> Transform {
    let other = if receiver == from { to } else { from };
    let (from_screen, to_target) = if is_detached_view(receiver) && !same_tree(receiver, other) {
        if receiver == from {
            (to_screen(from), IDENTITY)
        } else {
            (IDENTITY, to_screen(to))
        }
    } else {
        (to_screen(from), to_screen(to))
    };
    let back = geometry::invert(to_target).unwrap_or(IDENTITY);
    geometry::concat(from_screen, back)
}

fn is_view(space: Id) -> bool {
    space != 0 && {
        let class = lock().class_of(space);
        let view_class = runtime::class_named("UIView");
        lock().is_subclass(class, view_class)
    }
}

fn root_of(mut view: Id) -> Id {
    while view != 0 {
        let parent = super::view_state(view).superview;
        if parent == 0 {
            return view;
        }
        view = parent;
    }
    0
}

fn is_detached_view(space: Id) -> bool {
    if !is_view(space) {
        return false;
    }
    let root = root_of(space);
    let class = lock().class_of(root);
    let window_class = runtime::class_named("UIWindow");
    !lock().is_subclass(class, window_class)
}

fn same_tree(first: Id, second: Id) -> bool {
    is_view(first) && is_view(second) && root_of(first) == root_of(second)
}

/// How places in `space` become screen points; anything but a view uses those already.
fn to_screen(space: Id) -> Transform {
    if is_view(space) {
        touch::view_to_screen(space)
    } else {
        IDENTITY
    }
}
