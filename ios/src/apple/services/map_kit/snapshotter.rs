//! MapKit camera/boundary/filter helpers, control views, and `MKMapSnapshotter` rendering.
//!
//! Used by `super::controls_and_services`. Uses `super::{coordinate_for, map_point_for,
//! Coordinate, CoordinateRegion, CoordinateSpan, WORLD_SIDE}`, `core_data::collections`,
//! `graphics::{drawing, geometry}`, `shared::{counted, object, properties}`,
//! `apple_objects::runtime`, and `apple_system::mach`.
//!
//! Main parts, in order: snapshot rect storage, `register_camera_and_filters`,
//! `register_snapshotter`, control/camera handlers, and off-screen snapshot rasterization.

use std::collections::HashMap;
use std::sync::Mutex;

use super::controls_and_services::{map_annotations, map_visible_rect};
use super::{
    call_nsobject_dealloc, coordinate_for, map_point_for, map_rect_for_region, region_for_map_rect, Coordinate,
    CoordinateRegion, MAP_ERROR_DOMAIN, MAP_ERROR_SERVER_FAILURE, WORLD_SIDE,
};
use crate::apple::core_data::{collections, run_loop, string};
use crate::apple::graphics::geometry::{Point, Rect, Size};
use crate::apple::services::{core_location, extras};
use crate::apple::shared::object::{class_methods, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_new, property_set_object};
use crate::apple::shared::{counted, done_blocks};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::apple_system::mach::{block_copy, block_release, BlockHeader};

static SNAPSHOT_RECTS: Mutex<Option<HashMap<Id, (Rect, Size)>>> = Mutex::new(None);

pub(super) fn register_camera_and_filters() {
    let camera = runtime::class_named("MKMapCamera");
    class_methods(
        camera,
        &[
            (
                "cameraLookingAtCenterCoordinate:fromDistance:pitch:heading:",
                camera_from_distance as usize,
            ),
            (
                "cameraLookingAtCenterCoordinate:fromEyeCoordinate:eyeAltitude:",
                camera_from_eye as usize,
            ),
            (
                "cameraLookingAtMapItem:forViewSize:allowPitch:",
                camera_for_map_item as usize,
            ),
        ],
    );
    methods(
        camera,
        &[
            ("centerCoordinate", camera_center as usize),
            ("setCenterCoordinate:", camera_set_center as usize),
        ],
    );

    let boundary = runtime::class_named("MKMapCameraBoundary");
    methods(
        boundary,
        &[
            ("initWithMapRect:", boundary_init_rect as usize),
            ("initWithCoordinateRegion:", boundary_init_region as usize),
            ("mapRect", boundary_rect as usize),
            ("region", boundary_region as usize),
        ],
    );

    let poi_filter = runtime::class_named("MKPointOfInterestFilter");
    class_methods(
        poi_filter,
        &[
            ("filterIncludingAllCategories", poi_filter_all as usize),
            ("filterExcludingAllCategories", poi_filter_none as usize),
        ],
    );
    methods(
        poi_filter,
        &[
            ("initIncludingCategories:", poi_init_including as usize),
            ("initExcludingCategories:", poi_init_excluding as usize),
            ("includesCategory:", poi_includes as usize),
            ("excludesCategory:", poi_excludes as usize),
        ],
    );

    let addr_filter = runtime::class_named("MKAddressFilter");
    class_methods(
        addr_filter,
        &[
            ("filterIncludingAll", addr_filter_all as usize),
            ("filterExcludingAll", addr_filter_none as usize),
        ],
    );
    methods(
        addr_filter,
        &[
            ("initIncludingOptions:", addr_init_including as usize),
            ("initExcludingOptions:", addr_init_excluding as usize),
            ("includesOptions:", addr_includes as usize),
            ("excludesOptions:", addr_excludes as usize),
        ],
    );
}

pub(super) fn register_snapshotter() {
    let options = runtime::class_named("MKMapSnapshotOptions");
    methods(
        options,
        &[
            ("mapRect", boundary_rect as usize),
            ("setMapRect:", options_set_rect as usize),
            ("region", boundary_region as usize),
            ("setRegion:", options_set_region as usize),
        ],
    );

    let snapshot = runtime::class_named("MKMapSnapshot");
    methods(
        snapshot,
        &[
            ("pointForCoordinate:", snapshot_point_for_coord as usize),
            ("dealloc", snapshot_dealloc as usize),
        ],
    );

    let snapshotter = runtime::class_named("MKMapSnapshotter");
    methods(
        snapshotter,
        &[
            ("startWithCompletionHandler:", snapshotter_start as usize),
            ("startWithQueue:completionHandler:", snapshotter_start_queue as usize),
            ("cancel", snapshotter_cancel as usize),
        ],
    );
}

fn view_bounds(view: Id) -> Rect {
    let selector = runtime::sel("bounds");
    match runtime::imp_for(view, selector) {
        Some(implementation) => {
            let call: extern "C" fn(Id, Sel) -> Rect = unsafe { std::mem::transmute(implementation) };
            call(view, selector)
        }
        None => Rect::new(0.0, 0.0, 320.0, 480.0),
    }
}

pub(super) extern "C" fn map_convert_coord_to_point(this: Id, _: Sel, coordinate: Coordinate, _view: Id) -> Point {
    let rect = map_visible_rect(this, 0);
    let bounds = view_bounds(this);
    let point = map_point_for(coordinate);
    let width = rect.size.width.max(1.0);
    let height = rect.size.height.max(1.0);
    Point {
        x: (point.x - rect.origin.x) / width * bounds.size.width,
        y: (point.y - rect.origin.y) / height * bounds.size.height,
    }
}

pub(super) extern "C" fn map_convert_point_to_coord(this: Id, _: Sel, point: Point, _view: Id) -> Coordinate {
    let rect = map_visible_rect(this, 0);
    let bounds = view_bounds(this);
    let width = bounds.size.width.max(1.0);
    let height = bounds.size.height.max(1.0);
    coordinate_for(Point {
        x: rect.origin.x + point.x / width * rect.size.width,
        y: rect.origin.y + point.y / height * rect.size.height,
    })
}

pub(super) extern "C" fn map_convert_region_to_rect(this: Id, _: Sel, region: CoordinateRegion, view: Id) -> Rect {
    let nw = map_convert_coord_to_point(
        this,
        0,
        Coordinate {
            latitude: region.center.latitude + region.span.latitude_delta * 0.5,
            longitude: region.center.longitude - region.span.longitude_delta * 0.5,
        },
        view,
    );
    let se = map_convert_coord_to_point(
        this,
        0,
        Coordinate {
            latitude: region.center.latitude - region.span.latitude_delta * 0.5,
            longitude: region.center.longitude + region.span.longitude_delta * 0.5,
        },
        view,
    );
    Rect::new(nw.x.min(se.x), nw.y.min(se.y), (se.x - nw.x).abs(), (se.y - nw.y).abs())
}

pub(super) extern "C" fn map_convert_rect_to_region(this: Id, _: Sel, rect: Rect, view: Id) -> CoordinateRegion {
    let nw = map_convert_point_to_coord(this, 0, rect.origin, view);
    let se = map_convert_point_to_coord(
        this,
        0,
        Point {
            x: rect.origin.x + rect.size.width,
            y: rect.origin.y + rect.size.height,
        },
        view,
    );
    CoordinateRegion {
        center: Coordinate {
            latitude: (nw.latitude + se.latitude) * 0.5,
            longitude: (nw.longitude + se.longitude) * 0.5,
        },
        span: super::CoordinateSpan {
            latitude_delta: (nw.latitude - se.latitude).abs(),
            longitude_delta: (se.longitude - nw.longitude).abs(),
        },
    }
}

pub(super) extern "C" fn map_annotations_in_rect(this: Id, _: Sel, _rect: Rect) -> Id {
    let array = map_annotations(this, 0);
    runtime::send(runtime::class_named("NSSet"), "setWithArray:", &[array])
}

pub(super) extern "C" fn map_annotation_visible_rect(this: Id, _: Sel) -> Rect {
    view_bounds(this)
}

pub(super) extern "C" fn map_set_camera_animated(this: Id, _: Sel, camera: Id, _animated: u8) {
    property_set_object(this, "camera", camera);
}

pub(super) extern "C" fn map_set_boundary_animated(this: Id, _: Sel, boundary: Id, _animated: u8) {
    property_set_object(this, "cameraBoundary", boundary);
}

pub(super) extern "C" fn map_set_zoom_animated(this: Id, _: Sel, zoom: Id, _animated: u8) {
    property_set_object(this, "cameraZoomRange", zoom);
}

pub(super) extern "C" fn map_set_tracking_animated(this: Id, _: Sel, mode: isize, _animated: u8) {
    property_set(this, "userTrackingMode", mode as u64);
}

pub(super) extern "C" fn map_noop(_: Id, _: Sel) {}

extern "C" fn camera_from_distance(
    class: Class,
    _: Sel,
    center: Coordinate,
    distance: f64,
    pitch: f64,
    heading: f64,
) -> Id {
    let camera = counted::autorelease(runtime::alloc_instance(class));
    camera_set_center(camera, 0, center);
    property_set(camera, "centerCoordinateDistance", distance.to_bits());
    property_set(camera, "altitude", distance.to_bits());
    property_set(camera, "pitch", pitch.to_bits());
    property_set(camera, "heading", heading.to_bits());
    camera
}

extern "C" fn camera_from_eye(class: Class, _: Sel, center: Coordinate, _eye: Coordinate, altitude: f64) -> Id {
    camera_from_distance(class, 0, center, altitude, 0.0, 0.0)
}

extern "C" fn camera_for_map_item(class: Class, _: Sel, _item: Id, _size: Size, _pitch: u8) -> Id {
    counted::autorelease(runtime::alloc_instance(class))
}

extern "C" fn camera_center(this: Id, _: Sel) -> Coordinate {
    Coordinate {
        latitude: property_get(this, "centerLat").map_or(0.0, f64::from_bits),
        longitude: property_get(this, "centerLon").map_or(0.0, f64::from_bits),
    }
}

extern "C" fn camera_set_center(this: Id, _: Sel, coord: Coordinate) {
    property_set(this, "centerLat", coord.latitude.to_bits());
    property_set(this, "centerLon", coord.longitude.to_bits());
}

fn store_rect_props(object: Id, rect: Rect) {
    property_set(object, "rectX", rect.origin.x.to_bits());
    property_set(object, "rectY", rect.origin.y.to_bits());
    property_set(object, "rectW", rect.size.width.to_bits());
    property_set(object, "rectH", rect.size.height.to_bits());
}

fn read_rect_props(object: Id) -> Rect {
    Rect::new(
        property_get(object, "rectX").map_or(0.0, f64::from_bits),
        property_get(object, "rectY").map_or(0.0, f64::from_bits),
        property_get(object, "rectW").map_or(WORLD_SIDE, f64::from_bits),
        property_get(object, "rectH").map_or(WORLD_SIDE, f64::from_bits),
    )
}

extern "C" fn boundary_init_rect(this: Id, _: Sel, rect: Rect) -> Id {
    store_rect_props(this, rect);
    this
}

extern "C" fn boundary_init_region(this: Id, _: Sel, region: CoordinateRegion) -> Id {
    store_rect_props(this, map_rect_for_region(region));
    this
}

extern "C" fn boundary_rect(this: Id, _: Sel) -> Rect {
    read_rect_props(this)
}

extern "C" fn boundary_region(this: Id, _: Sel) -> CoordinateRegion {
    region_for_map_rect(read_rect_props(this))
}

extern "C" fn options_set_rect(this: Id, _: Sel, rect: Rect) {
    store_rect_props(this, rect);
}

extern "C" fn options_set_region(this: Id, _: Sel, region: CoordinateRegion) {
    store_rect_props(this, map_rect_for_region(region));
}

extern "C" fn poi_filter_all(class: Class, _: Sel) -> Id {
    counted::autorelease(runtime::alloc_instance(class))
}

extern "C" fn poi_filter_none(class: Class, _: Sel) -> Id {
    let filter = counted::autorelease(runtime::alloc_instance(class));
    property_set(filter, "excludesAll", 1);
    filter
}

extern "C" fn poi_init_including(this: Id, _: Sel, categories: Id) -> Id {
    property_set_object(this, "includedCategories", categories);
    this
}

extern "C" fn poi_init_excluding(this: Id, _: Sel, categories: Id) -> Id {
    property_set_object(this, "excludedCategories", categories);
    this
}

extern "C" fn poi_includes(this: Id, _: Sel, category: Id) -> bool {
    if property_get(this, "excludesAll").unwrap_or(0) != 0 {
        return false;
    }
    let target = string::get(category);
    let included = property_get(this, "includedCategories").unwrap_or(0) as Id;
    if included != 0 {
        return collections::array_items(included)
            .into_iter()
            .any(|item| string::get(item) == target);
    }
    let excluded = property_get(this, "excludedCategories").unwrap_or(0) as Id;
    if excluded != 0 {
        return !collections::array_items(excluded)
            .into_iter()
            .any(|item| string::get(item) == target);
    }
    true
}

extern "C" fn poi_excludes(this: Id, selector: Sel, category: Id) -> bool {
    !poi_includes(this, selector, category)
}

extern "C" fn addr_filter_all(class: Class, _: Sel) -> Id {
    counted::autorelease(runtime::alloc_instance(class))
}

extern "C" fn addr_filter_none(class: Class, _: Sel) -> Id {
    let filter = counted::autorelease(runtime::alloc_instance(class));
    property_set(filter, "excludedOptions", u64::MAX);
    filter
}

extern "C" fn addr_init_including(this: Id, _: Sel, options: usize) -> Id {
    property_set(this, "includedOptions", options as u64);
    this
}

extern "C" fn addr_init_excluding(this: Id, _: Sel, options: usize) -> Id {
    property_set(this, "excludedOptions", options as u64);
    this
}

extern "C" fn addr_includes(this: Id, _: Sel, options: usize) -> bool {
    let included = property_get(this, "includedOptions").unwrap_or(0) as usize;
    let excluded = property_get(this, "excludedOptions").unwrap_or(0) as usize;
    if included != 0 {
        (included & options) == options
    } else {
        (excluded & options) == 0
    }
}

extern "C" fn addr_excludes(this: Id, selector: Sel, options: usize) -> bool {
    !addr_includes(this, selector, options)
}

extern "C" fn snapshot_point_for_coord(this: Id, _: Sel, coordinate: Coordinate) -> Point {
    let (rect, size) = SNAPSHOT_RECTS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|table| table.get(&this).copied())
        .unwrap_or((
            Rect::new(0.0, 0.0, WORLD_SIDE, WORLD_SIDE),
            Size {
                width: 256.0,
                height: 256.0,
            },
        ));
    let point = map_point_for(coordinate);
    Point {
        x: (point.x - rect.origin.x) / rect.size.width.max(1.0) * size.width,
        y: (point.y - rect.origin.y) / rect.size.height.max(1.0) * size.height,
    }
}

extern "C" fn snapshot_dealloc(this: Id, _: Sel) {
    if let Some(table) = SNAPSHOT_RECTS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_mut()
    {
        table.remove(&this);
    }
    call_nsobject_dealloc(this);
}

extern "C" fn snapshotter_cancel(this: Id, _: Sel) {
    property_set(this, "cancelled", 1);
    property_set(this, "loading", 0);
}

fn deliver_snapshot_error(this: Id, copied: usize) {
    if property_get(this, "cancelled").unwrap_or(0) == 0 {
        property_set(this, "loading", 0);
        let error = counted::autorelease(extras::error(
            MAP_ERROR_DOMAIN,
            MAP_ERROR_SERVER_FAILURE,
            "Map snapshot tiles are unavailable offline",
        ));
        let invoke = unsafe { (*(copied as *const BlockHeader)).invoke };
        let call: extern "C" fn(usize, Id, Id) = unsafe { std::mem::transmute(invoke) };
        call(copied, 0, error);
    }
    counted::release(this);
    block_release(copied as *mut BlockHeader);
}

extern "C" fn snapshotter_start(this: Id, selector: Sel, completion: usize) {
    snapshotter_start_queue(this, selector, 0, completion);
}

extern "C" fn snapshotter_start_queue(this: Id, _: Sel, queue: Id, completion: usize) {
    if completion == 0 {
        return;
    }
    let copied = block_copy(completion as *mut BlockHeader) as usize;
    if copied == 0 {
        return;
    }
    property_set(this, "cancelled", 0);
    property_set(this, "loading", 1);
    let kept_this = counted::retain(this);
    if queue == 0 {
        run_loop::post(run_loop::Work::Native(Box::new(move || {
            deliver_snapshot_error(kept_this, copied);
        })));
    } else {
        done_blocks::run(queue, move || {
            deliver_snapshot_error(kept_this, copied);
        });
    }
}

pub(super) extern "C" fn red_color(_: Class, _: Sel) -> Id {
    runtime::send(runtime::class_named("UIColor"), "systemRedColor", &[])
}

pub(super) extern "C" fn green_color(_: Class, _: Sel) -> Id {
    runtime::send(runtime::class_named("UIColor"), "systemGreenColor", &[])
}

pub(super) extern "C" fn purple_color(_: Class, _: Sel) -> Id {
    runtime::send(runtime::class_named("UIColor"), "systemPurpleColor", &[])
}

pub(super) extern "C" fn point_ann_init_coord(this: Id, _: Sel, coord: Coordinate) -> Id {
    property_set(this, "coordinate", coord.latitude.to_bits());
    property_set(this, "longitude", coord.longitude.to_bits());
    this
}

pub(super) extern "C" fn point_ann_init_full(
    this: Id,
    selector: Sel,
    coord: Coordinate,
    title: Id,
    subtitle: Id,
) -> Id {
    point_ann_init_coord(this, selector, coord);
    property_set_object(this, "title", title);
    property_set_object(this, "subtitle", subtitle);
    this
}

pub(super) extern "C" fn placemark_init(this: Id, _: Sel, coord: Coordinate) -> Id {
    property_set(this, "coordinate", coord.latitude.to_bits());
    property_set(this, "longitude", coord.longitude.to_bits());
    let location = core_location::location_at(coord.latitude, coord.longitude);
    property_set_new(this, "location", location);
    // Nothing is known of the address: every part of it is empty.
    let address = runtime::send(runtime::class_named("CNPostalAddress"), "alloc", &[]);
    property_set_new(this, "postalAddress", runtime::send(address, "init", &[]));
    this
}

pub(super) extern "C" fn placemark_with_dictionary(this: Id, selector: Sel, coord: Coordinate, words: Id) -> Id {
    placemark_init(this, selector, coord);
    property_set_object(this, "addressDictionary", words);
    this
}

pub(super) extern "C" fn placemark_with_address(this: Id, selector: Sel, coord: Coordinate, address: Id) -> Id {
    placemark_init(this, selector, coord);
    property_set_object(this, "postalAddress", address);
    this
}
