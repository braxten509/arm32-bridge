//! Flattened 2D path outlines and 4x4 scanline pixel coverage rasterization.
//!
//! Used across `drawing` (`mod.rs`, `render`, `compose`, `text`, and `shapes` submodules) to
//! build subpaths (lines, arcs, rectangles, rounded rectangles, ellipses) and compute per-pixel
//! fill and clip coverage. Uses `apple::graphics::geometry::Rect` and `drawing::standard`.
//!
//! Main parts, in order: geometry and sampling constants, `Outline` and `Figure` types with
//! path-building methods, `coverage()` scanline rasterizer, and axis-aligned rectangle fast path.

use std::f64::consts::{FRAC_PI_2, PI, TAU};

use crate::apple::graphics::geometry::Rect;
use crate::apple::graphics::layers::{BOTTOM_LEFT, BOTTOM_RIGHT, TOP_LEFT, TOP_RIGHT};

use super::super::standard;

/// Number of line segments used to approximate an ellipse perimeter.
const ELLIPSE_SEGMENTS: usize = 64;
const CUBIC_STEPS: usize = 24;
const QUAD_CONTROL_WEIGHT: f64 = 2.0 / 3.0;
/// How far a cubic's control point goes towards the corner to draw a quarter ellipse.
const QUARTER_CIRCLE_CONTROL: f64 = 0.552_284_749_830_793_6;

/// Flattening density (segments per radian) and upper bound for circular arcs.
const ARC_SEGMENTS_PER_RADIAN: f64 = 16.0;
const MAX_ARC_SEGMENTS: usize = 256;

/// Numeric tolerances for degenerate tangent directions and straight corner angles.
const DIRECTION_EPSILON: f64 = 1e-12;
const ANGLE_EPSILON: f64 = 1e-9;

/// Supersampling grid dimensions (4x4 samples per device pixel).
const SUBPIXEL_GRID: f64 = 4.0;
const SUBPIXEL_STEPS: usize = 4;
const SUBPIXEL_WEIGHT: f32 = 1.0 / 16.0;

/// Original unflattened path command recorded alongside flattened figures for `CGPathApply`.
#[derive(Clone, Copy, Debug)]
pub(in crate::apple::graphics::drawing) enum PathCommand {
    MoveTo((f64, f64)),
    LineTo((f64, f64)),
    QuadCurveTo((f64, f64), (f64, f64)),
    CurveTo((f64, f64), (f64, f64), (f64, f64)),
    CloseSubpath,
}

/// Figures (subpaths): points joined by lines, maybe closed, plus original curve commands.
#[derive(Clone, Default)]
pub struct Outline {
    pub(in crate::apple::graphics::drawing) figures: Vec<Figure>,
    pub(in crate::apple::graphics::drawing) commands: Vec<PathCommand>,
}

#[derive(Clone, Default)]
pub(in crate::apple::graphics::drawing) struct Figure {
    pub(in crate::apple::graphics::drawing) points: Vec<(f64, f64)>,
    pub(in crate::apple::graphics::drawing) closed: bool,
}

impl Outline {
    /// Moves every point by `by` (device pixels; a transparency layer's corner).
    pub(in crate::apple::graphics::drawing) fn shift(&mut self, (shift_x, shift_y): (f64, f64)) {
        for point in self.figures.iter_mut().flat_map(|figure| figure.points.iter_mut()) {
            (point.0, point.1) = (point.0 + shift_x, point.1 + shift_y);
        }
        for command in &mut self.commands {
            match command {
                PathCommand::MoveTo(point) | PathCommand::LineTo(point) => {
                    *point = (point.0 + shift_x, point.1 + shift_y);
                }
                PathCommand::QuadCurveTo(control, end) => {
                    *control = (control.0 + shift_x, control.1 + shift_y);
                    *end = (end.0 + shift_x, end.1 + shift_y);
                }
                PathCommand::CurveTo(control_one, control_two, end) => {
                    *control_one = (control_one.0 + shift_x, control_one.1 + shift_y);
                    *control_two = (control_two.0 + shift_x, control_two.1 + shift_y);
                    *end = (end.0 + shift_x, end.1 + shift_y);
                }
                PathCommand::CloseSubpath => {}
            }
        }
    }

    /// A copy moved by `by`.
    pub(in crate::apple::graphics::drawing) fn moved(&self, by: (f64, f64)) -> Outline {
        let mut moved = self.clone();
        if by != (0.0, 0.0) {
            moved.shift(by);
        }
        moved
    }

    /// Reports whether this outline has no subpaths.
    pub(crate) fn is_empty(&self) -> bool {
        self.figures.is_empty()
    }

    /// Starts a new subpath at `point`, replacing an unused single-point move.
    pub(crate) fn move_to(&mut self, point: (f64, f64)) {
        self.commands.push(PathCommand::MoveTo(point));
        match self.figures.last_mut() {
            Some(figure) if figure.points.len() == 1 && !figure.closed => figure.points[0] = point,
            _ => self.figures.push(Figure {
                points: vec![point],
                closed: false,
            }),
        }
    }

    /// Appends a straight segment to `point`, starting a subpath if needed.
    pub(crate) fn line_to(&mut self, point: (f64, f64)) {
        self.commands.push(PathCommand::LineTo(point));
        self.push_flattened_point(point);
    }

    /// Appends a flattened point to the active figure without recording a `LineTo` command.
    pub(in crate::apple::graphics::drawing) fn push_flattened_point(&mut self, point: (f64, f64)) {
        match self.figures.last_mut() {
            Some(figure) if !figure.closed => figure.points.push(point),
            Some(figure) => {
                let start = figure.points[0];
                self.figures.push(Figure {
                    points: vec![start, point],
                    closed: false,
                });
            }
            None => self.figures.push(Figure {
                points: vec![point],
                closed: false,
            }),
        }
    }

    /// Marks the active subpath closed.
    pub(crate) fn close(&mut self) {
        if let Some(figure) = self.figures.last_mut() {
            figure.closed = true;
            self.commands.push(PathCommand::CloseSubpath);
        }
    }

    /// Flattens a cubic Bezier curve from `start_user` through `(control_one, control_two)` to `end`.
    pub(in crate::apple::graphics::drawing) fn append_cubic_curve(
        &mut self,
        control_one: (f64, f64),
        control_two: (f64, f64),
        end: (f64, f64),
        map: &dyn Fn((f64, f64)) -> (f64, f64),
        start_user: Option<(f64, f64)>,
    ) {
        let Some((x0, y0)) = start_user else {
            self.move_to(map(end));
            return;
        };
        self.commands
            .push(PathCommand::CurveTo(map(control_one), map(control_two), map(end)));
        self.flatten_cubic_points((x0, y0), control_one, control_two, end, map);
    }

    /// Flattens a quadratic Bezier curve from `start_user` via `control` to `end`.
    pub(in crate::apple::graphics::drawing) fn append_quad_curve(
        &mut self,
        control: (f64, f64),
        end: (f64, f64),
        map: &dyn Fn((f64, f64)) -> (f64, f64),
        start_user: Option<(f64, f64)>,
    ) {
        let Some(start) = start_user else {
            self.move_to(map(end));
            return;
        };
        self.commands.push(PathCommand::QuadCurveTo(map(control), map(end)));
        let control_one = (
            start.0 + QUAD_CONTROL_WEIGHT * (control.0 - start.0),
            start.1 + QUAD_CONTROL_WEIGHT * (control.1 - start.1),
        );
        let control_two = (
            end.0 + QUAD_CONTROL_WEIGHT * (control.0 - end.0),
            end.1 + QUAD_CONTROL_WEIGHT * (control.1 - end.1),
        );
        self.flatten_cubic_points(start, control_one, control_two, end, map);
    }

    fn flatten_cubic_points(
        &mut self,
        start: (f64, f64),
        control_one: (f64, f64),
        control_two: (f64, f64),
        end: (f64, f64),
        map: &dyn Fn((f64, f64)) -> (f64, f64),
    ) {
        for i in 1..=CUBIC_STEPS {
            let progress = i as f64 / CUBIC_STEPS as f64;
            let inverse = 1.0 - progress;
            let weight0 = inverse * inverse * inverse;
            let weight1 = 3.0 * inverse * inverse * progress;
            let weight2 = 3.0 * inverse * progress * progress;
            let weight3 = progress * progress * progress;
            self.push_flattened_point(map((
                weight0 * start.0 + weight1 * control_one.0 + weight2 * control_two.0 + weight3 * end.0,
                weight0 * start.1 + weight1 * control_one.1 + weight2 * control_two.1 + weight3 * end.1,
            )));
        }
    }

    /// Appends a closed axis-aligned rectangle mapped through `map`.
    pub(crate) fn rect(&mut self, rect: Rect, map: &dyn Fn((f64, f64)) -> (f64, f64)) {
        let (x0, y0, x1, y1) = (
            rect.origin.x,
            rect.origin.y,
            rect.origin.x + rect.size.width,
            rect.origin.y + rect.size.height,
        );
        let corners = [(x0, y0), (x1, y0), (x1, y1), (x0, y1)].map(map);
        self.figures.push(Figure {
            points: corners.to_vec(),
            closed: true,
        });
        self.commands.push(PathCommand::MoveTo(corners[0]));
        self.commands.push(PathCommand::LineTo(corners[1]));
        self.commands.push(PathCommand::LineTo(corners[2]));
        self.commands.push(PathCommand::LineTo(corners[3]));
        self.commands.push(PathCommand::CloseSubpath);
    }

    /// A rectangle whose corners are quarter ellipses `corner_width` by `corner_height`
    /// (each held to half the side), as `CGPathAddRoundedRect` draws them.
    pub(super) fn elliptical_rounded_rect(
        &mut self,
        rect: Rect,
        (corner_width, corner_height): (f64, f64),
        map: &dyn Fn((f64, f64)) -> (f64, f64),
    ) {
        let rect = standard(rect);
        let across = corner_width.max(0.0).min(rect.size.width / 2.0);
        let up = corner_height.max(0.0).min(rect.size.height / 2.0);
        let (x0, y0, x1, y1) = (
            rect.origin.x,
            rect.origin.y,
            rect.origin.x + rect.size.width,
            rect.origin.y + rect.size.height,
        );
        let middle = y0 + rect.size.height / 2.0;
        // Each corner: the point the side reaches, the corner itself and the next side's point.
        let corners = [
            ((x1, y1 - up), (x1, y1), (x1 - across, y1)),
            ((x0 + across, y1), (x0, y1), (x0, y1 - up)),
            ((x0, y0 + up), (x0, y0), (x0 + across, y0)),
            ((x1 - across, y0), (x1, y0), (x1, y0 + up)),
        ];
        self.move_to(map((x1, middle)));
        for (from, corner, to) in corners {
            self.line_to(map(from));
            let toward = |point: (f64, f64)| {
                (
                    point.0 + QUARTER_CIRCLE_CONTROL * (corner.0 - point.0),
                    point.1 + QUARTER_CIRCLE_CONTROL * (corner.1 - point.1),
                )
            };
            self.append_cubic_curve(toward(from), toward(to), to, map, Some(from));
        }
        self.close();
    }

    /// Adds a rectangle with round corners (the radius at most half the
    /// shorter side), its points passed through `map`.
    pub(in crate::apple::graphics::drawing) fn rounded_rect(
        &mut self,
        rect: Rect,
        radius: f64,
        map: &dyn Fn((f64, f64)) -> (f64, f64),
    ) {
        self.partly_rounded_rect(rect, radius, 0, map);
    }

    /// The same, with the corners in `square` (`layers::TOP_LEFT` and so on) left as they are.
    pub(in crate::apple::graphics::drawing) fn partly_rounded_rect(
        &mut self,
        rect: Rect,
        radius: f64,
        square: u8,
        map: &dyn Fn((f64, f64)) -> (f64, f64),
    ) {
        let rect = standard(rect);
        let radius = radius.max(0.0).min(rect.size.width / 2.0).min(rect.size.height / 2.0);
        let (left, top) = (rect.origin.x, rect.origin.y);
        let (right, bottom) = (left + rect.size.width, top + rect.size.height);
        // Clockwise from the top edge: each corner, its way inward across and down, and the quarter
        // turn its arc starts at.
        let corners = [
            (TOP_RIGHT, (right, top), (-1.0, 1.0), -1.0),
            (BOTTOM_RIGHT, (right, bottom), (-1.0, -1.0), 0.0),
            (BOTTOM_LEFT, (left, bottom), (1.0, -1.0), 1.0),
            (TOP_LEFT, (left, top), (1.0, 1.0), 2.0),
        ];
        let first = if square & TOP_LEFT == 0 { left + radius } else { left };
        self.move_to(map((first, top)));
        for (corner, (x, y), (across, down), quarter) in corners {
            if square & corner != 0 {
                self.line_to(map((x, y)));
                continue;
            }
            let center = (x + across * radius, y + down * radius);
            self.line_to(map(match corner {
                TOP_RIGHT | BOTTOM_LEFT => (center.0, y),
                _ => (x, center.1),
            }));
            self.arc(
                center,
                radius,
                quarter * FRAC_PI_2,
                (quarter + 1.0) * FRAC_PI_2,
                false,
                map,
            );
        }
        self.close();
    }

    /// How much (0..1) of each device pixel (rows from the bottom) the filled shape covers.
    pub(in crate::apple::graphics::drawing) fn cover(&self, even_odd: bool, width: usize, height: usize) -> Vec<f32> {
        coverage(&self.edges(), even_odd, width, height)
            .into_iter()
            .map(|value| value.min(1.0))
            .collect()
    }

    /// Returns the current subpath point, or `None` when the outline is empty.
    pub(in crate::apple::graphics::drawing) fn current(&self) -> Option<(f64, f64)> {
        let figure = self.figures.last()?;
        if figure.closed {
            figure.points.first().copied()
        } else {
            figure.points.last().copied()
        }
    }

    /// Appends every figure from `other` after transforming each point with `map`.
    pub(in crate::apple::graphics::drawing) fn append(
        &mut self,
        other: &Outline,
        map: &dyn Fn((f64, f64)) -> (f64, f64),
    ) {
        for figure in &other.figures {
            self.figures.push(Figure {
                points: figure.points.iter().map(|&point| map(point)).collect(),
                closed: figure.closed,
            });
        }
        for &command in &other.commands {
            let mapped = match command {
                PathCommand::MoveTo(point) => PathCommand::MoveTo(map(point)),
                PathCommand::LineTo(point) => PathCommand::LineTo(map(point)),
                PathCommand::QuadCurveTo(control, end) => PathCommand::QuadCurveTo(map(control), map(end)),
                PathCommand::CurveTo(control_one, control_two, end) => {
                    PathCommand::CurveTo(map(control_one), map(control_two), map(end))
                }
                PathCommand::CloseSubpath => PathCommand::CloseSubpath,
            };
            self.commands.push(mapped);
        }
    }

    /// A circle's arc around `center` from angle `start` to `end` in user
    /// space (angles grow from x towards y); `clockwise` follows Core
    /// Graphics: angles shrinking. Joined to the current point by a line.
    pub(super) fn arc(
        &mut self,
        center: (f64, f64),
        radius: f64,
        start: f64,
        end: f64,
        clockwise: bool,
        map: &dyn Fn((f64, f64)) -> (f64, f64),
    ) {
        let mut sweep = end - start;
        if clockwise {
            while sweep > 0.0 {
                sweep -= TAU;
            }
            sweep = sweep.max(-TAU);
        } else {
            while sweep < 0.0 {
                sweep += TAU;
            }
            sweep = sweep.min(TAU);
        }
        let steps = ((sweep.abs() * ARC_SEGMENTS_PER_RADIAN).ceil() as usize).clamp(1, MAX_ARC_SEGMENTS);
        for i in 0..=steps {
            let angle = start + sweep * i as f64 / steps as f64;
            let point = map((center.0 + radius * angle.cos(), center.1 + radius * angle.sin()));
            if i > 0 {
                self.push_flattened_point(point);
            } else if self.current().is_none() {
                self.move_to(point);
            } else {
                self.line_to(point);
            }
        }
        self.record_arc(center, (radius, radius), start, sweep, map);
    }

    /// Notes an arc as the curves Core Graphics makes of it: one for each quarter turn, and one for the rest.
    fn record_arc(
        &mut self,
        center: (f64, f64),
        (across, down): (f64, f64),
        start: f64,
        sweep: f64,
        map: &dyn Fn((f64, f64)) -> (f64, f64),
    ) {
        let mut done = 0.0;
        while (sweep - done).abs() > ANGLE_EPSILON {
            let turn = (sweep - done).clamp(-FRAC_PI_2, FRAC_PI_2);
            let (from, to) = (start + done, start + done + turn);
            let reach = 4.0 / 3.0 * (turn / 4.0).tan();
            let at = |angle: f64, ahead: f64| {
                let (sine, cosine) = angle.sin_cos();
                map((
                    center.0 + across * (cosine - ahead * sine),
                    center.1 + down * (sine + ahead * cosine),
                ))
            };
            self.commands
                .push(PathCommand::CurveTo(at(from, reach), at(to, -reach), at(to, 0.0)));
            done += turn;
        }
    }

    /// The arc of `radius` touching the line from the current point to `corner`
    /// and the line from `corner` to `target` (CGContextAddArcToPoint), in user
    /// space: `unmap` turns the current point back into it. With no current point
    /// it adds nothing (Quartz complains and ignores it).
    pub(super) fn arc_to_point(
        &mut self,
        corner: (f64, f64),
        target: (f64, f64),
        radius: f64,
        map: &dyn Fn((f64, f64)) -> (f64, f64),
        unmap: &dyn Fn((f64, f64)) -> (f64, f64),
    ) {
        let Some(start_point) = self.current().map(unmap) else {
            crate::log!("AddArcToPoint: no current point.");
            return;
        };
        let unit = |(x, y): (f64, f64)| {
            let length = (x * x + y * y).sqrt();
            (length > DIRECTION_EPSILON).then(|| (x / length, y / length))
        };
        let (Some(toward_start), Some(toward_target)) = (
            unit((start_point.0 - corner.0, start_point.1 - corner.1)),
            unit((target.0 - corner.0, target.1 - corner.1)),
        ) else {
            self.line_to(map(corner));
            return;
        };
        let cosine = (toward_start.0 * toward_target.0 + toward_start.1 * toward_target.1).clamp(-1.0, 1.0);
        let angle = cosine.acos();
        if radius <= 0.0 || angle < ANGLE_EPSILON || (PI - angle) < ANGLE_EPSILON {
            self.line_to(map(corner));
            return;
        }
        let along = radius / (angle / 2.0).tan();
        let first_tangent = (corner.0 + toward_start.0 * along, corner.1 + toward_start.1 * along);
        let second_tangent = (corner.0 + toward_target.0 * along, corner.1 + toward_target.1 * along);
        let Some(bisector) = unit((toward_start.0 + toward_target.0, toward_start.1 + toward_target.1)) else {
            return;
        };
        let away = radius / (angle / 2.0).sin();
        let center = (corner.0 + bisector.0 * away, corner.1 + bisector.1 * away);
        let start = (first_tangent.1 - center.1).atan2(first_tangent.0 - center.0);
        let end = (second_tangent.1 - center.1).atan2(second_tangent.0 - center.0);
        // The short way round: clockwise when the turn from start to target is.
        let cross =
            (corner.0 - start_point.0) * (target.1 - corner.1) - (corner.1 - start_point.1) * (target.0 - corner.0);
        self.line_to(map(first_tangent));
        self.arc(center, radius, start, end, cross < 0.0, map);
    }

    /// Appends a closed ellipse inscribed in `rect`, mapped through `map`.
    pub(super) fn ellipse(&mut self, rect: Rect, map: &dyn Fn((f64, f64)) -> (f64, f64)) {
        let rect = standard(rect);
        let (radius_x, radius_y) = (rect.size.width / 2.0, rect.size.height / 2.0);
        let (center_x, center_y) = (rect.origin.x + radius_x, rect.origin.y + radius_y);
        let points: Vec<(f64, f64)> = (0..ELLIPSE_SEGMENTS)
            .map(|i| {
                let angle = TAU * i as f64 / ELLIPSE_SEGMENTS as f64;
                map((center_x + radius_x * angle.cos(), center_y + radius_y * angle.sin()))
            })
            .collect();
        if let Some(&first) = points.first() {
            self.commands.push(PathCommand::MoveTo(first));
            self.record_arc((center_x, center_y), (radius_x, radius_y), 0.0, TAU, map);
            self.commands.push(PathCommand::CloseSubpath);
        }
        self.figures.push(Figure { points, closed: true });
    }

    /// Edges of the filled shape (every figure closed).
    pub(in crate::apple::graphics::drawing) fn edges(&self) -> Vec<((f64, f64), (f64, f64))> {
        let mut edges = Vec::new();
        for figure in &self.figures {
            let count = figure.points.len();
            for i in 0..count {
                edges.push((figure.points[i], figure.points[(i + 1) % count]));
            }
        }
        edges
    }
}

/// Coverage (0..1) of each device pixel (rows from the bottom) by the shape
/// with these edges, 4x4 samples per pixel.
pub(super) fn coverage(edges: &[((f64, f64), (f64, f64))], even_odd: bool, width: usize, height: usize) -> Vec<f32> {
    let mut mask = vec![0f32; width * height];
    if edges.is_empty() || width == 0 || height == 0 {
        return mask;
    }
    if let Some((x0, y0, x1, y1)) = axis_aligned_rect(edges) {
        return rect_coverage(x0, y0, x1, y1, width, height);
    }
    let min_y = edges
        .iter()
        .map(|edge| edge.0 .1.min(edge.1 .1))
        .fold(f64::INFINITY, f64::min)
        .max(0.0);
    let max_y = edges
        .iter()
        .map(|edge| edge.0 .1.max(edge.1 .1))
        .fold(f64::NEG_INFINITY, f64::max)
        .min(height as f64);
    if min_y >= max_y || min_y.is_nan() || max_y.is_nan() {
        return mask;
    }
    let mut crossings: Vec<(f64, i32)> = Vec::new();
    for row in
        (min_y * SUBPIXEL_GRID).floor() as usize..((max_y * SUBPIXEL_GRID).ceil() as usize).min(height * SUBPIXEL_STEPS)
    {
        let y = (row as f64 + 0.5) / SUBPIXEL_GRID;
        crossings.clear();
        for &((x0, y0), (x1, y1)) in edges {
            if (y0 <= y && y < y1) || (y1 <= y && y < y0) {
                crossings.push((x0 + (y - y0) * (x1 - x0) / (y1 - y0), if y1 > y0 { 1 } else { -1 }));
            }
        }
        crossings.sort_by(|left, right| left.0.total_cmp(&right.0));
        let mut winding = 0;
        for i in 0..crossings.len().saturating_sub(1) {
            winding += crossings[i].1;
            let inside = if even_odd { winding % 2 != 0 } else { winding != 0 };
            if !inside {
                continue;
            }
            // Samples at (sample + 0.5) / 4 between the two crossings.
            let first = ((crossings[i].0 * SUBPIXEL_GRID - 0.5).ceil().max(0.0)) as usize;
            let end = ((crossings[i + 1].0 * SUBPIXEL_GRID - 0.5).ceil().max(0.0) as usize).min(width * SUBPIXEL_STEPS);
            let line = &mut mask[(row / SUBPIXEL_STEPS) * width..(row / SUBPIXEL_STEPS + 1) * width];
            for sample in first..end {
                line[sample / SUBPIXEL_STEPS] += SUBPIXEL_WEIGHT;
            }
        }
    }
    mask
}

/// The edges of a plain axis-aligned rectangle (two vertical, two horizontal
/// lines), as its bounds in device space; None for any other shape.
fn axis_aligned_rect(edges: &[((f64, f64), (f64, f64))]) -> Option<(f64, f64, f64, f64)> {
    if edges.len() != 4 {
        return None;
    }
    let (mut x_values, mut y_values) = ([f64::NAN; 2], [f64::NAN; 2]);
    let (mut x_count, mut y_count) = (0usize, 0usize);
    for &((x0, y0), (x1, y1)) in edges {
        if x0 == x1 && y0 != y1 {
            if x_count == 2 {
                return None;
            }
            x_values[x_count] = x0;
            x_count += 1;
        } else if y0 == y1 && x0 != x1 {
            if y_count == 2 {
                return None;
            }
            y_values[y_count] = y0;
            y_count += 1;
        } else {
            return None;
        }
    }
    if x_count != 2 || y_count != 2 || x_values[0] == x_values[1] || y_values[0] == y_values[1] {
        return None;
    }
    Some((
        x_values[0].min(x_values[1]),
        y_values[0].min(y_values[1]),
        x_values[0].max(x_values[1]),
        y_values[0].max(y_values[1]),
    ))
}

/// Coverage of an axis-aligned rectangle: whole pixels inside are 1, outside
/// 0, and an edge pixel the fraction of it the rectangle covers. This is the
/// exact area (not the 4x4 sample count), so the two may differ by fractions
/// at an edge; that is fine, only the interior and outside must be exact.
fn rect_coverage(x0: f64, y0: f64, x1: f64, y1: f64, width: usize, height: usize) -> Vec<f32> {
    let mut mask = vec![0f32; width * height];
    let (min_x, max_x) = (x0.max(0.0).min(width as f64), x1.max(0.0).min(width as f64));
    let (min_y, max_y) = (y0.max(0.0).min(height as f64), y1.max(0.0).min(height as f64));
    if !(min_x < max_x && min_y < max_y) {
        return mask;
    }
    let (x_start, x_end) = (min_x.floor() as usize, (max_x.ceil() as usize).min(width));
    let (y_start, y_end) = (min_y.floor() as usize, (max_y.ceil() as usize).min(height));
    // A column's share of the rectangle, worked out once (only the first and
    // last columns can be a fraction; the rest are 1).
    let column: Vec<f32> = (x_start..x_end)
        .map(|x| (((x as f64 + 1.0).min(max_x) - (x as f64).max(min_x)).clamp(0.0, 1.0)) as f32)
        .collect();
    for y in y_start..y_end {
        let cover_y = (((y as f64 + 1.0).min(max_y) - (y as f64).max(min_y)).clamp(0.0, 1.0)) as f32;
        let row = &mut mask[y * width..(y + 1) * width];
        for (i, &cover_x) in column.iter().enumerate() {
            row[x_start + i] = cover_x * cover_y;
        }
    }
    mask
}
