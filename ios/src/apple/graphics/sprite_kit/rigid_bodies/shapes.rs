//! What bodies are made of: circles, convex polygons and edges, in metres.
//!
//! Used by `super::{contacts, solver}` and `sprite_kit::{physics, physics_queries}`. Uses
//! `super::vectors`.
//!
//! Polygons and edges have a thin skin, so that bodies at rest touch without overlapping.
//!
//! Main parts, in order: `Piece` and its measures, `Weight` (area, middle and how hard a shape is
//! to turn), and questions about a point, a box and a ray.

use super::vectors::{cross, direction, dot, right_of, vector, Place};
use crate::apple::graphics::sprite_kit::Vector;

/// How far bodies may overlap before they are pushed apart (Box2D's `b2_linearSlop`).
pub const SLOP: f64 = 0.005;
/// The skin around polygons and edges.
pub const SKIN: f64 = 2.0 * SLOP;

/// One convex part of a body, in the points of its node.
#[derive(Clone, Debug, PartialEq)]
pub enum Piece {
    Circle {
        center: Vector,
        radius: f64,
    },
    /// Its corners, going round with the inside on the left.
    Polygon {
        corners: Vec<Vector>,
    },
    /// A line that is solid from both sides, and what it goes on from and to in a longer one.
    Edge {
        from: Vector,
        to: Vector,
        before: Option<Vector>,
        after: Option<Vector>,
    },
}

/// A box with its sides level: the lowest and highest corner.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Extent {
    pub low: Vector,
    pub high: Vector,
}

impl Extent {
    pub const NOTHING: Extent = Extent {
        low: Vector {
            x: f64::INFINITY,
            y: f64::INFINITY,
        },
        high: Vector {
            x: f64::NEG_INFINITY,
            y: f64::NEG_INFINITY,
        },
    };

    pub fn with(self, other: Extent) -> Extent {
        Extent {
            low: vector(self.low.x.min(other.low.x), self.low.y.min(other.low.y)),
            high: vector(self.high.x.max(other.high.x), self.high.y.max(other.high.y)),
        }
    }

    pub fn wider(self, by: f64) -> Extent {
        Extent {
            low: self.low - vector(by, by),
            high: self.high + vector(by, by),
        }
    }

    pub fn meets(&self, other: &Extent) -> bool {
        self.low.x <= other.high.x
            && other.low.x <= self.high.x
            && self.low.y <= other.high.y
            && other.low.y <= self.high.y
    }
}

impl Piece {
    /// The corners of a polygon or the ends of an edge; a circle's middle.
    pub fn corners(&self) -> Vec<Vector> {
        match self {
            Piece::Circle { center, .. } => vec![*center],
            Piece::Polygon { corners } => corners.clone(),
            Piece::Edge { from, to, .. } => vec![*from, *to],
        }
    }

    /// How far it goes past its corners.
    pub fn radius(&self) -> f64 {
        match self {
            Piece::Circle { radius, .. } => *radius,
            _ => SKIN,
        }
    }

    /// The box around it, without its skin.
    pub fn extent(&self, place: &Place) -> Extent {
        let past = match self {
            Piece::Circle { radius, .. } => *radius,
            _ => 0.0,
        };
        self.corners()
            .into_iter()
            .map(|corner| place.apply(corner))
            .fold(Extent::NOTHING, |extent, at| extent.with(Extent { low: at, high: at }))
            .wider(past)
    }

    fn weight(&self) -> Weight {
        match self {
            Piece::Circle { center, radius } => {
                let area = std::f64::consts::PI * radius * radius;
                Weight {
                    area,
                    middle: *center,
                    turning: area * radius * radius / 2.0,
                }
            }
            Piece::Polygon { corners } => {
                // The sum of triangles from the first corner to each side: from far away it would be inexact.
                let mut sum = Weight::default();
                let mut first_moment = Vector::default();
                let base = corners.first().copied().unwrap_or_default();
                for (index, &start) in corners.iter().enumerate() {
                    let (start, end) = (start - base, corners[(index + 1) % corners.len()] - base);
                    let twice = cross(start, end);
                    sum.area += twice / 2.0;
                    first_moment += (start + end) * (twice / 6.0);
                    sum.turning += twice * (dot(start, start) + dot(start, end) + dot(end, end)) / 12.0;
                }
                if sum.area > 0.0 {
                    let middle = first_moment * (1.0 / sum.area);
                    sum.turning -= sum.area * dot(middle, middle);
                    sum.middle = middle + base;
                }
                sum
            }
            Piece::Edge { .. } => Weight::default(),
        }
    }

    /// Whether the point (in the node's points) is inside.
    pub fn holds(&self, at: Vector) -> bool {
        match self {
            Piece::Circle { center, radius } => dot(at - *center, at - *center) <= radius * radius,
            Piece::Polygon { corners } => sides(corners).all(|(start, end)| cross(end - start, at - start) >= 0.0),
            Piece::Edge { .. } => false,
        }
    }

    /// Whether any of it is in the convex shape with these corners (in the node's points).
    pub fn meets(&self, others: &[Vector]) -> bool {
        let own = self.corners();
        let past = match self {
            Piece::Circle { radius, .. } => *radius,
            _ => 0.0,
        };
        // Apart when some side's direction has all of one on this side and all of the other on that.
        let apart = |axis: Vector| {
            let reach = |points: &[Vector]| {
                points
                    .iter()
                    .fold((f64::INFINITY, f64::NEG_INFINITY), |(low, high), &point| {
                        let along = dot(point, axis);
                        (low.min(along), high.max(along))
                    })
            };
            let ((own_low, own_high), (low, high)) = (reach(&own), reach(others));
            own_low - past > high || low > own_high + past
        };
        let mut axes: Vec<Vector> = sides(others)
            .map(|(start, end)| direction(right_of(end - start)).0)
            .collect();
        match self {
            Piece::Circle { center, .. } => {
                let nearest = others.iter().copied().min_by(|&one, &other| {
                    dot(one - *center, one - *center).total_cmp(&dot(other - *center, other - *center))
                });
                axes.extend(nearest.map(|corner| direction(corner - *center).0));
            }
            _ => axes.extend(sides(&own).map(|(start, end)| direction(right_of(end - start)).0)),
        }
        !axes.into_iter().any(apart)
    }

    /// Where a line from `start` to `end` (in the node's points) first enters it: how far along it
    /// (0 to 1), and the direction out of the surface there.
    pub fn ray(&self, start: Vector, end: Vector) -> Option<(f64, Vector)> {
        let way = end - start;
        match self {
            Piece::Circle { center, radius } => {
                let from = start - *center;
                let (square, half, rest) = (dot(way, way), dot(from, way), dot(from, from) - radius * radius);
                let inside = half * half - square * rest;
                if inside < 0.0 || square <= 0.0 {
                    return None;
                }
                let along = (-half - inside.sqrt()) / square;
                (0.0..=1.0)
                    .contains(&along)
                    .then(|| (along, direction(from + way * along).0))
            }
            Piece::Polygon { corners } => {
                let (mut enters, mut leaves, mut out) = (0.0, 1.0, None);
                for (corner, next) in sides(corners) {
                    let normal = direction(right_of(next - corner)).0;
                    let (ahead, closing) = (dot(normal, corner - start), dot(normal, way));
                    if closing == 0.0 {
                        if ahead < 0.0 {
                            return None;
                        }
                    } else if closing < 0.0 && ahead / closing > enters {
                        enters = ahead / closing;
                        out = Some(normal);
                    } else if closing > 0.0 && ahead / closing < leaves {
                        leaves = ahead / closing;
                    }
                    if leaves < enters {
                        return None;
                    }
                }
                out.map(|normal| (enters, normal))
            }
            Piece::Edge { from, to, .. } => {
                let side = *to - *from;
                let turned = cross(way, side);
                if turned == 0.0 {
                    return None;
                }
                let along = cross(*from - start, side) / turned;
                let across = cross(*from - start, way) / turned;
                let normal = direction(right_of(side)).0;
                let normal = if dot(normal, way) > 0.0 { -normal } else { normal };
                ((0.0..=1.0).contains(&along) && (0.0..=1.0).contains(&across)).then_some((along, normal))
            }
        }
    }
}

/// Each side of a polygon, from corner to corner.
pub fn sides(corners: &[Vector]) -> impl Iterator<Item = (Vector, Vector)> + '_ {
    corners
        .iter()
        .enumerate()
        .map(|(index, &start)| (start, corners[(index + 1) % corners.len()]))
}

/// A shape's area, its middle, and how hard it is to turn about that middle for each unit of mass in a
/// square metre.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Weight {
    pub area: f64,
    pub middle: Vector,
    turning: f64,
}

impl Weight {
    pub fn of(pieces: &[Piece]) -> Weight {
        let mut sum = Weight::default();
        for piece in pieces.iter().map(Piece::weight).filter(|piece| piece.area > 0.0) {
            // Each part turns about its own middle, and that goes around the common one.
            let area = sum.area + piece.area;
            let apart = piece.middle - sum.middle;
            sum.turning += piece.turning + dot(apart, apart) * sum.area * piece.area / area;
            sum.middle += apart * (piece.area / area);
            sum.area = area;
        }
        sum
    }

    /// How hard a body of this shape and `mass` is to turn about its middle, or about its node's
    /// (0, 0) when it is `pinned` there.
    pub fn inertia(&self, mass: f64, pinned: bool) -> f64 {
        if self.area <= 0.0 {
            return 0.0;
        }
        let about_middle = mass * self.turning / self.area;
        match pinned {
            true => about_middle + mass * dot(self.middle, self.middle),
            false => about_middle,
        }
    }
}
