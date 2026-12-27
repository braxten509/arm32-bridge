//! Keeping text and shapes as real PDF text and paths in a `CGPDFContext`.
//!
//! Used by `shapes::canvas_drawing`, `shapes::paths`, `context_calls`, `context_extras`,
//! `context_text` and `core_text::line`. Uses `super::context` for the open page and the path
//! commands of `shapes`. What cannot be written this way (shadows, clips, blend modes, patterns,
//! transparency layers) is painted as pixels by the caller.
//!
//! Main parts, in order: what to paint, `keep_shape`, `record_pdf_text`, and the PDF operators.

use std::fmt::Write;

use super::context::{add_vector, is_pdf_context, page_transform};
use crate::apple::graphics::drawing::context_calls::canvas;
use crate::apple::graphics::drawing::shapes::{Outline, PathCommand};
use crate::apple::graphics::drawing::Canvas;
use crate::apple::graphics::geometry::{self, Transform};
use crate::apple_objects::runtime::Id;

/// Opacity is written in thousandths.
const SOLID: u16 = 1000;
/// How far a quadratic curve's control point reaches as a cubic one.
const QUADRATIC_REACH: f64 = 2.0 / 3.0;

type Spot = (f64, f64);

/// Which paints a shape takes.
#[derive(Clone, Copy)]
pub(in crate::apple::graphics::drawing) struct ShapePaint {
    pub(in crate::apple::graphics::drawing) fill: bool,
    pub(in crate::apple::graphics::drawing) even_odd: bool,
    pub(in crate::apple::graphics::drawing) stroke: bool,
}

impl ShapePaint {
    pub(in crate::apple::graphics::drawing) const FILL: ShapePaint = ShapePaint {
        fill: true,
        even_odd: false,
        stroke: false,
    };
    pub(in crate::apple::graphics::drawing) const STROKE: ShapePaint = ShapePaint {
        fill: false,
        even_odd: false,
        stroke: true,
    };

    fn operator(self) -> &'static str {
        match (self.fill, self.stroke, self.even_odd) {
            (true, false, false) => "f",
            (true, false, true) => "f*",
            (true, true, false) => "B",
            (true, true, true) => "B*",
            (false, true, _) => "S",
            (false, false, _) => "n",
        }
    }
}

/// Writes the outline `build` gives (in device pixels) into the open page as a path. Returns false,
/// without calling `build`, when the shape has to be painted as pixels instead. `build` may change
/// the line settings for this one shape; they are put back.
pub(in crate::apple::graphics::drawing) fn keep_shape(
    function: &str,
    context: Id,
    paint: ShapePaint,
    build: impl FnOnce(&mut Canvas) -> Outline,
) -> bool {
    if !is_pdf_context(context) {
        return false;
    }
    let Some(mut surface) = canvas(function, context) else {
        return false;
    };
    let state = &surface.state;
    let patterned = (paint.fill && state.tile_for(state.fill).is_some())
        || (paint.stroke && state.tile_for(state.stroke).is_some());
    let plain = state.shadow.is_none() && state.clip.is_none() && state.blend_mode == 0 && !patterned;
    let Some(inverse) = geometry::invert(state.ctm) else {
        return false;
    };
    if !plain || !surface.layers.is_empty() {
        return false;
    }
    let saved = surface.state.clone();
    let outline = build(&mut surface);
    let pen = std::mem::replace(&mut surface.state, saved);
    drop(surface);

    let fill_alpha = if paint.fill {
        thousandths(pen.fill[3] * pen.alpha)
    } else {
        SOLID
    };
    let stroke_alpha = if paint.stroke {
        thousandths(pen.stroke[3] * pen.alpha)
    } else {
        SOLID
    };
    let see_through = (fill_alpha < SOLID || stroke_alpha < SOLID).then_some((fill_alpha, stroke_alpha));
    let path = path_operators(&outline.commands, &|(x, y)| geometry::apply(inverse, x, y));
    add_vector(context, see_through, false, |base| {
        let mut operators = opening(see_through, page_transform(pen.ctm, base));
        if paint.fill {
            let [red, green, blue, _] = pen.fill.map(|part| part.clamp(0.0, 1.0));
            let _ = write!(operators, "{red:.4} {green:.4} {blue:.4} rg ");
        }
        if paint.stroke {
            let [red, green, blue, _] = pen.stroke.map(|part| part.clamp(0.0, 1.0));
            let _ = write!(
                operators,
                "{red:.4} {green:.4} {blue:.4} RG {:.4} w {} J {} j {:.4} M ",
                pen.line_width.max(0.0),
                pen.line_cap.clamp(0, 2),
                pen.line_join.clamp(0, 2),
                pen.miter_limit.max(1.0),
            );
            if let Some(dash) = &pen.dash {
                let (phase, lengths) = dash.as_ref();
                operators.push('[');
                for length in lengths {
                    let _ = write!(operators, "{length:.4} ");
                }
                let _ = write!(operators, "] {phase:.4} d ");
            }
        }
        let _ = write!(operators, "{path}{} Q", paint.operator());
        operators
    })
}

/// Emits a PDF text block (`BT ... Tf ... Tm (...) Tj ET`) directly into the page content stream.
pub(crate) fn record_pdf_text(
    context: Id,
    text: &str,
    font_size: f64,
    fill: [f64; 4],
    ctm: Transform,
    text_matrix: Transform,
) -> bool {
    if !is_pdf_context(context) {
        return false;
    }
    let Some(alpha) = canvas("CGContextShowText", context).map(|surface| surface.state.alpha) else {
        return false;
    };
    let opacity = thousandths(fill[3] * alpha);
    let see_through = (opacity < SOLID).then_some((opacity, SOLID));
    let escaped = pdf_escape(text);
    add_vector(context, see_through, true, |base| {
        let mut operators = opening(see_through, page_transform(ctm, base));
        let [red, green, blue, _] = fill.map(|part| part.clamp(0.0, 1.0));
        let Transform { a, b, c, d, tx, ty } = text_matrix;
        let size = font_size.max(1.0);
        let _ = write!(
            operators,
            "{red:.4} {green:.4} {blue:.4} rg BT /F1 {size:.4} Tf \
             {a:.4} {b:.4} {c:.4} {d:.4} {tx:.4} {ty:.4} Tm ({escaped}) Tj ET Q"
        );
        operators
    })
}

fn thousandths(opacity: f64) -> u16 {
    (opacity.clamp(0.0, 1.0) * f64::from(SOLID)).round() as u16
}

/// Saves the state, sets the opacity (a resource the writer makes by this name) and the transform.
fn opening(see_through: Option<(u16, u16)>, user: Transform) -> String {
    let mut operators = String::from("q ");
    if let Some((fill, stroke)) = see_through {
        let _ = write!(operators, "/Gs{fill}_{stroke} gs ");
    }
    let Transform { a, b, c, d, tx, ty } = user;
    let _ = write!(operators, "{a:.4} {b:.4} {c:.4} {d:.4} {tx:.4} {ty:.4} cm ");
    operators
}

/// The path construction operators for `commands`, each point passed through `map`.
fn path_operators(commands: &[PathCommand], map: &dyn Fn(Spot) -> Spot) -> String {
    let mut operators = String::new();
    // Where the path is now, and where the subpath began.
    let mut current: Option<Spot> = None;
    let mut start = (0.0, 0.0);
    for &command in commands {
        match command {
            PathCommand::MoveTo(point) => {
                let point = map(point);
                move_operator(&mut operators, point);
                (current, start) = (Some(point), point);
            }
            PathCommand::LineTo(point) => {
                let point = map(point);
                if current.is_some() {
                    let _ = write!(operators, "{:.4} {:.4} l ", point.0, point.1);
                } else {
                    move_operator(&mut operators, point);
                    start = point;
                }
                current = Some(point);
            }
            PathCommand::QuadCurveTo(control, end) => {
                let (control, end) = (map(control), map(end));
                if let Some(from) = current {
                    let toward = |near: Spot| {
                        (
                            near.0 + QUADRATIC_REACH * (control.0 - near.0),
                            near.1 + QUADRATIC_REACH * (control.1 - near.1),
                        )
                    };
                    curve_operator(&mut operators, toward(from), toward(end), end);
                } else {
                    move_operator(&mut operators, end);
                    start = end;
                }
                current = Some(end);
            }
            PathCommand::CurveTo(first, second, end) => {
                let end = map(end);
                if current.is_some() {
                    curve_operator(&mut operators, map(first), map(second), end);
                } else {
                    move_operator(&mut operators, end);
                    start = end;
                }
                current = Some(end);
            }
            PathCommand::CloseSubpath => {
                if current.is_some() {
                    operators.push_str("h ");
                    current = Some(start);
                }
            }
        }
    }
    operators
}

fn move_operator(operators: &mut String, (x, y): Spot) {
    let _ = write!(operators, "{x:.4} {y:.4} m ");
}

fn curve_operator(operators: &mut String, first: Spot, second: Spot, end: Spot) {
    let _ = write!(
        operators,
        "{:.4} {:.4} {:.4} {:.4} {:.4} {:.4} c ",
        first.0, first.1, second.0, second.1, end.0, end.1
    );
}

fn pdf_escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for character in text.chars() {
        match character {
            '\\' => out.push_str("\\\\"),
            '(' => out.push_str("\\("),
            ')' => out.push_str("\\)"),
            '\r' => out.push_str("\\r"),
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            other if other.is_ascii() && !other.is_ascii_control() => out.push(other),
            other => {
                let code = u32::from(other);
                if code <= 0xFF {
                    let _ = write!(out, "\\{code:03o}");
                } else {
                    out.push('?');
                }
            }
        }
    }
    out
}
