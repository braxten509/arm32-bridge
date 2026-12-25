//! Turns drawn outlines and the see-through parts of pictures into convex pieces.
//!
//! Used by `sprite_kit::physics_shapes`. Uses `super::vectors`.
//!
//! Main parts, in order: `tidy`, `convex_parts` (cutting ears off and joining what stays convex), and
//! `traced` (the outlines of a picture's solid parts, with fewer corners).

use super::vectors::{cross, dot, length};
use crate::apple::graphics::sprite_kit::Vector;

/// Twice the area; more than zero when it goes round with the inside on the left.
fn doubled_area(points: &[Vector]) -> f64 {
    (0..points.len())
        .map(|index| cross(points[index], points[(index + 1) % points.len()]))
        .sum()
}

/// How far `at` is from the line through `a` and `b`; to the left is more than zero.
fn beside(start: Vector, end: Vector, at: Vector) -> f64 {
    let way = length(end - start);
    if way == 0.0 {
        return length(at - start);
    }
    cross(end - start, at - start) / way
}

/// The outline with its inside on the left, without corners closer together than `near` or that lie
/// on the line between their neighbors.
pub fn tidy(points: &[Vector], near: f64) -> Vec<Vector> {
    let mut kept: Vec<Vector> = Vec::new();
    for &point in points {
        if kept.last().is_none_or(|&last| length(point - last) > near) {
            kept.push(point);
        }
    }
    while kept.len() > 1 && length(kept[0] - kept[kept.len() - 1]) <= near {
        kept.pop();
    }
    let mut index = 0;
    while kept.len() > 3 && index < kept.len() {
        let (before, after) = ((index + kept.len() - 1) % kept.len(), (index + 1) % kept.len());
        if beside(kept[before], kept[after], kept[index]).abs() <= near / 10.0 {
            kept.remove(index);
        } else {
            index += 1;
        }
    }
    if doubled_area(&kept) < 0.0 {
        kept.reverse();
    }
    kept
}

fn is_convex(points: &[Vector]) -> bool {
    let count = points.len();
    (0..count).all(|index| {
        let (start, end, following) = (points[index], points[(index + 1) % count], points[(index + 2) % count]);
        cross(end - start, following - end) >= 0.0
    })
}

/// The convex pieces that a tidy outline is made of. None for one without an inside.
pub fn convex_parts(outline: &[Vector]) -> Vec<Vec<Vector>> {
    if outline.len() < 3 || doubled_area(outline) <= 0.0 {
        return Vec::new();
    }
    if is_convex(outline) {
        return vec![outline.to_vec()];
    }
    let mut left: Vec<usize> = (0..outline.len()).collect();
    let mut parts: Vec<Vec<usize>> = Vec::new();
    while left.len() > 3 {
        let Some(ear) = (0..left.len()).find(|&index| is_ear(outline, &left, index)) else {
            // An outline that crosses itself: what is left counts as one piece.
            break;
        };
        let count = left.len();
        let corner = vec![left[(ear + count - 1) % count], left[ear], left[(ear + 1) % count]];
        join(outline, &mut parts, corner);
        left.remove(ear);
    }
    if left.len() == 3 {
        join(outline, &mut parts, left);
    } else {
        let rest: Vec<Vector> = left.iter().map(|&index| outline[index]).collect();
        let mut made: Vec<Vec<Vector>> = parts.iter().map(|part| points_of(outline, part)).collect();
        let hull = around(&rest);
        if hull.len() >= 3 && doubled_area(&hull) > 0.0 {
            made.push(hull);
        }
        return made;
    }
    parts.iter().map(|part| points_of(outline, part)).collect()
}

fn points_of(outline: &[Vector], part: &[usize]) -> Vec<Vector> {
    part.iter().map(|&index| outline[index]).collect()
}

/// Whether the corner sticks out and no other corner lies in its triangle.
fn is_ear(outline: &[Vector], left: &[usize], index: usize) -> bool {
    let count = left.len();
    let at = |offset: usize| left[(index + offset) % count];
    let (start, end, following) = (outline[at(count - 1)], outline[at(0)], outline[at(1)]);
    if cross(end - start, following - end) <= 0.0 {
        return false;
    }
    (2..count - 1).all(|offset| {
        let other = outline[at(offset)];
        cross(end - start, other - start) < 0.0
            || cross(following - end, other - end) < 0.0
            || cross(start - following, other - following) < 0.0
    })
}

/// Adds a triangle to a part it shares a side with when that stays convex, or as its own part.
fn join(outline: &[Vector], parts: &mut Vec<Vec<usize>>, triangle: Vec<usize>) {
    for part in parts.iter_mut() {
        for index in 0..part.len() {
            let (start, end) = (part[index], part[(index + 1) % part.len()]);
            for side in 0..3 {
                if triangle[side] == end && triangle[(side + 1) % 3] == start {
                    let mut wider = part.clone();
                    wider.insert(index + 1, triangle[(side + 2) % 3]);
                    if is_convex(&points_of(outline, &wider)) {
                        *part = wider;
                        return;
                    }
                }
            }
        }
    }
    parts.push(triangle);
}

/// The smallest convex outline around the points.
fn around(points: &[Vector]) -> Vec<Vector> {
    let mut sorted = points.to_vec();
    sorted.sort_by(|start, end| start.x.total_cmp(&end.x).then(start.y.total_cmp(&end.y)));
    let half = |points: &mut dyn Iterator<Item = Vector>| {
        let mut kept: Vec<Vector> = Vec::new();
        for point in points {
            while kept.len() > 1
                && cross(
                    kept[kept.len() - 1] - kept[kept.len() - 2],
                    point - kept[kept.len() - 1],
                ) <= 0.0
            {
                kept.pop();
            }
            kept.push(point);
        }
        kept.pop();
        kept
    };
    let mut whole = half(&mut sorted.iter().copied());
    whole.extend(half(&mut sorted.iter().rev().copied()));
    whole
}

/// The outlines of the solid parts of a picture of `wide` by `high` cells, as corners of cells (x to
/// the right, y down), each at most `off` cells beside the real edge. Holes are left out.
pub fn traced(wide: usize, high: usize, solid: &dyn Fn(usize, usize) -> bool, off: f64) -> Vec<Vec<Vector>> {
    let filled = |x: isize, y: isize| {
        x >= 0 && y >= 0 && (x as usize) < wide && (y as usize) < high && solid(x as usize, y as usize)
    };
    // The four ways to go: right, down, left, up; the solid cell is on the right hand.
    const WAYS: [(isize, isize); 4] = [(1, 0), (0, 1), (-1, 0), (0, -1)];
    let mut seen = vec![false; (wide + 1) * (high + 1)];
    let mut outlines = Vec::new();
    for y in 0..high as isize {
        for x in 0..wide as isize {
            // Each outline is found by a top edge of it.
            if !filled(x, y) || filled(x, y - 1) || seen[y as usize * (wide + 1) + x as usize] {
                continue;
            }
            let (mut at, mut way) = ((x, y), 0usize);
            let mut corners = Vec::new();
            loop {
                if way == 0 {
                    seen[at.1 as usize * (wide + 1) + at.0 as usize] = true;
                }
                corners.push(Vector {
                    x: at.0 as f64,
                    y: at.1 as f64,
                });
                at = (at.0 + WAYS[way].0, at.1 + WAYS[way].1);
                // The cells ahead, to the left and the right of the way.
                let (left, right) = match way {
                    0 => ((at.0, at.1 - 1), (at.0, at.1)),
                    1 => ((at.0, at.1), (at.0 - 1, at.1)),
                    2 => ((at.0 - 1, at.1), (at.0 - 1, at.1 - 1)),
                    _ => ((at.0 - 1, at.1 - 1), (at.0, at.1 - 1)),
                };
                way = if !filled(right.0, right.1) {
                    (way + 1) % 4
                } else if filled(left.0, left.1) {
                    (way + 3) % 4
                } else {
                    way
                };
                if at == (x, y) && way == 0 {
                    break;
                }
            }
            // Around a hole it goes the other way.
            if doubled_area(&corners) > 0.0 {
                outlines.push(simpler(&corners, off));
            }
        }
    }
    outlines
}

/// Leaves out corners that are at most `off` beside the line between those kept (Douglas and Peucker).
fn simpler(outline: &[Vector], off: f64) -> Vec<Vector> {
    let far = (0..outline.len())
        .max_by(|&start, &end| {
            let from_first = |index: usize| dot(outline[index] - outline[0], outline[index] - outline[0]);
            from_first(start).total_cmp(&from_first(end))
        })
        .unwrap_or(0);
    let mut keep = vec![false; outline.len() + 1];
    (keep[0], keep[far]) = (true, true);
    let at = |index: usize| outline[index % outline.len()];
    let mut parts = vec![(0, far), (far, outline.len())];
    while let Some((from, to)) = parts.pop() {
        let furthest = (from + 1..to)
            .map(|index| (index, beside(at(from), at(to), at(index)).abs()))
            .max_by(|start, end| start.1.total_cmp(&end.1));
        if let Some((index, _)) = furthest.filter(|&(_, distance)| distance > off) {
            keep[index] = true;
            parts.extend([(from, index), (index, to)]);
        }
    }
    outline
        .iter()
        .zip(keep)
        .filter_map(|(&point, keep)| keep.then_some(point))
        .collect()
}
