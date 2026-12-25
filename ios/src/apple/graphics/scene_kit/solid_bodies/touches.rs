//! Where two solids touch, which way they push each other, and how deep they are in each other.
//!
//! Used by `super::solver` and by whoever asks whether two bodies touch.
//!
//! Main parts, in order: `Touch`, `touching` for whole shapes, then for two pieces, then the points between them.

use super::nearest::{nearest, nearest_on_lines};
use super::pieces::{Piece, Side};
use super::shapes::{inside, Shape, Solid};
use super::triangles::Triangle;
use super::vectors::{Extent, Place, Vector, UP};

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Touch {
    /// The middle between both surfaces.
    pub(crate) at: Vector,
    /// From the first toward the second, 1 long.
    pub(crate) normal: Vector,
    /// Below 0 when a gap is left.
    pub(crate) depth: f64,
    /// How round the first and the second are there: a ball rolls on without its middle coming nearer.
    pub(super) roundings: [f64; 2],
}

impl Touch {
    fn other_way(self) -> Touch {
        Touch {
            normal: -self.normal,
            roundings: [self.roundings[1], self.roundings[0]],
            ..self
        }
    }
}

/// More points than this say nothing new about two shapes.
const MOST_TOUCHES: usize = 12;

/// Every place where the shapes touch or are nearer than `gap`.
pub(crate) fn touching(one: &Shape, one_place: &Place, other: &Shape, other_place: &Place, gap: f64) -> Vec<Touch> {
    let mut found = Vec::new();
    let placed = |shape: &Shape, place: &Place| -> Vec<(Place, Extent)> {
        let places = shape.parts.iter().map(|(part, solid)| {
            let place = inside(place, part);
            (place, solid.extent(&place))
        });
        places.collect()
    };
    let (ones, others) = (placed(one, one_place), placed(other, other_place));
    for ((_, one_solid), (first, one_extent)) in one.parts.iter().zip(&ones) {
        let near = one_extent.wider(gap);
        for ((_, other_solid), (second, other_extent)) in other.parts.iter().zip(&others) {
            if !near.meets(other_extent) {
                continue;
            }
            match (one_solid, other_solid) {
                (Solid::Piece(a), Solid::Piece(b)) => found.extend(pieces(a, first, b, second, gap)),
                (Solid::Piece(piece), Solid::Ground) => found.extend(ground(piece, first, second, gap)),
                (Solid::Ground, Solid::Piece(piece)) => {
                    found.extend(ground(piece, second, first, gap).into_iter().map(Touch::other_way));
                }
                (Solid::Piece(piece), Solid::Mesh(_)) => found.extend(mesh(piece, first, other_solid, second, gap)),
                (Solid::Mesh(_), Solid::Piece(piece)) => {
                    let touches = mesh(piece, second, one_solid, first, gap);
                    found.extend(touches.into_iter().map(Touch::other_way));
                }
                // Neither can move, so nobody asks.
                (Solid::Mesh(_) | Solid::Ground, Solid::Mesh(_) | Solid::Ground) => {}
            }
        }
    }
    if found.len() > MOST_TOUCHES {
        spread(found, MOST_TOUCHES)
    } else {
        found
    }
}

fn outward(touches: Vec<Touch>, place: &Place) -> impl Iterator<Item = Touch> + '_ {
    touches.into_iter().map(|touch| Touch {
        at: place.out(touch.at),
        normal: place.turn.of(touch.normal),
        ..touch
    })
}

/// Where the second is, seen from the first.
fn seen_from(first: &Place, second: &Place) -> Place {
    Place {
        at: first.own_point(second.at),
        turn: first.turn.back().after(second.turn),
    }
}

fn pieces(one: &Piece, one_place: &Place, other: &Piece, other_place: &Place, gap: f64) -> Vec<Touch> {
    let moved = other.placed(&seen_from(one_place, other_place));
    if !one.extent().wider(gap).meets(&moved.extent()) {
        return Vec::new();
    }
    let touches = rolled_out(between(one, &moved, gap), one);
    let from_other = rolled_out(touches.into_iter().map(Touch::other_way).collect(), &moved);
    outward(from_other, one_place).map(Touch::other_way).collect()
}

/// The touches of a piece with the ground, from the piece down.
fn ground(piece: &Piece, place: &Place, ground: &Place, gap: f64) -> Vec<Touch> {
    let up = ground.turn.of(UP);
    let points = piece.points.iter().map(|&point| place.out(point)).filter_map(|point| {
        let depth = piece.rounding - (point - ground.at).dot(up);
        (depth >= -gap).then(|| Touch {
            at: point + up * (depth / 2.0 - piece.rounding),
            normal: -up,
            depth,
            roundings: [piece.rounding, 0.0],
        })
    });
    let mut touches: Vec<Touch> = points.collect();
    if piece.wheel.is_some() {
        touches = rolled_out(touches, &piece.placed(place));
    }
    spread(touches, 4)
}

/// Makes a cylinder that lies on its side roll on its true roundness, not from corner to corner. The touches go out of
/// the piece.
fn rolled_out(mut touches: Vec<Touch>, piece: &Piece) -> Vec<Touch> {
    let Some(wheel) = piece.wheel else {
        return touches;
    };
    let reach = Extent::around(piece.points.iter().copied()).size().length();
    let mut left: Vec<Touch> = Vec::with_capacity(touches.len());
    for mut touch in touches.drain(..) {
        if touch.normal.dot(wheel.axis).abs() < 0.1 {
            let short = wheel.radius - (piece.farthest(touch.normal) - wheel.middle).dot(touch.normal);
            // A tilted cylinder touches at its rim, which is already where it should be.
            let short = short.clamp(0.0, wheel.radius * 0.02);
            touch.depth += short;
            let along = (touch.at - wheel.middle).dot(wheel.axis);
            let surface = wheel.middle + wheel.axis * along + touch.normal * wheel.radius;
            touch.at = surface - touch.normal * (touch.depth / 2.0);
            touch.roundings[0] = wheel.radius;
        }
        match left
            .iter_mut()
            .find(|known| (known.at - touch.at).length() < reach * 0.02)
        {
            Some(known) if known.depth < touch.depth => *known = touch,
            Some(_) => {}
            None => left.push(touch),
        }
    }
    left
}

fn mesh(piece: &Piece, place: &Place, mesh: &Solid, mesh_place: &Place, gap: f64) -> Vec<Touch> {
    let Solid::Mesh(triangles) = mesh else {
        return Vec::new();
    };
    let moved = piece.placed(&seen_from(mesh_place, place));
    let near = moved.extent().wider(gap);
    let mut found: Vec<Touch> = Vec::new();
    let close = near.size().length() * 0.01;
    triangles.each(&|extent| near.meets(extent), &mut |triangle| {
        if !near.meets(&Extent::around(triangle.corners)) {
            return;
        }
        for touch in triangle_touches(triangle, &moved, gap) {
            // Neighbors find the same point on the edge between them.
            let same = found
                .iter_mut()
                .find(|known| (known.at - touch.at).length() < close && known.normal.dot(touch.normal) > 0.95);
            match same {
                Some(known) if known.depth < touch.depth => *known = touch,
                Some(_) => {}
                None => found.push(touch),
            }
        }
    });
    let from_piece = rolled_out(found.into_iter().map(Touch::other_way).collect(), &moved);
    outward(from_piece, mesh_place).collect()
}

fn triangle_touches(triangle: &Triangle, piece: &Piece, gap: f64) -> Vec<Touch> {
    let flat = Piece::triangle(triangle.corners, triangle.normal);
    let Some(mut meeting) = way_between(&flat, piece, gap) else {
        return Vec::new();
    };
    let upright = meeting.normal.dot(triangle.normal);
    if upright.abs() < 0.999 && !can_bump(triangle, meeting.normal) {
        // The edge lies inside a floor, so only the floor itself pushes.
        let side = if upright < 0.0 { 1 } else { 0 };
        let normal = flat.sides[side].normal;
        meeting = Meeting {
            normal,
            gap: piece.farthest(-normal).dot(normal) - flat.sides[side].reach - piece.rounding,
            by: By::First(side),
        };
    }
    points_between(&flat, piece, &meeting, gap, false)
}

/// Whether the part of the triangle farthest along a way is an edge or corner that things can bump against.
fn can_bump(triangle: &Triangle, way: Vector) -> bool {
    let reach = triangle.corners.map(|corner| corner.dot(way));
    let most = reach.into_iter().fold(f64::NEG_INFINITY, f64::max);
    let size = Extent::around(triangle.corners).size().length();
    let there = reach.map(|reach| most - reach < size * 0.001);
    match there {
        [true, true, false] => triangle.bumps[0],
        [false, true, true] => triangle.bumps[1],
        [true, false, true] => triangle.bumps[2],
        [true, false, false] => triangle.bumps[0] || triangle.bumps[2],
        [false, true, false] => triangle.bumps[0] || triangle.bumps[1],
        [false, false, true] => triangle.bumps[1] || triangle.bumps[2],
        _ => true,
    }
}

/// What the way between two pieces was found from.
#[derive(Clone, Copy, Debug)]
enum By {
    /// A side of the first piece.
    First(usize),
    /// A side of the second piece.
    Second(usize),
    /// Two edges, given by their ways.
    Edges(Vector, Vector),
    /// One point on each.
    Points(Vector, Vector),
}

#[derive(Clone, Copy, Debug)]
struct Meeting {
    /// From the first toward the second.
    normal: Vector,
    /// Between the surfaces; below 0 when they overlap.
    gap: f64,
    by: By,
}

/// The touches of two pieces given in the same space.
fn between(one: &Piece, other: &Piece, gap: f64) -> Vec<Touch> {
    match way_between(one, other, gap) {
        Some(meeting) => points_between(one, other, &meeting, gap, true),
        None => Vec::new(),
    }
}

fn way_between(one: &Piece, other: &Piece, gap: f64) -> Option<Meeting> {
    let rounding = one.rounding + other.rounding;
    let meeting = if one.is_round() || other.is_round() {
        match nearest(one, other) {
            Some((from, to)) if (to - from).length() > 1e-7 => {
                let normal = (to - from).unit()?;
                Meeting {
                    normal,
                    gap: (to - from).length() - rounding,
                    by: aligned_side(one, other, normal).unwrap_or(By::Points(from, to)),
                }
            }
            _ => shallowest(one, other, gap)?,
        }
    } else {
        shallowest(one, other, gap)?
    };
    (meeting.gap <= gap).then_some(meeting)
}

/// The side that faces the other piece squarely, so that more than one point can touch.
fn aligned_side(one: &Piece, other: &Piece, normal: Vector) -> Option<By> {
    let facing = |sides: &[Side], way: Vector| sides.iter().position(|side| side.normal.dot(way) > 0.9995);
    let first = facing(&one.sides, normal).map(By::First);
    first.or_else(|| facing(&other.sides, -normal).map(By::Second))
}

/// The way in which the pieces overlap least, tried along all sides and across all pairs of edges.
fn shallowest(one: &Piece, other: &Piece, gap: f64) -> Option<Meeting> {
    let rounding = one.rounding + other.rounding;
    let mut best: Option<Meeting> = None;
    let size = one.extent().size().length().min(other.extent().size().length());
    // An edge has to be clearly better than a side, or resting things would switch between both.
    let slack = size * 0.002;
    for (place, side) in one.sides.iter().enumerate() {
        let between = other.farthest(-side.normal).dot(side.normal) - side.reach - rounding;
        if between > gap {
            return None;
        }
        if best.is_none_or(|best| between > best.gap) {
            best = Some(Meeting {
                normal: side.normal,
                gap: between,
                by: By::First(place),
            });
        }
    }
    for (place, side) in other.sides.iter().enumerate() {
        let between = one.farthest(-side.normal).dot(side.normal) - side.reach - rounding;
        if between > gap {
            return None;
        }
        if best.is_none_or(|best| between > best.gap + slack) {
            best = Some(Meeting {
                normal: -side.normal,
                gap: between,
                by: By::Second(place),
            });
        }
    }
    let toward = other.middle() - one.middle();
    for &first in &one.ways {
        for &second in &other.ways {
            let Some(across) = first
                .cross(second)
                .unit()
                .filter(|_| first.cross(second).length() > 0.02)
            else {
                continue;
            };
            let normal = if across.dot(toward) < 0.0 { -across } else { across };
            let between = other.farthest(-normal).dot(normal) - one.farthest(normal).dot(normal) - rounding;
            if between > gap {
                return None;
            }
            if best.is_none_or(|best| between > best.gap + slack) {
                best = Some(Meeting {
                    normal,
                    gap: between,
                    by: By::Edges(first, second),
                });
            }
        }
    }
    if best.is_none() {
        // Two balls or rods right through each other: any way out will do.
        let line = one.ways.first().or(other.ways.first()).copied();
        let normal = line.map_or(UP, |line| line.across()[0]);
        best = Some(Meeting {
            normal,
            gap: -rounding,
            by: By::Points(one.middle(), other.middle()),
        });
    }
    best
}

fn points_between(one: &Piece, other: &Piece, meeting: &Meeting, gap: f64, may_miss: bool) -> Vec<Touch> {
    let normal = meeting.normal;
    let roundings = [one.rounding, other.rounding];
    let single = |from: Vector, to: Vector| {
        let (from, to) = (from + normal * one.rounding, to - normal * other.rounding);
        vec![Touch {
            at: (from + to) * 0.5,
            normal,
            depth: -(to - from).dot(normal),
            roundings,
        }]
    };
    let touches = match meeting.by {
        By::Points(from, to) => match (&one.points[..], &other.points[..]) {
            ([a, b], [c, d]) => return rods([*a, *b], [*c, *d], one, other, meeting),
            _ => return single(from, to),
        },
        By::Edges(first, second) => {
            let from = edge_toward(one, first, normal);
            let to = edge_toward(other, second, -normal);
            let (along, beside) = nearest_on_lines(from, to);
            let on = |[start, end]: [Vector; 2], part: f64| start + (end - start) * part;
            return single(on(from, along), on(to, beside));
        }
        By::First(side) => clipped(one, &one.sides[side], other, normal, gap),
        By::Second(side) => clipped(other, &other.sides[side], one, -normal, gap)
            .into_iter()
            .map(Touch::other_way)
            .collect(),
    };
    if touches.is_empty() && may_miss {
        return single(one.farthest(normal), other.farthest(-normal));
    }
    spread(touches, 4)
}

/// Two rods side by side touch at both ends of where they pass each other; else at one point.
fn rods(from: [Vector; 2], to: [Vector; 2], one: &Piece, other: &Piece, meeting: &Meeting) -> Vec<Touch> {
    let normal = meeting.normal;
    let touch = |start: Vector, end: Vector| {
        let (start, end) = (start + normal * one.rounding, end - normal * other.rounding);
        Touch {
            at: (start + end) * 0.5,
            normal,
            depth: -(end - start).dot(normal),
            roundings: [one.rounding, other.rounding],
        }
    };
    let line = from[1] - from[0];
    let ways = [line, to[1] - to[0]].map(|way| way.unit().unwrap_or(UP));
    if ways[0].dot(ways[1]).abs() > 0.995 {
        let along = |point: Vector| ((point - from[0]).dot(line) / line.dot(line)).clamp(0.0, 1.0);
        let [start, end] = to.map(along);
        if (start - end).abs() > 0.05 {
            return [(start, to[0]), (end, to[1])]
                .map(|(part, _)| {
                    let here = from[0] + line * part;
                    let (_, there) = nearest_on_lines([here, here], to);
                    touch(here, to[0] + (to[1] - to[0]) * there)
                })
                .to_vec();
        }
    }
    let (along, beside) = nearest_on_lines(from, to);
    vec![touch(from[0] + line * along, to[0] + (to[1] - to[0]) * beside)]
}

/// The edge that runs in this way or back and lies farthest toward `normal`.
fn edge_toward(piece: &Piece, way: Vector, normal: Vector) -> [Vector; 2] {
    let ends = piece.edges.iter().map(|edge| edge.map(|place| piece.points[place]));
    let same_way = ends.filter(|[from, to]| (*to - *from).unit().is_some_and(|unit| unit.dot(way).abs() > 0.999));
    let reach = |[from, to]: &[Vector; 2]| (*from + *to).dot(normal);
    let best = same_way.max_by(|one, other| reach(one).total_cmp(&reach(other)));
    best.unwrap_or_else(|| [piece.farthest(normal); 2])
}

/// The part of `other` above one side of `piece`, cut off at that side's edges.
fn clipped(piece: &Piece, side: &Side, other: &Piece, normal: Vector, gap: f64) -> Vec<Touch> {
    let facing = other
        .sides
        .iter()
        .min_by(|one, other| one.normal.dot(normal).total_cmp(&other.normal.dot(normal)));
    let mut outline: Vec<Vector> = match facing {
        Some(facing) => facing.corners.iter().map(|&corner| other.points[corner]).collect(),
        None => other.points.clone(),
    };
    for (place, &corner) in side.corners.iter().enumerate() {
        let from = piece.points[corner];
        let to = piece.points[side.corners[(place + 1) % side.corners.len()]];
        let inward = side.normal.cross(to - from).unit().unwrap_or_default();
        let within = |point: Vector| (point - from).dot(inward);
        let mut left = Vec::with_capacity(outline.len() + 2);
        for (place, &point) in outline.iter().enumerate() {
            let next = outline[(place + 1) % outline.len()];
            let (here, there) = (within(point), within(next));
            if here >= 0.0 {
                left.push(point);
            }
            if (here > 0.0 && there < 0.0) || (here < 0.0 && there > 0.0) {
                left.push(point + (next - point) * (here / (here - there)));
            }
        }
        outline = left;
    }
    let touch = |point: Vector| {
        let depth = side.reach - point.dot(side.normal) + piece.rounding + other.rounding;
        (depth >= -gap).then(|| Touch {
            at: point - normal * (other.rounding - depth / 2.0),
            normal,
            depth,
            roundings: [piece.rounding, other.rounding],
        })
    };
    outline.into_iter().filter_map(touch).collect()
}

/// The points that say the most: the deepest, then always the one farthest from those already chosen.
fn spread(mut touches: Vec<Touch>, most: usize) -> Vec<Touch> {
    let extent = Extent::around(touches.iter().map(|touch| touch.at));
    let close = extent.size().length() * 0.01;
    let mut chosen: Vec<Touch> = Vec::with_capacity(most);
    let Some(deepest) = (0..touches.len()).max_by(|&one, &other| touches[one].depth.total_cmp(&touches[other].depth))
    else {
        return chosen;
    };
    chosen.push(touches.swap_remove(deepest));
    while chosen.len() < most {
        let distance = |touch: &Touch| {
            let from = chosen.iter().map(|known| {
                let turned = 1.0 - known.normal.dot(touch.normal);
                (known.at - touch.at).length() + turned * extent.size().length()
            });
            from.fold(f64::INFINITY, f64::min)
        };
        let farthest =
            (0..touches.len()).max_by(|&one, &other| distance(&touches[one]).total_cmp(&distance(&touches[other])));
        match farthest.filter(|&place| distance(&touches[place]) > close) {
            Some(place) => {
                let touch = touches.swap_remove(place);
                chosen.push(touch);
            }
            None => break,
        }
    }
    chosen
}
