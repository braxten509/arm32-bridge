//! How near two solids are, and where, as long as they do not overlap.
//!
//! Used by `super::{touches, rays}`. The way it works is known as GJK: it walks over the differences between points of
//! both solids toward the one nearest to nothing.
//!
//! Main parts, in order: `nearest`, the walk's weighing, and the nearest points of two lines.

use super::pieces::Piece;
use super::vectors::Vector;

/// The nearest point of each piece without its rounding; `None` when they overlap.
pub(super) fn nearest(one: &Piece, other: &Piece) -> Option<(Vector, Vector)> {
    let pair = |way: Vector| {
        let (from, to) = (one.farthest(way), other.farthest(-way));
        (from - to, from, to)
    };
    let mut kept = vec![pair(other.middle() - one.middle())];
    let mut weights = [1.0, 0.0, 0.0, 0.0];
    let mut difference = kept[0].0;
    for _ in 0..40 {
        let square = difference.dot(difference);
        let size = kept.iter().map(|(point, ..)| point.dot(*point)).fold(0.0, f64::max);
        if square <= size * 1e-20 + 1e-24 {
            return None;
        }
        let next = pair(-difference);
        let known = kept.iter().any(|(point, ..)| (*point - next.0).length() < 1e-12);
        if known || square - difference.dot(next.0) <= square * 1e-9 {
            break;
        }
        kept.push(next);
        weights = weigh(&kept)?;
        let mut place = 0;
        kept.retain(|_| {
            place += 1;
            weights[place - 1] > 0.0
        });
        let mut left = weights.into_iter().filter(|weight| *weight > 0.0);
        weights = std::array::from_fn(|_| left.next().unwrap_or(0.0));
        difference = mixed(&kept, &weights, |pair| pair.0);
    }
    Some((
        mixed(&kept, &weights, |pair| pair.1),
        mixed(&kept, &weights, |pair| pair.2),
    ))
}

type Pair = (Vector, Vector, Vector);

fn mixed(kept: &[Pair], weights: &[f64; 4], part: impl Fn(&Pair) -> Vector) -> Vector {
    let parts = kept.iter().zip(weights).map(|(pair, weight)| part(pair) * *weight);
    parts.fold(Vector::default(), |sum, part| sum + part)
}

/// How much of each of up to four points makes the point nearest to nothing; `None` when nothing is between them.
fn weigh(kept: &[Pair]) -> Option<[f64; 4]> {
    let mut best = (f64::INFINITY, [0.0; 4]);
    let count = kept.len();
    for chosen in 1_usize..1 << count {
        let places: Vec<usize> = (0..count).filter(|place| chosen >> place & 1 == 1).collect();
        let points: Vec<Vector> = places.iter().map(|&place| kept[place].0).collect();
        let Some(parts) = weights_within(&points) else {
            continue;
        };
        if places.len() == 4 {
            return None;
        }
        let nearest = points
            .iter()
            .zip(&parts)
            .fold(Vector::default(), |sum, (point, part)| sum + *point * *part);
        if nearest.dot(nearest) < best.0 {
            let mut weights = [0.0; 4];
            places
                .iter()
                .zip(&parts)
                .for_each(|(&place, &part)| weights[place] = part);
            best = (nearest.dot(nearest), weights);
        }
    }
    Some(best.1)
}

/// The weights of the point of a line, triangle or solid nearest to nothing, if it is truly inside.
fn weights_within(points: &[Vector]) -> Option<Vec<f64>> {
    let weights = match *points {
        [_] => vec![1.0],
        [a, b] => {
            let line = b - a;
            let part = -a.dot(line) / line.dot(line);
            vec![1.0 - part, part]
        }
        [a, b, c] => {
            let normal = (b - a).cross(c - a);
            let whole = normal.dot(normal);
            let part = |from: Vector, to: Vector| from.cross(to).dot(normal) / whole;
            vec![part(b, c), part(c, a), part(a, b)]
        }
        [a, b, c, d] => {
            let size = |one: Vector, two: Vector, three: Vector| one.dot(two.cross(three));
            let whole = size(b - a, c - a, d - a);
            let parts = [size(b, c, d), -size(c, d, a), size(d, a, b), -size(a, b, c)];
            parts.iter().map(|part| part / whole).collect()
        }
        _ => return None,
    };
    weights.iter().all(|weight| *weight > 0.0).then_some(weights)
}

/// How far along each of two lines their nearest points are, from 0 to 1.
pub(super) fn nearest_on_lines(one: [Vector; 2], other: [Vector; 2]) -> (f64, f64) {
    let (first, second, gap) = (one[1] - one[0], other[1] - other[0], one[0] - other[0]);
    let (long, wide, both) = (first.dot(first), second.dot(second), first.dot(second));
    let (along, beside) = (first.dot(gap), second.dot(gap));
    if long < 1e-18 {
        let part = if wide < 1e-18 { 0.0 } else { beside / wide };
        return (0.0, part.clamp(0.0, 1.0));
    }
    if wide < 1e-18 {
        return ((-along / long).clamp(0.0, 1.0), 0.0);
    }
    let bottom = long * wide - both * both;
    let part = if bottom > 1e-12 * long * wide {
        ((both * beside - along * wide) / bottom).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let there = (both * part + beside) / wide;
    if there < 0.0 {
        ((-along / long).clamp(0.0, 1.0), 0.0)
    } else if there > 1.0 {
        (((both - along) / long).clamp(0.0, 1.0), 1.0)
    } else {
        (part, there)
    }
}
