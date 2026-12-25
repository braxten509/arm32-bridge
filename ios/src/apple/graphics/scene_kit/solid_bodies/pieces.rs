//! One solid piece of a shape: some points, the flat sides between them, and a rounding around it all.
//!
//! Used by everything in `super` that touches shapes. A ball is one point with a rounding, a rod is two.
//!
//! Main parts, in order: `Piece`, how pieces are made, and what is asked of them.

use super::hulls::{outermost, sides_around};
use super::vectors::{Extent, Vector};

/// Edge ways tried when two pieces are held against each other; round pieces have more, but their sides say enough.
const MOST_WAYS: usize = 24;

#[derive(Clone, Debug, Default)]
pub(crate) struct Side {
    /// Out of the piece, 1 long.
    pub(super) normal: Vector,
    /// How far out the side is, along `normal`.
    pub(super) reach: f64,
    /// The places of its corners in `Piece::points`, counter-clockwise from outside.
    pub(super) corners: Vec<usize>,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct Piece {
    pub(super) points: Vec<Vector>,
    pub(super) sides: Vec<Side>,
    pub(super) edges: Vec<[usize; 2]>,
    /// The different ways of the edges, 1 long.
    pub(super) ways: Vec<Vector>,
    pub(super) rounding: f64,
    /// Set when it is truly round around a line, though its points only have corners.
    pub(super) wheel: Option<Wheel>,
}

/// The line in the middle of a cylinder, and how thick it is.
#[derive(Clone, Copy, Debug)]
pub(super) struct Wheel {
    pub(super) middle: Vector,
    pub(super) axis: Vector,
    pub(super) radius: f64,
}

impl Piece {
    pub(crate) fn ball(middle: Vector, radius: f64) -> Piece {
        Piece {
            points: vec![middle],
            rounding: thickness(radius),
            ..Piece::default()
        }
    }

    /// A line between two points with a rounding.
    pub(crate) fn rod(from: Vector, to: Vector, radius: f64) -> Piece {
        Piece {
            ways: (to - from).unit().into_iter().collect(),
            points: vec![from, to],
            edges: vec![[0, 1]],
            rounding: thickness(radius),
            ..Piece::default()
        }
    }

    /// An upright cylinder around the height axis.
    pub(crate) fn cylinder(low: f64, high: f64, radius: f64) -> Piece {
        const CORNERS: usize = 20;
        let radius = thickness(radius);
        let points = (0..CORNERS).flat_map(|corner| {
            let (sine, cosine) = (corner as f64 * std::f64::consts::TAU / CORNERS as f64).sin_cos();
            [low, high].map(|height| Vector::new(cosine * radius, height, sine * radius))
        });
        Piece {
            wheel: Some(Wheel {
                middle: Vector::default(),
                axis: super::vectors::UP,
                radius,
            }),
            ..Piece::around(&points.collect::<Vec<_>>())
        }
    }

    pub(crate) fn block(low: Vector, high: Vector) -> Piece {
        let corners = (0..8).map(|corner| {
            let pick = |bit: usize, low: f64, high: f64| if corner >> bit & 1 == 0 { low } else { high };
            Vector::new(pick(0, low.x, high.x), pick(1, low.y, high.y), pick(2, low.z, high.z))
        });
        Piece::around(&corners.collect::<Vec<_>>())
    }

    /// The smallest solid around the points. Flat ones get a little thickness, since something flat has no inside.
    pub(crate) fn around(points: &[Vector]) -> Piece {
        let mut points = outermost(points);
        for _ in 0..3 {
            let sides = sides_around(&points);
            if sides.len() >= 4 {
                return Piece::with_sides(points, sides);
            }
            let Some(thin) = thin_way(&points) else {
                break;
            };
            // Only the rim of something flat, and the ends of something straight, say how large it is.
            points = match sides.first() {
                Some((_, rim)) => rim.iter().map(|&corner| points[corner]).collect(),
                None => ends_of(&points),
            };
            let size = Extent::around(points.iter().copied()).size().length().max(1e-4);
            let half = thin * (size * 2e-4);
            points = points.iter().flat_map(|&point| [point - half, point + half]).collect();
        }
        Piece::ball(points.first().copied().unwrap_or_default(), 1e-4)
    }

    /// One triangle, with a side on both its faces.
    pub(super) fn triangle(corners: [Vector; 3], normal: Vector) -> Piece {
        let sides = vec![(normal, vec![0, 1, 2]), (-normal, vec![0, 2, 1])];
        Piece::with_sides(corners.to_vec(), sides)
    }

    fn with_sides(points: Vec<Vector>, sides: Vec<(Vector, Vec<usize>)>) -> Piece {
        let mut edges: Vec<[usize; 2]> = Vec::new();
        for (_, corners) in &sides {
            for (place, &from) in corners.iter().enumerate() {
                let to = corners[(place + 1) % corners.len()];
                let edge = [from.min(to), from.max(to)];
                if !edges.contains(&edge) {
                    edges.push(edge);
                }
            }
        }
        let mut lines: Vec<Vector> = edges.iter().map(|[from, to]| points[*to] - points[*from]).collect();
        lines.sort_by(|one, other| other.length().total_cmp(&one.length()));
        let mut ways: Vec<Vector> = Vec::new();
        for way in lines.into_iter().filter_map(Vector::unit) {
            if ways.len() < MOST_WAYS && ways.iter().all(|known| known.dot(way).abs() < 0.9999) {
                ways.push(way);
            }
        }
        let side = |(normal, corners): (Vector, Vec<usize>)| Side {
            normal,
            reach: points[corners[0]].dot(normal),
            corners,
        };
        Piece {
            sides: sides.into_iter().map(side).collect(),
            points,
            edges,
            ways,
            ..Piece::default()
        }
    }

    /// The same piece, larger or smaller along each axis. Round ones stay round, as thick as they get anywhere.
    pub(super) fn scaled(&self, by: Vector) -> Piece {
        let points: Vec<Vector> = self.points.iter().map(|point| point.by_parts(by)).collect();
        let size = by.x.abs().max(by.y.abs()).max(by.z.abs());
        if self.is_round() {
            return match points[..] {
                [from, to] => Piece::rod(from, to, self.rounding * size),
                _ => Piece::ball(points.first().copied().unwrap_or_default(), self.rounding * size),
            };
        }
        let across = |wheel: &Wheel| wheel.axis.across().map(|way| way.by_parts(by).length());
        let wheel = self.wheel.filter(|wheel| {
            let [one, other] = across(wheel);
            (one - other).abs() < 1e-4 * one.max(other)
        });
        Piece {
            wheel: wheel.map(|wheel| Wheel {
                middle: wheel.middle.by_parts(by),
                axis: wheel.axis.by_parts(by).unit().unwrap_or(wheel.axis),
                radius: wheel.radius * across(&wheel)[0],
            }),
            rounding: self.rounding * size,
            ..Piece::around(&points)
        }
    }

    pub(super) fn is_round(&self) -> bool {
        self.sides.is_empty()
    }

    /// The point farthest along a way, without the rounding.
    pub(super) fn farthest(&self, way: Vector) -> Vector {
        let mut best = (f64::NEG_INFINITY, Vector::default());
        for &point in &self.points {
            let reach = point.dot(way);
            if reach > best.0 {
                best = (reach, point);
            }
        }
        best.1
    }

    pub(super) fn middle(&self) -> Vector {
        let sum = self.points.iter().fold(Vector::default(), |sum, &point| sum + point);
        sum * (1.0 / self.points.len().max(1) as f64)
    }

    pub(crate) fn extent(&self) -> Extent {
        Extent::around(self.points.iter().copied()).wider(self.rounding)
    }

    /// The same piece, moved and turned.
    pub(super) fn placed(&self, place: &super::vectors::Place) -> Piece {
        let turned = |&way: &Vector| place.turn.of(way);
        Piece {
            points: self.points.iter().map(|&point| place.out(point)).collect(),
            sides: self
                .sides
                .iter()
                .map(|side| {
                    let normal = turned(&side.normal);
                    Side {
                        normal,
                        reach: side.reach + normal.dot(place.at),
                        corners: side.corners.clone(),
                    }
                })
                .collect(),
            edges: self.edges.clone(),
            ways: self.ways.iter().map(turned).collect(),
            rounding: self.rounding,
            wheel: self.wheel.map(|wheel| Wheel {
                middle: place.out(wheel.middle),
                axis: place.turn.of(wheel.axis),
                ..wheel
            }),
        }
    }
}

/// The two points farthest apart of some in a line.
fn ends_of(points: &[Vector]) -> Vec<Vector> {
    let farthest = |from: Vector| {
        let away = |point: &&Vector| (**point - from).length();
        points
            .iter()
            .max_by(|one, other| away(one).total_cmp(&away(other)))
            .copied()
    };
    let one = points.first().copied().and_then(farthest);
    let ends: Vec<Vector> = one.into_iter().chain(one.and_then(farthest)).collect();
    if points.len() > 2 {
        ends
    } else {
        points.to_vec()
    }
}

/// A radius a game gave, or nothing for what isn't one.
fn thickness(radius: f64) -> f64 {
    if radius.is_finite() {
        radius.max(0.0)
    } else {
        0.0
    }
}

/// A way in which the points have no size.
fn thin_way(points: &[Vector]) -> Option<Vector> {
    let first = *points.first()?;
    let line = points.iter().find_map(|&point| (point - first).unit());
    let Some(line) = line else {
        return Some(super::vectors::UP);
    };
    let across = points.iter().map(|&point| line.cross(point - first));
    let widest = across.max_by(|one, other| one.length().total_cmp(&other.length()))?;
    if widest.length() < 1e-9 {
        return Some(line.across()[0]);
    }
    widest.unit()
}
