//! Apple MapKit (`MK*`): overlays, CoreGraphics renderers, GeoJSON decoder, distance formatter, map configurations, controls, snapshots, directions, and search error responses.
//!
//! Used by `crate::apple::register` after `services::newer::register`. Uses `core_data`,
//! `graphics::{drawing, geometry}`, `services::{extras, map_math}`, `shared::{counted, described,
//! object, properties}`, `apple_objects::runtime`, and `loader::symbols`.
//!
//! Main parts, in order: submodules, C coordinate/region structs, POI constants, `register`,
//! coordinate projection helpers, and `NSValue` / `NSUserActivity` MapKit categories.

mod controls_and_services;
mod geojson_and_format;
mod overlay_renderers;
mod overlay_tables;
mod overlays;
mod service_tables;
mod snapshotter;
mod tile_and_geodesic;

use std::f64::consts::PI;

use crate::apple::core_data::string;
use crate::apple::graphics::geometry::{Point, Rect};
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::{property_get, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};
use crate::loader::symbols::{leak, Registry};

pub(super) const WORLD_SIDE: f64 = 268_435_456.0;
pub(super) const MAP_ERROR_DOMAIN: &str = "MKErrorDomain";
/// `MKErrorServerFailure` (2).
pub(super) const MAP_ERROR_SERVER_FAILURE: isize = 2;
/// `MKErrorDecodingFailed` (6).
pub(super) const MAP_ERROR_DECODING_FAILED: isize = 6;

const EXTRA_POI_CATEGORIES: &[(&str, &str)] = &[
    (
        "MKPointOfInterestCategoryAirportTerminal",
        "MKPOICategoryAirportTerminal",
    ),
    (
        "MKPointOfInterestCategoryAutomotiveDealership",
        "MKPOICategoryAutomotiveDealership",
    ),
    (
        "MKPointOfInterestCategoryCommercialVehicleDealership",
        "MKPOICategoryCommercialVehicleDealership",
    ),
    (
        "MKPointOfInterestCategoryInformationBooth",
        "MKPOICategoryInformationBooth",
    ),
    (
        "MKPointOfInterestCategoryMotorbikeDealership",
        "MKPOICategoryMotorbikeDealership",
    ),
    ("MKPointOfInterestCategoryPicnicArea", "MKPOICategoryPicnicArea"),
    ("MKPointOfInterestCategoryRangerStation", "MKPOICategoryRangerStation"),
    ("MKPointOfInterestCategoryRestArea", "MKPOICategoryRestArea"),
    ("MKPointOfInterestCategoryScenicView", "MKPOICategoryScenicView"),
    ("MKPointOfInterestCategoryTicketOffice", "MKPOICategoryTicketOffice"),
    ("MKPointOfInterestCategoryVisitorCenter", "MKPOICategoryVisitorCenter"),
];

/// `CLLocationCoordinate2D`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct Coordinate {
    pub(super) latitude: f64,
    pub(super) longitude: f64,
}

/// `MKCoordinateSpan`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct CoordinateSpan {
    pub(super) latitude_delta: f64,
    pub(super) longitude_delta: f64,
}

/// `MKCoordinateRegion`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct CoordinateRegion {
    pub(super) center: Coordinate,
    pub(super) span: CoordinateSpan,
}

/// `MKTileOverlayPath`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct TileOverlayPath {
    pub(super) x: isize,
    pub(super) y: isize,
    pub(super) z: isize,
    pub(super) content_scale_factor: f64,
}

/// Registers all MapKit classes, methods, categories, and missing POI category symbols.
pub fn register(registry: &mut Registry) {
    for &(symbol, value) in EXTRA_POI_CATEGORIES {
        registry.data(symbol, leak(string::make(value)));
    }
    overlays::register();
    geojson_and_format::register();
    controls_and_services::register();

    let activity = runtime::class_named("NSUserActivity");
    if activity != 0 {
        methods(
            activity,
            &[
                ("mapItem", activity_map_item as usize),
                ("setMapItem:", activity_set_map_item as usize),
            ],
        );
    }
}

/// Projects a WGS-84 coordinate into Web Mercator `MKMapPoint`.
pub(super) fn map_point_for(coordinate: Coordinate) -> Point {
    let sine = coordinate.latitude.clamp(-85.0, 85.0).to_radians().sin();
    Point {
        x: (coordinate.longitude + 180.0) / 360.0 * WORLD_SIDE,
        y: (0.5 - ((1.0 + sine) / (1.0 - sine)).ln() / (4.0 * PI)) * WORLD_SIDE,
    }
}

/// Unprojects a Web Mercator `MKMapPoint` into a WGS-84 coordinate.
pub(super) fn coordinate_for(point: Point) -> Coordinate {
    let wrapped = (point.x / WORLD_SIDE * 360.0).rem_euclid(360.0);
    let latitude = (2.0 * (PI - 2.0 * PI * point.y / WORLD_SIDE).exp().atan() - PI / 2.0).to_degrees();
    Coordinate {
        latitude,
        longitude: wrapped - 180.0,
    }
}

/// Converts a `CoordinateRegion` to its bounding `MKMapRect`.
pub(super) fn map_rect_for_region(region: CoordinateRegion) -> Rect {
    let north_west = map_point_for(Coordinate {
        latitude: region.center.latitude + region.span.latitude_delta * 0.5,
        longitude: region.center.longitude - region.span.longitude_delta * 0.5,
    });
    let south_east = map_point_for(Coordinate {
        latitude: region.center.latitude - region.span.latitude_delta * 0.5,
        longitude: region.center.longitude + region.span.longitude_delta * 0.5,
    });
    Rect::new(
        north_west.x.min(south_east.x),
        north_west.y.min(south_east.y),
        (south_east.x - north_west.x).abs(),
        (south_east.y - north_west.y).abs(),
    )
}

/// Converts an `MKMapRect` to its `CoordinateRegion`.
pub(super) fn region_for_map_rect(rect: Rect) -> CoordinateRegion {
    let center = coordinate_for(Point {
        x: rect.origin.x + rect.size.width * 0.5,
        y: rect.origin.y + rect.size.height * 0.5,
    });
    let top = coordinate_for(rect.origin);
    let bottom = coordinate_for(Point {
        x: rect.origin.x + rect.size.width,
        y: rect.origin.y + rect.size.height,
    });
    CoordinateRegion {
        center,
        span: CoordinateSpan {
            latitude_delta: (top.latitude - bottom.latitude).abs(),
            longitude_delta: rect.size.width / WORLD_SIDE * 360.0,
        },
    }
}

/// Invokes `-[NSObject dealloc]` after cleaning MapKit side-table entries.
pub(super) fn call_nsobject_dealloc(this: Id) {
    let selector = runtime::sel("dealloc");
    let implementation = {
        let mut state = runtime::lock();
        state.lookup(runtime::class_named("NSObject"), selector)
    };
    if let Some(function) = implementation {
        let dealloc: extern "C" fn(Id, Sel) = unsafe { std::mem::transmute(function) };
        dealloc(this, selector);
    }
}

extern "C" fn activity_map_item(this: Id, _: Sel) -> Id {
    property_get(this, "mapItem").unwrap_or(0) as Id
}

extern "C" fn activity_set_map_item(this: Id, _: Sel, item: Id) {
    property_set_object(this, "mapItem", item);
}
