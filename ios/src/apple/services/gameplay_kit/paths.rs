//! `GKPath`: a line of points an agent can follow, with a width.
//!
//! Used by `super::register` and `super::goals`. Uses `super::steering`, `super::graph_nodes` and
//! `crate::apple::shared`.
//!
//! Main parts, in order: `register`, making paths, their points, and `Line` for finding one's way on them.

// Apple passes its small vectors in vector registers, as these types do.
#![allow(improper_ctypes_definitions)]

use super::graph_nodes::place_of_node;
use super::steering::{length, minus, nearest_on_line, plus, times, Place, ORIGIN};
use super::{allocated, handed_over, PerObject, INSTANCE_SIZE};
use crate::apple::core_data::collections;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use std::arch::aarch64::{float32x2_t, float32x4_t};

/// The points of a path and how wide it is.
#[derive(Clone, Default)]
pub(super) struct Line {
    points: Vec<Place>,
    radius: f32,
    closed: bool,
}

static LINES: PerObject<Line> = PerObject::new();

pub(super) fn register() {
    let path = define_class("GKPath", "NSObject", INSTANCE_SIZE);
    class_methods(
        path,
        &[
            ("pathWithPoints:count:radius:cyclical:", make_flat as usize),
            ("pathWithFloat3Points:count:radius:cyclical:", make_deep as usize),
            ("pathWithGraphNodes:radius:", make_from_nodes as usize),
        ],
    );
    methods(
        path,
        &[
            ("initWithPoints:count:radius:cyclical:", init_flat as usize),
            ("initWithFloat3Points:count:radius:cyclical:", init_deep as usize),
            ("initWithGraphNodes:radius:", init_from_nodes as usize),
            ("radius", radius as usize),
            ("setRadius:", set_radius as usize),
            ("isCyclical", closed as usize),
            ("cyclical", closed as usize),
            ("setCyclical:", set_closed as usize),
            ("numPoints", count as usize),
            ("pointAtIndex:", flat_point as usize),
            ("float2AtIndex:", flat_point as usize),
            ("float3AtIndex:", deep_point as usize),
        ],
    );
    runtime::on_object_finished(|object| {
        LINES.forget(object);
    });
}

/// A copy of what the path is.
pub(super) fn line_of(path: Id) -> Line {
    LINES.with(path, |line| line.clone())
}

/// Hands a place over as Apple's `vector_float2`.
pub(super) fn as_flat(place: Place) -> float32x2_t {
    // SAFETY: both are two floats.
    unsafe { std::mem::transmute([place[0], place[1]]) }
}

/// Hands a place over as Apple's `vector_float3`.
pub(super) fn as_deep(place: Place) -> float32x4_t {
    // SAFETY: both are four floats.
    unsafe { std::mem::transmute([place[0], place[1], place[2], 0.0]) }
}

pub(super) fn from_flat(value: float32x2_t) -> Place {
    // SAFETY: both are two floats.
    let [across, up]: [f32; 2] = unsafe { std::mem::transmute(value) };
    [across, up, 0.0]
}

pub(super) fn from_deep(value: float32x4_t) -> Place {
    // SAFETY: both are four floats.
    let [across, up, deep, _]: [f32; 4] = unsafe { std::mem::transmute(value) };
    [across, up, deep]
}

/// Reads `count` flat points a game keeps at `points`.
pub(super) fn read_flat(points: *const [f32; 2], count: usize) -> Vec<Place> {
    if points.is_null() {
        return Vec::new();
    }
    // SAFETY: the game says there are `count` points.
    (0..count)
        .map(|index| unsafe { points.add(index).read_unaligned() })
        .map(|[across, up]| [across, up, 0.0])
        .collect()
}

fn keep(this: Id, points: Vec<Place>, radius: f32, closed: bool) -> Id {
    let line = Line { points, radius, closed };
    LINES.with(this, |kept| *kept = line);
    this
}

type Points = *const [f32; 2];
type DeepPoints = *const [f32; 4];

extern "C" fn make_flat(class: Class, selector: Sel, points: Points, count: usize, radius: f32, closed: u8) -> Id {
    handed_over(init_flat(allocated(class), selector, points, count, radius, closed))
}

extern "C" fn make_deep(class: Class, selector: Sel, points: DeepPoints, count: usize, radius: f32, closed: u8) -> Id {
    handed_over(init_deep(allocated(class), selector, points, count, radius, closed))
}

extern "C" fn make_from_nodes(class: Class, selector: Sel, nodes: Id, radius: f32) -> Id {
    handed_over(init_from_nodes(allocated(class), selector, nodes, radius))
}

extern "C" fn init_flat(this: Id, _: Sel, points: Points, count: usize, radius: f32, closed: u8) -> Id {
    keep(this, read_flat(points, count), radius, closed != 0)
}

extern "C" fn init_deep(this: Id, _: Sel, points: DeepPoints, count: usize, radius: f32, closed: u8) -> Id {
    let count = if points.is_null() { 0 } else { count };
    // SAFETY: the game says there are `count` points, each as large as four floats.
    let points = (0..count)
        .map(|index| unsafe { points.add(index).read_unaligned() })
        .map(|[across, up, deep, _]| [across, up, deep])
        .collect();
    keep(this, points, radius, closed != 0)
}

extern "C" fn init_from_nodes(this: Id, _: Sel, nodes: Id, radius: f32) -> Id {
    let points = collections::array_items(nodes).into_iter().map(place_of_node).collect();
    keep(this, points, radius, false)
}

extern "C" fn radius(this: Id, _: Sel) -> f32 {
    LINES.with(this, |line| line.radius)
}

extern "C" fn set_radius(this: Id, _: Sel, radius: f32) {
    LINES.with(this, |line| line.radius = radius);
}

extern "C" fn closed(this: Id, _: Sel) -> bool {
    LINES.with(this, |line| line.closed)
}

extern "C" fn set_closed(this: Id, _: Sel, closed: u8) {
    LINES.with(this, |line| line.closed = closed != 0);
}

extern "C" fn count(this: Id, _: Sel) -> usize {
    LINES.with(this, |line| line.points.len())
}

fn point(this: Id, index: usize) -> Place {
    LINES.with(this, |line| line.points.get(index).copied().unwrap_or(ORIGIN))
}

extern "C" fn flat_point(this: Id, _: Sel, index: usize) -> float32x2_t {
    as_flat(point(this, index))
}

extern "C" fn deep_point(this: Id, _: Sel, index: usize) -> float32x4_t {
    as_deep(point(this, index))
}

impl Line {
    /// Each piece of the line as its two ends.
    fn pieces(&self) -> Vec<(Place, Place)> {
        let mut pieces: Vec<_> = self.points.windows(2).map(|ends| (ends[0], ends[1])).collect();
        if self.closed && self.points.len() > 2 {
            pieces.push((self.points[self.points.len() - 1], self.points[0]));
        }
        pieces
    }

    /// The nearest place on the line, and how far from its start that is.
    fn nearest(&self, place: Place) -> (Place, f32) {
        let mut walked = 0.0;
        let mut best = (self.points.first().copied().unwrap_or(ORIGIN), 0.0);
        let mut least = f32::INFINITY;
        for (start, end) in self.pieces() {
            let (near, part) = nearest_on_line(place, start, end);
            let whole = length(minus(end, start));
            let distance = length(minus(near, place));
            if distance < least {
                least = distance;
                best = (near, walked + part * whole);
            }
            walked += whole;
        }
        best
    }

    /// The place this far from the start. Past an end it is that end, or around again on a closed line.
    fn place_at(&self, distance: f32) -> Place {
        let pieces = self.pieces();
        let whole: f32 = pieces.iter().map(|&(start, end)| length(minus(end, start))).sum();
        let mut left = if self.closed && whole > 0.0 {
            distance.rem_euclid(whole)
        } else {
            distance.clamp(0.0, whole)
        };
        for &(start, end) in &pieces {
            let long = length(minus(end, start));
            if left <= long && long > 0.0 {
                return plus(start, times(minus(end, start), left / long));
            }
            left -= long;
        }
        self.points.last().copied().unwrap_or(ORIGIN)
    }

    /// Where someone who will be at `ahead` should head to stay on the line, or nothing if they are on it.
    pub(super) fn way_back(&self, ahead: Place) -> Option<Place> {
        let (near, _) = self.nearest(ahead);
        (!self.points.is_empty() && length(minus(near, ahead)) > self.radius).then_some(near)
    }

    /// Where someone at `here`, soon at `ahead`, should head to go along the line, `reach` further.
    pub(super) fn way_along(&self, here: Place, ahead: Place, reach: f32, forward: bool) -> Option<Place> {
        if self.points.is_empty() {
            return None;
        }
        let way = if forward { 1.0 } else { -1.0 };
        let (now, then) = (self.nearest(here).1, self.nearest(ahead).1);
        let right_way = (then - now) * way > 0.0;
        if right_way && self.way_back(ahead).is_none() {
            return None;
        }
        Some(self.place_at(now + reach * way))
    }
}
