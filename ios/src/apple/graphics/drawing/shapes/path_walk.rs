//! Handing a `CGPath`'s parts to a game one by one: `CGPathApply` and `CGPathApplyWithBlock`.
//!
//! Used by `super::register`. Uses `super::{outline, path_extras}`,
//! `crate::apple::graphics::geometry::Point`, and `crate::apple_system::mach::BlockHeader`.
//!
//! Main parts, in order: element types, `register`, the walk, and the two C functions.

use super::outline::{Outline, PathCommand};
use super::path_extras::clone_outline;
use crate::apple::graphics::geometry::Point;
use crate::apple_objects::runtime::Id;
use crate::apple_system::mach::BlockHeader;
use crate::loader::symbols::Registry;

const ELEMENT_MOVE_TO: i32 = 0;
const ELEMENT_ADD_LINE_TO: i32 = 1;
const ELEMENT_ADD_QUAD_CURVE_TO: i32 = 2;
const ELEMENT_ADD_CURVE_TO: i32 = 3;
const ELEMENT_CLOSE_SUBPATH: i32 = 4;

#[repr(C)]
struct PathElement {
    element_type: i32,
    points: *mut Point,
}

type PathApplierFunction = extern "C" fn(usize, *const PathElement);

/// Registers `CGPathApply` and `CGPathApplyWithBlock`.
pub(super) fn register(registry: &mut Registry) {
    registry.function("CGPathApply", path_apply_callback as usize);
    registry.function("CGPathApplyWithBlock", path_apply_block as usize);
}

/// The commands a path was built from, or the lines of its figures when it kept none.
fn commands_of(outline: Outline) -> Vec<PathCommand> {
    if !outline.commands.is_empty() {
        return outline.commands;
    }
    let mut commands = Vec::new();
    for figure in outline.figures {
        let Some((&first, others)) = figure.points.split_first() else {
            continue;
        };
        commands.push(PathCommand::MoveTo(first));
        commands.extend(others.iter().map(|&point| PathCommand::LineTo(point)));
        if figure.closed {
            commands.push(PathCommand::CloseSubpath);
        }
    }
    commands
}

/// Calls `visit` with every part of `path` in order.
fn walk(path: Id, visit: impl Fn(&PathElement)) {
    let Some(outline) = clone_outline(path) else {
        return;
    };
    let origin = (0.0, 0.0);
    for command in commands_of(outline) {
        let (element_type, count, places) = match command {
            PathCommand::MoveTo(end) => (ELEMENT_MOVE_TO, 1, [end, origin, origin]),
            PathCommand::LineTo(end) => (ELEMENT_ADD_LINE_TO, 1, [end, origin, origin]),
            PathCommand::QuadCurveTo(control, end) => (ELEMENT_ADD_QUAD_CURVE_TO, 2, [control, end, origin]),
            PathCommand::CurveTo(first, second, end) => (ELEMENT_ADD_CURVE_TO, 3, [first, second, end]),
            PathCommand::CloseSubpath => (ELEMENT_CLOSE_SUBPATH, 0, [origin; 3]),
        };
        let mut points = places.map(|(x, y)| Point { x, y });
        visit(&PathElement {
            element_type,
            points: if count == 0 {
                std::ptr::null_mut()
            } else {
                points.as_mut_ptr()
            },
        });
    }
}

extern "C" fn path_apply_callback(path: Id, info: usize, function: Option<PathApplierFunction>) {
    if let Some(callback) = function {
        walk(path, |element| callback(info, element));
    }
}

extern "C" fn path_apply_block(path: Id, block: *const BlockHeader) {
    if block.is_null() {
        return;
    }
    let invoke: extern "C" fn(*const BlockHeader, *const PathElement) = unsafe { std::mem::transmute((*block).invoke) };
    walk(path, |element| invoke(block, element));
}
