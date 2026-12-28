//! Finds the four real corners of a tilted four-sided shape among its edge pixels.
//!
//! Used by `super::detector` for Core Image rectangle features and Vision's rectangle observations.
//!
//! Main parts, in order: the outer hull of the pixels, then the largest four-sided shape inside it.

/// A pixel as `(column, row)`, rows counted from the top.
pub(super) type Pixel = (i64, i64);

const MOST_HULL_POINTS: usize = 200;

/// The corners of the largest four-sided shape through `pixels`: top left, top right, bottom right
/// and bottom left as seen on screen; `None` when the pixels do not span four corners.
pub(super) fn four_corners(pixels: &[Pixel]) -> Option<[Pixel; 4]> {
    let mut hull = convex_hull(pixels);
    if hull.len() > MOST_HULL_POINTS {
        let step = hull.len().div_ceil(MOST_HULL_POINTS);
        hull = hull.into_iter().step_by(step).collect();
    }
    let count = hull.len();
    if count < 4 {
        return None;
    }
    let mut best: Option<(i64, [Pixel; 4])> = None;
    // Each pair of hull points as a diagonal, with the farthest point on either side of it.
    for first in 0..count {
        for second in first + 2..count {
            let (start, end) = (hull[first], hull[second]);
            let near = hull[first + 1..second].iter().copied();
            let far = hull[second + 1..].iter().chain(&hull[..first]).copied();
            let height = |point: Pixel| turn(start, end, point).abs();
            let (Some(one), Some(other)) = (
                near.max_by_key(|&point| height(point)),
                far.max_by_key(|&point| height(point)),
            ) else {
                continue;
            };
            let area = height(one) + height(other);
            if height(one) > 0 && height(other) > 0 && best.is_none_or(|(most, _)| area > most) {
                best = Some((area, [start, one, end, other]));
            }
        }
    }
    best.map(|(_, corners)| ordered(corners))
}

fn turn(origin: Pixel, first: Pixel, second: Pixel) -> i64 {
    (first.0 - origin.0) * (second.1 - origin.1) - (first.1 - origin.1) * (second.0 - origin.0)
}

// Andrew's monotone chain; the points come back in order around the shape.
fn convex_hull(pixels: &[Pixel]) -> Vec<Pixel> {
    let mut sorted = pixels.to_vec();
    sorted.sort_unstable();
    sorted.dedup();
    if sorted.len() < 3 {
        return sorted;
    }
    let chain = |points: &mut dyn Iterator<Item = Pixel>| {
        let mut side: Vec<Pixel> = Vec::new();
        for point in points {
            while side.len() > 1 && turn(side[side.len() - 2], side[side.len() - 1], point) <= 0 {
                side.pop();
            }
            side.push(point);
        }
        side.pop();
        side
    };
    let mut hull = chain(&mut sorted.iter().copied());
    hull.extend(chain(&mut sorted.iter().rev().copied()));
    hull
}

// With rows growing downwards, a rising angle around the middle runs clockwise on screen.
fn ordered(mut corners: [Pixel; 4]) -> [Pixel; 4] {
    let middle_x = corners.iter().map(|corner| corner.0 as f64).sum::<f64>() / 4.0;
    let middle_y = corners.iter().map(|corner| corner.1 as f64).sum::<f64>() / 4.0;
    let angle = |point: &Pixel| (point.1 as f64 - middle_y).atan2(point.0 as f64 - middle_x);
    corners.sort_by(|one, two| angle(one).total_cmp(&angle(two)));
    let top_left = (0..4).min_by_key(|&i| corners[i].0 + corners[i].1).unwrap_or(0);
    corners.rotate_left(top_left);
    corners
}
