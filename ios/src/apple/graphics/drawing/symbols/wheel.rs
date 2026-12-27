//! The turning wheel that shows an app is busy, one picture for each step.
//!
//! Used by `screens::controls::{refresh_control, spinners}`. Uses `super::super::{context_calls, shapes}` and `shared::counted`.
//!
//! Main parts, in order: `wheel_picture`, `growing_wheel_picture`, and drawing.

use super::super::context_calls::{
    graphics_begin_image_context_with_options, graphics_end_image_context,
    graphics_get_image_from_current_image_context,
};
use super::super::{current_context, new_path, path_line, path_move, set_stroke_in, stroke_path_in, StrokeStyle};
use crate::apple::graphics::geometry::{Point, Size};
use crate::apple::shared::counted;
use crate::apple_objects::runtime::Id;

const ROUND: i32 = 1;

/// One of the `spokes` pictures of a turning wheel, `side` points wide: the spoke at `step` is the strongest.
pub fn wheel_picture(side: f64, spokes: usize, step: usize, rgba: [f64; 4]) -> Id {
    /// How strong the weakest spoke is.
    const WEAKEST: f64 = 0.25;
    draw_wheel(side, spokes, rgba, |spoke| {
        let behind = (step + spokes - spoke) % spokes;
        1.0 - (1.0 - WEAKEST) * (behind as f64 / (spokes - 1).max(1) as f64)
    })
}

/// A wheel that has only its first `shown` spokes yet.
pub fn growing_wheel_picture(side: f64, spokes: usize, shown: usize, rgba: [f64; 4]) -> Id {
    draw_wheel(side, spokes, rgba, |spoke| if spoke < shown { 1.0 } else { 0.0 })
}

/// A wheel whose spokes are as strong as `strength_of` says.
fn draw_wheel(side: f64, spokes: usize, rgba: [f64; 4], strength_of: impl Fn(usize) -> f64) -> Id {
    /// Where a spoke begins and ends from the middle.
    const FROM: f64 = 0.24;
    const TO: f64 = 0.45;
    let size = Size {
        width: side,
        height: side,
    };
    graphics_begin_image_context_with_options(size, false, 0.0);
    let context = current_context();
    let style = StrokeStyle {
        width: side * 0.095,
        cap: ROUND,
        join: ROUND,
        miter_limit: 10.0,
        dash: None,
    };
    for spoke in 0..spokes {
        let strength = strength_of(spoke);
        if strength <= 0.0 {
            continue;
        }
        set_stroke_in(context, [rgba[0], rgba[1], rgba[2], rgba[3] * strength]);
        let turn = spoke as f64 / spokes as f64 * std::f64::consts::TAU;
        let at = |far: f64| Point {
            x: side * (0.5 + far * turn.sin()),
            y: side * (0.5 - far * turn.cos()),
        };
        let path = new_path();
        path_move(path, at(FROM));
        path_line(path, at(TO));
        stroke_path_in(context, path, &style);
        counted::release(path);
    }
    let picture = graphics_get_image_from_current_image_context();
    graphics_end_image_context();
    picture
}
