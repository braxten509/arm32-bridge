//! Areas and lines of paths cut against each other: the geometry behind `CGPath`'s set operations.
//!
//! Used by `booleans.rs`. Curves are walked as short chords that remember their curve, so what comes
//! out is made of the same curves again. Uses `outline`.
//!
//! Main parts, in order: `Shape` read from a path, `split` where chords cross, `combine` for areas,
//! `clip_line` for lines, and `Run`s written back as a path.

use std::collections::HashMap;
use std::f64::consts::TAU;

use super::outline::{Outline, PathCommand};

pub(super) type Place = (f64, f64);
type Vertex = (i64, i64);

/// Chords a curve is walked as.
const CHORDS: usize = 32;
/// Points closer than this share of a path's size are one point.
const GRID_SHARE: f64 = 1e-9;
/// How far beside an edge its two sides are looked at, in grid steps.
const SIDE_STEPS: f64 = 64.0;
const SMALLEST_TOLERANCE: f64 = 1e-6;

/// A straight piece of a path, and which part of which curve it stands for.
#[derive(Clone, Copy)]
pub(super) struct Chord {
    pub(super) start: Place,
    pub(super) end: Place,
    curve: Option<usize>,
    from: f64,
    to: f64,
    /// Which subpath it belongs to.
    figure: usize,
}

/// The chords of a path and the curves they stand for.
#[derive(Default)]
pub(super) struct Shape {
    pub(super) chords: Vec<Chord>,
    curves: Vec<[Place; 4]>,
}

impl Shape {
    /// Reads a path; `closes` gives every subpath the closing line that filling it implies.
    pub(super) fn read(outline: &Outline, closes: bool) -> Self {
        let mut shape = Self::default();
        let mut figure = 0;
        let (mut first, mut current) = ((0.0, 0.0), (0.0, 0.0));
        let mut is_open = false;
        for command in commands_of(outline) {
            match command {
                PathCommand::MoveTo(point) => {
                    if closes && is_open {
                        shape.line(current, first, figure);
                    }
                    figure += 1;
                    (first, current, is_open) = (point, point, false);
                }
                PathCommand::LineTo(point) => {
                    shape.line(current, point, figure);
                    (current, is_open) = (point, true);
                }
                PathCommand::QuadCurveTo(control, end) => {
                    let toward = |from: Place| between(from, control, 2.0 / 3.0);
                    let curve = [current, toward(current), toward(end), end];
                    shape.curve(curve, figure);
                    (current, is_open) = (end, true);
                }
                PathCommand::CurveTo(one, two, end) => {
                    shape.curve([current, one, two, end], figure);
                    (current, is_open) = (end, true);
                }
                PathCommand::CloseSubpath => {
                    shape.line(current, first, figure);
                    (current, is_open) = (first, false);
                }
            }
        }
        if closes && is_open {
            shape.line(current, first, figure);
        }
        shape
    }

    fn line(&mut self, start: Place, end: Place, figure: usize) {
        if start != end {
            self.chords.push(Chord {
                start,
                end,
                curve: None,
                from: 0.0,
                to: 1.0,
                figure,
            });
        }
    }

    fn curve(&mut self, curve: [Place; 4], figure: usize) {
        let number = self.curves.len();
        self.curves.push(curve);
        let mut start = curve[0];
        for step in 1..=CHORDS {
            let to = step as f64 / CHORDS as f64;
            let end = point_on(&curve, to);
            let from = (step - 1) as f64 / CHORDS as f64;
            if start != end {
                self.chords.push(Chord {
                    start,
                    end,
                    curve: Some(number),
                    from,
                    to,
                    figure,
                });
                start = end;
            }
        }
    }

    /// Adds another shape's chords after its own and says where they start.
    fn join(&mut self, other: Shape) -> usize {
        let first_chord = self.chords.len();
        let first_curve = self.curves.len();
        let figures = self.chords.iter().map(|chord| chord.figure).max().unwrap_or(0) + 1;
        self.curves.extend(other.curves);
        self.chords.extend(other.chords.into_iter().map(|chord| Chord {
            curve: chord.curve.map(|curve| curve + first_curve),
            figure: chord.figure + figures,
            ..chord
        }));
        first_chord
    }

    fn step(&self) -> f64 {
        let ends = self.chords.iter().flat_map(|chord| [chord.start, chord.end]);
        let size = ends.map(|(x, y)| x.abs().max(y.abs())).fold(1.0, f64::max);
        size * GRID_SHARE
    }
}

/// The commands a path was built from, or the lines of its figures when it kept none.
fn commands_of(outline: &Outline) -> Vec<PathCommand> {
    if !outline.commands.is_empty() {
        return outline.commands.clone();
    }
    let mut commands = Vec::new();
    for figure in &outline.figures {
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

fn between(from: Place, to: Place, share: f64) -> Place {
    (from.0 + (to.0 - from.0) * share, from.1 + (to.1 - from.1) * share)
}

fn point_on(curve: &[Place; 4], at: f64) -> Place {
    halves(curve, at).0[3]
}

/// The two curves that make up `curve`, cut at `at`.
fn halves(curve: &[Place; 4], at: f64) -> ([Place; 4], [Place; 4]) {
    let [start, one, two, end] = *curve;
    let (first, middle, last) = (between(start, one, at), between(one, two, at), between(two, end, at));
    let (left, right) = (between(first, middle, at), between(middle, last, at));
    let cut = between(left, right, at);
    ([start, first, left, cut], [cut, right, last, end])
}

/// The part of `curve` from `from` to `to`, backwards when `from` is the later one.
fn part(curve: &[Place; 4], from: f64, to: f64) -> [Place; 4] {
    let (low, high) = (from.min(to), from.max(to));
    let before = halves(curve, high).0;
    let inner = match high > 0.0 {
        true => halves(&before, low / high).1,
        false => before,
    };
    match from <= to {
        true => inner,
        false => [inner[3], inner[2], inner[1], inner[0]],
    }
}

/// Cuts every chord where it meets another, so that chords only ever share ends.
pub(super) fn split(chords: &[Chord], step: f64) -> Vec<(Chord, usize)> {
    let mut cuts: Vec<Vec<(f64, Place)>> = vec![Vec::new(); chords.len()];
    let low = |chord: &Chord| chord.start.0.min(chord.end.0);
    let mut order: Vec<usize> = (0..chords.len()).collect();
    order.sort_by(|&left, &right| low(&chords[left]).total_cmp(&low(&chords[right])));
    for (place, &first) in order.iter().enumerate() {
        let right_edge = chords[first].start.0.max(chords[first].end.0) + step;
        for &second in &order[place + 1..] {
            if low(&chords[second]) > right_edge {
                break;
            }
            for (on_first, on_second, point) in meetings(&chords[first], &chords[second], step) {
                cuts[first].push((on_first, point));
                cuts[second].push((on_second, point));
            }
        }
    }
    let mut pieces = Vec::new();
    for (index, (chord, mut cut)) in chords.iter().zip(cuts).enumerate() {
        cut.sort_by(|left, right| left.0.total_cmp(&right.0));
        let mut at = (0.0, chord.start);
        for next in cut.into_iter().chain([(1.0, chord.end)]) {
            if distance(at.1, next.1) <= step {
                continue;
            }
            let share = |along: f64| chord.from + (chord.to - chord.from) * along;
            let piece = Chord {
                start: at.1,
                end: next.1,
                from: share(at.0),
                to: share(next.0),
                ..*chord
            };
            pieces.push((piece, index));
            at = next;
        }
    }
    pieces
}

fn distance(left: Place, right: Place) -> f64 {
    (left.0 - right.0).hypot(left.1 - right.1)
}

/// Where two chords meet: how far along each, and the point. Chords on one line meet at their ends.
fn meetings(first: &Chord, second: &Chord, step: f64) -> Vec<(f64, f64, Place)> {
    let (first_dx, first_dy) = (first.end.0 - first.start.0, first.end.1 - first.start.1);
    let (second_dx, second_dy) = (second.end.0 - second.start.0, second.end.1 - second.start.1);
    let (length_first, length_second) = (first_dx.hypot(first_dy), second_dx.hypot(second_dy));
    if length_first <= step || length_second <= step {
        return Vec::new();
    }
    let (gap_x, gap_y) = (second.start.0 - first.start.0, second.start.1 - first.start.1);
    let cross = first_dx * second_dy - first_dy * second_dx;
    let (slack_first, slack_second) = (step / length_first, step / length_second);
    if cross.abs() > length_first * length_second * 1e-10 {
        let along_first = (gap_x * second_dy - gap_y * second_dx) / cross;
        let along_second = (gap_x * first_dy - gap_y * first_dx) / cross;
        let inside = |along: f64, slack: f64| along >= -slack && along <= 1.0 + slack;
        if !(inside(along_first, slack_first) && inside(along_second, slack_second)) {
            return Vec::new();
        }
        let along_first = along_first.clamp(0.0, 1.0);
        let point = between(first.start, first.end, along_first);
        return vec![(along_first, along_second.clamp(0.0, 1.0), point)];
    }
    // Side by side: only chords on the very same line touch.
    if (gap_x * first_dy - gap_y * first_dx).abs() / length_first > step {
        return Vec::new();
    }
    let on_first = |point: Place| {
        ((point.0 - first.start.0) * first_dx + (point.1 - first.start.1) * first_dy) / length_first.powi(2)
    };
    let on_second = |point: Place| {
        ((point.0 - second.start.0) * second_dx + (point.1 - second.start.1) * second_dy) / length_second.powi(2)
    };
    let mut found = Vec::new();
    for point in [second.start, second.end, first.start, first.end] {
        let (first_part, second_part) = (on_first(point), on_second(point));
        if (-slack_first..=1.0 + slack_first).contains(&first_part)
            && (-slack_second..=1.0 + slack_second).contains(&second_part)
        {
            found.push((first_part.clamp(0.0, 1.0), second_part.clamp(0.0, 1.0), point));
        }
    }
    found
}

/// Whether the outlines of two paths cross or touch anywhere.
pub(super) fn touches(first: &Outline, second: &Outline) -> bool {
    let mut shape = Shape::read(first, true);
    let boundary = shape.join(Shape::read(second, true));
    let step = shape.step();
    let (ours, theirs) = shape.chords.split_at(boundary);
    ours.iter()
        .any(|one| theirs.iter().any(|other| !meetings(one, other, step).is_empty()))
}

/// How often the chords go around `point`.
fn winding<'c>(chords: impl Iterator<Item = &'c Chord>, point: Place) -> i32 {
    let mut turns = 0;
    for chord in chords {
        let (start, end) = (chord.start, chord.end);
        if (start.1 <= point.1) == (end.1 <= point.1) {
            continue;
        }
        let across = start.0 + (point.1 - start.1) / (end.1 - start.1) * (end.0 - start.0);
        if across > point.0 {
            turns += if end.1 > start.1 { 1 } else { -1 };
        }
    }
    turns
}

/// Whether a winding number counts as inside under a fill rule.
pub(super) fn fills(turns: i32, even_odd: bool) -> bool {
    match even_odd {
        true => turns % 2 != 0,
        false => turns != 0,
    }
}

/// Which parts of two areas a result keeps, told whether a place is in the first and the second.
pub(super) type Keep = fn(bool, bool) -> bool;

/// The outline of the area `keep` picks out of two paths, as closed loops with the area on their left.
pub(super) fn combine(first: &Outline, second: &Outline, even_odd: bool, keep: Keep) -> Vec<Loop> {
    let mut shape = Shape::read(first, true);
    let boundary = shape.join(Shape::read(second, true));
    let step = shape.step();
    let pieces = split(&shape.chords, step);
    let inside = |point: Place| {
        let side = |is_second: bool| {
            let own = pieces.iter().filter(|(_, source)| (*source >= boundary) == is_second);
            fills(winding(own.map(|(piece, _)| piece), point), even_odd)
        };
        keep(side(false), side(true))
    };
    let vertex = |place: Place| vertex_of(place, step);
    let mut seen: HashMap<(Vertex, Vertex), ()> = HashMap::new();
    let mut edges = Vec::new();
    for (piece, _) in &pieces {
        let (start, end) = (vertex(piece.start), vertex(piece.end));
        if start == end || seen.insert((start.min(end), start.max(end)), ()).is_some() {
            continue;
        }
        let (dx, dy) = (piece.end.0 - piece.start.0, piece.end.1 - piece.start.1);
        let aside = step * SIDE_STEPS / dx.hypot(dy);
        let middle = between(piece.start, piece.end, 0.5);
        let left = inside((middle.0 - dy * aside, middle.1 + dx * aside));
        let right = inside((middle.0 + dy * aside, middle.1 - dx * aside));
        match (left, right) {
            (true, false) => edges.push(*piece),
            (false, true) => edges.push(reversed(piece)),
            _ => {}
        }
    }
    link(&edges, step)
        .into_iter()
        .map(|chords| Loop::new(&shape, chords))
        .collect()
}

fn vertex_of(place: Place, step: f64) -> Vertex {
    let grid = step * 8.0;
    ((place.0 / grid).round() as i64, (place.1 / grid).round() as i64)
}

fn reversed(chord: &Chord) -> Chord {
    Chord {
        start: chord.end,
        end: chord.start,
        from: chord.to,
        to: chord.from,
        ..*chord
    }
}

/// Puts directed edges together into loops, turning as tightly round the area as each meeting allows.
fn link(edges: &[Chord], step: f64) -> Vec<Vec<Chord>> {
    let mut from: HashMap<Vertex, Vec<usize>> = HashMap::new();
    for (index, edge) in edges.iter().enumerate() {
        from.entry(vertex_of(edge.start, step)).or_default().push(index);
    }
    let mut used = vec![false; edges.len()];
    let mut loops = Vec::new();
    let angle = |from: Place, to: Place| (to.1 - from.1).atan2(to.0 - from.0);
    for first in 0..edges.len() {
        if used[first] {
            continue;
        }
        used[first] = true;
        let home = vertex_of(edges[first].start, step);
        let mut walked = vec![edges[first]];
        loop {
            let last = walked[walked.len() - 1];
            let here = vertex_of(last.end, step);
            if here == home {
                break;
            }
            let back = angle(last.end, last.start);
            let turn = |index: usize| {
                let turn = (back - angle(edges[index].start, edges[index].end)).rem_euclid(TAU);
                if turn == 0.0 {
                    TAU
                } else {
                    turn
                }
            };
            let waiting = from.get(&here).into_iter().flatten().copied();
            let next = waiting
                .filter(|&index| !used[index])
                .min_by(|&left, &right| turn(left).total_cmp(&turn(right)));
            let Some(next) = next else {
                break;
            };
            used[next] = true;
            walked.push(edges[next]);
        }
        if walked.len() > 1 {
            loops.push(walked);
        }
    }
    loops
}

/// The parts of the line `line` that are inside (or outside) the area of `area`.
pub(super) fn clip_line(line: &Outline, area: &Outline, even_odd: bool, wants_inside: bool) -> Vec<Loop> {
    let mut shape = Shape::read(line, false);
    let boundary = shape.join(Shape::read(area, true));
    let step = shape.step();
    let pieces = split(&shape.chords, step);
    let around = || {
        pieces
            .iter()
            .filter(|(_, source)| *source >= boundary)
            .map(|(piece, _)| piece)
    };
    let mut kept: Vec<Vec<Chord>> = Vec::new();
    for (piece, source) in &pieces {
        if *source >= boundary {
            continue;
        }
        let middle = between(piece.start, piece.end, 0.5);
        if fills(winding(around(), middle), even_odd) != wants_inside {
            continue;
        }
        match kept.last_mut() {
            Some(run)
                if run.last().is_some_and(|last| {
                    last.figure == piece.figure && distance(last.end, piece.start) <= step * 8.0
                }) =>
            {
                run.push(*piece)
            }
            _ => kept.push(vec![*piece]),
        }
    }
    kept.into_iter()
        .map(|chords| {
            let mut shape_loop = Loop::new(&shape, chords);
            shape_loop.closed = false;
            shape_loop
        })
        .collect()
}

/// One stretch of a result: a line or a curve to a point.
#[derive(Clone, Copy)]
enum Run {
    Line(Place),
    Curve(Place, Place, Place),
}

/// One subpath of a result.
pub(super) struct Loop {
    start: Place,
    runs: Vec<Run>,
    closed: bool,
    /// The chords it was made of, for measuring.
    pub(super) points: Vec<Place>,
}

impl Loop {
    /// Joins chords that continue one curve, or one straight line, into runs.
    fn new(shape: &Shape, mut chords: Vec<Chord>) -> Self {
        let continues = |last: &Chord, next: &Chord| match (last.curve, next.curve) {
            (Some(one), Some(other)) => {
                one == other && (last.to - next.from).abs() < 1e-6 && (last.to > last.from) == (next.to > next.from)
            }
            (None, None) => {
                let (ax, ay) = (last.end.0 - last.start.0, last.end.1 - last.start.1);
                let (bx, by) = (next.end.0 - next.start.0, next.end.1 - next.start.1);
                ax * bx + ay * by > 0.0 && (ax * by - ay * bx).abs() <= ax.hypot(ay) * bx.hypot(by) * 1e-7
            }
            _ => false,
        };
        // Start where one run ends and another begins, so none is cut in two.
        let count = chords.len();
        let breaks = (0..count).find(|&at| !continues(&chords[(at + count - 1) % count], &chords[at]));
        chords.rotate_left(breaks.unwrap_or(0));
        let points = chords.iter().map(|chord| chord.start).collect();
        let start = chords.first().map_or((0.0, 0.0), |chord| chord.start);
        let mut runs = Vec::new();
        let mut first = 0;
        for at in 1..=chords.len() {
            if at < chords.len() && continues(&chords[at - 1], &chords[at]) {
                continue;
            }
            let (head, tail) = (&chords[first], &chords[at - 1]);
            runs.push(match head.curve {
                None => Run::Line(tail.end),
                Some(curve) => {
                    let [from, one, two, to] = part(&shape.curves[curve], head.from, tail.to);
                    // The ends were cut on chords, a hair off the curve: move the controls with them.
                    let moved = |point: Place, was: Place, is: Place| (point.0 + is.0 - was.0, point.1 + is.1 - was.1);
                    Run::Curve(moved(one, from, head.start), moved(two, to, tail.end), tail.end)
                }
            });
            first = at;
        }
        Self {
            start,
            runs,
            closed: true,
            points,
        }
    }

    /// Twice the area it goes around: positive when the area is on the inside of a counterclockwise walk.
    pub(super) fn turning_area(&self) -> f64 {
        let next = self.points.iter().cycle().skip(1);
        let parts = self.points.iter().zip(next);
        parts.map(|((ax, ay), (bx, by))| ax * by - ay * bx).sum()
    }

    /// Whether `point` is within the loop.
    pub(super) fn surrounds(&self, point: Place) -> bool {
        let next = self.points.iter().cycle().skip(1);
        let chords: Vec<Chord> = self
            .points
            .iter()
            .zip(next)
            .map(|(&start, &end)| Chord {
                start,
                end,
                curve: None,
                from: 0.0,
                to: 1.0,
                figure: 0,
            })
            .collect();
        winding(chords.iter(), point) != 0
    }

    /// Adds the loop to a path.
    pub(super) fn write(&self, outline: &mut Outline) {
        let same = |point: Place| point;
        outline.move_to(self.start);
        let mut current = self.start;
        for (index, run) in self.runs.iter().enumerate() {
            match *run {
                // Closing draws the last line by itself.
                Run::Line(end) if self.closed && index + 1 == self.runs.len() && distance(end, self.start) < 1e-6 => {}
                Run::Line(end) => {
                    outline.line_to(end);
                    current = end;
                }
                Run::Curve(one, two, end) => {
                    outline.append_cubic_curve(one, two, end, &same, Some(current));
                    current = end;
                }
            }
        }
        if self.closed {
            outline.close();
        }
    }
}

/// A path with every curve walked as lines that stay within `tolerance` of it.
pub(super) fn flattened(outline: &Outline, tolerance: f64) -> Outline {
    let tolerance = tolerance.max(SMALLEST_TOLERANCE);
    let mut result = Outline::default();
    let mut current = (0.0, 0.0);
    for command in commands_of(outline) {
        match command {
            PathCommand::MoveTo(point) => {
                result.move_to(point);
                current = point;
            }
            PathCommand::LineTo(point) => {
                result.line_to(point);
                current = point;
            }
            PathCommand::QuadCurveTo(control, end) => {
                let toward = |from: Place| between(from, control, 2.0 / 3.0);
                lines_along(&mut result, [current, toward(current), toward(end), end], tolerance, 0);
                current = end;
            }
            PathCommand::CurveTo(one, two, end) => {
                lines_along(&mut result, [current, one, two, end], tolerance, 0);
                current = end;
            }
            PathCommand::CloseSubpath => result.close(),
        }
    }
    result
}

fn lines_along(outline: &mut Outline, curve: [Place; 4], tolerance: f64, depth: u32) {
    let [start, one, two, end] = curve;
    let (dx, dy) = (end.0 - start.0, end.1 - start.1);
    let length = dx.hypot(dy);
    let off = |point: Place| match length > 0.0 {
        true => ((point.0 - start.0) * dy - (point.1 - start.1) * dx).abs() / length,
        false => distance(point, start),
    };
    if depth >= 16 || off(one).max(off(two)) <= tolerance {
        outline.line_to(end);
        return;
    }
    let (first, second) = halves(&curve, 0.5);
    lines_along(outline, first, tolerance, depth + 1);
    lines_along(outline, second, tolerance, depth + 1);
}
