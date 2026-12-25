//! Extended Core Graphics `CGPath` construction, copying, stroking, dashing, and inspection APIs.
//!
//! Used by `shapes::register` and `context_extras` to expose the remaining `CGPath*` C functions
//! (curves, multi-point/rect batches, relative arcs, transformed/dashed/stroked copies, element
//! enumeration via `CGPathApply`, equality, bounds, emptiness, and rectangle detection).
//!
//! Uses `super::{outline, paths, stroke}`, `crate::apple::graphics::geometry`,
//! `crate::apple_objects::runtime`, and `crate::loader::symbols`.
//!
//! Main parts, in order: element-type and geometry constants, `PathElement` C struct, `register()`,
//! sibling curve/dash helpers, and all 22 `CGPath*` C entry points.

use std::f64::consts::TAU;

use crate::apple::graphics::geometry::{self, Point, Rect, Transform, IDENTITY, NULL_RECT};
use crate::apple_objects::runtime::Id;
use crate::loader::symbols::Registry;

use super::outline::{Figure, Outline, PathCommand};
use super::paths::{
    edit_path, new_path, path_apply, path_bounds, path_contains, path_copy, path_current, path_is_empty, path_state,
};
use super::stroke::{stroke_polygons, Pen};

const ELEMENT_MOVE_TO: i32 = 0;
const ELEMENT_ADD_LINE_TO: i32 = 1;
const ELEMENT_ADD_QUAD_CURVE_TO: i32 = 2;
const ELEMENT_ADD_CURVE_TO: i32 = 3;
const ELEMENT_CLOSE_SUBPATH: i32 = 4;
const COORDINATE_EPSILON: f64 = 1e-6;
const FULL_CIRCLE_EPSILON: f64 = 1e-9;
const HALF_LINE_WIDTH_DIVISOR: f64 = 2.0;

#[repr(C)]
struct PathElement {
    element_type: i32,
    points: *mut Point,
}

type PathApplierFunction = extern "C" fn(usize, *const PathElement);

/// Registers all 22 extended `CGPath*` C functions.
pub(super) fn register(registry: &mut Registry) {
    for (name, function) in [
        ("CGPathAddCurveToPoint", path_add_curve_to_point as usize),
        ("CGPathAddQuadCurveToPoint", path_add_quad_curve_to_point as usize),
        ("CGPathAddLines", path_add_lines as usize),
        ("CGPathAddRects", path_add_rects as usize),
        ("CGPathAddRelativeArc", path_add_relative_arc as usize),
        ("CGPathAddPath", path_add_path as usize),
        ("CGPathCreateCopy", path_create_copy as usize),
        ("CGPathCreateMutableCopy", path_create_mutable_copy as usize),
        (
            "CGPathCreateCopyByTransformingPath",
            path_create_copy_by_transforming as usize,
        ),
        (
            "CGPathCreateMutableCopyByTransformingPath",
            path_create_mutable_copy_by_transforming as usize,
        ),
        ("CGPathCreateWithRect", path_create_with_rect as usize),
        (
            "CGPathCreateWithEllipseInRect",
            path_create_with_ellipse_in_rect as usize,
        ),
        ("CGPathCreateCopyByDashingPath", path_create_copy_by_dashing as usize),
        ("CGPathCreateCopyByStrokingPath", path_create_copy_by_stroking as usize),
        ("CGPathApply", path_apply_callback as usize),
        ("CGPathContainsPoint", path_contains_point as usize),
        ("CGPathEqualToPath", path_equal_to_path as usize),
        ("CGPathGetBoundingBox", path_get_bounding_box as usize),
        ("CGPathGetPathBoundingBox", path_get_path_bounding_box as usize),
        ("CGPathGetCurrentPoint", path_get_current_point as usize),
        ("CGPathIsEmpty", path_is_empty_entry as usize),
        ("CGPathIsRect", path_is_rect as usize),
    ] {
        registry.function(name, function);
    }
}

/// Flattens a cubic Bezier curve from the current point through `(control_one, control_two)` to `end`.
pub(in crate::apple::graphics::drawing) fn append_cubic_curve(
    outline: &mut Outline,
    control_one: (f64, f64),
    control_two: (f64, f64),
    end: (f64, f64),
    map: &dyn Fn((f64, f64)) -> (f64, f64),
    start_user: Option<(f64, f64)>,
) {
    outline.append_cubic_curve(control_one, control_two, end, map, start_user);
}

/// Flattens a quadratic Bezier curve from the current point via `control` to `end` into `outline`.
pub(in crate::apple::graphics::drawing) fn append_quad_curve(
    outline: &mut Outline,
    control: (f64, f64),
    end: (f64, f64),
    map: &dyn Fn((f64, f64)) -> (f64, f64),
    start_user: Option<(f64, f64)>,
) {
    outline.append_quad_curve(control, end, map, start_user);
}

/// Creates a `CGPath` directly from an owned `Outline`.
pub(in crate::apple::graphics::drawing) fn path_from_outline(outline: Outline) -> Id {
    let path = new_path();
    if let Some(state_lock) = path_state(path) {
        *state_lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = outline;
    }
    path
}

/// Computes an outline representing the stroked boundary of `outline` using `pen`.
pub(in crate::apple::graphics::drawing) fn stroked_outline(outline: &Outline, pen: &Pen<'_>) -> Outline {
    let polygons = stroke_polygons(outline, pen);
    let mut commands = Vec::new();
    let figures: Vec<Figure> = polygons
        .into_iter()
        .filter(|polygon| polygon.len() >= 3)
        .map(|points| {
            commands.push(PathCommand::MoveTo(points[0]));
            for &point in &points[1..] {
                commands.push(PathCommand::LineTo(point));
            }
            commands.push(PathCommand::CloseSubpath);
            Figure { points, closed: true }
        })
        .collect();
    Outline { figures, commands }
}

pub(super) fn clone_outline(path: Id) -> Option<Outline> {
    let state_lock = path_state(path)?;
    Some(
        state_lock
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone(),
    )
}

fn read_transform(matrix: *const Transform) -> Transform {
    if matrix.is_null() {
        IDENTITY
    } else {
        unsafe { *matrix }
    }
}

fn dash_outline(outline: &Outline, phase: f64, lengths: &[f64]) -> Outline {
    let total_pattern: f64 = lengths.iter().copied().sum();
    if total_pattern <= 0.0 || lengths.iter().any(|&length| length < 0.0) {
        return outline.clone();
    }
    let mut output = Outline::default();
    for figure in &outline.figures {
        if figure.points.len() < 2 {
            continue;
        }
        let mut segment_points = figure.points.clone();
        if figure.closed {
            segment_points.push(figure.points[0]);
        }
        let mut offset = phase.rem_euclid(total_pattern);
        let mut pattern_index = 0usize;
        while offset >= lengths[pattern_index] && lengths[pattern_index] > 0.0 {
            offset -= lengths[pattern_index];
            pattern_index = (pattern_index + 1) % lengths.len();
        }
        let mut remaining_in_dash = (lengths[pattern_index] - offset).max(0.0);
        let mut drawing = pattern_index.is_multiple_of(2);

        for pair in segment_points.windows(2) {
            let (mut x0, mut y0) = pair[0];
            let (x1, y1) = pair[1];
            let mut segment_length = (x1 - x0).hypot(y1 - y0);
            while segment_length > COORDINATE_EPSILON {
                let step = remaining_in_dash.min(segment_length);
                let ratio = step / segment_length;
                let next_x = x0 + (x1 - x0) * ratio;
                let next_y = y0 + (y1 - y0) * ratio;
                if drawing && step > 0.0 {
                    output.move_to((x0, y0));
                    output.line_to((next_x, next_y));
                }
                x0 = next_x;
                y0 = next_y;
                segment_length -= step;
                remaining_in_dash -= step;
                if remaining_in_dash <= COORDINATE_EPSILON {
                    pattern_index = (pattern_index + 1) % lengths.len();
                    remaining_in_dash = lengths[pattern_index];
                    drawing = pattern_index.is_multiple_of(2);
                }
            }
        }
    }
    output
}

extern "C" fn path_add_curve_to_point(
    path: Id,
    matrix: *const Transform,
    control_one_x: f64,
    control_one_y: f64,
    control_two_x: f64,
    control_two_y: f64,
    x: f64,
    y: f64,
) {
    let inverse = geometry::invert(read_transform(matrix));
    edit_path("CGPathAddCurveToPoint", path, matrix, |outline, map| {
        let start = outline
            .current()
            .and_then(|point| inverse.map(|inv| geometry::apply(inv, point.0, point.1)));
        append_cubic_curve(
            outline,
            (control_one_x, control_one_y),
            (control_two_x, control_two_y),
            (x, y),
            map,
            start,
        );
    });
}

extern "C" fn path_add_quad_curve_to_point(
    path: Id,
    matrix: *const Transform,
    control_x: f64,
    control_y: f64,
    x: f64,
    y: f64,
) {
    let inverse = geometry::invert(read_transform(matrix));
    edit_path("CGPathAddQuadCurveToPoint", path, matrix, |outline, map| {
        let start = outline
            .current()
            .and_then(|point| inverse.map(|inv| geometry::apply(inv, point.0, point.1)));
        append_quad_curve(outline, (control_x, control_y), (x, y), map, start);
    });
}

extern "C" fn path_add_lines(path: Id, matrix: *const Transform, points: *const Point, count: usize) {
    if points.is_null() || count == 0 {
        return;
    }
    let slice = unsafe { std::slice::from_raw_parts(points, count) };
    edit_path("CGPathAddLines", path, matrix, |outline, map| {
        outline.move_to(map((slice[0].x, slice[0].y)));
        for point in &slice[1..] {
            outline.line_to(map((point.x, point.y)));
        }
    });
}

extern "C" fn path_add_rects(path: Id, matrix: *const Transform, rects: *const Rect, count: usize) {
    if rects.is_null() || count == 0 {
        return;
    }
    let slice = unsafe { std::slice::from_raw_parts(rects, count) };
    edit_path("CGPathAddRects", path, matrix, |outline, map| {
        for &rect in slice {
            outline.rect(rect, map);
        }
    });
}

extern "C" fn path_add_relative_arc(
    path: Id,
    matrix: *const Transform,
    x: f64,
    y: f64,
    radius: f64,
    start_angle: f64,
    delta: f64,
) {
    if delta.abs() <= FULL_CIRCLE_EPSILON {
        edit_path("CGPathAddRelativeArc", path, matrix, |outline, map| {
            let point = map((x + radius * start_angle.cos(), y + radius * start_angle.sin()));
            if outline.current().is_none() {
                outline.move_to(point);
            } else {
                outline.line_to(point);
            }
        });
        return;
    }
    let clamped_delta = delta.clamp(-TAU, TAU);
    let clockwise = clamped_delta < 0.0;
    let end_angle = start_angle + clamped_delta;
    edit_path("CGPathAddRelativeArc", path, matrix, |outline, map| {
        outline.arc((x, y), radius, start_angle, end_angle, clockwise, map);
    });
}

extern "C" fn path_add_path(target: Id, matrix: *const Transform, source: Id) {
    let Some(other) = clone_outline(source) else {
        return;
    };
    edit_path("CGPathAddPath", target, matrix, |outline, map| {
        outline.append(&other, map);
    });
}

extern "C" fn path_create_copy(path: Id) -> Id {
    if path == 0 || path_state(path).is_none() {
        return 0;
    }
    path_copy(path)
}

extern "C" fn path_create_mutable_copy(path: Id) -> Id {
    path_create_copy(path)
}

extern "C" fn path_create_copy_by_transforming(path: Id, transform: *const Transform) -> Id {
    let copy = path_create_copy(path);
    if copy != 0 && !transform.is_null() {
        path_apply(copy, unsafe { *transform });
    }
    copy
}

extern "C" fn path_create_mutable_copy_by_transforming(path: Id, transform: *const Transform) -> Id {
    path_create_copy_by_transforming(path, transform)
}

extern "C" fn path_create_with_rect(rect: Rect, transform: *const Transform) -> Id {
    let path = new_path();
    edit_path("CGPathCreateWithRect", path, transform, |outline, map| {
        outline.rect(rect, map);
    });
    path
}

extern "C" fn path_create_with_ellipse_in_rect(rect: Rect, transform: *const Transform) -> Id {
    let path = new_path();
    edit_path("CGPathCreateWithEllipseInRect", path, transform, |outline, map| {
        outline.ellipse(rect, map);
    });
    path
}

extern "C" fn path_create_copy_by_dashing(
    path: Id,
    transform: *const Transform,
    phase: f64,
    lengths: *const f64,
    count: usize,
) -> Id {
    let Some(outline) = clone_outline(path) else {
        return 0;
    };
    let dashed = if lengths.is_null() || count == 0 {
        outline
    } else {
        let slice = unsafe { std::slice::from_raw_parts(lengths, count) };
        dash_outline(&outline, phase, slice)
    };
    let result = path_from_outline(dashed);
    if !transform.is_null() {
        path_apply(result, unsafe { *transform });
    }
    result
}

extern "C" fn path_create_copy_by_stroking(
    path: Id,
    transform: *const Transform,
    line_width: f64,
    line_cap: i32,
    line_join: i32,
    miter_limit: f64,
) -> Id {
    let Some(outline) = clone_outline(path) else {
        return 0;
    };
    let pen = Pen {
        half: (line_width.max(0.0)) / HALF_LINE_WIDTH_DIVISOR,
        cap: line_cap,
        join: line_join,
        miter_limit,
        dash: None,
    };
    let result = path_from_outline(stroked_outline(&outline, &pen));
    if !transform.is_null() {
        path_apply(result, unsafe { *transform });
    }
    result
}

extern "C" fn path_apply_callback(path: Id, info: usize, function: Option<PathApplierFunction>) {
    let Some(callback) = function else {
        return;
    };
    let Some(outline) = clone_outline(path) else {
        return;
    };
    if !outline.commands.is_empty() {
        for command in outline.commands {
            match command {
                PathCommand::MoveTo((x, y)) => {
                    let mut points = [Point { x, y }];
                    let element = PathElement {
                        element_type: ELEMENT_MOVE_TO,
                        points: points.as_mut_ptr(),
                    };
                    callback(info, &element);
                }
                PathCommand::LineTo((x, y)) => {
                    let mut points = [Point { x, y }];
                    let element = PathElement {
                        element_type: ELEMENT_ADD_LINE_TO,
                        points: points.as_mut_ptr(),
                    };
                    callback(info, &element);
                }
                PathCommand::QuadCurveTo(control, end) => {
                    let mut points = [
                        Point {
                            x: control.0,
                            y: control.1,
                        },
                        Point { x: end.0, y: end.1 },
                    ];
                    let element = PathElement {
                        element_type: ELEMENT_ADD_QUAD_CURVE_TO,
                        points: points.as_mut_ptr(),
                    };
                    callback(info, &element);
                }
                PathCommand::CurveTo(control_one, control_two, end) => {
                    let mut points = [
                        Point {
                            x: control_one.0,
                            y: control_one.1,
                        },
                        Point {
                            x: control_two.0,
                            y: control_two.1,
                        },
                        Point { x: end.0, y: end.1 },
                    ];
                    let element = PathElement {
                        element_type: ELEMENT_ADD_CURVE_TO,
                        points: points.as_mut_ptr(),
                    };
                    callback(info, &element);
                }
                PathCommand::CloseSubpath => {
                    let element = PathElement {
                        element_type: ELEMENT_CLOSE_SUBPATH,
                        points: std::ptr::null_mut(),
                    };
                    callback(info, &element);
                }
            }
        }
        return;
    }
    for figure in outline.figures {
        if figure.points.is_empty() {
            continue;
        }
        let mut first = Point {
            x: figure.points[0].0,
            y: figure.points[0].1,
        };
        let move_element = PathElement {
            element_type: ELEMENT_MOVE_TO,
            points: &mut first,
        };
        callback(info, &move_element);
        for &(x, y) in &figure.points[1..] {
            let mut next = Point { x, y };
            let line_element = PathElement {
                element_type: ELEMENT_ADD_LINE_TO,
                points: &mut next,
            };
            callback(info, &line_element);
        }
        if figure.closed {
            let close_element = PathElement {
                element_type: ELEMENT_CLOSE_SUBPATH,
                points: std::ptr::null_mut(),
            };
            callback(info, &close_element);
        }
    }
}

extern "C" fn path_contains_point(path: Id, matrix: *const Transform, point: Point, even_odd: bool) -> bool {
    let mapped = if matrix.is_null() {
        point
    } else {
        let Some(inverse) = geometry::invert(unsafe { *matrix }) else {
            return false;
        };
        let (x, y) = geometry::apply(inverse, point.x, point.y);
        Point { x, y }
    };
    path_contains(path, mapped, even_odd)
}

extern "C" fn path_equal_to_path(first: Id, second: Id) -> bool {
    if first == second {
        return true;
    }
    let (Some(left), Some(right)) = (clone_outline(first), clone_outline(second)) else {
        return false;
    };
    if left.figures.len() != right.figures.len() {
        return false;
    }
    left.figures.iter().zip(right.figures.iter()).all(|(a, b)| {
        a.closed == b.closed
            && a.points.len() == b.points.len()
            && a.points
                .iter()
                .zip(b.points.iter())
                .all(|(p, q)| (p.0 - q.0).abs() <= COORDINATE_EPSILON && (p.1 - q.1).abs() <= COORDINATE_EPSILON)
    })
}

extern "C" fn path_get_bounding_box(path: Id) -> Rect {
    if path_is_empty(path) {
        return NULL_RECT;
    }
    let Some(outline) = clone_outline(path) else {
        return NULL_RECT;
    };
    let (mut min_x, mut min_y, mut max_x, mut max_y) =
        (f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY);
    let mut include = |(x, y): (f64, f64)| {
        min_x = min_x.min(x);
        min_y = min_y.min(y);
        max_x = max_x.max(x);
        max_y = max_y.max(y);
    };
    for figure in &outline.figures {
        for &point in &figure.points {
            include(point);
        }
    }
    for &command in &outline.commands {
        match command {
            PathCommand::MoveTo(point) | PathCommand::LineTo(point) => include(point),
            PathCommand::QuadCurveTo(control, end) => {
                include(control);
                include(end);
            }
            PathCommand::CurveTo(control_one, control_two, end) => {
                include(control_one);
                include(control_two);
                include(end);
            }
            PathCommand::CloseSubpath => {}
        }
    }
    if min_x.is_infinite() {
        NULL_RECT
    } else {
        Rect::new(min_x, min_y, max_x - min_x, max_y - min_y)
    }
}

extern "C" fn path_get_path_bounding_box(path: Id) -> Rect {
    if path_is_empty(path) {
        return NULL_RECT;
    }
    path_bounds(path)
}

extern "C" fn path_get_current_point(path: Id) -> Point {
    path_current(path).unwrap_or_default()
}

extern "C" fn path_is_empty_entry(path: Id) -> bool {
    path_is_empty(path)
}

extern "C" fn path_is_rect(path: Id, rect_out: *mut Rect) -> bool {
    let Some(outline) = clone_outline(path) else {
        return false;
    };
    if outline.figures.len() != 1 {
        return false;
    }
    let figure = &outline.figures[0];
    let mut corners = figure.points.clone();
    if corners.len() == 5 {
        let first = corners[0];
        let last = corners[4];
        if (first.0 - last.0).abs() <= COORDINATE_EPSILON && (first.1 - last.1).abs() <= COORDINATE_EPSILON {
            corners.pop();
        }
    }
    if corners.len() != 4 {
        return false;
    }
    let (mut min_x, mut min_y, mut max_x, mut max_y) =
        (f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY);
    for &(x, y) in &corners {
        min_x = min_x.min(x);
        min_y = min_y.min(y);
        max_x = max_x.max(x);
        max_y = max_y.max(y);
    }
    let is_axis_aligned = (0..4).all(|i| {
        let first_corner = corners[i];
        let second_corner = corners[(i + 1) % 4];
        let horizontal = (first_corner.1 - second_corner.1).abs() <= COORDINATE_EPSILON;
        let vertical = (first_corner.0 - second_corner.0).abs() <= COORDINATE_EPSILON;
        let on_box = ((first_corner.0 - min_x).abs() <= COORDINATE_EPSILON
            || (first_corner.0 - max_x).abs() <= COORDINATE_EPSILON)
            && ((first_corner.1 - min_y).abs() <= COORDINATE_EPSILON
                || (first_corner.1 - max_y).abs() <= COORDINATE_EPSILON);
        (horizontal || vertical) && on_box
    });
    if !is_axis_aligned {
        return false;
    }
    if !rect_out.is_null() {
        unsafe { *rect_out = Rect::new(min_x, min_y, max_x - min_x, max_y - min_y) };
    }
    true
}
