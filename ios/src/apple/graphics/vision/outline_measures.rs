//! What is worked out from an outline's points.
//!
//! The smallest circle round them and the simpler outline `polygonApproximationWithEpsilon:` gives.
//!
//! Used by `super::geometry` and `super::geometry_utilities`. Uses nothing else.
//!
//! Main parts, in order: the smallest enclosing circle (Welzl), then Douglas and Peucker.

/// The smallest circle holding every point: its centre and radius.
pub(super) fn enclosing_circle(points: &[(f64, f64)]) -> Option<(f64, f64, f64)> {
    let mut points = points.to_vec();
    // A fixed shuffle: the same points always give the same circle, and sorted ones stay quick.
    let mut state = 0x2545_f491u64;
    for index in (1..points.len()).rev() {
        state = state.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
        points.swap(index, ((state >> 33) % (index as u64 + 1)) as usize);
    }
    let first = *points.first()?;
    let mut circle = (first.0, first.1, 0.0);
    let holds = |circle: (f64, f64, f64), point: (f64, f64)| {
        (point.0 - circle.0).hypot(point.1 - circle.1) <= circle.2 + 1.0e-12
    };
    for one in 1..points.len() {
        if holds(circle, points[one]) {
            continue;
        }
        circle = (points[one].0, points[one].1, 0.0);
        for two in 0..one {
            if holds(circle, points[two]) {
                continue;
            }
            circle = circle_across(points[one], points[two]);
            for three in 0..two {
                if !holds(circle, points[three]) {
                    circle = circle_through(points[one], points[two], points[three]);
                }
            }
        }
    }
    Some(circle)
}

fn circle_across(one: (f64, f64), two: (f64, f64)) -> (f64, f64, f64) {
    let (x, y) = ((one.0 + two.0) * 0.5, (one.1 + two.1) * 0.5);
    (x, y, (one.0 - x).hypot(one.1 - y))
}

fn circle_through(one: (f64, f64), two: (f64, f64), three: (f64, f64)) -> (f64, f64, f64) {
    let (bx, by) = (two.0 - one.0, two.1 - one.1);
    let (cx, cy) = (three.0 - one.0, three.1 - one.1);
    let twice = 2.0 * (bx * cy - by * cx);
    if twice.abs() < 1.0e-18 {
        // Three in a line: the circle across the two furthest apart.
        let pairs = [
            circle_across(one, two),
            circle_across(one, three),
            circle_across(two, three),
        ];
        return pairs
            .into_iter()
            .fold(pairs[0], |best, next| if next.2 > best.2 { next } else { best });
    }
    let (second_squared, third_squared) = (bx * bx + by * by, cx * cx + cy * cy);
    let x = (cy * second_squared - by * third_squared) / twice;
    let y = (bx * third_squared - cx * second_squared) / twice;
    (one.0 + x, one.1 + y, x.hypot(y))
}

/// `points`, from the first to the last, without those within `epsilon` of the line that is kept.
/// Distances are in widths of the picture, whose width over height is `shape`.
pub(super) fn simplify(points: &[[f32; 2]], epsilon: f32, shape: f64) -> Vec<[f32; 2]> {
    if points.len() <= 2 || epsilon <= 0.0 {
        return points.to_vec();
    }
    let upright: Vec<[f32; 2]> = points.iter().map(|point| [point[0], point[1] / shape as f32]).collect();
    let mut keep = vec![false; points.len()];
    keep[0] = true;
    keep[points.len() - 1] = true;
    let mut spans = vec![(0, points.len() - 1)];
    while let Some((first, last)) = spans.pop() {
        let mut farthest = (first, epsilon);
        for index in first + 1..last {
            let distance = distance_from_line(upright[index], upright[first], upright[last]);
            if distance > farthest.1 {
                farthest = (index, distance);
            }
        }
        if farthest.0 != first {
            keep[farthest.0] = true;
            spans.push((first, farthest.0));
            spans.push((farthest.0, last));
        }
    }
    points
        .iter()
        .zip(keep)
        .filter_map(|(&point, kept)| kept.then_some(point))
        .collect()
}

// The distance from the whole line through `start` and `end`; from `start` where they are one point.
fn distance_from_line(point: [f32; 2], start: [f32; 2], end: [f32; 2]) -> f32 {
    let (line_x, line_y) = (end[0] - start[0], end[1] - start[1]);
    let (out_x, out_y) = (point[0] - start[0], point[1] - start[1]);
    let length = line_x.hypot(line_y);
    if length < 1.0e-6 {
        return out_x.hypot(out_y);
    }
    (line_x * out_y - line_y * out_x).abs() / length
}
