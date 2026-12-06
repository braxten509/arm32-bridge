//! Path stroke expansion with dashes, line caps, and corner joins.
//!
//! Used by `shapes::canvas_drawing` (and `shapes_tests`) to expand a user-space `Outline` into
//! consistently wound polygons representing line bands, round/square caps, miter/round/bevel
//! joins, and dash segments. Uses `shapes::outline::Outline`.
//!
//! Main parts, in order: geometry and cap/join constants, `Pen` configuration struct,
//! `stroke_polygons()` and `oriented_edges()`, and polyline/dash expansion helpers.

use std::f64::consts::TAU;

use super::outline::Outline;

/// Numeric tolerances for duplicate vertices, collinear joins, and sharp miters.
const POINT_EPSILON: f64 = 1e-12;
const COLLINEAR_EPSILON: f64 = 1e-9;
const MITER_SQUARED_EPSILON: f64 = 1e-24;

/// Polygon segments approximating round caps and round joins.
const CIRCLE_SEGMENTS: usize = 16;

/// `CGLineCap` and `CGLineJoin` enum values.
const LINE_CAP_ROUND: i32 = 1;
const LINE_CAP_SQUARE: i32 = 2;
const LINE_JOIN_MITER: i32 = 0;
const LINE_JOIN_ROUND: i32 = 1;

/// How a stroke is drawn, in user space: half its width, CGLineCap (butt
/// 0, round 1, square 2), CGLineJoin (miter 0, round 1, bevel 2), the miter
/// limit and the dash (phase, lengths on and off).
pub(in crate::apple::graphics::drawing) struct Pen<'a> {
    pub half: f64,
    pub cap: i32,
    pub join: i32,
    pub miter_limit: f64,
    pub dash: Option<&'a (f64, Vec<f64>)>,
}

/// The polygons a stroke of the outline covers: a band along each line, the
/// joins at its corners and the caps at open ends (dashes cut into pieces
/// with caps of their own). Filled nonzero once all turn the same way,
/// they are the stroke.
pub(super) fn stroke_polygons(outline: &Outline, pen: &Pen) -> Vec<Vec<(f64, f64)>> {
    let mut polygons = Vec::new();
    for figure in &outline.figures {
        let mut points = figure.points.clone();
        points.dedup_by(|first, second| same(*first, *second));
        if figure.closed && points.len() > 1 && same(points[0], points[points.len() - 1]) {
            points.pop();
        }
        let closed = figure.closed && points.len() > 2;
        match pen.dash {
            Some(dash) => dashed(&points, closed, dash)
                .into_iter()
                .for_each(|piece| stroke_line(&piece, false, pen, &mut polygons)),
            None => stroke_line(&points, closed, pen, &mut polygons),
        }
    }
    polygons
}

/// Polygons (points in device space) as edges all turning the same way.
pub(super) fn oriented_edges(polygons: &[Vec<(f64, f64)>]) -> Vec<((f64, f64), (f64, f64))> {
    let mut edges = Vec::new();
    for points in polygons {
        let count = points.len();
        let area: f64 = (0..count)
            .map(|i| points[i].0 * points[(i + 1) % count].1 - points[(i + 1) % count].0 * points[i].1)
            .sum();
        for i in 0..count {
            let (start, end) = (points[i], points[(i + 1) % count]);
            edges.push(if area >= 0.0 { (start, end) } else { (end, start) });
        }
    }
    edges
}

fn same(first: (f64, f64), second: (f64, f64)) -> bool {
    (first.0 - second.0).abs() < POINT_EPSILON && (first.1 - second.1).abs() < POINT_EPSILON
}

fn unit(start: (f64, f64), end: (f64, f64)) -> Option<(f64, f64)> {
    let (delta_x, delta_y) = (end.0 - start.0, end.1 - start.1);
    let length = (delta_x * delta_x + delta_y * delta_y).sqrt();
    (length > POINT_EPSILON).then(|| (delta_x / length, delta_y / length))
}

/// A circle of `radius` around `center` as a polygon.
fn circle(center: (f64, f64), radius: f64) -> Vec<(f64, f64)> {
    (0..CIRCLE_SEGMENTS)
        .map(|i| TAU * i as f64 / CIRCLE_SEGMENTS as f64)
        .map(|angle| (center.0 + radius * angle.cos(), center.1 + radius * angle.sin()))
        .collect()
}

/// One polyline's stroke polygons.
fn stroke_line(points: &[(f64, f64)], closed: bool, pen: &Pen, out: &mut Vec<Vec<(f64, f64)>>) {
    let mut points = points.to_vec();
    points.dedup_by(|first, second| same(*first, *second));
    let (count, half) = (points.len(), pen.half);
    if count < 2 {
        // A lone point: a dot for round and square caps.
        if let (Some(&point), LINE_CAP_ROUND | LINE_CAP_SQUARE) = (points.first(), pen.cap) {
            out.push(if pen.cap == LINE_CAP_ROUND {
                circle(point, half)
            } else {
                vec![
                    (point.0 - half, point.1 - half),
                    (point.0 + half, point.1 - half),
                    (point.0 + half, point.1 + half),
                    (point.0 - half, point.1 + half),
                ]
            });
        }
        return;
    }
    let lines = if closed { count } else { count - 1 };
    for i in 0..lines {
        let (start, end) = (points[i], points[(i + 1) % count]);
        let Some((step_x, step_y)) = unit(start, end) else {
            continue;
        };
        let (normal_x, normal_y) = (-step_y * half, step_x * half);
        out.push(vec![
            (start.0 + normal_x, start.1 + normal_y),
            (end.0 + normal_x, end.1 + normal_y),
            (end.0 - normal_x, end.1 - normal_y),
            (start.0 - normal_x, start.1 - normal_y),
        ]);
    }
    let corners = if closed { 0..count } else { 1..count - 1 };
    for i in corners {
        let (before, vertex, after) = (points[(i + count - 1) % count], points[i], points[(i + 1) % count]);
        let (Some(incoming), Some(outgoing)) = (unit(before, vertex), unit(vertex, after)) else {
            continue;
        };
        let cross = incoming.0 * outgoing.1 - incoming.1 * outgoing.0;
        if cross.abs() < COLLINEAR_EPSILON && incoming.0 * outgoing.0 + incoming.1 * outgoing.1 > 0.0 {
            continue;
        }
        if pen.join == LINE_JOIN_ROUND {
            out.push(circle(vertex, half));
            continue;
        }
        // The outer side of the turn.
        let side = if cross > 0.0 { -1.0 } else { 1.0 };
        let (normal_in, normal_out) = (
            (-incoming.1 * half * side, incoming.0 * half * side),
            (-outgoing.1 * half * side, outgoing.0 * half * side),
        );
        let (outer_in, outer_out) = (
            (vertex.0 + normal_in.0, vertex.1 + normal_in.1),
            (vertex.0 + normal_out.0, vertex.1 + normal_out.1),
        );
        let bisector = (normal_in.0 + normal_out.0, normal_in.1 + normal_out.1);
        let bisector_squared = bisector.0 * bisector.0 + bisector.1 * bisector.1;
        // The miter's length over the line width is 1 / sin(half the angle between the lines).
        let ratio = if bisector_squared > MITER_SQUARED_EPSILON {
            2.0 * half / bisector_squared.sqrt()
        } else {
            f64::INFINITY
        };
        if pen.join == LINE_JOIN_MITER && ratio <= pen.miter_limit {
            let scale = 2.0 * half * half / bisector_squared;
            out.push(vec![
                vertex,
                outer_in,
                (vertex.0 + bisector.0 * scale, vertex.1 + bisector.1 * scale),
                outer_out,
            ]);
        } else {
            out.push(vec![vertex, outer_in, outer_out]);
        }
    }
    if closed {
        return;
    }
    for (end, inner) in [(points[0], points[1]), (points[count - 1], points[count - 2])] {
        let Some((step_x, step_y)) = unit(inner, end) else {
            continue;
        };
        match pen.cap {
            LINE_CAP_ROUND => out.push(circle(end, half)),
            LINE_CAP_SQUARE => {
                let (normal_x, normal_y) = (-step_y * half, step_x * half);
                let far = (end.0 + step_x * half, end.1 + step_y * half);
                out.push(vec![
                    (end.0 + normal_x, end.1 + normal_y),
                    (far.0 + normal_x, far.1 + normal_y),
                    (far.0 - normal_x, far.1 - normal_y),
                    (end.0 - normal_x, end.1 - normal_y),
                ]);
            }
            _ => {}
        }
    }
}

/// A polyline cut by a dash pattern into the pieces drawn.
fn dashed(points: &[(f64, f64)], closed: bool, (phase, lengths): &(f64, Vec<f64>)) -> Vec<Vec<(f64, f64)>> {
    let total: f64 = lengths.iter().sum();
    if points.len() < 2 || total <= 0.0 {
        return vec![points.to_vec()];
    }
    let mut path = points.to_vec();
    if closed {
        path.push(points[0]);
    }
    // Where the phase starts in the pattern (dashes on, gaps off, in turn).
    let (mut index, mut on, mut left) = (0, true, lengths[0]);
    let mut skip = phase.rem_euclid(total);
    while skip > 0.0 {
        if skip >= left {
            skip -= left;
            index = (index + 1) % lengths.len();
            (on, left) = (!on, lengths[index]);
        } else {
            left -= skip;
            skip = 0.0;
        }
    }
    let mut pieces = Vec::new();
    let mut piece = if on { vec![path[0]] } else { Vec::new() };
    for pair in path.windows(2) {
        let (start, end) = (pair[0], pair[1]);
        let length = ((end.0 - start.0).powi(2) + (end.1 - start.1).powi(2)).sqrt();
        let mut done = 0.0;
        while length - done > left {
            done += left;
            let fraction = done / length;
            let split_point = (
                start.0 + (end.0 - start.0) * fraction,
                start.1 + (end.1 - start.1) * fraction,
            );
            if on {
                piece.push(split_point);
                pieces.push(std::mem::take(&mut piece));
            } else {
                piece = vec![split_point];
            }
            index = (index + 1) % lengths.len();
            (on, left) = (!on, lengths[index]);
        }
        left -= length - done;
        if on {
            piece.push(end);
        }
    }
    if on && piece.len() >= 2 {
        pieces.push(piece);
    }
    pieces
}
