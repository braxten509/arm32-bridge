//! Other ways to look at a finished path: as straight lines, and in words.
//!
//! Used through `super` by `graphics::bezier`, whose curves describe themselves in words, and by
//! `sprite_kit::more_actions`, whose sprites follow the lines.
//!
//! Uses `super::{outline, path_extras}` and `crate::apple::core_data::collections`.
//!
//! Main parts, in order: `path_lines` and `path_words`.

use super::outline::PathCommand;
use super::path_extras::clone_outline;
use crate::apple::core_data::collections::general_text;
use crate::apple::graphics::geometry::Point;
use crate::apple_objects::runtime::Id;

/// How many digits of a number a path in words shows.
const PRINTED_DIGITS: i32 = 6;

/// The path as straight lines, one list for each of its figures; a closed one ends where it began.
pub fn path_lines(path: Id) -> Vec<Vec<Point>> {
    let figures = clone_outline(path).map_or_else(Vec::new, |outline| outline.figures);
    figures
        .into_iter()
        .map(|figure| {
            let first = figure.points.first().copied().filter(|_| figure.closed);
            let points = figure.points.into_iter().chain(first);
            points.map(|(x, y)| Point { x, y }).collect()
        })
        .collect()
}

/// Each step of a path in words, as `UIBezierPath` describes itself.
pub fn path_words(path: Id) -> Vec<String> {
    let point = |(x, y): (f64, f64)| {
        let short = |number: f64| general_text(number, PRINTED_DIGITS);
        format!("{{{}, {}}}", short(x), short(y))
    };
    let word = |command: PathCommand| match command {
        PathCommand::MoveTo(to) => format!("<MoveTo {}>", point(to)),
        PathCommand::LineTo(to) => format!("<LineTo {}>", point(to)),
        PathCommand::QuadCurveTo(control, end) => format!("<QuadCurveTo {} - {}>", point(end), point(control)),
        PathCommand::CurveTo(first, second, end) => {
            format!("<CurveTo {} {} {}>", point(end), point(first), point(second))
        }
        PathCommand::CloseSubpath => "<Close>".to_string(),
    };
    clone_outline(path).map_or_else(Vec::new, |outline| outline.commands.into_iter().map(word).collect())
}
