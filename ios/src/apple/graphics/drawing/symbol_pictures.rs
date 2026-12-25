//! Simple line drawings of our own: Apple's symbol names (`xmark`, `chevron.left`, …) and the turning wheel.
//!
//! Used by `screens::controls::{modern::symbols, spinners}`. Uses
//! `super::{context_calls, shapes}`, `graphics::geometry`, `screens::views` and `shared::counted`.
//!
//! Apple's own symbols may not be shipped. These few cover what buttons usually show; a name without a drawing
//! gets a plain ring, so that a button never looks empty.
//!
//! Main parts, in order: `Mark`, the drawings, finding the one for a name, drawing it, and the wheel.

use super::context_calls::{
    graphics_begin_image_context_with_options, graphics_end_image_context,
    graphics_get_image_from_current_image_context,
};
use super::{current_context, fill_path_in, new_path, path_arc, path_close, path_line, path_move, path_rounded_rect};
use super::{set_fill_in, set_stroke_in, stroke_path_in, StrokeStyle};
use crate::apple::graphics::geometry::{Point, Rect, Size};
use crate::apple::screens::views;
use crate::apple::shared::counted;
use crate::apple_objects::runtime::Id;

const BLACK: [f64; 4] = [0.0, 0.0, 0.0, 1.0];
const WHITE: [f64; 4] = [1.0, 1.0, 1.0, 1.0];
/// `UIImageRenderingModeAlwaysTemplate`: symbols take the color of what shows them.
const TEMPLATE: i64 = 2;
/// How wide a symbol's square is for the size of the letters beside it.
const SIDE_PER_POINT: f64 = 1.2;
/// A line's width in a square of side 1, at the usual weight.
const LINE: f64 = 0.09;
const ROUND: i32 = 1;

/// A piece of a drawing in a square of side 1, from the top left corner.
enum Mark {
    Line(&'static [(f64, f64)]),
    /// An outline, full when the symbol's name asks for it or something is around it.
    Shape(&'static [(f64, f64)]),
    /// Middle, radius, and from where to where it goes, in turns from the right on, downward.
    Arc((f64, f64), f64, f64, f64),
    Dot((f64, f64), f64),
}

use Mark::{Arc, Dot, Line, Shape};

const GEAR: &[Mark] = &[
    Arc((0.5, 0.5), 0.27, 0.0, 1.0),
    Line(&[(0.5, 0.06), (0.5, 0.2)]),
    Line(&[(0.5, 0.8), (0.5, 0.94)]),
    Line(&[(0.06, 0.5), (0.2, 0.5)]),
    Line(&[(0.8, 0.5), (0.94, 0.5)]),
    Line(&[(0.19, 0.19), (0.29, 0.29)]),
    Line(&[(0.71, 0.71), (0.81, 0.81)]),
    Line(&[(0.81, 0.19), (0.71, 0.29)]),
    Line(&[(0.29, 0.71), (0.19, 0.81)]),
];

/// The first name that a symbol's own begins with is taken, so longer ones come first.
const DRAWINGS: &[(&str, &[Mark])] = &[
    (
        "xmark",
        &[Line(&[(0.2, 0.2), (0.8, 0.8)]), Line(&[(0.8, 0.2), (0.2, 0.8)])],
    ),
    (
        "multiply",
        &[Line(&[(0.2, 0.2), (0.8, 0.8)]), Line(&[(0.8, 0.2), (0.2, 0.8)])],
    ),
    ("checkmark", &[Line(&[(0.17, 0.55), (0.4, 0.8), (0.83, 0.2)])]),
    (
        "plus",
        &[Line(&[(0.5, 0.15), (0.5, 0.85)]), Line(&[(0.15, 0.5), (0.85, 0.5)])],
    ),
    ("minus", &[Line(&[(0.15, 0.5), (0.85, 0.5)])]),
    ("chevron.left", &[Line(&[(0.65, 0.12), (0.3, 0.5), (0.65, 0.88)])]),
    ("chevron.backward", &[Line(&[(0.65, 0.12), (0.3, 0.5), (0.65, 0.88)])]),
    ("chevron.right", &[Line(&[(0.35, 0.12), (0.7, 0.5), (0.35, 0.88)])]),
    ("chevron.forward", &[Line(&[(0.35, 0.12), (0.7, 0.5), (0.35, 0.88)])]),
    ("chevron.up", &[Line(&[(0.12, 0.65), (0.5, 0.3), (0.88, 0.65)])]),
    ("chevron.down", &[Line(&[(0.12, 0.35), (0.5, 0.7), (0.88, 0.35)])]),
    (
        "arrow.left",
        &[
            Line(&[(0.9, 0.5), (0.12, 0.5)]),
            Line(&[(0.42, 0.18), (0.12, 0.5), (0.42, 0.82)]),
        ],
    ),
    (
        "arrow.backward",
        &[
            Line(&[(0.9, 0.5), (0.12, 0.5)]),
            Line(&[(0.42, 0.18), (0.12, 0.5), (0.42, 0.82)]),
        ],
    ),
    (
        "arrow.right",
        &[
            Line(&[(0.1, 0.5), (0.88, 0.5)]),
            Line(&[(0.58, 0.18), (0.88, 0.5), (0.58, 0.82)]),
        ],
    ),
    (
        "arrow.forward",
        &[
            Line(&[(0.1, 0.5), (0.88, 0.5)]),
            Line(&[(0.58, 0.18), (0.88, 0.5), (0.58, 0.82)]),
        ],
    ),
    (
        "arrow.up",
        &[
            Line(&[(0.5, 0.9), (0.5, 0.12)]),
            Line(&[(0.18, 0.42), (0.5, 0.12), (0.82, 0.42)]),
        ],
    ),
    (
        "arrow.down",
        &[
            Line(&[(0.5, 0.1), (0.5, 0.88)]),
            Line(&[(0.18, 0.58), (0.5, 0.88), (0.82, 0.58)]),
        ],
    ),
    (
        "arrow.clockwise",
        &[
            Arc((0.5, 0.52), 0.34, 0.0, 0.83),
            Line(&[(0.56, 0.05), (0.72, 0.24), (0.5, 0.36)]),
        ],
    ),
    (
        "arrow.counterclockwise",
        &[
            Arc((0.5, 0.52), 0.34, 0.67, 1.5),
            Line(&[(0.44, 0.05), (0.28, 0.24), (0.5, 0.36)]),
        ],
    ),
    (
        "square.and.arrow.up",
        &[
            Line(&[
                (0.35, 0.4),
                (0.18, 0.4),
                (0.18, 0.92),
                (0.82, 0.92),
                (0.82, 0.4),
                (0.65, 0.4),
            ]),
            Line(&[(0.5, 0.65), (0.5, 0.08)]),
            Line(&[(0.32, 0.25), (0.5, 0.08), (0.68, 0.25)]),
        ],
    ),
    ("play", &[Shape(&[(0.2, 0.1), (0.88, 0.5), (0.2, 0.9)])]),
    (
        "pause",
        &[
            Shape(&[(0.2, 0.12), (0.42, 0.12), (0.42, 0.88), (0.2, 0.88)]),
            Shape(&[(0.58, 0.12), (0.8, 0.12), (0.8, 0.88), (0.58, 0.88)]),
        ],
    ),
    (
        "stop",
        &[Shape(&[(0.15, 0.15), (0.85, 0.15), (0.85, 0.85), (0.15, 0.85)])],
    ),
    (
        "star",
        &[Shape(&[
            (0.5, 0.04),
            (0.62, 0.38),
            (0.97, 0.38),
            (0.69, 0.6),
            (0.79, 0.95),
            (0.5, 0.74),
            (0.21, 0.95),
            (0.31, 0.6),
            (0.03, 0.38),
            (0.38, 0.38),
        ])],
    ),
    (
        "line.3.horizontal",
        &[
            Line(&[(0.1, 0.25), (0.9, 0.25)]),
            Line(&[(0.1, 0.5), (0.9, 0.5)]),
            Line(&[(0.1, 0.75), (0.9, 0.75)]),
        ],
    ),
    (
        "line.horizontal.3",
        &[
            Line(&[(0.1, 0.25), (0.9, 0.25)]),
            Line(&[(0.1, 0.5), (0.9, 0.5)]),
            Line(&[(0.1, 0.75), (0.9, 0.75)]),
        ],
    ),
    (
        "ellipsis",
        &[Dot((0.17, 0.5), 0.09), Dot((0.5, 0.5), 0.09), Dot((0.83, 0.5), 0.09)],
    ),
    (
        "magnifyingglass",
        &[Arc((0.42, 0.42), 0.3, 0.0, 1.0), Line(&[(0.64, 0.64), (0.9, 0.9)])],
    ),
    ("info", &[Dot((0.5, 0.2), 0.08), Line(&[(0.5, 0.42), (0.5, 0.86)])]),
    (
        "exclamationmark",
        &[Line(&[(0.5, 0.12), (0.5, 0.6)]), Dot((0.5, 0.84), 0.07)],
    ),
    (
        "questionmark",
        &[
            Arc((0.5, 0.32), 0.2, 0.5, 1.15),
            Line(&[(0.62, 0.48), (0.5, 0.58), (0.5, 0.66)]),
            Dot((0.5, 0.86), 0.07),
        ],
    ),
    (
        "speaker",
        &[Shape(&[
            (0.12, 0.36),
            (0.32, 0.36),
            (0.58, 0.12),
            (0.58, 0.88),
            (0.32, 0.64),
            (0.12, 0.64),
        ])],
    ),
    (
        "house",
        &[Shape(&[
            (0.5, 0.08),
            (0.95, 0.5),
            (0.82, 0.5),
            (0.82, 0.92),
            (0.18, 0.92),
            (0.18, 0.5),
            (0.05, 0.5),
        ])],
    ),
    (
        "person",
        &[
            Dot((0.5, 0.28), 0.2),
            Shape(&[
                (0.1, 0.94),
                (0.16, 0.7),
                (0.35, 0.56),
                (0.65, 0.56),
                (0.84, 0.7),
                (0.9, 0.94),
            ]),
        ],
    ),
    (
        "heart",
        &[Shape(&[
            (0.5, 0.9),
            (0.2, 0.64),
            (0.07, 0.46),
            (0.06, 0.29),
            (0.16, 0.15),
            (0.31, 0.12),
            (0.43, 0.17),
            (0.5, 0.28),
            (0.57, 0.17),
            (0.69, 0.12),
            (0.84, 0.15),
            (0.94, 0.29),
            (0.93, 0.46),
            (0.8, 0.64),
        ])],
    ),
    (
        "trash",
        &[
            Shape(&[(0.22, 0.27), (0.78, 0.27), (0.72, 0.92), (0.28, 0.92)]),
            Line(&[(0.13, 0.24), (0.87, 0.24)]),
            Line(&[(0.38, 0.22), (0.4, 0.1), (0.6, 0.1), (0.62, 0.22)]),
        ],
    ),
    (
        "lock",
        &[
            Shape(&[(0.18, 0.46), (0.82, 0.46), (0.82, 0.92), (0.18, 0.92)]),
            Line(&[(0.3, 0.44), (0.3, 0.28)]),
            Arc((0.5, 0.28), 0.2, 0.5, 1.0),
            Line(&[(0.7, 0.28), (0.7, 0.44)]),
        ],
    ),
    (
        "bell",
        &[
            Shape(&[
                (0.12, 0.76),
                (0.24, 0.62),
                (0.26, 0.36),
                (0.36, 0.18),
                (0.5, 0.12),
                (0.64, 0.18),
                (0.74, 0.36),
                (0.76, 0.62),
                (0.88, 0.76),
            ]),
            Arc((0.5, 0.82), 0.09, 0.0, 0.5),
        ],
    ),
    (
        "cart",
        &[
            Line(&[(0.04, 0.16), (0.2, 0.16), (0.34, 0.66), (0.84, 0.66)]),
            Shape(&[(0.24, 0.27), (0.94, 0.27), (0.84, 0.55), (0.32, 0.55)]),
            Dot((0.4, 0.84), 0.07),
            Dot((0.76, 0.84), 0.07),
        ],
    ),
    (
        "bolt",
        &[Shape(&[
            (0.6, 0.04),
            (0.2, 0.56),
            (0.47, 0.56),
            (0.38, 0.96),
            (0.8, 0.42),
            (0.53, 0.42),
        ])],
    ),
    (
        "flag",
        &[
            Line(&[(0.18, 0.08), (0.18, 0.94)]),
            Shape(&[(0.2, 0.12), (0.86, 0.12), (0.72, 0.34), (0.86, 0.56), (0.2, 0.56)]),
        ],
    ),
    (
        "envelope",
        &[
            Shape(&[(0.06, 0.2), (0.94, 0.2), (0.94, 0.8), (0.06, 0.8)]),
            Line(&[(0.08, 0.22), (0.5, 0.56), (0.92, 0.22)]),
        ],
    ),
    (
        "clock",
        &[
            Arc((0.5, 0.5), 0.43, 0.0, 1.0),
            Line(&[(0.5, 0.24), (0.5, 0.52), (0.68, 0.62)]),
        ],
    ),
    (
        "music.note",
        &[Dot((0.34, 0.8), 0.14), Line(&[(0.46, 0.8), (0.46, 0.12), (0.76, 0.24)])],
    ),
    (
        "trophy",
        &[
            Shape(&[(0.26, 0.1), (0.74, 0.1), (0.7, 0.42), (0.5, 0.56), (0.3, 0.42)]),
            Line(&[(0.26, 0.18), (0.1, 0.18), (0.14, 0.34), (0.3, 0.42)]),
            Line(&[(0.74, 0.18), (0.9, 0.18), (0.86, 0.34), (0.7, 0.42)]),
            Line(&[(0.5, 0.56), (0.5, 0.86)]),
            Line(&[(0.3, 0.9), (0.7, 0.9)]),
        ],
    ),
    ("gearshape", GEAR),
    ("gear", GEAR),
];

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

/// What a later part of a name adds to the drawing.
const EXTRAS: &[(&str, &[Mark])] = &[
    ("slash", &[Line(&[(0.1, 0.1), (0.9, 0.9)])]),
    (
        "wave",
        &[Arc((0.55, 0.5), 0.2, 0.89, 1.11), Arc((0.55, 0.5), 0.36, 0.89, 1.11)],
    ),
];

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
pub fn symbol_picture(name: &str, points: f64, weight: f64) -> Id {
    let side = (points * SIDE_PER_POINT).clamp(1.0, 1024.0);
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
    draw(context, &symbol, side, weight);
    let picture = graphics_get_image_from_current_image_context();
    graphics_end_image_context();
    views::image_changed(picture, |info| info.rendering_mode = TEMPLATE)
}

fn draw(context: Id, symbol: &Symbol, side: f64, weight: f64) {
    let style = |width: f64| StrokeStyle {
        width: width * side,
        cap: ROUND,
        join: ROUND,
        miter_limit: 10.0,
        dash: None,
    };
    let line = LINE * weight;
    let mut color = BLACK;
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
            set_fill_in(context, BLACK);
            fill_path_in(context, path, false);
            // The drawing is cut out in white: a template only counts how see-through it is, so it is erased.
            color = WHITE;
        }
        set_stroke_in(context, BLACK);
        stroke_path_in(context, path, &style(line));
        counted::release(path);
    }
    let erase = color == WHITE;
    if erase {
        super::context_calls::set_alpha_and_blend(context, 1.0, ERASE);
    }
    set_fill_in(context, BLACK);
    set_stroke_in(context, BLACK);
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
