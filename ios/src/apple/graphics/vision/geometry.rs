//! Vision geometry value types (`VNPoint`, `VNPoint3D`, `VNDetectedPoint`, `VNRecognizedPoint`, `VNVector`, `VNCircle`, `VNContour`, and `VNGeometryUtils`).
//!
//! Used by `super::{register, observations, algorithms}`. Uses `core_data`, `graphics::geometry`,
//! `shared::{counted, described, object, properties}`, and `apple_objects::runtime`.
//!
//! Main parts, in order: 4x4 matrix ABI layout, contour storage, `register`, point/vector/circle
//! methods, `VNContour` methods, and `VNGeometryUtils` area/perimeter/bounding-circle math.

use std::collections::HashMap;
use std::sync::Mutex;

use super::geometry_utilities::{
    autorelease_object, copy_self, geometry_area, geometry_bounding_circle_contour, geometry_bounding_circle_points,
    geometry_bounding_circle_simd, geometry_perimeter, release_object, retain_object,
};
use super::{write_vision_error, ERROR_INVALID_ARGUMENT};
use crate::apple::core_data::collections;
use crate::apple::graphics::geometry::Point;
use crate::apple::shared::counted;
use crate::apple::shared::described::{describe, Described, Kind, BARE};
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

/// `simd_float4x4` ABI-compatible 4x4 column-major transform.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub(super) struct Float4x4 {
    pub(super) columns: [[f32; 4]; 4],
}

impl Default for Float4x4 {
    fn default() -> Self {
        Self {
            columns: [
                [1.0, 0.0, 0.0, 0.0],
                [0.0, 1.0, 0.0, 0.0],
                [0.0, 0.0, 1.0, 0.0],
                [0.0, 0.0, 0.0, 1.0],
            ],
        }
    }
}

/// Stored normalized points and hierarchy for a `VNContour`.
#[derive(Clone)]
pub(super) struct ContourData {
    pub(super) points: Vec<[f32; 2]>,
    pub(super) children: Vec<Id>,
    pub(super) index_path: Id,
    /// Width over height of the picture the outline was traced on.
    pub(super) shape: f64,
}

pub(super) static CONTOURS: Mutex<Option<HashMap<Id, ContourData>>> = Mutex::new(None);
static POINTS_3_DIMENSION: Mutex<Option<HashMap<Id, Float4x4>>> = Mutex::new(None);

const GEOMETRY_CLASSES: &[Described] = &[
    Described {
        name: "VNPoint",
        properties: &[("x", Kind::Real(0.0)), ("y", Kind::Real(0.0))],
        ..BARE
    },
    Described {
        name: "VNDetectedPoint",
        parent: "VNPoint",
        properties: &[("confidence", Kind::Single(0.0))],
        ..BARE
    },
    Described {
        name: "VNRecognizedPoint",
        parent: "VNDetectedPoint",
        properties: &[("identifier", Kind::Copied)],
        ..BARE
    },
    Described {
        name: "VNPoint3D",
        ..BARE
    },
    Described {
        name: "VNRecognizedPoint3D",
        parent: "VNPoint3D",
        properties: &[("identifier", Kind::Copied)],
        ..BARE
    },
    Described {
        name: "VNHumanBodyRecognizedPoint3D",
        parent: "VNRecognizedPoint3D",
        properties: &[("parentJoint", Kind::Copied)],
        ..BARE
    },
    Described {
        name: "VNVector",
        properties: &[("x", Kind::Real(0.0)), ("y", Kind::Real(0.0))],
        ..BARE
    },
    Described {
        name: "VNCircle",
        properties: &[("center", Kind::Strong), ("radius", Kind::Real(0.0))],
        ..BARE
    },
    Described {
        name: "VNGeometryUtils",
        ..BARE
    },
];

/// Registers all Vision geometry classes and their math methods.
pub(super) fn register() {
    describe(GEOMETRY_CLASSES);

    let point = runtime::class_named("VNPoint");
    class_methods(
        point,
        &[
            ("zeroPoint", point_zero as usize),
            ("pointByApplyingVector:toPoint:", point_apply_vector as usize),
            ("distanceBetweenPoint:point:", point_distance_between as usize),
        ],
    );
    methods(
        point,
        &[
            ("initWithX:y:", point_init_xy as usize),
            ("initWithLocation:", point_init_location as usize),
            ("location", point_location as usize),
            ("distanceToPoint:", point_distance_to as usize),
        ],
    );

    let point_3d = runtime::class_named("VNPoint3D");
    methods(
        point_3d,
        &[
            ("initWithPosition:", point3d_init as usize),
            ("position", point3d_position as usize),
            ("dealloc", point3d_dealloc as usize),
        ],
    );
    let body_point_3d = runtime::class_named("VNHumanBodyRecognizedPoint3D");
    methods(body_point_3d, &[("localPosition", point3d_position as usize)]);

    let vector = runtime::class_named("VNVector");
    class_methods(
        vector,
        &[
            ("zeroVector", vector_zero as usize),
            ("unitVectorForVector:", vector_unit as usize),
            ("vectorByMultiplyingVector:byScalar:", vector_scale as usize),
            ("vectorByAddingVector:toVector:", vector_add as usize),
            ("vectorBySubtractingVector:fromVector:", vector_sub as usize),
            ("dotProductOfVector:vector:", vector_dot as usize),
        ],
    );
    methods(
        vector,
        &[
            ("initWithXComponent:yComponent:", point_init_xy as usize),
            ("initWithR:theta:", vector_init_polar as usize),
            ("initWithVectorHead:tail:", vector_init_head_tail as usize),
            ("x", vector_x as usize),
            ("y", vector_y as usize),
            ("r", vector_length as usize),
            ("theta", vector_theta as usize),
            ("length", vector_length as usize),
            ("squaredLength", vector_squared_length as usize),
        ],
    );

    let circle = runtime::class_named("VNCircle");
    class_methods(circle, &[("zeroCircle", circle_zero as usize)]);
    methods(
        circle,
        &[
            ("initWithCenter:radius:", circle_init_radius as usize),
            ("initWithCenter:diameter:", circle_init_diameter as usize),
            ("diameter", circle_diameter as usize),
            ("containsPoint:", circle_contains_point as usize),
            (
                "containsPoint:inCircumferentialRingOfWidth:",
                circle_contains_in_ring as usize,
            ),
        ],
    );

    let contour = define_class("VNContour", "NSObject", 8);
    counted::count_class(contour);
    methods(
        contour,
        &[
            ("pointCount", contour_point_count as usize),
            ("normalizedPoints", contour_normalized_points as usize),
            ("normalizedPath", contour_normalized_path as usize),
            ("aspectRatio", contour_aspect_ratio as usize),
            ("gamebridgeImageShape", contour_shape as usize),
            ("childContourCount", contour_child_count as usize),
            ("childContours", contour_children as usize),
            ("childContourAtIndex:error:", contour_child_at as usize),
            ("indexPath", contour_index_path as usize),
            ("polygonApproximationWithEpsilon:error:", contour_polygon as usize),
            ("retain", retain_object as usize),
            ("release", release_object as usize),
            ("autorelease", autorelease_object as usize),
            ("copyWithZone:", copy_self as usize),
        ],
    );

    let geometry_utilities = runtime::class_named("VNGeometryUtils");
    class_methods(
        geometry_utilities,
        &[
            (
                "boundingCircleForContour:error:",
                geometry_bounding_circle_contour as usize,
            ),
            (
                "boundingCircleForPoints:error:",
                geometry_bounding_circle_points as usize,
            ),
            (
                "boundingCircleForSIMDPoints:pointCount:error:",
                geometry_bounding_circle_simd as usize,
            ),
            ("calculateArea:forContour:orientedArea:error:", geometry_area as usize),
            ("calculatePerimeter:forContour:error:", geometry_perimeter as usize),
        ],
    );
}

/// Creates a retained `VNContour` holding `points` and child contours.
pub(super) fn make_contour(points: Vec<[f32; 2]>, children: Vec<Id>, index_path: Id, shape: f64) -> Id {
    let object = runtime::alloc_instance(runtime::class_named("VNContour"));
    let kept_path = if index_path != 0 {
        counted::retain(index_path)
    } else {
        0
    };
    let kept_children: Vec<Id> = children.into_iter().map(counted::retain).collect();
    CONTOURS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_or_insert_with(HashMap::new)
        .insert(
            object,
            ContourData {
                points,
                children: kept_children,
                index_path: kept_path,
                shape,
            },
        );
    counted::track(object, free_contour);
    counted::autorelease(object)
}

/// Reads the points of a `VNContour`.
pub(super) fn contour_points_of(object: Id) -> Option<Vec<[f32; 2]>> {
    CONTOURS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()?
        .get(&object)
        .map(|data| data.points.clone())
}

/// The width over height of the picture a `VNContour` was traced on; 1 for one that is not known.
pub(super) fn contour_shape_of(object: Id) -> f64 {
    CONTOURS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|table| table.get(&object))
        .map_or(1.0, |data| data.shape)
}

extern "C" fn contour_shape(this: Id, _: Sel) -> f64 {
    contour_shape_of(this)
}

fn free_contour(object: Id) {
    let removed = CONTOURS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_mut()
        .and_then(|table| table.remove(&object));
    if let Some(data) = removed {
        if data.index_path != 0 {
            counted::release(data.index_path);
        }
        for child in data.children {
            counted::release(child);
        }
    }
}

pub(super) fn read_xy(object: Id) -> (f64, f64) {
    let x = property_get(object, "x").map_or(0.0, f64::from_bits);
    let y = property_get(object, "y").map_or(0.0, f64::from_bits);
    (x, y)
}

fn write_xy(object: Id, x: f64, y: f64) {
    property_set(object, "x", x.to_bits());
    property_set(object, "y", y.to_bits());
}

fn make_point(x: f64, y: f64) -> Id {
    let object = counted::autorelease(runtime::alloc_instance(runtime::class_named("VNPoint")));
    write_xy(object, x, y);
    object
}

fn make_vector(x: f64, y: f64) -> Id {
    let object = counted::autorelease(runtime::alloc_instance(runtime::class_named("VNVector")));
    write_xy(object, x, y);
    object
}

pub(super) fn make_circle(center_x: f64, center_y: f64, radius: f64) -> Id {
    let object = counted::autorelease(runtime::alloc_instance(runtime::class_named("VNCircle")));
    let center = make_point(center_x, center_y);
    property_set_object(object, "center", center);
    property_set(object, "radius", radius.to_bits());
    object
}

extern "C" fn point_zero(_: Class, _: Sel) -> Id {
    make_point(0.0, 0.0)
}

extern "C" fn point_init_xy(this: Id, _: Sel, x: f64, y: f64) -> Id {
    write_xy(this, x, y);
    this
}

extern "C" fn point_init_location(this: Id, _: Sel, location: Point) -> Id {
    write_xy(this, location.x, location.y);
    this
}

extern "C" fn point_location(this: Id, _: Sel) -> Point {
    let (x, y) = read_xy(this);
    Point { x, y }
}

extern "C" fn point_apply_vector(_: Class, _: Sel, vector: Id, point: Id) -> Id {
    let (vx, vy) = read_xy(vector);
    let (px, py) = read_xy(point);
    make_point(px + vx, py + vy)
}

extern "C" fn point_distance_between(_: Class, _: Sel, first: Id, second: Id) -> f64 {
    let (x1, y1) = read_xy(first);
    let (x2, y2) = read_xy(second);
    (x2 - x1).hypot(y2 - y1)
}

extern "C" fn point_distance_to(this: Id, _: Sel, other: Id) -> f64 {
    let (x1, y1) = read_xy(this);
    let (x2, y2) = read_xy(other);
    (x2 - x1).hypot(y2 - y1)
}

extern "C" fn point3d_init(this: Id, _: Sel, position: Float4x4) -> Id {
    POINTS_3_DIMENSION
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_or_insert_with(HashMap::new)
        .insert(this, position);
    this
}

extern "C" fn point3d_position(this: Id, _: Sel) -> Float4x4 {
    POINTS_3_DIMENSION
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|table| table.get(&this).copied())
        .unwrap_or_default()
}

extern "C" fn point3d_dealloc(this: Id, _: Sel) {
    if let Some(table) = POINTS_3_DIMENSION
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_mut()
    {
        table.remove(&this);
    }
    super::call_nsobject_dealloc(this);
}

extern "C" fn vector_zero(_: Class, _: Sel) -> Id {
    make_vector(0.0, 0.0)
}

extern "C" fn vector_init_polar(this: Id, _: Sel, radius: f64, theta: f64) -> Id {
    write_xy(this, radius * theta.cos(), radius * theta.sin());
    this
}

extern "C" fn vector_init_head_tail(this: Id, _: Sel, head: Id, tail: Id) -> Id {
    let (hx, hy) = read_xy(head);
    let (tx, ty) = read_xy(tail);
    write_xy(this, tx - hx, ty - hy);
    this
}

extern "C" fn vector_length(this: Id, _: Sel) -> f64 {
    let (x, y) = read_xy(this);
    x.hypot(y)
}

extern "C" fn vector_squared_length(this: Id, _: Sel) -> f64 {
    let (x, y) = read_xy(this);
    x * x + y * y
}

extern "C" fn vector_theta(this: Id, _: Sel) -> f64 {
    let (x, y) = read_xy(this);
    y.atan2(x)
}

extern "C" fn vector_x(this: Id, _: Sel) -> f64 {
    let value = property_get(this, "x").map_or(0.0, f64::from_bits);
    if !value.is_finite() {
        collections::raise_named(
            "NSInvalidArgumentException",
            "VNVector: vector component is undefined".to_string(),
        );
        return 0.0;
    }
    value
}

extern "C" fn vector_y(this: Id, _: Sel) -> f64 {
    let value = property_get(this, "y").map_or(0.0, f64::from_bits);
    if !value.is_finite() {
        collections::raise_named(
            "NSInvalidArgumentException",
            "VNVector: vector component is undefined".to_string(),
        );
        return 0.0;
    }
    value
}

extern "C" fn vector_unit(_: Class, _: Sel, vector: Id) -> Id {
    let (x, y) = read_xy(vector);
    let length = x.hypot(y);
    if !length.is_finite() || length == 0.0 {
        return make_vector(f64::NAN, f64::NAN);
    }
    make_vector(x / length, y / length)
}

extern "C" fn vector_scale(_: Class, _: Sel, vector: Id, scalar: f64) -> Id {
    let (x, y) = read_xy(vector);
    make_vector(x * scalar, y * scalar)
}

extern "C" fn vector_add(_: Class, _: Sel, first: Id, second: Id) -> Id {
    let (x1, y1) = read_xy(first);
    let (x2, y2) = read_xy(second);
    make_vector(x1 + x2, y1 + y2)
}

extern "C" fn vector_sub(_: Class, _: Sel, first: Id, second: Id) -> Id {
    let (x1, y1) = read_xy(first);
    let (x2, y2) = read_xy(second);
    make_vector(x2 - x1, y2 - y1)
}

extern "C" fn vector_dot(_: Class, _: Sel, first: Id, second: Id) -> f64 {
    let (x1, y1) = read_xy(first);
    let (x2, y2) = read_xy(second);
    x1 * x2 + y1 * y2
}

extern "C" fn circle_zero(_: Class, _: Sel) -> Id {
    make_circle(0.0, 0.0, 0.0)
}

extern "C" fn circle_init_radius(this: Id, _: Sel, center: Id, radius: f64) -> Id {
    if !radius.is_finite() || radius < 0.0 {
        counted::release(this);
        return 0;
    }
    property_set_object(this, "center", center);
    property_set(this, "radius", radius.to_bits());
    this
}

extern "C" fn circle_init_diameter(this: Id, _: Sel, center: Id, diameter: f64) -> Id {
    circle_init_radius(this, 0, center, diameter * 0.5)
}

extern "C" fn circle_diameter(this: Id, _: Sel) -> f64 {
    property_get(this, "radius").map_or(0.0, f64::from_bits) * 2.0
}

extern "C" fn circle_contains_point(this: Id, _: Sel, point: Id) -> bool {
    let center = property_get(this, "center").unwrap_or(0) as Id;
    let radius = property_get(this, "radius").map_or(0.0, f64::from_bits);
    let (cx, cy) = read_xy(center);
    let (px, py) = read_xy(point);
    (px - cx).hypot(py - cy) <= radius + 1.0e-9
}

extern "C" fn circle_contains_in_ring(this: Id, _: Sel, point: Id, ring_width: f64) -> bool {
    let center = property_get(this, "center").unwrap_or(0) as Id;
    let radius = property_get(this, "radius").map_or(0.0, f64::from_bits);
    let (cx, cy) = read_xy(center);
    let (px, py) = read_xy(point);
    let distance = (px - cx).hypot(py - cy);
    (distance - radius).abs() <= ring_width.max(0.0) * 0.5 + 1.0e-9
}

extern "C" fn contour_point_count(this: Id, _: Sel) -> isize {
    CONTOURS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|table| table.get(&this))
        .map_or(0, |data| data.points.len() as isize)
}

extern "C" fn contour_normalized_points(this: Id, _: Sel) -> *const [f32; 2] {
    CONTOURS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|table| table.get(&this))
        .map_or(std::ptr::null(), |data| data.points.as_ptr())
}

extern "C" fn contour_normalized_path(_this: Id, _: Sel) -> Id {
    0
}

extern "C" fn contour_aspect_ratio(this: Id, _: Sel) -> f32 {
    let Some(points) = contour_points_of(this) else {
        return 1.0;
    };
    if points.is_empty() {
        return 1.0;
    }
    let min_x = points.iter().map(|point| point[0]).fold(f32::MAX, f32::min);
    let max_x = points.iter().map(|point| point[0]).fold(f32::MIN, f32::max);
    let min_y = points.iter().map(|point| point[1]).fold(f32::MAX, f32::min);
    let max_y = points.iter().map(|point| point[1]).fold(f32::MIN, f32::max);
    let height = (max_y - min_y).max(1.0e-6);
    (max_x - min_x) / height
}

extern "C" fn contour_child_count(this: Id, _: Sel) -> isize {
    CONTOURS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|table| table.get(&this))
        .map_or(0, |data| data.children.len() as isize)
}

extern "C" fn contour_children(this: Id, _: Sel) -> Id {
    let items = CONTOURS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|table| table.get(&this))
        .map(|data| data.children.clone())
        .unwrap_or_default();
    counted::autorelease(collections::array_from(&items))
}

extern "C" fn contour_child_at(this: Id, _: Sel, index: usize, error_out: *mut Id) -> Id {
    let found = CONTOURS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|table| table.get(&this))
        .and_then(|data| data.children.get(index).copied());
    match found {
        Some(child) => child,
        None => {
            write_vision_error(error_out, ERROR_INVALID_ARGUMENT, "child contour index out of bounds");
            0
        }
    }
}

extern "C" fn contour_index_path(this: Id, _: Sel) -> Id {
    CONTOURS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|table| table.get(&this))
        .map_or(0, |data| data.index_path)
}

extern "C" fn contour_polygon(this: Id, _: Sel, epsilon: f32, error_out: *mut Id) -> Id {
    let Some(points) = contour_points_of(this) else {
        write_vision_error(error_out, ERROR_INVALID_ARGUMENT, "invalid contour");
        return 0;
    };
    // An outline is closed: simplify the way round, back to the first point.
    let mut round = points;
    if round.len() > 2 && round.first() != round.last() {
        round.push(round[0]);
    }
    let simplified = douglas_peucker(&round, epsilon.max(0.0));
    make_contour(simplified, Vec::new(), 0, contour_shape_of(this))
}

fn douglas_peucker(points: &[[f32; 2]], epsilon: f32) -> Vec<[f32; 2]> {
    if points.len() <= 2 || epsilon <= 0.0 {
        return points.to_vec();
    }
    let first = points[0];
    let last = points[points.len() - 1];
    let mut best_index = 0usize;
    let mut best_distance = 0.0f32;
    for (index, &point) in points.iter().enumerate().skip(1).take(points.len() - 2) {
        let distance = point_to_segment_distance(point, first, last);
        if distance > best_distance {
            best_distance = distance;
            best_index = index;
        }
    }
    if best_distance > epsilon {
        let mut left = douglas_peucker(&points[..=best_index], epsilon);
        let right = douglas_peucker(&points[best_index..], epsilon);
        left.pop();
        left.extend_from_slice(&right);
        left
    } else {
        vec![first, last]
    }
}

fn point_to_segment_distance(point: [f32; 2], start: [f32; 2], end: [f32; 2]) -> f32 {
    let delta_x = end[0] - start[0];
    let delta_y = end[1] - start[1];
    let squared = delta_x * delta_x + delta_y * delta_y;
    if squared < 1.0e-12 {
        return (point[0] - start[0]).hypot(point[1] - start[1]);
    }
    let projection = (((point[0] - start[0]) * delta_x + (point[1] - start[1]) * delta_y) / squared).clamp(0.0, 1.0);
    let closest_x = start[0] + projection * delta_x;
    let closest_y = start[1] + projection * delta_y;
    (point[0] - closest_x).hypot(point[1] - closest_y)
}
