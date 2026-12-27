//! MapKit overlays (`MKShape`, `MKMultiPoint`, `MKPolyline`, `MKGeodesicPolyline`, `MKPolygon`, `MKMultiPolyline`, `MKMultiPolygon`, `MKCircle`, `MKTileOverlay`) and their renderers and legacy views.
//!
//! Used by `super::{register, geojson_and_format, controls_and_services}`. Uses
//! `super::{overlay_renderers, overlay_tables, tile_and_geodesic}`, `core_data::collections`,
//! `graphics::geometry`, `shared::{counted, described, object}`, and `apple_objects::runtime`.
//!
//! Main parts, in order: overlay geometry storage, `register`, GeoJSON/renderer helpers,
//! overlay constructors, and `MKShape` teardown.

use std::collections::HashMap;
use std::sync::Mutex;

use super::overlay_renderers::*;
use super::overlay_tables::OVERLAY_CLASSES;
use super::tile_and_geodesic::{
    meters_per_map_point_at, subdivide_geodesic, tile_bounding_rect, tile_coordinate, tile_dealloc, tile_init_template,
    tile_load_path, tile_set_size, tile_size, tile_url_for_path,
};
use super::{call_nsobject_dealloc, coordinate_for, map_point_for, Coordinate};
use crate::apple::core_data::collections;
use crate::apple::graphics::geometry::{Point, Rect};
use crate::apple::shared::counted;
use crate::apple::shared::described::describe;
use crate::apple::shared::object::{class_methods, methods};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

#[repr(C)]
#[derive(Clone, Copy)]
struct PointRange {
    location: usize,
    length: usize,
}

#[derive(Clone)]
pub(super) struct OverlayData {
    pub(super) points: Vec<Point>,
    pub(super) bounding_rect: Rect,
    pub(super) center: Coordinate,
    pub(super) radius: f64,
    pub(super) interior_polygons: Vec<Id>,
    pub(super) children: Vec<Id>,
}

pub(super) static OVERLAYS: Mutex<Option<HashMap<Id, OverlayData>>> = Mutex::new(None);

/// Registers all MapKit overlay geometry classes, renderers, and legacy overlay views.
pub(super) fn register() {
    describe(OVERLAY_CLASSES);

    let shape = runtime::class_named("MKShape");
    methods(
        shape,
        &[
            ("coordinate", overlay_coordinate as usize),
            ("boundingMapRect", overlay_bounding_rect as usize),
            ("intersectsMapRect:", overlay_intersects_rect as usize),
            ("canReplaceMapContent", overlay_false as usize),
            ("dealloc", overlay_dealloc as usize),
        ],
    );

    let multi_point = runtime::class_named("MKMultiPoint");
    methods(
        multi_point,
        &[
            ("points", multipoint_points as usize),
            ("pointCount", multipoint_count as usize),
            ("getCoordinates:range:", multipoint_get_coordinates as usize),
            ("locationAtPointIndex:", multipoint_location_at as usize),
            ("locationsAtPointIndexes:", multipoint_locations_at as usize),
        ],
    );

    let polyline = runtime::class_named("MKPolyline");
    class_methods(
        polyline,
        &[
            ("polylineWithPoints:count:", polyline_with_points as usize),
            ("polylineWithCoordinates:count:", polyline_with_coordinates as usize),
        ],
    );

    let geodesic = runtime::class_named("MKGeodesicPolyline");
    class_methods(
        geodesic,
        &[
            ("polylineWithPoints:count:", geodesic_with_points as usize),
            ("polylineWithCoordinates:count:", geodesic_with_coordinates as usize),
        ],
    );

    let polygon = runtime::class_named("MKPolygon");
    class_methods(
        polygon,
        &[
            ("polygonWithPoints:count:", polygon_with_points as usize),
            ("polygonWithCoordinates:count:", polygon_with_coordinates as usize),
            (
                "polygonWithPoints:count:interiorPolygons:",
                polygon_with_points_interiors as usize,
            ),
            (
                "polygonWithCoordinates:count:interiorPolygons:",
                polygon_with_coordinates_interiors as usize,
            ),
        ],
    );
    methods(polygon, &[("interiorPolygons", polygon_interiors as usize)]);

    let multi_polyline = runtime::class_named("MKMultiPolyline");
    methods(
        multi_polyline,
        &[
            ("initWithPolylines:", multi_init_children as usize),
            ("polylines", multi_children as usize),
        ],
    );

    let multi_polygon = runtime::class_named("MKMultiPolygon");
    methods(
        multi_polygon,
        &[
            ("initWithPolygons:", multi_init_children as usize),
            ("polygons", multi_children as usize),
        ],
    );

    let circle = runtime::class_named("MKCircle");
    class_methods(
        circle,
        &[
            ("circleWithCenterCoordinate:radius:", circle_with_center as usize),
            ("circleWithMapRect:", circle_with_rect as usize),
        ],
    );
    methods(circle, &[("radius", circle_radius as usize)]);

    let tile = runtime::class_named("MKTileOverlay");
    methods(
        tile,
        &[
            ("initWithURLTemplate:", tile_init_template as usize),
            ("tileSize", tile_size as usize),
            ("setTileSize:", tile_set_size as usize),
            ("URLForTilePath:", tile_url_for_path as usize),
            ("loadTileAtPath:result:", tile_load_path as usize),
            ("coordinate", tile_coordinate as usize),
            ("boundingMapRect", tile_bounding_rect as usize),
            ("intersectsMapRect:", overlay_true as usize),
            ("dealloc", tile_dealloc as usize),
        ],
    );

    for class_name in ["MKOverlayRenderer", "MKOverlayView"] {
        methods(
            runtime::class_named(class_name),
            &[
                ("pointForMapPoint:", renderer_point_for_map_point as usize),
                ("mapPointForPoint:", renderer_map_point_for_point as usize),
                ("rectForMapRect:", renderer_rect_for_map_rect as usize),
                ("mapRectForRect:", renderer_map_rect_for_rect as usize),
                ("canDrawMapRect:zoomScale:", renderer_can_draw as usize),
                ("drawMapRect:zoomScale:inContext:", renderer_draw as usize),
            ],
        );
    }

    for class_name in ["MKOverlayPathRenderer", "MKOverlayPathView"] {
        methods(
            runtime::class_named(class_name),
            &[
                (
                    "applyStrokePropertiesToContext:atZoomScale:",
                    path_apply_stroke as usize,
                ),
                ("applyFillPropertiesToContext:atZoomScale:", path_apply_fill as usize),
                ("strokePath:inContext:", path_stroke as usize),
                ("fillPath:inContext:", path_fill as usize),
            ],
        );
    }

    methods(
        runtime::class_named("MKGradientPolylineRenderer"),
        &[("setColors:atLocations:", gradient_set_colors as usize)],
    );
}

/// Builds an `MKMultiPoint` from a Rust slice of coordinates (used by GeoJSON decoder).
pub(super) fn make_multipoint_from_coords(coords: &[Coordinate]) -> Id {
    let points: Vec<Point> = coords.iter().copied().map(map_point_for).collect();
    store_overlay(
        runtime::class_named("MKMultiPoint"),
        overlay_from_points(points, Vec::new()),
    )
}

/// Builds an `MKPolyline` from a Rust slice of coordinates (used by GeoJSON decoder).
pub(super) fn make_polyline_from_coords(coords: &[Coordinate]) -> Id {
    let points: Vec<Point> = coords.iter().copied().map(map_point_for).collect();
    store_overlay(
        runtime::class_named("MKPolyline"),
        overlay_from_points(points, Vec::new()),
    )
}

/// Builds an `MKPolygon` from an exterior ring and optional interior hole polygons.
pub(super) fn make_polygon_from_coords(coords: &[Coordinate], interiors: Vec<Id>) -> Id {
    let points: Vec<Point> = coords.iter().copied().map(map_point_for).collect();
    store_overlay(
        runtime::class_named("MKPolygon"),
        overlay_from_points(points, interiors),
    )
}

fn store_overlay(class: Class, data: OverlayData) -> Id {
    let object = counted::autorelease(runtime::alloc_instance(class));
    OVERLAYS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_or_insert_with(HashMap::new)
        .insert(object, data);
    object
}

pub(super) fn overlay_of(object: Id) -> Option<OverlayData> {
    OVERLAYS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()?
        .get(&object)
        .cloned()
}

extern "C" fn overlay_dealloc(this: Id, _: Sel) {
    let removed = OVERLAYS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_mut()
        .and_then(|table| table.remove(&this));
    if let Some(data) = removed {
        for hole in data.interior_polygons {
            if hole != 0 {
                counted::release(hole);
            }
        }
        for child in data.children {
            if child != 0 {
                counted::release(child);
            }
        }
    }
    call_nsobject_dealloc(this);
}

fn bounds_of_points(points: &[Point]) -> Rect {
    if points.is_empty() {
        return Rect::default();
    }
    let min_x = points.iter().map(|point| point.x).fold(f64::MAX, f64::min);
    let max_x = points.iter().map(|point| point.x).fold(f64::MIN, f64::max);
    let min_y = points.iter().map(|point| point.y).fold(f64::MAX, f64::min);
    let max_y = points.iter().map(|point| point.y).fold(f64::MIN, f64::max);
    Rect::new(min_x, min_y, (max_x - min_x).max(0.0), (max_y - min_y).max(0.0))
}

fn overlay_from_points(points: Vec<Point>, interiors: Vec<Id>) -> OverlayData {
    let bounding_rect = bounds_of_points(&points);
    let center = coordinate_for(Point {
        x: bounding_rect.origin.x + bounding_rect.size.width * 0.5,
        y: bounding_rect.origin.y + bounding_rect.size.height * 0.5,
    });
    OverlayData {
        points,
        bounding_rect,
        center,
        radius: 0.0,
        interior_polygons: interiors.into_iter().map(counted::retain).collect(),
        children: Vec::new(),
    }
}

extern "C" fn overlay_coordinate(this: Id, _: Sel) -> Coordinate {
    overlay_of(this).map_or_else(Coordinate::default, |data| data.center)
}

extern "C" fn overlay_bounding_rect(this: Id, _: Sel) -> Rect {
    overlay_of(this).map_or_else(Rect::default, |data| data.bounding_rect)
}

extern "C" fn overlay_intersects_rect(this: Id, _: Sel, rect: Rect) -> bool {
    let bounds = overlay_bounding_rect(this, 0);
    bounds.origin.x < rect.origin.x + rect.size.width
        && bounds.origin.x + bounds.size.width > rect.origin.x
        && bounds.origin.y < rect.origin.y + rect.size.height
        && bounds.origin.y + bounds.size.height > rect.origin.y
}

extern "C" fn overlay_false(_: Id, _: Sel) -> bool {
    false
}

extern "C" fn overlay_true(_: Id, _: Sel) -> bool {
    true
}

extern "C" fn multipoint_points(this: Id, _: Sel) -> *const Point {
    OVERLAYS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|table| table.get(&this))
        .map_or(std::ptr::null(), |data| data.points.as_ptr())
}

extern "C" fn multipoint_count(this: Id, _: Sel) -> usize {
    overlay_of(this).map_or(0, |data| data.points.len())
}

extern "C" fn multipoint_get_coordinates(this: Id, _: Sel, out: *mut Coordinate, range: PointRange) {
    if out.is_null() {
        return;
    }
    let Some(data) = overlay_of(this) else { return };
    let end = range.location.saturating_add(range.length).min(data.points.len());
    for (offset, &point) in data.points[range.location.min(data.points.len())..end]
        .iter()
        .enumerate()
    {
        unsafe { *out.add(offset) = coordinate_for(point) };
    }
}

extern "C" fn multipoint_location_at(this: Id, _: Sel, index: usize) -> f64 {
    let Some(data) = overlay_of(this) else { return 0.0 };
    if data.points.len() <= 1 || index == 0 {
        return 0.0;
    }
    let mut cumulative = 0.0;
    let mut total = 0.0;
    for step in 1..data.points.len() {
        let seg = (data.points[step].x - data.points[step - 1].x).hypot(data.points[step].y - data.points[step - 1].y);
        total += seg;
        if step <= index {
            cumulative = total;
        }
    }
    if total > 0.0 {
        (cumulative / total).clamp(0.0, 1.0)
    } else {
        0.0
    }
}

extern "C" fn multipoint_locations_at(this: Id, _: Sel, index_set: Id) -> Id {
    let count = multipoint_count(this, 0);
    let mut list = Vec::new();
    for index in 0..count {
        if index_set != 0 && runtime::send(index_set, "containsIndex:", &[index]) & 0xFF != 0 {
            list.push(collections::number_float(multipoint_location_at(this, 0, index)));
        }
    }
    let array = counted::autorelease(collections::array_from(&list));
    for item in list {
        counted::release(item);
    }
    array
}

extern "C" fn polyline_with_points(class: Class, _: Sel, points: *const Point, count: usize) -> Id {
    let slice = if points.is_null() || count == 0 {
        &[]
    } else {
        unsafe { std::slice::from_raw_parts(points, count) }
    };
    store_overlay(class, overlay_from_points(slice.to_vec(), Vec::new()))
}

extern "C" fn polyline_with_coordinates(class: Class, _: Sel, coords: *const Coordinate, count: usize) -> Id {
    let slice = if coords.is_null() || count == 0 {
        &[]
    } else {
        unsafe { std::slice::from_raw_parts(coords, count) }
    };
    let points: Vec<Point> = slice.iter().copied().map(map_point_for).collect();
    store_overlay(class, overlay_from_points(points, Vec::new()))
}

extern "C" fn geodesic_with_points(class: Class, _: Sel, points: *const Point, count: usize) -> Id {
    let slice = if points.is_null() || count == 0 {
        &[]
    } else {
        unsafe { std::slice::from_raw_parts(points, count) }
    };
    let coords: Vec<Coordinate> = slice.iter().copied().map(coordinate_for).collect();
    store_overlay(class, overlay_from_points(subdivide_geodesic(&coords), Vec::new()))
}

extern "C" fn geodesic_with_coordinates(class: Class, _: Sel, coords: *const Coordinate, count: usize) -> Id {
    let slice = if coords.is_null() || count == 0 {
        &[]
    } else {
        unsafe { std::slice::from_raw_parts(coords, count) }
    };
    store_overlay(class, overlay_from_points(subdivide_geodesic(slice), Vec::new()))
}

extern "C" fn polygon_with_points(class: Class, selector: Sel, points: *const Point, count: usize) -> Id {
    polygon_with_points_interiors(class, selector, points, count, 0)
}

extern "C" fn polygon_with_points_interiors(
    class: Class,
    _: Sel,
    points: *const Point,
    count: usize,
    interiors: Id,
) -> Id {
    let slice = if points.is_null() || count == 0 {
        &[]
    } else {
        unsafe { std::slice::from_raw_parts(points, count) }
    };
    let holes = if interiors != 0 {
        collections::array_items(interiors)
    } else {
        Vec::new()
    };
    store_overlay(class, overlay_from_points(slice.to_vec(), holes))
}

extern "C" fn polygon_with_coordinates(class: Class, selector: Sel, coords: *const Coordinate, count: usize) -> Id {
    polygon_with_coordinates_interiors(class, selector, coords, count, 0)
}

extern "C" fn polygon_with_coordinates_interiors(
    class: Class,
    _: Sel,
    coords: *const Coordinate,
    count: usize,
    interiors: Id,
) -> Id {
    let slice = if coords.is_null() || count == 0 {
        &[]
    } else {
        unsafe { std::slice::from_raw_parts(coords, count) }
    };
    let points: Vec<Point> = slice.iter().copied().map(map_point_for).collect();
    let holes = if interiors != 0 {
        collections::array_items(interiors)
    } else {
        Vec::new()
    };
    store_overlay(class, overlay_from_points(points, holes))
}

extern "C" fn polygon_interiors(this: Id, _: Sel) -> Id {
    let items = overlay_of(this).map_or_else(Vec::new, |data| data.interior_polygons);
    counted::autorelease(collections::array_from(&items))
}

extern "C" fn multi_init_children(this: Id, _: Sel, array: Id) -> Id {
    let children = if array != 0 {
        collections::array_items(array)
    } else {
        Vec::new()
    };
    let mut min_x = f64::MAX;
    let mut min_y = f64::MAX;
    let mut max_x = f64::MIN;
    let mut max_y = f64::MIN;
    for &child in &children {
        if let Some(child_data) = overlay_of(child) {
            min_x = min_x.min(child_data.bounding_rect.origin.x);
            min_y = min_y.min(child_data.bounding_rect.origin.y);
            max_x = max_x.max(child_data.bounding_rect.origin.x + child_data.bounding_rect.size.width);
            max_y = max_y.max(child_data.bounding_rect.origin.y + child_data.bounding_rect.size.height);
        }
    }
    let bounding_rect = if min_x <= max_x && min_y <= max_y {
        Rect::new(min_x, min_y, max_x - min_x, max_y - min_y)
    } else {
        Rect::default()
    };
    let center = coordinate_for(Point {
        x: bounding_rect.origin.x + bounding_rect.size.width * 0.5,
        y: bounding_rect.origin.y + bounding_rect.size.height * 0.5,
    });
    let old = OVERLAYS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_or_insert_with(HashMap::new)
        .insert(
            this,
            OverlayData {
                points: Vec::new(),
                bounding_rect,
                center,
                radius: 0.0,
                interior_polygons: Vec::new(),
                children: children.into_iter().map(counted::retain).collect(),
            },
        );
    if let Some(previous) = old {
        for child in previous.children {
            counted::release(child);
        }
    }
    this
}

extern "C" fn multi_children(this: Id, _: Sel) -> Id {
    let items = overlay_of(this).map_or_else(Vec::new, |data| data.children);
    counted::autorelease(collections::array_from(&items))
}

extern "C" fn circle_with_center(class: Class, _: Sel, center: Coordinate, radius: f64) -> Id {
    let map_center = map_point_for(center);
    let meters_per_point = meters_per_map_point_at(center.latitude);
    let map_radius = if meters_per_point > 1.0e-6 {
        radius.max(0.0) / meters_per_point
    } else {
        0.0
    };
    let bounding_rect = Rect::new(
        map_center.x - map_radius,
        map_center.y - map_radius,
        map_radius * 2.0,
        map_radius * 2.0,
    );
    store_overlay(
        class,
        OverlayData {
            points: Vec::new(),
            bounding_rect,
            center,
            radius: radius.max(0.0),
            interior_polygons: Vec::new(),
            children: Vec::new(),
        },
    )
}

extern "C" fn circle_with_rect(class: Class, _: Sel, map_rect: Rect) -> Id {
    let center = coordinate_for(Point {
        x: map_rect.origin.x + map_rect.size.width * 0.5,
        y: map_rect.origin.y + map_rect.size.height * 0.5,
    });
    let meters_per_point = meters_per_map_point_at(center.latitude);
    let radius = map_rect.size.width.max(map_rect.size.height) * 0.5 * meters_per_point;
    store_overlay(
        class,
        OverlayData {
            points: Vec::new(),
            bounding_rect: map_rect,
            center,
            radius,
            interior_polygons: Vec::new(),
            children: Vec::new(),
        },
    )
}

extern "C" fn circle_radius(this: Id, _: Sel) -> f64 {
    overlay_of(this).map_or(0.0, |data| data.radius)
}
