//! The sides of the smallest solid around some points.
//!
//! Used by `super::shapes`.
//!
//! With few points it is quick enough to try every three of them: a plane through three points that has all others on
//! one side is a side of the solid. Large meshes first give up all points but the outermost ones.
//!
//! Main parts, in order: `outermost`, and `sides_around`.

use super::vectors::{Extent, Vector};

/// Points a solid is made of at most; more make bumping slower but hardly better.
const MOST_POINTS: usize = 40;

/// Points far enough apart to matter, the outermost ones if there are too many.
pub(super) fn outermost(points: &[Vector]) -> Vec<Vector> {
    let points: Vec<Vector> = points.iter().copied().filter(|point| point.is_finite()).collect();
    let close = closeness(&points);
    let mut kept: Vec<Vector> = Vec::new();
    let mut keep = |point: Vector| {
        if kept.iter().all(|other| (*other - point).length() > close) {
            kept.push(point);
        }
        kept.len()
    };
    let fits = points.len() <= 4096 && points.iter().all(|&point| keep(point) <= MOST_POINTS);
    if fits {
        return kept;
    }
    // Ways spread evenly around a ball, and the axes.
    let golden = std::f64::consts::PI * (3.0 - 5.0_f64.sqrt());
    let around = (0..MOST_POINTS - 6).map(|number| {
        let y = 1.0 - 2.0 * (number as f64 + 0.5) / (MOST_POINTS - 6) as f64;
        let (sine, cosine) = (golden * number as f64).sin_cos();
        let radius = (1.0 - y * y).sqrt();
        Vector::new(cosine * radius, y, sine * radius)
    });
    let axes = [(1.0, 0.0, 0.0), (0.0, 1.0, 0.0), (0.0, 0.0, 1.0)].map(|(x, y, z)| Vector::new(x, y, z));
    let mut kept: Vec<Vector> = Vec::new();
    for way in around.chain(axes).chain(axes.map(|axis| -axis)) {
        let farthest = points
            .iter()
            .max_by(|one, other| one.dot(way).total_cmp(&other.dot(way)));
        if let Some(&point) = farthest.filter(|&&point| kept.iter().all(|other| (*other - point).length() > close)) {
            kept.push(point);
        }
    }
    kept
}

/// Points nearer than this count as one.
fn closeness(points: &[Vector]) -> f64 {
    let size = Extent::around(points.iter().copied()).size().length();
    if size.is_finite() {
        (size * 1e-5).max(1e-9)
    } else {
        1e-9
    }
}

/// The sides as their ways out and their corners, counter-clockwise from outside. Flat points have two sides.
pub(super) fn sides_around(points: &[Vector]) -> Vec<(Vector, Vec<usize>)> {
    let close = closeness(points) * 4.0;
    let mut sides: Vec<(Vector, Vec<usize>)> = Vec::new();
    let count = points.len();
    for first in 0..count {
        for second in first + 1..count {
            for third in second + 1..count {
                let across = (points[second] - points[first]).cross(points[third] - points[first]);
                let Some(normal) = across.unit() else {
                    continue;
                };
                let above = |normal: Vector| points.iter().all(|&point| (point - points[first]).dot(normal) <= close);
                for normal in [normal, -normal] {
                    let known = |(way, corners): &(Vector, Vec<usize>)| {
                        way.dot(normal) > 0.99999 && (points[corners[0]] - points[first]).dot(normal).abs() <= close
                    };
                    if !sides.iter().any(known) && above(normal) {
                        let corners = in_order(points, normal, points[first], close);
                        if corners.len() >= 3 {
                            sides.push((normal, corners));
                        }
                    }
                }
            }
        }
    }
    sides
}

/// The corners on the plane through `on`, one after the other around it, without those inside or along an edge.
fn in_order(points: &[Vector], normal: Vector, on: Vector, close: f64) -> Vec<usize> {
    let [across, _] = normal.across();
    let up = normal.cross(across);
    let mut flat: Vec<(f64, f64, usize)> = (0..points.len())
        .filter(|&place| (points[place] - on).dot(normal).abs() <= close)
        .map(|place| (points[place].dot(across), points[place].dot(up), place))
        .collect();
    flat.sort_by(|one, other| one.0.total_cmp(&other.0).then(one.1.total_cmp(&other.1)));
    // Along the lower side, and back along the upper one, always turning left.
    let mut around = half_around(flat.iter());
    around.extend(half_around(flat.iter().rev()));
    around
}

/// One half of the way around flat points, without its last point, where the other half starts.
fn half_around<'a>(points: impl Iterator<Item = &'a (f64, f64, usize)>) -> Vec<usize> {
    let mut kept: Vec<(f64, f64, usize)> = Vec::new();
    for &here in points {
        while let [.., before, last] = kept[..] {
            let (one, other) = (
                (last.0 - before.0, last.1 - before.1),
                (here.0 - last.0, here.1 - last.1),
            );
            let turn = one.0 * other.1 - one.1 * other.0;
            if turn > 1e-7 * one.0.hypot(one.1) * other.0.hypot(other.1) {
                break;
            }
            kept.pop();
        }
        kept.push(here);
    }
    kept.pop();
    kept.into_iter().map(|(_, _, place)| place).collect()
}
