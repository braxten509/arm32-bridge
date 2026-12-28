//! Vision `VNGeometryUtils` bounding circle, polygon area, and perimeter calculations.
//!
//! Used by `super::geometry`. Uses `super::geometry::{make_circle, read_xy, CONTOURS}`,
//! `super::{write_vision_error, ERROR_INVALID_ARGUMENT}`, `core_data::collections`,
//! `shared::{counted, object}`, and `apple_objects::runtime`.
//!
//! Main parts, in order: `wire_utilities`, bounding circle calculation, and Objective-C handlers.

use super::geometry::{contour_points_of, contour_shape_of, make_circle, read_xy};
use super::{write_vision_error, ERROR_INVALID_ARGUMENT};
use crate::apple::core_data::collections;
use crate::apple::shared::counted;
use crate::apple_objects::runtime::{Class, Id, Sel};

/// Attaches class methods to `VNGeometryUtils`.
fn bounding_circle_from_coords(coords: &[(f64, f64)]) -> Option<(f64, f64, f64)> {
    if coords.is_empty() {
        return None;
    }
    // Ritter's bounding circle refined to include every point.
    let first = coords[0];
    let farthest = coords.iter().copied().max_by(|one, two| {
        (one.0 - first.0)
            .hypot(one.1 - first.1)
            .total_cmp(&(two.0 - first.0).hypot(two.1 - first.1))
    })?;
    let opposite = coords.iter().copied().max_by(|one, two| {
        (one.0 - farthest.0)
            .hypot(one.1 - farthest.1)
            .total_cmp(&(two.0 - farthest.0).hypot(two.1 - farthest.1))
    })?;
    let mut center_x = (farthest.0 + opposite.0) * 0.5;
    let mut center_y = (farthest.1 + opposite.1) * 0.5;
    let mut radius = (opposite.0 - farthest.0).hypot(opposite.1 - farthest.1) * 0.5;
    for &(px, py) in coords {
        let distance = (px - center_x).hypot(py - center_y);
        if distance > radius {
            let new_radius = (radius + distance) * 0.5;
            let shift = (new_radius - radius) / distance.max(1.0e-12);
            center_x += (px - center_x) * shift;
            center_y += (py - center_y) * shift;
            radius = new_radius;
        }
    }
    Some((center_x, center_y, radius))
}

pub(super) extern "C" fn geometry_bounding_circle_contour(_: Class, _: Sel, contour: Id, error_out: *mut Id) -> Id {
    let Some(points) = contour_points_of(contour) else {
        write_vision_error(error_out, ERROR_INVALID_ARGUMENT, "contour is nil or empty");
        return 0;
    };
    // A circle is round in the picture, so measure with both axes in units of its width.
    let shape = contour_shape_of(contour);
    let coords: Vec<(f64, f64)> = points
        .into_iter()
        .map(|point| (point[0] as f64, point[1] as f64 / shape))
        .collect();
    match bounding_circle_from_coords(&coords) {
        Some((cx, cy, radius)) => make_circle(cx, cy * shape, radius),
        None => {
            write_vision_error(error_out, ERROR_INVALID_ARGUMENT, "contour has no points");
            0
        }
    }
}

pub(super) extern "C" fn geometry_bounding_circle_points(_: Class, _: Sel, points_array: Id, error_out: *mut Id) -> Id {
    let coords: Vec<(f64, f64)> = collections::array_items(points_array)
        .into_iter()
        .map(read_xy)
        .collect();
    match bounding_circle_from_coords(&coords) {
        Some((cx, cy, radius)) => make_circle(cx, cy, radius),
        None => {
            write_vision_error(error_out, ERROR_INVALID_ARGUMENT, "point list is empty");
            0
        }
    }
}

pub(super) extern "C" fn geometry_bounding_circle_simd(
    _: Class,
    _: Sel,
    points_pointer: *const [f32; 2],
    count: isize,
    error_out: *mut Id,
) -> Id {
    if points_pointer.is_null() || count <= 0 {
        write_vision_error(error_out, ERROR_INVALID_ARGUMENT, "SIMD point buffer is empty");
        return 0;
    }
    let slice = unsafe { std::slice::from_raw_parts(points_pointer, count as usize) };
    let coords: Vec<(f64, f64)> = slice.iter().map(|point| (point[0] as f64, point[1] as f64)).collect();
    match bounding_circle_from_coords(&coords) {
        Some((cx, cy, radius)) => make_circle(cx, cy, radius),
        None => {
            write_vision_error(error_out, ERROR_INVALID_ARGUMENT, "point buffer is empty");
            0
        }
    }
}

pub(super) extern "C" fn geometry_area(
    _: Class,
    _: Sel,
    area_out: *mut f64,
    contour: Id,
    oriented: u8,
    error_out: *mut Id,
) -> bool {
    let Some(points) = contour_points_of(contour) else {
        write_vision_error(error_out, ERROR_INVALID_ARGUMENT, "invalid contour");
        return false;
    };
    if points.len() < 3 {
        if !area_out.is_null() {
            unsafe { *area_out = 0.0 };
        }
        return true;
    }
    let mut sum = 0.0f64;
    for i in 0..points.len() {
        let current = points[i];
        let next = points[(i + 1) % points.len()];
        sum += current[0] as f64 * next[1] as f64 - next[0] as f64 * current[1] as f64;
    }
    // In units of the picture's width, squared.
    let sum = sum / contour_shape_of(contour);
    let area = if oriented != 0 { sum * 0.5 } else { (sum * 0.5).abs() };
    if !area_out.is_null() {
        unsafe { *area_out = area };
    }
    true
}

pub(super) extern "C" fn geometry_perimeter(
    _: Class,
    _: Sel,
    perimeter_out: *mut f64,
    contour: Id,
    error_out: *mut Id,
) -> bool {
    let Some(points) = contour_points_of(contour) else {
        write_vision_error(error_out, ERROR_INVALID_ARGUMENT, "invalid contour");
        return false;
    };
    if points.len() < 2 {
        if !perimeter_out.is_null() {
            unsafe { *perimeter_out = 0.0 };
        }
        return true;
    }
    let mut total = 0.0f64;
    for i in 0..points.len() {
        let current = points[i];
        let next = points[(i + 1) % points.len()];
        total += (next[0] as f64 - current[0] as f64).hypot(next[1] as f64 - current[1] as f64);
    }
    if !perimeter_out.is_null() {
        unsafe { *perimeter_out = total };
    }
    true
}

pub(super) extern "C" fn retain_object(this: Id, _: Sel) -> Id {
    counted::root_retain(this)
}

pub(super) extern "C" fn release_object(this: Id, _: Sel) {
    counted::root_release(this);
}

pub(super) extern "C" fn autorelease_object(this: Id, _: Sel) -> Id {
    counted::autorelease(this)
}

pub(super) extern "C" fn copy_self(this: Id, _: Sel, _zone: usize) -> Id {
    counted::retain(this)
}
