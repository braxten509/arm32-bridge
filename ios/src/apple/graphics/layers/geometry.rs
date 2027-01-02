//! Layer bounds, position, frame, anchor point, 2D/3D transforms, and coordinate conversion.
//!
//! Used by `super::register`, `super` re-exports, `super::hierarchy`, `crate::apple::screens::views`,
//! `crate::apple::screens::touch`, `graphics::animation`, and `graphics::pictures`. Uses `super::{actions,
//! hierarchy, state}`, `super::super::geometry`, `crate::apple::shared::object`,
//! `crate::apple_objects::runtime`, and `crate::fw::{touch, uikit}`.
//!
//! Main parts, in order: numeric and traversal constants, public geometry accessors and transform
//! helpers, crate-internal box helpers, `register`, private frame/conversion helpers, and Objective-C
//! geometry methods.

use super::super::geometry::{apply, concat, invert, Point, Rect, Size, Transform, Transform3D, IDENTITY, IDENTITY_3D};
use super::actions::{begin_change, end_change};
use super::hierarchy::parent_of;
use super::state::{anchor, read, sublayer_transform, view_of, with, z_position, LayerState};
use crate::apple::screens::touch::view_step;
use crate::apple::screens::views::{convert_rect, send_rect, view_frame, view_state, view_state_mut};
use crate::apple::shared::object::{did_change, kvo_active, kvo_observes_key, methods, tells_itself, will_change};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

const DETERMINANT_EPSILON: f64 = 1e-12;
const MAX_LAYER_DEPTH: usize = 256;

/// Returns the layer's bounds rectangle (delegating to the backing `UIView` when present).
pub fn bounds(layer: Id) -> Rect {
    match view_of(layer) {
        0 => read(layer, |state| state.bounds),
        view => {
            let state = view_state(view);
            Rect {
                origin: state.bounds_origin,
                size: state.frame.size,
            }
        }
    }
}

/// Returns the layer's position in its superlayer's coordinate space.
pub fn position(layer: Id) -> Point {
    match view_of(layer) {
        0 => read(layer, |state| state.position),
        view => {
            let (view_rect, anchor_point) = (view_state(view).frame, anchor(layer));
            Point {
                x: view_rect.origin.x + view_rect.size.width * anchor_point.x,
                y: view_rect.origin.y + view_rect.size.height * anchor_point.y,
            }
        }
    }
}

/// Returns the layer's frame rectangle (computed from bounds, anchor, transform, and position).
pub fn frame(layer: Id) -> Rect {
    match view_of(layer) {
        0 => read(layer, own_frame),
        view => view_state(view).frame,
    }
}

/// Returns the layer's full 3D transform.
///
/// A view's layer retains its full 3D transform (including perspective) while its backing view holds
/// the 2D affine projection; setting a new transform on the view replaces the 3D matrix.
pub fn transform(layer: Id) -> Transform3D {
    match view_of(layer) {
        0 => read(layer, |state| state.transform),
        view => {
            let (full, flat) = (read(layer, |state| state.transform), view_state(view).transform);
            if affine_of(full) == flat {
                full
            } else {
                affine_to_3d(flat)
            }
        }
    }
}

/// Runs `change` while notifying any KVO watchers of `keys` on `layer`, holding no lock during callbacks.
///
/// Unwatched layers skip straight to `change`. Only keys with an active observer on `layer` are announced,
/// with `will_change` before and `did_change` in reverse order after `change`.
pub fn notify_change<R>(layer: Id, keys: &[&str], change: impl FnOnce() -> R) -> R {
    if layer == 0 || !kvo_active() {
        return change();
    }
    let mut watched: [&str; 4] = [""; 4];
    let mut count = 0;
    for &key in keys {
        if count < watched.len() && kvo_observes_key(layer, key) {
            watched[count] = key;
            count += 1;
        }
    }
    if count == 0 {
        return change();
    }
    for &key in &watched[..count] {
        will_change(layer, key);
    }
    let result = change();
    for &key in watched[..count].iter().rev() {
        did_change(layer, key);
    }
    result
}

/// Replaces a view's layer transform when the view's own 2D transform changes.
pub fn view_transform_set(view: Id, transform: Transform) {
    if let layer @ 1.. = view_state(view).layer {
        with(layer, |state| state.transform = affine_to_3d(transform));
    }
}

/// Promotes a 2D affine transform into a 4x4 Core Animation 3D transform.
pub fn affine_to_3d(transform: Transform) -> Transform3D {
    let mut matrix = IDENTITY_3D;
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

/// Extracts the 2D affine components from a 4x4 Core Animation 3D transform.
pub fn affine_of(matrix: Transform3D) -> Transform {
    Transform {
        a: matrix.0[0],
        b: matrix.0[1],
        c: matrix.0[4],
        d: matrix.0[5],
        tx: matrix.0[12],
        ty: matrix.0[13],
    }
}

/// Returns the 2D transform from `layer`'s local space into its superlayer's space.
pub fn to_parent(layer: Id) -> Transform {
    if let view @ 1.. = view_of(layer) {
        return view_step(view);
    }
    read(layer, |state| {
        let (anchor_x, anchor_y) = (
            state.bounds.size.width * state.anchor.x,
            state.bounds.size.height * state.anchor.y,
        );
        let to_anchor = Transform {
            tx: -(state.bounds.origin.x + anchor_x),
            ty: -(state.bounds.origin.y + anchor_y),
            ..IDENTITY
        };
        let translate_parent = Transform {
            tx: state.position.x,
            ty: state.position.y,
            ..IDENTITY
        };
        concat(concat(to_anchor, affine_of(state.transform)), translate_parent)
    })
}

/// Returns the 2D transform from `layer`'s local space to its root layer's space.
pub fn to_root(layer: Id) -> Transform {
    let mut combined = IDENTITY;
    let mut current = layer;
    for _ in 0..MAX_LAYER_DEPTH {
        let parent = parent_of(current);
        if current == 0 || parent == 0 {
            break;
        }
        combined = concat(combined, to_parent(current));
        current = parent;
    }
    combined
}

/// Computes the bounding box of a `size` rectangle anchored at `(0, 0)` after applying `transform`.
pub fn transformed_box(size: Size, anchor_point: Point, transform: Transform) -> Rect {
    let (left, top) = (-size.width * anchor_point.x, -size.height * anchor_point.y);
    let corners = [
        (left, top),
        (left + size.width, top),
        (left, top + size.height),
        (left + size.width, top + size.height),
    ];
    let points = corners.map(|(x, y)| {
        (
            transform.a * x + transform.c * y + transform.tx,
            transform.b * x + transform.d * y + transform.ty,
        )
    });
    let (min_x, max_x) = points
        .iter()
        .fold((f64::INFINITY, f64::NEG_INFINITY), |(low, high), point| {
            (low.min(point.0), high.max(point.0))
        });
    let (min_y, max_y) = points
        .iter()
        .fold((f64::INFINITY, f64::NEG_INFINITY), |(low, high), point| {
            (low.min(point.1), high.max(point.1))
        });
    Rect::new(min_x, min_y, max_x - min_x, max_y - min_y)
}

/// Computes the bounds size and anchor position that fit `rect` under `transform` for `-setFrame:`.
///
/// Keeps `size` unchanged when `transform` flattens the box or produces negative dimensions.
pub fn place_in_frame(size: Size, anchor_point: Point, transform: Transform, rect: Rect) -> (Size, Point) {
    let (abs_xx, abs_xy, abs_yx, abs_yy) = (
        transform.a.abs(),
        transform.b.abs(),
        transform.c.abs(),
        transform.d.abs(),
    );
    // width' = |a| w + |c| h, height' = |b| w + |d| h.
    let determinant = abs_xx * abs_yy - abs_xy * abs_yx;
    let mut bounds_size = size;
    if determinant.abs() > DETERMINANT_EPSILON {
        let width = (abs_yy * rect.size.width - abs_yx * rect.size.height) / determinant;
        let height = (abs_xx * rect.size.height - abs_xy * rect.size.width) / determinant;
        if width >= 0.0 && height >= 0.0 {
            bounds_size = Size { width, height };
        }
    }
    let offset = transformed_box(bounds_size, anchor_point, transform);
    (
        bounds_size,
        Point {
            x: rect.origin.x - offset.origin.x,
            y: rect.origin.y - offset.origin.y,
        },
    )
}

/// Registers `CALayer` geometry, transform, and coordinate-conversion Objective-C methods.
pub(super) fn register(layer: Class) {
    tells_itself(layer, &["bounds", "position", "frame"]);
    methods(
        layer,
        &[
            ("bounds", layer_bounds as usize),
            ("setBounds:", layer_set_bounds as usize),
            ("position", layer_position as usize),
            ("setPosition:", layer_set_position as usize),
            ("frame", layer_frame as usize),
            ("setFrame:", layer_set_frame as usize),
            ("anchorPoint", layer_anchor as usize),
            ("setAnchorPoint:", layer_set_anchor as usize),
            ("zPosition", layer_z as usize),
            ("setZPosition:", layer_set_z as usize),
            ("transform", layer_transform as usize),
            ("setTransform:", layer_set_transform as usize),
            ("sublayerTransform", layer_sublayer_transform as usize),
            ("setSublayerTransform:", layer_set_sublayer_transform as usize),
            ("affineTransform", layer_affine_transform as usize),
            ("setAffineTransform:", layer_set_affine_transform as usize),
            ("visibleRect", layer_visible_rect as usize),
            ("convertPoint:fromLayer:", layer_convert_point_from as usize),
            ("convertPoint:toLayer:", layer_convert_point_to as usize),
            ("convertRect:fromLayer:", layer_convert_rect_from as usize),
            ("convertRect:toLayer:", layer_convert_rect_to as usize),
        ],
    );
}

/// Computes the frame of a standalone layer from its bounds, anchor, transform, and position.
fn own_frame(state: &LayerState) -> Rect {
    let offset = transformed_box(state.bounds.size, state.anchor, affine_of(state.transform));
    Rect {
        origin: Point {
            x: state.position.x + offset.origin.x,
            y: state.position.y + offset.origin.y,
        },
        size: offset.size,
    }
}

/// Converts coordinates from `from`'s space to `to`'s space through their root (`0` means root space).
fn conversion(from: Id, to: Id) -> Transform {
    let root = |layer: Id| if layer == 0 { IDENTITY } else { to_root(layer) };
    concat(root(from), invert(root(to)).unwrap_or(IDENTITY))
}

extern "C" fn layer_bounds(this: Id, _: Sel) -> Rect {
    bounds(this)
}

pub(super) extern "C" fn layer_set_bounds(this: Id, _: Sel, rect: Rect) {
    match view_of(this) {
        0 => {
            let keys: &[&str] = if bounds(this).size != rect.size {
                &["bounds", "frame"]
            } else {
                &["bounds"]
            };
            let action = begin_change(this, "bounds");
            notify_change(this, keys, || with(this, |state| state.bounds = rect));
            end_change(this, "bounds", action);
        }
        view => send_rect(view, "setBounds:", rect),
    }
}

extern "C" fn layer_position(this: Id, _: Sel) -> Point {
    position(this)
}

pub(super) extern "C" fn layer_set_position(this: Id, _: Sel, point: Point) {
    match view_of(this) {
        0 => {
            let action = begin_change(this, "position");
            notify_change(this, &["position", "frame"], || {
                with(this, |state| state.position = point);
            });
            end_change(this, "position", action);
        }
        view => {
            let selector = runtime::sel("setCenter:");
            if let Some(implementation) = runtime::imp_for(view, selector) {
                let method: extern "C" fn(Id, Sel, Point) = unsafe { std::mem::transmute(implementation) };
                method(view, selector, point);
            }
        }
    }
}

extern "C" fn layer_frame(this: Id, _: Sel) -> Rect {
    match view_of(this) {
        0 => frame(this),
        view => view_frame(view, 0),
    }
}

pub(super) extern "C" fn layer_set_frame(this: Id, _: Sel, rect: Rect) {
    match view_of(this) {
        0 => {
            let (old_size, old_position, anchor_point, affine) = read(this, |state| {
                (
                    state.bounds.size,
                    state.position,
                    state.anchor,
                    affine_of(state.transform),
                )
            });
            let (new_size, new_position) = place_in_frame(old_size, anchor_point, affine, rect);
            let keys: &[&str] = match (new_size != old_size, new_position != old_position) {
                (true, true) => &["bounds", "position", "frame"],
                (true, false) => &["bounds", "frame"],
                (false, true) => &["position", "frame"],
                (false, false) => &["frame"],
            };
            // A new frame is a new position and bounds: each runs its action.
            let (moved, sized) = (begin_change(this, "position"), begin_change(this, "bounds"));
            notify_change(this, keys, || {
                with(this, |state| {
                    (state.bounds.size, state.position) = (new_size, new_position)
                });
            });
            end_change(this, "position", moved);
            end_change(this, "bounds", sized);
        }
        view => send_rect(view, "setFrame:", rect),
    }
}

extern "C" fn layer_anchor(this: Id, _: Sel) -> Point {
    anchor(this)
}

/// Keeps the layer's position fixed when `anchorPoint` changes, shifting a view's frame to match UIKit.
pub(super) extern "C" fn layer_set_anchor(this: Id, _: Sel, point: Point) {
    let view = view_of(this);
    let kept = if view != 0 { Some(position(this)) } else { None };
    notify_change(this, &["frame"], || {
        with(this, |state| state.anchor = point);
        if let Some(at) = kept {
            let state = view_state_mut(view);
            let size = state.frame.size;
            state.frame.origin = Point {
                x: at.x - size.width * point.x,
                y: at.y - size.height * point.y,
            };
        }
    });
}

extern "C" fn layer_z(this: Id, _: Sel) -> f64 {
    z_position(this)
}

extern "C" fn layer_set_z(this: Id, _: Sel, z: f64) {
    with(this, |state| state.z = z);
}

extern "C" fn layer_transform(this: Id, _: Sel) -> Transform3D {
    transform(this)
}

/// Stores the full 3D transform on the layer and synchronizes its 2D affine part to a backing view.
extern "C" fn layer_set_transform(this: Id, _: Sel, transform: Transform3D) {
    let action = begin_change(this, "transform");
    with(this, |state| state.transform = transform);
    if let view @ 1.. = view_of(this) {
        view_state_mut(view).transform = affine_of(transform);
    }
    end_change(this, "transform", action);
}

extern "C" fn layer_sublayer_transform(this: Id, _: Sel) -> Transform3D {
    sublayer_transform(this)
}

extern "C" fn layer_set_sublayer_transform(this: Id, _: Sel, transform: Transform3D) {
    with(this, |state| state.sublayer_transform = transform);
}

extern "C" fn layer_affine_transform(this: Id, _: Sel) -> Transform {
    affine_of(transform(this))
}

pub(super) extern "C" fn layer_set_affine_transform(this: Id, selector: Sel, transform: Transform) {
    layer_set_transform(this, selector, affine_to_3d(transform));
}

/// Returns the layer's bounds (scrolling layers like `CAScrollLayer` are not modelled here).
extern "C" fn layer_visible_rect(this: Id, _: Sel) -> Rect {
    bounds(this)
}

pub(super) extern "C" fn layer_convert_point_from(this: Id, _: Sel, point: Point, other: Id) -> Point {
    let (x, y) = apply(conversion(other, this), point.x, point.y);
    Point { x, y }
}

pub(super) extern "C" fn layer_convert_point_to(this: Id, _: Sel, point: Point, other: Id) -> Point {
    let (x, y) = apply(conversion(this, other), point.x, point.y);
    Point { x, y }
}

pub(super) extern "C" fn layer_convert_rect_from(this: Id, _: Sel, rect: Rect, other: Id) -> Rect {
    convert_rect(conversion(other, this), rect)
}

pub(super) extern "C" fn layer_convert_rect_to(this: Id, _: Sel, rect: Rect, other: Id) -> Rect {
    convert_rect(conversion(this, other), rect)
}
