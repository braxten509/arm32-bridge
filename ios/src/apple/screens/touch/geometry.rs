//! Coordinate transforms between view bounds, window points, screen points, and letterboxed pixels.
//!
//! Used by sibling `delivery`, `hit_test`, `objects`, `screens::{controls, gestures, views}`,
//! and `graphics::layers`. Uses `screens::views`, `graphics::{eagl, geometry, layers}`, and
//! `apple_objects::runtime`.
//!
//! Main parts, in order: hierarchy depth constant, public `window_to_points`, crate-internal view
//! and window transform helpers, and private chain/window helpers.

use super::super::views::{screen_points, view_state, window_turn};
use crate::apple::graphics::eagl;
use crate::apple::graphics::geometry::{apply, concat, invert, Point, Transform, IDENTITY};
use crate::apple::graphics::layers;
use crate::apple_objects::runtime::{self, Id};

const MAX_VIEW_CHAIN_DEPTH: usize = 64;

/// Converts a top-left window pixel into iPhone screen points, clamping letterbox bars to the edge.
pub fn window_to_points(x: f64, y: f64, width: i32, height: i32) -> Point {
    let (points_wide, points_high, _) = screen_points();
    let (x0, y0, x1, y1) = eagl::picture_area(width.max(1), height.max(1));
    // `picture_area` counts y upward from the bottom (GL), so top starts at `height - y1`.
    let (top, bottom) = (height.max(1) - y1, height.max(1) - y0);
    let across = ((x - x0 as f64) / (x1 - x0).max(1) as f64).clamp(0.0, 1.0);
    let down = ((y - top as f64) / (bottom - top).max(1) as f64).clamp(0.0, 1.0);
    Point {
        x: across * points_wide,
        y: down * points_high,
    }
}

/// Returns a view's top-left origin accumulated in window points for test assertions.
#[cfg(feature = "own_tests")]
pub(crate) fn origin_in_window(view: Id) -> Point {
    let mut point = Point::default();
    let mut current = view;
    for _ in 0..MAX_VIEW_CHAIN_DEPTH {
        if current == 0 {
            break;
        }
        let state = view_state(current);
        if state.superview == 0 {
            break;
        }
        point.x += state.frame.origin.x - state.bounds_origin.x;
        point.y += state.frame.origin.y - state.bounds_origin.y;
        current = state.superview;
    }
    point
}

/// Maps points from `view`'s bounds up through every ancestor transform to its window.
pub(crate) fn view_to_window(view: Id) -> Transform {
    view_chain(view, false)
}

/// Maps points from `view`'s bounds all the way to screen points, including any window turn.
pub(crate) fn view_to_screen(view: Id) -> Transform {
    view_chain(view, true)
}

/// Maps a top-level window's (or root view's) points to screen points.
pub(crate) fn window_to_screen(window: Id) -> Transform {
    let step = view_step(window);
    match window_turn() {
        Some(turn) if is_window(window) => concat(step, turn),
        _ => step,
    }
}

/// Converts a screen point into window points through `turn` when present.
pub(crate) fn screen_to_window_with(turn: Option<Transform>, point: Point) -> Point {
    match turn.and_then(invert) {
        Some(back) => {
            let (x, y) = apply(back, point.x, point.y);
            Point { x, y }
        }
        None => point,
    }
}

/// Converts a window point into `view`'s bounds coordinates (`convertPoint:fromView:nil`).
pub(crate) fn point_in_view(view: Id, point: Point) -> Point {
    let back = invert(view_to_window(view)).unwrap_or(IDENTITY);
    let (x, y) = apply(back, point.x, point.y);
    Point { x, y }
}

/// Returns the affine transform from one view's bounds into its superview's coordinate space.
pub(crate) fn view_step(view: Id) -> Transform {
    let state = view_state(view);
    let anchor = layers::view_anchor(view);
    let size = state.frame.size;
    let (anchor_x, anchor_y) = (size.width * anchor.x, size.height * anchor.y);
    let to_anchor = Transform {
        tx: -(state.bounds_origin.x + anchor_x),
        ty: -(state.bounds_origin.y + anchor_y),
        ..IDENTITY
    };
    let to_superview = Transform {
        tx: state.frame.origin.x + anchor_x,
        ty: state.frame.origin.y + anchor_y,
        ..IDENTITY
    };
    concat(concat(to_anchor, state.transform), to_superview)
}

fn is_window(view: Id) -> bool {
    let class = runtime::class_named("UIWindow");
    class != 0 && runtime::send(view, "isKindOfClass:", &[class as Id]) & 0xFF != 0
}

fn view_chain(view: Id, with_top: bool) -> Transform {
    let mut transform = IDENTITY;
    let mut current = view;
    for _ in 0..MAX_VIEW_CHAIN_DEPTH {
        if current == 0 {
            break;
        }
        let superview = view_state(current).superview;
        if superview == 0 && !with_top {
            break;
        }
        transform = concat(
            transform,
            if superview == 0 {
                window_to_screen(current)
            } else {
                view_step(current)
            },
        );
        current = superview;
    }
    transform
}
