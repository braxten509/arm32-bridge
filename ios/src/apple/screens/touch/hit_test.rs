//! `UIView` hit-testing (`hitTest:withEvent:` and `pointInside:withEvent:`) and visibility rules.
//!
//! Used by sibling `delivery`, `test_taps`, `hit_test_tests`, and `screens::{controls, views}`.
//! Uses `super::geometry`, `screens::views`, `core_data::exception`, `graphics::geometry`,
//! `shared::properties`, and `apple_objects::{forward, runtime}`.
//!
//! Main parts, in order: threshold constants, crate-internal and module-internal hit-testing entry
//! points, and private forwarding/alpha/OpenGL layer helpers.

use super::super::views::view_state;
use super::geometry::view_step;
use crate::apple::core_data::exception;
use crate::apple::graphics::geometry::{apply, invert, Point, IDENTITY};
use crate::apple::shared::properties::property_get;
use crate::apple_objects::forward;
use crate::apple_objects::runtime::{self, lock, Class, Id, Sel};

/// Views fainter than this take no touches. Alpha is kept as a small float, so 0.01 itself is just under it.
const MIN_TOUCHABLE_ALPHA: f64 = 0.01;
const MAX_GL_SEARCH_DEPTH: usize = 64;

/// Implements `-[UIView hitTest:withEvent:]` for `point` in `view`'s own coordinates.
///
/// Returns `0` when interaction is off, the view is hidden, its alpha is below `0.01` (unless it
/// hosts a `CAEAGLLayer`), or `pointInside:withEvent:` says no. Otherwise checks front-to-back
/// subviews and skips undrawn placeholder views (`notDrawn`).
pub(crate) fn view_hit_test(view: Id, point: Point, event: Id) -> Id {
    let asks = |name: &str| runtime::send(view, name, &[]) & 0xFF != 0;
    // OpenGL layers render regardless of view alpha, so a transparent GL host still takes touches.
    let invisible = f64::from(view_alpha_message(view) as f32) < MIN_TOUCHABLE_ALPHA && !holds_gl_picture(view);
    if !asks("isUserInteractionEnabled") || asks("isHidden") || invisible {
        return 0;
    }
    let state = view_state(view);
    // A game's window takes every touch on the screen, however it is turned.
    let is_window = state.superview == 0 && runtime::is_kind_of(view, runtime::class_named("UIWindow"));
    if !is_window && send_point_query(view, "pointInside:withEvent:", point, event) & 0xFF == 0 {
        return 0;
    }
    for child in state.subviews.clone().into_iter().rev() {
        let back = invert(view_step(child)).unwrap_or(IDENTITY);
        let (x, y) = apply(back, point.x, point.y);
        let found = send_point_query(child, "hitTest:withEvent:", Point { x, y }, event);
        if found != 0 {
            return found;
        }
    }
    if property_get(view, "notDrawn").is_some() {
        0
    } else {
        view
    }
}

/// Implements `-[UIView pointInside:withEvent:]`: reports whether `point` lies in `view`'s bounds.
pub(crate) fn view_point_inside(view: Id, point: Point) -> bool {
    let state = view_state(view);
    let (origin, size) = (state.bounds_origin, state.frame.size);
    point.x >= origin.x && point.y >= origin.y && point.x < origin.x + size.width && point.y < origin.y + size.height
}

/// Finds the view in `window` hit by `point`, falling back to `window` when hit-testing returns `0`.
pub(crate) fn hit_test(window: Id, point: Point) -> Id {
    hit_test_with(window, point, 0)
}

/// Hit-tests `window` at `point` while passing the live `UIEvent`, falling back to `window`.
pub(super) fn hit_test_with(window: Id, point: Point, event: Id) -> Id {
    match send_point_query(window, "hitTest:withEvent:", point, event) {
        0 => window,
        found => found,
    }
}

/// Sends `-hitTest:withEvent:` or `-pointInside:withEvent:` with exception and forwarding checks.
fn send_point_query(view: Id, name: &str, point: Point, event: Id) -> usize {
    match method_for(view, name) {
        Some((receiver, selector, implementation)) => {
            let method: extern "C" fn(Id, Sel, Point, Id) -> usize = unsafe { std::mem::transmute(implementation) };
            method(receiver, selector, point, event)
        }
        None => 0,
    }
}

/// Resolves `(receiver, selector, imp)` with forwarding, returning `None` if an exception is pending.
fn method_for(view: Id, name: &str) -> Option<(Id, Sel, usize)> {
    if view == 0 || exception::pending() {
        return None;
    }
    let selector = runtime::sel(name);
    let mut receiver = view;
    let implementation = runtime::imp_for(view, selector).or_else(|| {
        let isa = lock().class_of(view);
        forward::after_miss(&mut receiver, isa, selector, 0)
    })?;
    Some((receiver, selector, implementation))
}

/// Queries `-alpha` through message dispatch, returning `0.0` during pending exceptions.
fn view_alpha_message(view: Id) -> f64 {
    if exception::pending() {
        return 0.0;
    }
    match method_for(view, "alpha") {
        Some((receiver, selector, implementation)) => {
            let method: extern "C" fn(Id, Sel) -> f64 = unsafe { std::mem::transmute(implementation) };
            method(receiver, selector)
        }
        None => 1.0,
    }
}

/// Reports whether `view` or any descendant is backed by a `CAEAGLLayer` or `CAMetalLayer`.
fn holds_gl_picture(view: Id) -> bool {
    let gl_layer = runtime::class_named("CAEAGLLayer");
    let metal_layer = runtime::class_named("CAMetalLayer");
    fn search(view: Id, gl_layer: Class, metal_layer: Class, depth: usize) -> bool {
        let state = view_state(view);
        let layer = state.layer;
        if layer != 0 && {
            let runtime_state = lock();
            let layer_class = runtime_state.class_of(layer);
            (gl_layer != 0 && runtime_state.is_subclass(layer_class, gl_layer))
                || (metal_layer != 0 && runtime_state.is_subclass(layer_class, metal_layer))
        } {
            return true;
        }
        depth < MAX_GL_SEARCH_DEPTH
            && state
                .subviews
                .clone()
                .into_iter()
                .any(|child| search(child, gl_layer, metal_layer, depth + 1))
    }
    search(view, gl_layer, metal_layer, 0)
}
