//! What a straight line, or a shape moved along one, runs into first.
//!
//! Used by `super::super::physics_queries`.
//!
//! Main parts, in order: `Strike`, `ray`, and `sweep`.

use super::nearest::nearest;
use super::pieces::Piece;
use super::shapes::{inside, Shape, Solid};
use super::vectors::{Extent, Place, Turn, Vector, UP};

/// Where something was hit.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Strike {
    /// How much of the way was gone, from 0 to 1.
    pub(crate) part: f64,
    pub(crate) at: Vector,
    /// Out of what was hit.
    pub(crate) normal: Vector,
}

fn first_of(best: &mut Option<Strike>, strike: Option<Strike>) {
    if let Some(strike) = strike.filter(|strike| best.is_none_or(|best| strike.part < best.part)) {
        *best = Some(strike);
    }
}

/// The first point of a shape on the line between two points. A mesh is hit from behind only if `both_faces`.
pub(crate) fn ray(shape: &Shape, place: &Place, from: Vector, to: Vector, both_faces: bool) -> Option<Strike> {
    let mut best: Option<Strike> = None;
    if !shape.extent(place).meets(&Extent::around([from, to]).wider(1e-6)) {
        return best;
    }
    for (part, solid) in &shape.parts {
        let whole = inside(place, part);
        let (start, end) = (whole.own_point(from), whole.own_point(to));
        let mut found: Option<Strike> = None;
        match solid {
            Solid::Piece(piece) if piece.is_round() => first_of(&mut found, through_round(piece, start, end)),
            Solid::Piece(piece) => first_of(&mut found, through_sides(piece, start, end)),
            Solid::Ground => {
                let (high, low) = (start.y, end.y);
                if high >= 0.0 && low < 0.0 {
                    let part = high / (high - low);
                    first_of(&mut found, Some(strike(start, end, part, UP)));
                }
            }
            Solid::Mesh(mesh) => {
                let line = Extent::around([start, end]);
                mesh.each(&|extent| line.meets(extent), &mut |triangle| {
                    let hit = through_triangle(&triangle.corners, triangle.normal, start, end);
                    let faces = |hit: &Strike| both_faces || hit.normal.dot(triangle.normal) > 0.0;
                    first_of(&mut found, hit.filter(faces));
                });
            }
        }
        first_of(&mut best, found.map(|strike| outward(strike, &whole)));
    }
    best
}

fn strike(from: Vector, to: Vector, part: f64, normal: Vector) -> Strike {
    Strike {
        part,
        at: from + (to - from) * part,
        normal,
    }
}

fn outward(strike: Strike, place: &Place) -> Strike {
    Strike {
        at: place.out(strike.at),
        normal: place.turn.of(strike.normal),
        ..strike
    }
}

/// Where a line enters a ball or a rod with round ends. One that starts inside does not enter.
fn through_round(piece: &Piece, from: Vector, to: Vector) -> Option<Strike> {
    let (first, last) = (*piece.points.first()?, *piece.points.last()?);
    let (line, axis, radius) = (to - from, last - first, piece.rounding);
    let on_axis = |point: Vector| {
        let long = axis.dot(axis);
        let share = if long > 0.0 {
            (point - first).dot(axis) / long
        } else {
            0.0
        };
        (share, first + axis * share.clamp(0.0, 1.0))
    };
    if (from - on_axis(from).1).length() < radius {
        return None;
    }
    // The part of the way at which something this far off, coming nearer this fast, is a radius away.
    let enters = |off: Vector, coming: Vector| {
        let (fast, near) = (coming.dot(coming), off.dot(coming));
        let below = near * near - fast * (off.dot(off) - radius * radius);
        (fast > 0.0 && below >= 0.0)
            .then(|| (-near - below.sqrt()) / fast)
            .filter(|part| (0.0..=1.0).contains(part))
    };
    let ends = [first, last].map(|end| enters(from - end, line));
    let long = axis.dot(axis);
    let middle = (long > 0.0)
        .then(|| {
            let flat = |vector: Vector| vector - axis * (vector.dot(axis) / long);
            enters(flat(from - first), flat(line))
        })
        .flatten()
        .filter(|part| (0.0..=1.0).contains(&on_axis(from + line * *part).0));
    let part = ends.into_iter().chain([middle]).flatten().min_by(f64::total_cmp)?;
    let at = from + line * part;
    let normal = (at - on_axis(at).1).unit()?;
    Some(strike(from, to, part, normal))
}

fn through_sides(piece: &Piece, from: Vector, to: Vector) -> Option<Strike> {
    let line = to - from;
    let (mut enter, mut leave, mut normal) = (f64::NEG_INFINITY, 1.0_f64, None);
    for side in &piece.sides {
        let (above, along) = (from.dot(side.normal) - side.reach, line.dot(side.normal));
        if along.abs() < 1e-300 {
            if above > 0.0 {
                return None;
            }
            continue;
        }
        let part = -above / along;
        if along > 0.0 {
            leave = leave.min(part);
        } else if part > enter {
            (enter, normal) = (part, Some(side.normal));
        }
    }
    // A line that starts inside does not enter.
    (enter >= 0.0 && enter <= leave).then(|| strike(from, to, enter, normal.unwrap_or(UP)))
}

fn through_triangle(corners: &[Vector; 3], normal: Vector, from: Vector, to: Vector) -> Option<Strike> {
    let line = to - from;
    let along = line.dot(normal);
    if along.abs() < 1e-300 {
        return None;
    }
    let part = (corners[0] - from).dot(normal) / along;
    let at = from + line * part;
    let within = (0..3).all(|place| {
        let edge = corners[(place + 1) % 3] - corners[place];
        edge.cross(at - corners[place]).dot(normal) >= -1e-9 * edge.dot(edge)
    });
    let facing = if along < 0.0 { normal } else { -normal };
    ((0.0..=1.0).contains(&part) && within).then(|| strike(from, to, part, facing))
}

/// How far a moved piece is from something, with the nearest point there and the way out of it.
type Gap = (f64, Vector, Vector);

fn gap_to(piece: &Piece, moved: &Piece) -> Option<Gap> {
    let (from, to) = nearest(piece, moved)?;
    let normal = (to - from).unit()?;
    let gap = (to - from).length() - piece.rounding - moved.rounding;
    Some((gap, from + normal * piece.rounding, normal))
}

/// The way of a moving piece.
struct Path {
    from: Place,
    to: Place,
}

impl Path {
    fn at(&self, part: f64) -> Place {
        let turn = self.to.turn.after(self.from.turn.back()).spin();
        Place {
            at: self.from.at + (self.to.at - self.from.at) * part,
            turn: Turn::from_spin(turn * part).after(self.from.turn),
        }
    }

    /// Goes on by as much as is surely free, until nothing is left; `None` when the end comes first. A piece that is
    /// inside something from the start has nothing to run into.
    fn until(&self, piece: &Piece, gap: &dyn Fn(&Place, &Piece) -> Option<Gap>) -> Option<Strike> {
        let line = self.to.at - self.from.at;
        let reach = piece.points.iter().map(|point| point.length()).fold(0.0, f64::max) + piece.rounding;
        let turning = self.to.turn.after(self.from.turn.back()).spin().length() * reach;
        let close = (line.length() * 1e-5).clamp(1e-6, 1e-3);
        let mut part = 0.0;
        for _ in 0..64 {
            let place = self.at(part);
            let (left, at, normal) = gap(&place, &piece.placed(&place))?;
            let coming = turning - line.dot(normal);
            if left <= close && coming > 0.0 {
                return (part > 0.0 || left > -close).then_some(Strike { part, at, normal });
            }
            if coming <= 1e-12 {
                return None;
            }
            part += (left.max(close * 0.5)) / coming;
            if part > 1.0 {
                return None;
            }
        }
        None
    }
}

/// What a shape hits first in another on its way from one place to another.
pub(crate) fn sweep(moving: &Shape, from: &Place, to: &Place, other: &Shape, other_place: &Place) -> Option<Strike> {
    let mut best = None;
    for (part, solid) in &moving.parts {
        let Solid::Piece(piece) = solid else {
            continue;
        };
        for (other_part, other_solid) in &other.parts {
            let whole = inside(other_place, other_part);
            let seen = |place: &Place| {
                let place = inside(place, part);
                Place {
                    at: whole.own_point(place.at),
                    turn: whole.turn.back().after(place.turn),
                }
            };
            let path = Path {
                from: seen(from),
                to: seen(to),
            };
            let mut found = None;
            match other_solid {
                Solid::Piece(still) => first_of(&mut found, path.until(piece, &|_, moved| gap_to(still, moved))),
                Solid::Ground => {
                    let gap = |_: &Place, moved: &Piece| {
                        let lowest = moved.farthest(-UP);
                        let at = Vector::new(lowest.x, 0.0, lowest.z);
                        Some((lowest.y - moved.rounding, at, UP))
                    };
                    first_of(&mut found, path.until(piece, &gap));
                }
                Solid::Mesh(mesh) => {
                    let ends = [&path.from, &path.to].map(|place| piece.placed(place).extent());
                    let reach = ends[0].with(ends[1]);
                    mesh.each(&|extent| reach.meets(extent), &mut |triangle| {
                        let flat = Piece::triangle(triangle.corners, triangle.normal);
                        first_of(&mut found, path.until(piece, &|_, moved| gap_to(&flat, moved)));
                    });
                }
            }
            first_of(&mut best, found.map(|strike| outward(strike, &whole)));
        }
    }
    best
}
