//! The boxes around text fields, as pictures that stretch over a field of any size.
//!
//! Used by `screens::controls::field_looks`. Uses `super::{context_calls, shapes}`, `graphics::geometry`,
//! `screens::views`, and `shared::counted`.
//!
//! Main parts, in order: the measures, `BoxLook`, `field_box_picture`, and the drawing.

use std::sync::Mutex;

use super::context_calls::{
    graphics_begin_image_context_with_options, graphics_end_image_context,
    graphics_get_image_from_current_image_context,
};
use super::{
    current_context, fill_path_in, new_path, path_rect, path_rounded_rect, set_fill_in, set_stroke_in, stroke_path_in,
    StrokeStyle,
};
use crate::apple::graphics::geometry::{Rect, Size};
use crate::apple::screens::views;
use crate::apple::shared::counted;
use crate::apple_objects::runtime::Id;

/// The picture's side, and how much of each edge keeps its size.
const SIDE: f64 = 24.0;
const KEPT: f64 = 10.0;
const ROUND_CORNER: f64 = 6.0;
const SEARCH_CORNER: f64 = 10.0;
const WHITE: [f64; 4] = [1.0, 1.0, 1.0, 1.0];
const BLACK: [f64; 4] = [0.0, 0.0, 0.0, 1.0];
const ROUND_LINE: [f64; 4] = [0.8, 0.8, 0.8, 1.0];
const BEZEL_LINE: [f64; 4] = [0.5, 0.5, 0.5, 1.0];
const BEZEL_SHADE: [f64; 4] = [0.75, 0.75, 0.75, 1.0];
/// iOS `tertiarySystemFillColor` in light and dark mode.
const SEARCH_LIGHT_FILL: [f64; 4] = [118.0 / 255.0, 118.0 / 255.0, 128.0 / 255.0, 0.12];
const SEARCH_DARK_FILL: [f64; 4] = [118.0 / 255.0, 118.0 / 255.0, 128.0 / 255.0, 0.24];

/// What is around a text field.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum BoxLook {
    /// `UITextBorderStyleLine`: a black line.
    Line,
    /// `UITextBorderStyleBezel`: a gray line with a shade at the top and left, white inside.
    Bezel,
    /// `UITextBorderStyleRoundedRect`: round corners and a thin light line, white inside.
    Round,
    /// A search bar's light fill: round and translucent gray, without a line.
    Search,
    /// A search bar's dark fill: round and translucent gray for dark mode or black bars.
    SearchDark,
}

/// The picture of a box, made once.
pub fn field_box_picture(look: BoxLook) -> Id {
    static MADE: Mutex<[Id; 5]> = Mutex::new([0; 5]);
    let made = || MADE.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let known = made()[look as usize];
    if known != 0 {
        return known;
    }
    let size = Size {
        width: SIDE,
        height: SIDE,
    };
    graphics_begin_image_context_with_options(size, false, 0.0);
    draw(look);
    let picture = graphics_get_image_from_current_image_context();
    graphics_end_image_context();
    let picture = counted::retain(views::image_changed(picture, |info| info.caps = Some([KEPT; 4])));
    made()[look as usize] = picture;
    picture
}

fn draw(look: BoxLook) {
    let context = current_context();
    let inset = |by: f64| Rect::new(by, by, SIDE - 2.0 * by, SIDE - 2.0 * by);
    let stroke = |path: Id, width: f64, color: [f64; 4]| {
        set_stroke_in(context, color);
        let style = StrokeStyle {
            width,
            cap: 0,
            join: 0,
            miter_limit: 10.0,
            dash: None,
        };
        stroke_path_in(context, path, &style);
    };
    let path = new_path();
    match look {
        BoxLook::Line => {
            path_rect(path, inset(0.5));
            stroke(path, 1.0, BLACK);
        }
        BoxLook::Bezel => {
            let layers = [
                (Rect::new(0.0, 0.0, SIDE, SIDE), BEZEL_LINE),
                (Rect::new(1.0, 1.0, SIDE - 2.0, SIDE - 2.0), BEZEL_SHADE),
                (Rect::new(2.0, 2.0, SIDE - 3.0, SIDE - 3.0), WHITE),
            ];
            for (rect, color) in layers {
                let part = new_path();
                path_rect(part, rect);
                set_fill_in(context, color);
                fill_path_in(context, part, false);
                counted::release(part);
            }
        }
        BoxLook::Round => {
            path_rounded_rect(path, inset(0.25), ROUND_CORNER);
            set_fill_in(context, WHITE);
            fill_path_in(context, path, false);
            stroke(path, 0.5, ROUND_LINE);
        }
        BoxLook::Search | BoxLook::SearchDark => {
            path_rounded_rect(path, inset(0.25), SEARCH_CORNER);
            let fill = if look == BoxLook::SearchDark {
                SEARCH_DARK_FILL
            } else {
                SEARCH_LIGHT_FILL
            };
            set_fill_in(context, fill);
            fill_path_in(context, path, false);
        }
    }
    counted::release(path);
}
