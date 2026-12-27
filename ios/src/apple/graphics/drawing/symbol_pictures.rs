//! Simple line drawings of our own: Apple's symbol names (`xmark`, `chevron.left`, …) and the turning wheel.
//!
//! Used by `screens::controls::{modern::symbols, spinners}`. Uses
//! `super::{context_calls, shapes}`, `graphics::geometry`, `screens::views` and `shared::counted`.
//!
//! Apple's own symbols may not be shipped. These few cover what buttons usually show; a name without a drawing
//! gets a plain ring, so that a button never looks empty.
//!
//! Main parts, in order: finding the drawing for a name (`super::symbol_shapes`), drawing it, and the wheel.

use std::collections::HashMap;
use std::sync::Mutex;

use super::context_calls::{
    graphics_begin_image_context_with_options, graphics_end_image_context,
    graphics_get_image_from_current_image_context,
};
use super::symbol_shapes::Mark::{self, Arc, Dot, Line, Shape};
use super::symbol_shapes::{DRAWINGS, EXTRAS};
use super::{current_context, fill_path_in, new_path, path_arc, path_close, path_line, path_move, path_rounded_rect};
use super::{set_fill_in, set_stroke_in, stroke_path_in, StrokeStyle};
use crate::apple::graphics::geometry::{Point, Rect, Size};
use crate::apple::screens::views;
use crate::apple::shared::counted;
use crate::apple_objects::runtime::Id;

const BLACK: [f64; 4] = [0.0, 0.0, 0.0, 1.0];
/// `UIImageRenderingModeAlwaysTemplate`: symbols take the color of what shows them.
const TEMPLATE: i64 = 2;
/// How wide a symbol's square is for the size of the letters beside it.
pub const SIDE_PER_POINT: f64 = 1.2;
/// A line's width in a square of side 1, at the usual weight.
const LINE: f64 = 0.09;
const ROUND: i32 = 1;
/// How many drawn symbols are kept at most.
const MOST_KEPT: usize = 256;

/// What tells drawn symbols apart: the name, then side, weight and screen scale.
type Look = (String, [u64; 3]);

/// What is around a drawing: `xmark.circle`, `plus.square.fill`.
#[derive(Clone, Copy, PartialEq)]
enum Around {
    Nothing,
    Circle,
    Square,
    Triangle,
}

struct Symbol {
    marks: &'static [Mark],
    around: Around,
    filled: bool,
    /// Lines on top, for `speaker.wave.2` and `bell.slash`.
    extra: Vec<&'static Mark>,
}

/// The drawing for a name, and whether it is one of ours.
fn symbol(name: &str) -> Option<Symbol> {
    let parts: Vec<&str> = name.split('.').collect();
    let around = if parts.contains(&"circle") {
        Around::Circle
    } else if parts.contains(&"square") && !name.starts_with("square.and") {
        Around::Square
    } else if parts.contains(&"triangle") {
        Around::Triangle
    } else {
        Around::Nothing
    };
    let begins = |known: &&(&str, &[Mark])| {
        name.strip_prefix(known.0)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with('.'))
    };
    let marks = DRAWINGS.iter().find(begins).map(|known| known.1);
    if marks.is_none() && !["circle", "square", "triangle"].contains(&parts[0]) {
        return None;
    }
    Some(Symbol {
        marks: marks.unwrap_or(&[]),
        around,
        filled: parts.contains(&"fill"),
        extra: EXTRAS
            .iter()
            .filter(|(part, _)| parts[1..].contains(part))
            .flat_map(|(_, marks)| marks.iter())
            .collect(),
    })
}

/// Whether a name has a drawing of its own.
pub fn is_drawn_symbol(name: &str) -> bool {
    symbol(name).is_some()
}

/// An autoreleased template picture for a symbol beside letters of `points` size, `weight` times the usual thickness.
///
/// Each is drawn once, and every caller gets an image of its own with those pixels.
pub fn symbol_picture(name: &str, points: f64, weight: f64) -> Id {
    static DRAWN: Mutex<Option<HashMap<Look, Id>>> = Mutex::new(None);
    let side = (points * SIDE_PER_POINT * 8.0).round().clamp(8.0, 8192.0) / 8.0;
    let look = (
        name.to_string(),
        [side, weight, views::screen_points().2].map(f64::to_bits),
    );
    let drawn = || DRAWN.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let known = drawn().as_ref().and_then(|all| all.get(&look).copied());
    let picture = known.unwrap_or_else(|| {
        let picture = drawn_symbol(name, side, weight, None);
        let mut all = drawn();
        let all = all.get_or_insert_with(HashMap::new);
        // One that isn't kept is just drawn again the next time.
        if picture != 0 && all.len() < MOST_KEPT {
            all.entry(look).or_insert_with(|| counted::retain(picture));
        }
        picture
    });
    views::image_changed(picture, |info| info.rendering_mode = TEMPLATE)
}

/// The same in colors of its own: what the symbol says, and what is around that. It keeps them wherever it shows.
pub fn colored_symbol_picture(name: &str, points: f64, weight: f64, colors: [[f64; 4]; 2]) -> Id {
    const ORIGINAL: i64 = 1;
    let side = (points * SIDE_PER_POINT * 8.0).round().clamp(8.0, 8192.0) / 8.0;
    let picture = drawn_symbol(name, side, weight, Some(colors));
    views::image_changed(picture, |info| info.rendering_mode = ORIGINAL)
}

fn drawn_symbol(name: &str, side: f64, weight: f64, colors: Option<[[f64; 4]; 2]>) -> Id {
    let symbol = symbol(name).unwrap_or(Symbol {
        marks: &[],
        around: Around::Circle,
        filled: false,
        extra: Vec::new(),
    });
    let size = Size {
        width: side,
        height: side,
    };
    graphics_begin_image_context_with_options(size, false, 0.0);
    let context = current_context();
    draw(context, &symbol, side, weight, colors);
    let picture = graphics_get_image_from_current_image_context();
    graphics_end_image_context();
    picture
}

fn draw(context: Id, symbol: &Symbol, side: f64, weight: f64, colors: Option<[[f64; 4]; 2]>) {
    let [front, behind] = colors.unwrap_or([BLACK; 2]);
    let style = |width: f64| StrokeStyle {
        width: width * side,
        cap: ROUND,
        join: ROUND,
        miter_limit: 10.0,
        dash: None,
    };
    let line = LINE * weight;
    let mut erase = false;
    // What is around takes the drawing's edges; the drawing itself shrinks to fit inside.
    let (shift, part) = match symbol.around {
        Around::Nothing => (0.0, 1.0),
        _ => (0.24, 0.52),
    };
    // A triangle has its room lower down.
    let lower = if symbol.around == Around::Triangle { 0.09 } else { 0.0 };
    if symbol.around != Around::Nothing {
        let path = new_path();
        let whole = Rect::new(
            line / 2.0 * side,
            line / 2.0 * side,
            (1.0 - line) * side,
            (1.0 - line) * side,
        );
        let corner = if symbol.around == Around::Circle { 0.5 } else { 0.2 };
        if symbol.around == Around::Triangle {
            for (place, (x, y)) in [(0.5, 0.1), (0.94, 0.88), (0.06, 0.88)].into_iter().enumerate() {
                let point = Point {
                    x: x * side,
                    y: y * side,
                };
                match place {
                    0 => path_move(path, point),
                    _ => path_line(path, point),
                }
            }
            path_close(path);
        } else {
            path_rounded_rect(path, whole, corner * whole.size.width);
        }
        if symbol.filled {
            set_fill_in(context, behind);
            fill_path_in(context, path, false);
            // The drawing is cut out: a template only counts how see-through it is.
            erase = colors.is_none();
        }
        set_stroke_in(context, behind);
        stroke_path_in(context, path, &style(line));
        counted::release(path);
    }
    if erase {
        super::context_calls::set_alpha_and_blend(context, 1.0, ERASE);
    }
    set_fill_in(context, front);
    set_stroke_in(context, front);
    let at = |(x, y): (f64, f64)| Point {
        x: (shift + x * part) * side,
        y: (shift + lower + y * part) * side,
    };
    let full = symbol.filled || symbol.around != Around::Nothing;
    for mark in symbol.marks.iter().chain(symbol.extra.iter().copied()) {
        let path = new_path();
        match mark {
            Line(points) | Shape(points) => {
                for (place, &point) in points.iter().enumerate() {
                    if place == 0 {
                        path_move(path, at(point));
                    } else {
                        path_line(path, at(point));
                    }
                }
            }
            Arc(middle, radius, from, to) => {
                let turn = std::f64::consts::TAU;
                path_arc(path, at(*middle), radius * part * side, from * turn, to * turn, false);
            }
            Dot(middle, radius) => path_arc(
                path,
                at(*middle),
                radius * part * side,
                0.0,
                std::f64::consts::TAU,
                false,
            ),
        }
        match mark {
            Shape(_) => {
                path_close(path);
                if full {
                    fill_path_in(context, path, false);
                }
                let width = if full { 0.03 } else { line * 0.8 };
                stroke_path_in(context, path, &style(width * part));
            }
            Dot(..) => fill_path_in(context, path, false),
            Line(_) | Arc(..) => stroke_path_in(context, path, &style(line * part.max(0.7))),
        }
        counted::release(path);
    }
}

/// `kCGBlendModeDestinationOut`: takes away what is under it.
const ERASE: i32 = 23;

/// One of the `spokes` pictures of a turning wheel, `side` points wide: the spoke at `step` is the strongest.
pub fn wheel_picture(side: f64, spokes: usize, step: usize, rgba: [f64; 4]) -> Id {
    /// How strong the weakest spoke is, and where a spoke begins and ends from the middle.
    const WEAKEST: f64 = 0.25;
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
        let behind = (step + spokes - spoke) % spokes;
        let strength = 1.0 - (1.0 - WEAKEST) * (behind as f64 / (spokes - 1).max(1) as f64);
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
