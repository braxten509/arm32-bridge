//! Projective geometry, screen-region math, and rounded-bounds containment for layer groups.
//!
//! Used by `compose::group` and `compose::composite` (plus `compose_tests`) to compute group
//! bounding boxes, transform 3D perspective pictures, and skip no-op rounded-bounds clips.
//! Uses `apple::graphics::geometry`, `apple::graphics::pictures`, and `render::content_rect`.
//!
//! Main parts, in order: numeric tolerances, projective matrix helpers, screen area and shadow
//! region calculation, and rounded-bounds containment checking.

use crate::apple::graphics::geometry::{self, Point, Rect, Transform};
use crate::apple::graphics::layers;
use crate::apple::graphics::pictures::{meet, screen_box, Group, Picture, TRANSITION_MARK};

use super::super::render;

/// Minimum projective w coordinate considered in front of the eye.
const DEPTH_EPSILON: f64 = 1e-9;

/// Minimum determinant or perspective w magnitude considered invertible.
const DETERMINANT_EPSILON: f64 = 1e-12;

/// Rounding slack when testing whether a picture already lies inside rounded bounds.
const BOUNDS_SLACK: f64 = 0.01;

/// Shadow margin multiplier covering three Gaussian standard deviations.
const SHADOW_BLUR_SIGMA_MULTIPLIER: f64 = 3.0;

/// UIViewContentModeScaleAspectFill crops to the view's area.
const CONTENT_MODE_ASPECT_FILL: i64 = 2;

/// How much a transform scales lengths.
pub(super) fn scale_of(transform: Transform) -> f64 {
    (transform.a * transform.d - transform.b * transform.c).abs().sqrt()
}

/// The screen area holding all the pictures (as far as each may draw).
pub(super) fn covered(pictures: &[Picture]) -> Option<Rect> {
    pictures
        .iter()
        .map(|picture| {
            meet(
                picture_box(picture, Rect::new(0.0, 0.0, picture.area.0, picture.area.1)),
                picture.clip,
            )
        })
        .filter(|rect| rect.size.width > 0.0 && rect.size.height > 0.0)
        .reduce(union)
}

/// A picture's place with its perspective (`pictures` `Proj`): rows
/// (a, b, p0), (c, d, p1), (tx, ty, w); a point is a row on the left.
pub(super) fn projective(picture: &Picture) -> [f64; 9] {
    let (transform, [persp_x, persp_y, persp_w]) = (picture.place, picture.perspective.unwrap_or([0.0, 0.0, 1.0]));
    [
        transform.a,
        transform.b,
        persp_x,
        transform.c,
        transform.d,
        persp_y,
        transform.tx,
        transform.ty,
        persp_w,
    ]
}

/// Where `matrix` puts (x, y); None behind the eye.
pub(super) fn project(matrix: &[f64; 9], x: f64, y: f64) -> Option<(f64, f64)> {
    let w = x * matrix[2] + y * matrix[5] + matrix[8];
    (w > DEPTH_EPSILON).then(|| {
        (
            (x * matrix[0] + y * matrix[3] + matrix[6]) / w,
            (x * matrix[1] + y * matrix[4] + matrix[7]) / w,
        )
    })
}

/// The inverse of a 3x3 map (None when it flattens the plane).
pub(super) fn invert_3(matrix: &[f64; 9]) -> Option<[f64; 9]> {
    let cofactor = |row: usize, column: usize| {
        let (row0, row1) = ((row + 1) % 3, (row + 2) % 3);
        let (column0, column1) = ((column + 1) % 3, (column + 2) % 3);
        matrix[row0 * 3 + column0] * matrix[row1 * 3 + column1]
            - matrix[row0 * 3 + column1] * matrix[row1 * 3 + column0]
    };
    let determinant: f64 = (0..3).map(|column| matrix[column] * cofactor(0, column)).sum();
    (determinant.abs() > DETERMINANT_EPSILON).then(|| std::array::from_fn(|i| cofactor(i % 3, i / 3) / determinant))
}

/// The screen area `rect` (in a picture's own points) covers, its perspective too.
pub(super) fn picture_box(picture: &Picture, rect: Rect) -> Rect {
    match picture.perspective {
        None => screen_box(picture.place, rect),
        Some(_) => projected_box(&projective(picture), rect),
    }
}

/// The screen area `rect` covers through the projective map `matrix`.
pub(super) fn projected_box(matrix: &[f64; 9], rect: Rect) -> Rect {
    let corners: Option<Vec<(f64, f64)>> = [(0.0, 0.0), (1.0, 0.0), (0.0, 1.0), (1.0, 1.0)]
        .iter()
        .map(|(unit_x, unit_y)| {
            project(
                matrix,
                rect.origin.x + unit_x * rect.size.width,
                rect.origin.y + unit_y * rect.size.height,
            )
        })
        .collect();
    let Some(corners) = corners else { return Rect::default() };
    let (left, right) = corners
        .iter()
        .fold((f64::INFINITY, f64::NEG_INFINITY), |(low, high), corner| {
            (low.min(corner.0), high.max(corner.0))
        });
    let (top, bottom) = corners
        .iter()
        .fold((f64::INFINITY, f64::NEG_INFINITY), |(low, high), corner| {
            (low.min(corner.1), high.max(corner.1))
        });
    Rect::new(left, top, right - left, bottom - top)
}

/// A group's place with its perspective (as `projective`).
pub(super) fn group_projective(group: &Group) -> [f64; 9] {
    let (transform, [persp_x, persp_y, persp_w]) = (group.place, group.perspective.unwrap_or([0.0, 0.0, 1.0]));
    [
        transform.a,
        transform.b,
        persp_x,
        transform.c,
        transform.d,
        persp_y,
        transform.tx,
        transform.ty,
        persp_w,
    ]
}

/// A group's nearest affine place (its own when it has no perspective).
pub(super) fn group_flat(group: &Group) -> Transform {
    let transform = group.place;
    match group.perspective {
        Some([_, _, w]) if w.abs() > DETERMINANT_EPSILON => Transform {
            a: transform.a / w,
            b: transform.b / w,
            c: transform.c / w,
            d: transform.d / w,
            tx: transform.tx / w,
            ty: transform.ty / w,
        },
        _ => transform,
    }
}

/// A point in a group's own points on the canvas (`screen`: screen points to its pixels).
pub(super) fn group_point(group: &Group, screen: Transform, x: f64, y: f64) -> (f64, f64) {
    let (screen_x, screen_y) = project(&group_projective(group), x, y).unwrap_or((x, y));
    geometry::apply(screen, screen_x, screen_y)
}

/// The shadow's offset in screen points.
pub(super) fn screen_offset(group: &Group, offset: (f64, f64)) -> (f64, f64) {
    let transform = group_flat(group);
    (
        transform.a * offset.0 + transform.c * offset.1,
        transform.b * offset.0 + transform.d * offset.1,
    )
}

/// The screen area a group's picture covers: what it shows and its shadow,
/// cut to its bounds, its mask and the area it may draw in.
pub(super) fn region(group: &Group, clip: Rect, content: &[Picture], mask: &[Picture]) -> Option<Rect> {
    let margin = layers::reach(&group.effects.filters) * scale_of(group_flat(group));
    let mut area = covered(content).map(|area| {
        Rect::new(
            area.origin.x - margin,
            area.origin.y - margin,
            area.size.width + 2.0 * margin,
            area.size.height + 2.0 * margin,
        )
    });
    if let Some(shadow) = &group.shadow {
        let source = match &shadow.path {
            Some(figures) => {
                let points: Vec<Point> = figures.iter().flatten().copied().collect();
                let (x0, x1) = points
                    .iter()
                    .fold((f64::INFINITY, f64::NEG_INFINITY), |(low, high), point| {
                        (low.min(point.x), high.max(point.x))
                    });
                let (y0, y1) = points
                    .iter()
                    .fold((f64::INFINITY, f64::NEG_INFINITY), |(low, high), point| {
                        (low.min(point.y), high.max(point.y))
                    });
                (x0 < x1 && y0 < y1)
                    .then(|| projected_box(&group_projective(group), Rect::new(x0, y0, x1 - x0, y1 - y0)))
            }
            None => area,
        };
        if let Some(source) = source {
            let (offset_x, offset_y) = screen_offset(group, shadow.offset);
            let margin = SHADOW_BLUR_SIGMA_MULTIPLIER * shadow.radius * scale_of(group_flat(group)) + 1.0;
            let moved = Rect::new(
                source.origin.x + offset_x - margin,
                source.origin.y + offset_y - margin,
                source.size.width + 2.0 * margin,
                source.size.height + 2.0 * margin,
            );
            area = Some(area.map_or(moved, |existing| union(existing, moved)));
        }
    }
    let mut area = area?;
    if group.clips {
        area = meet(area, projected_box(&group_projective(group), group.bounds));
    }
    if group.masked {
        area = meet(area, covered(mask)?);
    }
    let area = meet(area, clip);
    (area.size.width > 0.0 && area.size.height > 0.0).then_some(area)
}

/// Whether all `picture` draws lies inside the group's bounds (their corners
/// rounded by its radius), so clipping to them changes nothing.
pub(super) fn inside_bounds(group: &Group, picture: &Picture) -> bool {
    if group.perspective.is_some() || picture.perspective.is_some() || picture.path.starts_with(TRANSITION_MARK) {
        return false;
    }
    let Some(back) = geometry::invert(group.place) else {
        return false;
    };
    let area = Rect::new(0.0, 0.0, picture.area.0, picture.area.1);
    // Mode 2 is cropped to its area; the others draw in their content rect.
    let drawn = if picture.mode == CONTENT_MODE_ASPECT_FILL {
        area
    } else {
        render::content_rect(area, picture.size, picture.mode)
    };
    let bounds = group.bounds;
    let (radius_x, radius_y) = (
        group.radius.min(bounds.size.width / 2.0),
        group.radius.min(bounds.size.height / 2.0),
    );
    let (middle_x, middle_y) = (
        bounds.origin.x + bounds.size.width / 2.0,
        bounds.origin.y + bounds.size.height / 2.0,
    );
    let inside = |(x, y): (f64, f64)| {
        let (left, top) = (bounds.origin.x - BOUNDS_SLACK, bounds.origin.y - BOUNDS_SLACK);
        let (right, bottom) = (
            bounds.origin.x + bounds.size.width + BOUNDS_SLACK,
            bounds.origin.y + bounds.size.height + BOUNDS_SLACK,
        );
        if !(left..=right).contains(&x) || !(top..=bottom).contains(&y) {
            return false;
        }
        // Inside a rounded corner's square: within its ellipse.
        let corner = match (x < middle_x, y < middle_y) {
            (true, true) => layers::TOP_LEFT,
            (false, true) => layers::TOP_RIGHT,
            (true, false) => layers::BOTTOM_LEFT,
            (false, false) => layers::BOTTOM_RIGHT,
        };
        if group.square_corners & corner != 0 {
            return true;
        }
        let center_x = if x < bounds.origin.x + radius_x {
            bounds.origin.x + radius_x
        } else if x > bounds.origin.x + bounds.size.width - radius_x {
            bounds.origin.x + bounds.size.width - radius_x
        } else {
            return true;
        };
        let center_y = if y < bounds.origin.y + radius_y {
            bounds.origin.y + radius_y
        } else if y > bounds.origin.y + bounds.size.height - radius_y {
            bounds.origin.y + bounds.size.height - radius_y
        } else {
            return true;
        };
        let (delta_x, delta_y) = (
            (x - center_x) / (radius_x + BOUNDS_SLACK),
            (y - center_y) / (radius_y + BOUNDS_SLACK),
        );
        delta_x * delta_x + delta_y * delta_y <= 1.0
    };
    let x_edges = [drawn.origin.x, drawn.origin.x + drawn.size.width];
    let y_edges = [drawn.origin.y, drawn.origin.y + drawn.size.height];
    // The bounds (round or not) are convex: corners inside means all inside.
    x_edges.iter().all(|&x| {
        y_edges.iter().all(|&y| {
            let (screen_x, screen_y) = geometry::apply(picture.place, x, y);
            inside(geometry::apply(back, screen_x, screen_y))
        })
    })
}

fn union(first: Rect, second: Rect) -> Rect {
    let (left, top) = (first.origin.x.min(second.origin.x), first.origin.y.min(second.origin.y));
    let right = (first.origin.x + first.size.width).max(second.origin.x + second.size.width);
    let bottom = (first.origin.y + first.size.height).max(second.origin.y + second.size.height);
    Rect::new(left, top, right - left, bottom - top)
}
