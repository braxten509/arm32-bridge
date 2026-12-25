//! Paths drawn backwards (`-[UIBezierPath bezierPathByReversingPath]`).
//!
//! Used by `crate::apple::graphics::bezier`. Uses `super::outline` for the figures and commands and
//! `super::path_extras` for the new path object.
//!
//! Main parts, in order: `path_reversed`, and turning one figure's commands around.

use super::outline::{Outline, PathCommand};
use super::path_extras::path_from_outline;
use super::paths::path_state;
use crate::apple_objects::runtime::Id;

/// A new path with every figure drawn backwards, last figure first.
pub fn path_reversed(path: Id) -> Id {
    let source = path_state(path)
        .map(|state_lock| turned_around(&state_lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner())));
    path_from_outline(source.unwrap_or_default())
}

fn turned_around(outline: &Outline) -> Outline {
    let mut figures = outline.figures.clone();
    figures.reverse();
    figures.iter_mut().for_each(|figure| figure.points.reverse());
    let starts_figure = |command: &PathCommand| matches!(command, PathCommand::MoveTo(_));
    let parts: Vec<&[PathCommand]> = outline.commands.chunk_by(|_, next| !starts_figure(next)).collect();
    let commands = parts.into_iter().rev().flat_map(figure_backwards).collect();
    Outline { figures, commands }
}

/// One figure's commands from its last point to its first, closed again when it was closed.
fn figure_backwards(commands: &[PathCommand]) -> Vec<PathCommand> {
    let mut at = (0.0, 0.0);
    let (mut back, mut closed) = (Vec::with_capacity(commands.len()), false);
    for &command in commands {
        let before = at;
        match command {
            PathCommand::MoveTo(point) => at = point,
            PathCommand::LineTo(point) => {
                back.push(PathCommand::LineTo(before));
                at = point;
            }
            PathCommand::QuadCurveTo(control, end) => {
                back.push(PathCommand::QuadCurveTo(control, before));
                at = end;
            }
            PathCommand::CurveTo(first, second, end) => {
                back.push(PathCommand::CurveTo(second, first, before));
                at = end;
            }
            PathCommand::CloseSubpath => closed = true,
        }
    }
    back.push(PathCommand::MoveTo(at));
    back.reverse();
    if closed {
        back.push(PathCommand::CloseSubpath);
    }
    back
}
