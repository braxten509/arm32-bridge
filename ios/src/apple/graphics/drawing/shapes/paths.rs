//! Mutable CGPath objects, UIBezierPath helpers, and CAShapeLayer path drawing.
//!
//! Used by `apple::graphics::bezier`, `apple::graphics::layers`, `drawing/render`,
//! `shapes::canvas_drawing`, and `shapes/mod.rs` registration. Uses `shapes::outline::Outline`,
//! `apple::core_data::changes`, `apple::graphics::layers`, and `drawing`'s `Canvas`.
//!
//! Main parts, in order: curve-flattening constant, `StrokeStyle`, public `UIBezierPath` and
//! `CAShapeLayer` path APIs, drawing-internal `draw_path_on()`, `register()`, and `CGPath` C
//! entry points.

use std::sync::Mutex;

use crate::apple::core_data::changes;
use crate::apple::graphics::geometry::{self, Point, Rect, Transform, IDENTITY};
use crate::apple::graphics::layers;
use crate::apple_objects::runtime::Id;
use crate::loader::symbols::Registry;

use super::super::pdf::{keep_shape, ShapePaint};
use super::super::{canvas, classes, complain, state, wrap, Canvas};
use super::outline::{Outline, PathCommand};

/// Number of line segments used to flatten a cubic Bezier curve.
const CUBIC_CURVE_STEPS: usize = 24;

/// How UIBezierPath strokes: its width, CGLineCap, CGLineJoin, miter limit
/// and dash (phase, lengths).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct StrokeStyle {
    pub width: f64,
    pub cap: i32,
    pub join: i32,
    pub miter_limit: f64,
    pub dash: Option<(f64, Vec<f64>)>,
}

/// A new empty CGPath.
pub fn new_path() -> Id {
    path_create_mutable()
}

/// Moves the path's current point to `point`.
pub fn path_move(path: Id, point: Point) {
    edit(path, |outline| outline.move_to((point.x, point.y)));
}

/// Appends a straight segment to `point`.
pub fn path_line(path: Id, point: Point) {
    edit(path, |outline| outline.line_to((point.x, point.y)));
}

/// A cubic curve from the current point, flattened into short lines.
pub fn path_curve(path: Id, control1: Point, control2: Point, end: Point) {
    edit(path, |outline| {
        let Some((x0, y0)) = outline.current() else {
            outline.move_to((end.x, end.y));
            return;
        };
        outline.commands.push(PathCommand::CurveTo(
            (control1.x, control1.y),
            (control2.x, control2.y),
            (end.x, end.y),
        ));
        for i in 1..=CUBIC_CURVE_STEPS {
            let progress = i as f64 / CUBIC_CURVE_STEPS as f64;
            let inverse = 1.0 - progress;
            let (weight0, weight1, weight2, weight3) = (
                inverse * inverse * inverse,
                3.0 * inverse * inverse * progress,
                3.0 * inverse * progress * progress,
                progress * progress * progress,
            );
            outline.push_flattened_point((
                weight0 * x0 + weight1 * control1.x + weight2 * control2.x + weight3 * end.x,
                weight0 * y0 + weight1 * control1.y + weight2 * control2.y + weight3 * end.y,
            ));
        }
    });
}

/// Appends a quadratic Bezier curve from the current point via `control` to `end`.
pub fn path_quad(path: Id, control: Point, end: Point) {
    edit(path, |outline| {
        let Some((x0, y0)) = outline.current() else {
            outline.move_to((end.x, end.y));
            return;
        };
        outline
            .commands
            .push(PathCommand::QuadCurveTo((control.x, control.y), (end.x, end.y)));
        let control1 = (x0 + 2.0 / 3.0 * (control.x - x0), y0 + 2.0 / 3.0 * (control.y - y0));
        let control2 = (
            end.x + 2.0 / 3.0 * (control.x - end.x),
            end.y + 2.0 / 3.0 * (control.y - end.y),
        );
        for i in 1..=CUBIC_CURVE_STEPS {
            let progress = i as f64 / CUBIC_CURVE_STEPS as f64;
            let inverse = 1.0 - progress;
            let (weight0, weight1, weight2, weight3) = (
                inverse * inverse * inverse,
                3.0 * inverse * inverse * progress,
                3.0 * inverse * progress * progress,
                progress * progress * progress,
            );
            outline.push_flattened_point((
                weight0 * x0 + weight1 * control1.0 + weight2 * control2.0 + weight3 * end.x,
                weight0 * y0 + weight1 * control1.1 + weight2 * control2.1 + weight3 * end.y,
            ));
        }
    });
}

/// Appends a circular arc around `center` from `start` to `end`.
pub fn path_arc(path: Id, center: Point, radius: f64, start: f64, end: f64, clockwise: bool) {
    edit(path, |outline| {
        outline.arc((center.x, center.y), radius, start, end, clockwise, &|point| point)
    });
}

/// Closes the current subpath.
pub fn path_close(path: Id) {
    edit(path, |outline| outline.close());
}

/// Appends a closed rectangle subpath.
pub fn path_rect(path: Id, rect: Rect) {
    edit(path, |outline| outline.rect(rect, &|point| point));
}

/// Appends a closed ellipse subpath inscribed in `rect`.
pub fn path_oval(path: Id, rect: Rect) {
    edit(path, |outline| outline.ellipse(rect, &|point| point));
}

/// A rectangle with round corners (the radius at most half the shorter side).
pub fn path_rounded_rect(path: Id, rect: Rect, radius: f64) {
    edit(path, |outline| outline.rounded_rect(rect, radius, &|point| point));
}

/// Adds a box with round corners as `CGPathAddRoundedRect` does: from the middle of its right side, with the x axis
/// turning towards the y axis.
pub fn path_round_box(path: Id, rect: Rect, radius: f64) {
    edit(path, |outline| {
        outline.elliptical_rounded_rect(rect, (radius, radius), &|point| point)
    });
}

/// Returns the current point of `path`, if any.
pub fn path_current(path: Id) -> Option<Point> {
    let state_lock = path_state(path)?;
    let current = state_lock
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .current();
    current.map(|(x, y)| Point { x, y })
}

/// Returns `true` when `path` is invalid or has no figures.
pub fn path_is_empty(path: Id) -> bool {
    path_state(path).is_none_or(|state_lock| {
        state_lock
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .figures
            .is_empty()
    })
}

/// The smallest rectangle holding the path's points.
pub fn path_bounds(path: Id) -> Rect {
    let Some(state_lock) = path_state(path) else {
        return Rect::default();
    };
    let outline = state_lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let mut x0 = f64::INFINITY;
    let mut x1 = f64::NEG_INFINITY;
    let mut y0 = f64::INFINITY;
    let mut y1 = f64::NEG_INFINITY;
    let mut any = false;
    for figure in &outline.figures {
        for &(x, y) in &figure.points {
            x0 = x0.min(x);
            x1 = x1.max(x);
            y0 = y0.min(y);
            y1 = y1.max(y);
            any = true;
        }
    }
    if !any {
        return Rect::default();
    }
    Rect::new(x0, y0, x1 - x0, y1 - y0)
}

/// The path's points, one list per figure (curves already in short lines;
/// a closed figure ends back at its start).
pub fn path_points(path: Id) -> Vec<Vec<Point>> {
    let Some(state_lock) = path_state(path) else {
        return Vec::new();
    };
    let outline = state_lock
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .clone();
    outline
        .figures
        .iter()
        .map(|figure| {
            let mut points: Vec<Point> = figure.points.iter().map(|&(x, y)| Point { x, y }).collect();
            if let (true, Some(&first)) = (figure.closed, points.first()) {
                points.push(first);
            }
            points
        })
        .collect()
}

/// Returns a new mutable copy of `path`.
pub fn path_copy(path: Id) -> Id {
    let copy = new_path();
    if let Some(state_lock) = path_state(path) {
        let outline = state_lock
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone();
        edit(copy, |target| *target = outline);
    }
    copy
}

/// Moves every point of the path by `transform`.
pub fn path_apply(path: Id, transform: Transform) {
    edit(path, |outline| {
        for figure in &mut outline.figures {
            for point in &mut figure.points {
                *point = geometry::apply(transform, point.0, point.1);
            }
        }
        for command in &mut outline.commands {
            match command {
                PathCommand::MoveTo(point) | PathCommand::LineTo(point) => {
                    *point = geometry::apply(transform, point.0, point.1);
                }
                PathCommand::QuadCurveTo(control, end) => {
                    *control = geometry::apply(transform, control.0, control.1);
                    *end = geometry::apply(transform, end.0, end.1);
                }
                PathCommand::CurveTo(control_one, control_two, end) => {
                    *control_one = geometry::apply(transform, control_one.0, control_one.1);
                    *control_two = geometry::apply(transform, control_two.0, control_two.1);
                    *end = geometry::apply(transform, end.0, end.1);
                }
                PathCommand::CloseSubpath => {}
            }
        }
    });
}

/// Appends all figures from `other` onto `path`.
pub fn path_append(path: Id, other: Id) {
    let Some(source) = path_state(other).map(|state_lock| {
        state_lock
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }) else {
        return;
    };
    edit(path, |outline| outline.append(&source, &|point| point));
}

/// Whether the point is inside the filled path.
pub fn path_contains(path: Id, point: Point, even_odd: bool) -> bool {
    let Some(state_lock) = path_state(path) else {
        return false;
    };
    let outline = state_lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let mut winding = 0;
    for figure in &outline.figures {
        let count = figure.points.len();
        if count < 2 {
            continue;
        }
        let mut previous = figure.points[count - 1];
        for &current in &figure.points {
            let ((x0, y0), (x1, y1)) = (previous, current);
            previous = current;
            if (y0 <= point.y && point.y < y1) || (y1 <= point.y && point.y < y0) {
                let x = x0 + (point.y - y0) * (x1 - x0) / (y1 - y0);
                if x > point.x {
                    winding += if y1 > y0 { 1 } else { -1 };
                }
            }
        }
    }
    if even_odd {
        winding % 2 != 0
    } else {
        winding != 0
    }
}

/// -[UIBezierPath fill]: the path added to the context's and filled with
/// its fill colour (CGContextAddPath, CGContextFillPath).
pub fn fill_path_in(context: Id, path: Id, even_odd: bool) {
    let paint = ShapePaint {
        even_odd,
        ..ShapePaint::FILL
    };
    if keep_shape("-[UIBezierPath fill]", context, paint, |surface| {
        take_path_with(surface, path)
    }) {
        return;
    }
    if let Some(mut surface) = canvas("-[UIBezierPath fill]", context) {
        let outline = take_path_with(&mut surface, path);
        surface.shadowed(
            |target| target.outline_area(&outline, false),
            |target, by| target.fill_outline(&outline.moved(by), even_odd),
        );
    }
}

/// -[UIBezierPath stroke]: the path added to the context's and stroked with
/// its stroke colour and the path's own line settings.
pub fn stroke_path_in(context: Id, path: Id, style: &StrokeStyle) {
    let kept = keep_shape("-[UIBezierPath stroke]", context, ShapePaint::STROKE, |surface| {
        surface.set_stroke_style(style);
        take_path_with(surface, path)
    });
    if kept {
        return;
    }
    if let Some(mut surface) = canvas("-[UIBezierPath stroke]", context) {
        let outline = take_path_with(&mut surface, path);
        let saved = surface.state.clone();
        surface.set_stroke_style(style);
        surface.shadowed(
            |target| target.outline_area(&outline, true),
            |target, by| target.stroke_outline(&outline.moved(by)),
        );
        surface.state = saved;
    }
}

/// -[UIBezierPath addClip]: the path added to the context's and clipped to.
pub fn clip_path_in(context: Id, path: Id, even_odd: bool) {
    if let Some(mut surface) = canvas("-[UIBezierPath addClip]", context) {
        let outline = take_path_with(&mut surface, path);
        surface.clip_to(&outline, even_odd);
    }
}

/// Fills and strokes a CGPath (in the context's user space): `fill` and
/// `stroke` colours (straight RGBA) and the line width; None leaves that out.
pub(in crate::apple::graphics::drawing) fn draw_path_on(
    surface: &mut Canvas,
    path: Id,
    fill: Option<[f64; 4]>,
    stroke: Option<([f64; 4], &StrokeStyle)>,
    even_odd: bool,
) {
    let Some(state_lock) = path_state(path) else { return };
    let source = state_lock
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .clone();
    let mut outline = Outline::default();
    outline.append(&source, &surface.to_device());
    if let Some(color) = fill {
        let saved = surface.state.fill;
        surface.state.fill = color;
        surface.fill_outline(&outline, even_odd);
        surface.state.fill = saved;
    }
    if let Some((color, style)) = stroke {
        // A shape layer's own line settings, not the context's.
        let saved = surface.state.clone();
        surface.state.stroke = color;
        surface.set_stroke_style(style);
        surface.stroke_outline(&outline);
        surface.state = saved;
    }
}

/// Returns the locked outline storage backing a `CGPath` object.
pub(super) fn path_state(path: Id) -> Option<&'static Mutex<Outline>> {
    state::<Mutex<Outline>>(path, classes().path)
}

/// Registers Core Graphics `CGPath` C functions.
pub(super) fn register(registry: &mut Registry) {
    for (name, function) in [
        ("CGPathCreateMutable", path_create_mutable as usize),
        ("CGPathRetain", path_retain as usize),
        ("CGPathRelease", path_release as usize),
        ("CGPathMoveToPoint", path_move_to_point as usize),
        ("CGPathAddLineToPoint", path_add_line_to_point as usize),
        ("CGPathAddArcToPoint", path_add_arc_to_point as usize),
        ("CGPathAddArc", path_add_arc as usize),
        ("CGPathAddRect", path_add_rect as usize),
        ("CGPathAddRoundedRect", path_add_rounded_rect as usize),
        ("CGPathAddEllipseInRect", path_add_ellipse_in_rect as usize),
        ("CGPathCloseSubpath", path_close_subpath as usize),
    ] {
        registry.function(name, function);
    }
}

/// Marks the layers drawing `path` as changed (`core_data::changes`).
fn mark_holders(path: Id) {
    for layer in layers::path_holders(path) {
        changes::changed(layer);
    }
}

/// Paths aren't counted (`shared::counted` keeps its classes few): a released
/// path stays usable, which is harmless as nothing here keeps one.
extern "C" fn path_create_mutable() -> Id {
    wrap(classes().path, Mutex::new(Outline::default()))
}

extern "C" fn path_retain(path: Id) -> Id {
    path
}

extern "C" fn path_release(_path: Id) {}

/// Edits a CGPath; points pass through its optional transform `matrix`.
pub(super) fn edit_path(
    function: &str,
    path: Id,
    matrix: *const Transform,
    work: impl FnOnce(&mut Outline, &dyn Fn((f64, f64)) -> (f64, f64)),
) {
    let Some(state_lock) = path_state(path) else {
        complain(function, "path", path);
        return;
    };
    let transform = if matrix.is_null() { IDENTITY } else { unsafe { *matrix } };
    work(
        &mut state_lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner()),
        &|(x, y)| geometry::apply(transform, x, y),
    );
    // A path installed on a CAShapeLayer (or used by a shadow) that the game
    // edits in place changes what is drawn: mark its layers after the edit.
    mark_holders(path);
}

fn edit(path: Id, work: impl FnOnce(&mut Outline)) {
    if let Some(state_lock) = path_state(path) {
        work(&mut state_lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner()));
        // A path installed on a CAShapeLayer (or used by a shadow) that the
        // game edits in place changes what is drawn: mark its layers after
        // the edit (a path only built to draw with marks nothing).
        mark_holders(path);
    }
}

/// The context's path with a CGPath added to it (CGContextAddPath), taken
/// out of the context: what UIBezierPath fills, strokes or clips to.
fn take_path_with(surface: &mut Canvas, path: Id) -> Outline {
    let mut outline = std::mem::take(&mut surface.path);
    if let Some(state_lock) = path_state(path) {
        let source = state_lock
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone();
        outline.append(&source, &surface.to_device());
    }
    outline
}

extern "C" fn path_move_to_point(path: Id, matrix: *const Transform, x: f64, y: f64) {
    edit_path("CGPathMoveToPoint", path, matrix, |outline, map| {
        outline.move_to(map((x, y)))
    });
}

extern "C" fn path_add_line_to_point(path: Id, matrix: *const Transform, x: f64, y: f64) {
    edit_path("CGPathAddLineToPoint", path, matrix, |outline, map| {
        outline.line_to(map((x, y)))
    });
}

extern "C" fn path_add_arc_to_point(
    path: Id,
    matrix: *const Transform,
    x1: f64,
    y1: f64,
    x2: f64,
    y2: f64,
    radius: f64,
) {
    let inverse = if matrix.is_null() {
        Some(IDENTITY)
    } else {
        geometry::invert(unsafe { *matrix })
    };
    let Some(inverse) = inverse else { return };
    edit_path("CGPathAddArcToPoint", path, matrix, |outline, map| {
        outline.arc_to_point((x1, y1), (x2, y2), radius, map, &|(x, y)| {
            geometry::apply(inverse, x, y)
        })
    });
}

extern "C" fn path_add_arc(
    path: Id,
    matrix: *const Transform,
    x: f64,
    y: f64,
    radius: f64,
    start: f64,
    end: f64,
    clockwise: bool,
) {
    edit_path("CGPathAddArc", path, matrix, |outline, map| {
        outline.arc((x, y), radius, start, end, clockwise, map)
    });
}

extern "C" fn path_add_rect(path: Id, matrix: *const Transform, rect: Rect) {
    edit_path("CGPathAddRect", path, matrix, |outline, map| outline.rect(rect, map));
}

pub(super) extern "C" fn path_add_rounded_rect(
    path: Id,
    matrix: *const Transform,
    rect: Rect,
    corner_width: f64,
    corner_height: f64,
) {
    edit_path("CGPathAddRoundedRect", path, matrix, |outline, map| {
        if corner_width > 0.0 && corner_height > 0.0 {
            outline.elliptical_rounded_rect(rect, (corner_width, corner_height), map);
        } else {
            outline.rect(rect, map);
        }
    });
}

extern "C" fn path_add_ellipse_in_rect(path: Id, matrix: *const Transform, rect: Rect) {
    edit_path("CGPathAddEllipseInRect", path, matrix, |outline, map| {
        outline.ellipse(rect, map)
    });
}

extern "C" fn path_close_subpath(path: Id) {
    edit_path("CGPathCloseSubpath", path, std::ptr::null(), |outline, _| {
        outline.close()
    });
}
