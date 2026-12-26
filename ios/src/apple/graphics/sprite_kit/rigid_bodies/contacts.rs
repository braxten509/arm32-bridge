//! Where two pieces touch: the direction they press in and one or two points.
//!
//! Used by `super::{solver, sweeps}`. Uses `super::{shapes, vectors}`.
//!
//! The method is the published one of Box2D (Erin Catto): find the direction in which the shapes
//! are furthest apart, then cut the facing side of one to the side of the other. All corners are
//! given in the world, one list for each piece.
//!
//! Main parts, in order: `Manifold` and where it is in the world, `touch`, and the pairs of kinds:
//! two circles, a circle on a polygon or an edge, two polygons, and a polygon on an edge.

use super::shapes::{sides, Piece, SLOP};
use super::vectors::{cross, direction, dot, right_of, Place};
use crate::apple::graphics::sprite_kit::Vector;

/// A side of the second shape is only taken for the pressing one when it is this much further away,
/// so that the choice doesn't flicker.
const FLICKER: f64 = 0.1 * SLOP;
/// The same for a polygon's side against an edge.
const EDGE_SHARE: f64 = 0.98;
const EDGE_EXTRA: f64 = 0.001;

/// Which shape's side they press against; the points lie on the other.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Against {
    /// Two round ones, or a round one on a corner that belongs to a longer edge.
    Middles,
    First,
    Second,
}

/// How two pieces touch, in the points of their bodies, so that it stays true while they move a little.
#[derive(Clone, Debug)]
pub struct Manifold {
    against: Against,
    /// The direction out of the side, and a point on it.
    normal: Vector,
    base: Vector,
    pub points: Vec<TouchPoint>,
}

#[derive(Clone, Copy, Debug)]
pub struct TouchPoint {
    /// On the other body.
    on: Vector,
    /// Says which corner and side it came from: the same one in the next step has the same number.
    pub name: u32,
}

/// One point of a manifold in the world.
#[derive(Clone, Copy, Debug)]
pub struct Pressed {
    /// From the first body to the second.
    pub normal: Vector,
    pub at: Vector,
    /// How far apart the surfaces are; less than zero when they overlap.
    pub apart: f64,
}

impl Manifold {
    /// Where point `index` is now, for bodies at these places with these radii.
    pub fn pressed(&self, index: usize, first: (&Place, f64), second: (&Place, f64)) -> Pressed {
        let ((first, first_radius), (second, second_radius)) = (first, second);
        let on = self.points[index].on;
        if self.against == Against::Middles {
            let (start, end) = (first.apply(self.base), second.apply(on));
            let (normal, _) = direction(end - start);
            let (start, end) = (start + normal * first_radius, end - normal * second_radius);
            return Pressed {
                normal,
                at: (start + end) * 0.5,
                apart: dot(end - start, normal),
            };
        }
        let (side, other, side_radius, radius) = match self.against {
            Against::Second => (second, first, second_radius, first_radius),
            _ => (first, second, first_radius, second_radius),
        };
        let normal = side.turn.apply(self.normal);
        let point = other.apply(on);
        let above = dot(point - side.apply(self.base), normal);
        // Halfway between the two surfaces.
        let at = point + normal * ((side_radius - above - radius) * 0.5);
        Pressed {
            normal: if self.against == Against::Second {
                -normal
            } else {
                normal
            },
            at,
            apart: above - side_radius - radius,
        }
    }
}

/// One piece of a body, where it is now.
#[derive(Clone, Copy)]
pub struct Placed<'body> {
    pub piece: &'body Piece,
    /// The piece's corners in the world.
    pub corners: &'body [Vector],
    pub place: &'body Place,
}

/// How `first` and `second` touch. A round piece always comes second, and an edge first.
pub fn touch(first: Placed, second: Placed) -> Option<Manifold> {
    match (first.piece, second.piece) {
        (Piece::Circle { .. }, Piece::Circle { .. }) => two_circles(first, second),
        (Piece::Edge { before, after, .. }, Piece::Circle { .. }) => {
            let neighbors = (
                before.map(|at| first.place.apply(at)),
                after.map(|at| first.place.apply(at)),
            );
            circle_on_edge(first, second, neighbors)
        }
        (_, Piece::Circle { .. }) => circle_on_polygon(first, second),
        (Piece::Edge { before, after, .. }, _) => {
            let neighbors = (
                before.map(|at| first.place.apply(at)),
                after.map(|at| first.place.apply(at)),
            );
            polygon_on_edge(first, second, neighbors)
        }
        _ => two_polygons(first, second),
    }
}

/// Whether `touch` wants these two the other way round.
pub fn is_swapped(first: &Piece, second: &Piece) -> bool {
    let rank = |piece: &Piece| match piece {
        Piece::Edge { .. } => 0,
        Piece::Polygon { .. } => 1,
        Piece::Circle { .. } => 2,
    };
    rank(second) < rank(first)
}

fn single(against: Against, normal: Vector, base: Vector, on: Vector) -> Option<Manifold> {
    Some(Manifold {
        against,
        normal,
        base,
        points: vec![TouchPoint { on, name: 0 }],
    })
}

fn two_circles(first: Placed, second: Placed) -> Option<Manifold> {
    let (start, end) = (first.corners[0], second.corners[0]);
    let reach = first.piece.radius_to(second.piece) + second.piece.radius_to(first.piece);
    (dot(end - start, end - start) <= reach * reach).then_some(())?;
    // Exactly on top of each other they have to go some way.
    let nudge = if start == end {
        Vector { x: SLOP, y: 0.0 }
    } else {
        Vector::default()
    };
    single(
        Against::Middles,
        Vector::default(),
        first.place.undo(start - nudge),
        second.place.undo(end),
    )
}

fn circle_on_polygon(first: Placed, second: Placed) -> Option<Manifold> {
    let middle = second.corners[0];
    let reach = first.piece.radius_to(second.piece) + second.piece.radius_to(first.piece);
    let (index, above) = furthest_side(first.corners, &[middle])?;
    if above > reach {
        return None;
    }
    let (start, end) = side(first.corners, index);
    let mut normal = direction(right_of(end - start)).0;
    let mut base = (start + end) * 0.5;
    if above > 0.0 {
        // Past the end of the side it is the corner that touches.
        let corner = if dot(middle - start, end - start) <= 0.0 {
            Some(start)
        } else if dot(middle - end, start - end) <= 0.0 {
            Some(end)
        } else {
            None
        };
        if let Some(corner) = corner {
            if dot(middle - corner, middle - corner) > reach * reach {
                return None;
            }
            normal = direction(middle - corner).0;
            base = corner;
        }
    }
    single(
        Against::First,
        first.place.turn.undo(normal),
        first.place.undo(base),
        second.place.undo(middle),
    )
}

type Neighbors = (Option<Vector>, Option<Vector>);

fn circle_on_edge(first: Placed, second: Placed, (before, after): Neighbors) -> Option<Manifold> {
    let (start, end, middle) = (first.corners[0], first.corners[1], second.corners[0]);
    let reach = first.piece.radius_to(second.piece) + second.piece.radius_to(first.piece);
    let way = end - start;
    let near = |at: Vector| dot(middle - at, middle - at) <= reach * reach;
    let corner = if dot(way, middle - start) <= 0.0 {
        // The edge before this one has it when it is over that one.
        if before.is_some_and(|before| dot(start - before, start - middle) > 0.0) {
            return None;
        }
        Some(start)
    } else if dot(way, end - middle) <= 0.0 {
        if after.is_some_and(|after| dot(after - end, middle - end) > 0.0) {
            return None;
        }
        Some(end)
    } else {
        None
    };
    // Right on the corner there is no direction to it: the edge's own side does.
    if let Some(corner) = corner.filter(|&corner| corner != middle) {
        near(corner).then_some(())?;
        return single(
            Against::Middles,
            Vector::default(),
            first.place.undo(corner),
            second.place.undo(middle),
        );
    }
    let normal = direction(right_of(way)).0;
    let above = dot(middle - start, normal);
    let normal = if above < 0.0 { -normal } else { normal };
    (above.abs() <= reach).then_some(())?;
    single(
        Against::First,
        first.place.turn.undo(normal),
        first.place.undo(start),
        second.place.undo(middle),
    )
}

fn side(corners: &[Vector], index: usize) -> (Vector, Vector) {
    (corners[index], corners[(index + 1) % corners.len()])
}

/// The side of `corners` that `others` are furthest outside of, and how far.
fn furthest_side(corners: &[Vector], others: &[Vector]) -> Option<(usize, f64)> {
    sides(corners)
        .map(|(start, end)| {
            let normal = direction(right_of(end - start)).0;
            others
                .iter()
                .map(|&other| dot(normal, other - start))
                .fold(f64::INFINITY, f64::min)
        })
        .enumerate()
        .max_by(|start, end| start.1.total_cmp(&end.1))
}

fn two_polygons(first: Placed, second: Placed) -> Option<Manifold> {
    let reach = first.piece.radius_to(second.piece) + second.piece.radius_to(first.piece);
    let (first_side, first_above) = furthest_side(first.corners, second.corners)?;
    let (second_side, second_above) = furthest_side(second.corners, first.corners)?;
    if first_above.max(second_above) > reach {
        return None;
    }
    if second_above > first_above + FLICKER {
        clipped(Against::Second, second, second_side, first, reach)
    } else {
        clipped(Against::First, first, first_side, second, reach)
    }
}

fn polygon_on_edge(first: Placed, second: Placed, (before, after): Neighbors) -> Option<Manifold> {
    let reach = first.piece.radius_to(second.piece) + second.piece.radius_to(first.piece);
    let (start, end) = (first.corners[0], first.corners[1]);
    let way = end - start;
    let middle = second
        .corners
        .iter()
        .fold(Vector::default(), |sum, &corner| sum + corner)
        * (1.0 / second.corners.len() as f64);
    // The side of the edge the polygon is on; the edge's own sides are (a, b) and (b, a).
    let front = usize::from(dot(right_of(way), middle - start) < 0.0);
    let sign = if front == 0 { 1.0 } else { -1.0 };
    let normal = direction(right_of(way)).0 * sign;
    let edge_above = second
        .corners
        .iter()
        .map(|&corner| dot(normal, corner - start))
        .fold(f64::INFINITY, f64::min);
    let (polygon_side, polygon_above) = furthest_side(second.corners, first.corners)?;
    if edge_above.max(polygon_above) > reach {
        return None;
    }
    // Where this edge goes on in another one, a side of the polygon may only press as far round as
    // the other edge's own direction: else a box sliding over a flat floor trips at each joint.
    let allowed = || {
        let (facing_start, facing_end) = side(second.corners, polygon_side);
        let presses = -direction(right_of(facing_end - facing_start)).0;
        let turns_away = |one: Vector, next: Vector| cross(one, next) * sign > 0.0;
        if dot(presses, way) > 0.0 {
            after.is_none_or(|after| turns_away(way, after - end) && dot(presses, after - end) <= 0.0)
        } else {
            before.is_none_or(|before| turns_away(start - before, way) && dot(presses, start - before) >= 0.0)
        }
    };
    if polygon_above - reach > EDGE_SHARE * (edge_above - reach) + EDGE_EXTRA && allowed() {
        clipped(Against::Second, second, polygon_side, first, reach)
    } else {
        clipped(Against::First, first, front, second, reach)
    }
}

/// The part of `other`'s facing side that lies over side `index` of `reference` and near it.
fn clipped(against: Against, reference: Placed, index: usize, other: Placed, reach: f64) -> Option<Manifold> {
    let (start, end) = side(reference.corners, index);
    let (way, long) = direction(end - start);
    let normal = right_of(way);
    let (facing, _) = sides(other.corners)
        .map(|(facing_start, facing_end)| dot(normal, direction(right_of(facing_end - facing_start)).0))
        .enumerate()
        .min_by(|start, end| start.1.total_cmp(&end.1))?;
    let (facing_start, facing_end) = side(other.corners, facing);
    // Each end as far along the reference side as it is, and moved to its end when past it.
    let (from, to) = (dot(facing_start - start, way), dot(facing_end - start, way));
    let (low, high) = (-reach, long + reach);
    if from.max(to) < low || from.min(to) > high {
        return None;
    }
    let points = [(facing_start, from, 0), (facing_end, to, 1)]
        .into_iter()
        .map(|(end, along, number)| {
            let held = along.max(low).min(high);
            if held == along {
                return (end, number);
            }
            let share = (held - from) / (to - from);
            (facing_start + (facing_end - facing_start) * share, number + 2)
        })
        .filter(|(at, _)| dot(*at - start, normal) <= reach)
        .map(|(at, number)| TouchPoint {
            on: other.place.undo(at),
            name: (index as u32) << 16 | (facing as u32) << 4 | number << 1 | u32::from(against == Against::Second),
        })
        .collect::<Vec<_>>();
    (!points.is_empty()).then(|| Manifold {
        against,
        normal: reference.place.turn.undo(normal),
        base: reference.place.undo(start),
        points,
    })
}

/// How far apart two convex shapes without skins are at least, and in which direction from the first
/// to the second.
pub fn gap(first: &[Vector], second: &[Vector]) -> (f64, Vector) {
    let along = |axis: Vector| {
        let past = |corners: &[Vector], way: f64| {
            corners
                .iter()
                .map(|&corner| dot(corner, axis) * way)
                .fold(f64::NEG_INFINITY, f64::max)
        };
        (-past(second, -1.0) - past(first, 1.0), axis)
    };
    let nearest = first
        .iter()
        .flat_map(|&start| second.iter().map(move |&end| end - start))
        .min_by(|start, end| dot(*start, *start).total_cmp(&dot(*end, *end)))
        .unwrap_or_default();
    let outward = |corners: &[Vector], way: f64| -> Vec<Vector> {
        if corners.len() < 2 {
            return Vec::new();
        }
        sides(corners)
            .map(|(start, end)| direction(right_of(end - start)).0 * way)
            .collect()
    };
    outward(first, 1.0)
        .into_iter()
        .chain(outward(second, -1.0))
        .chain([direction(nearest).0])
        .map(along)
        .max_by(|start, end| start.0.total_cmp(&end.0))
        .unwrap_or((0.0, Vector::default()))
}
