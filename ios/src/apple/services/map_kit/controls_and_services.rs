//! MapKit configurations, controls, camera, map view state, snapshots, directions, search, geocoding, and Look Around classes.
//!
//! Used by `super::register`. Uses `super::{overlays, Coordinate, CoordinateRegion,
//! MAP_ERROR_DOMAIN, MAP_ERROR_SERVER_FAILURE}`, `core_data`, `graphics::{drawing, geometry}`,
//! `services::extras`, `shared::{counted, described, object, properties}`, `apple_objects`,
//! and `apple_system::mach`.
//!
//! Main parts, in order: new MapKit class tables, extension tables for existing `MK*` classes,
//! `register`, `MKMapView` overlay/annotation/projection methods, camera/filter methods, and
//! `MKMapSnapshotter` real overlay image rendering.

use std::collections::HashMap;
use std::sync::Mutex;

use super::{
    call_nsobject_dealloc, map_rect_for_region, region_for_map_rect, Coordinate, CoordinateRegion, MAP_ERROR_DOMAIN,
    MAP_ERROR_SERVER_FAILURE, WORLD_SIDE,
};
use crate::apple::core_data::{collections, string};
use crate::apple::graphics::geometry::Rect;
use crate::apple::shared::counted;
use crate::apple::shared::described::Told::Failure;
use crate::apple::shared::described::{describe, extend, Answer, Described, Kind, Told, BARE};
use crate::apple::shared::object::{class_methods, methods};
use crate::apple::shared::properties::property_get;
use crate::apple_objects::runtime::{self, Class, Id, Sel};

const NO_MAP_SERVICE: Told = Failure(
    MAP_ERROR_DOMAIN,
    MAP_ERROR_SERVER_FAILURE,
    "Map service is unavailable offline",
);

#[derive(Clone, Default)]
struct MapViewState {
    annotations: Vec<Id>,
    selected_annotations: Vec<Id>,
    overlays: Vec<Id>,
    renderers: HashMap<Id, Id>,
    registered_classes: HashMap<String, Class>,
    region: CoordinateRegion,
    visible_rect: Rect,
}

static MAP_VIEWS: Mutex<Option<HashMap<Id, MapViewState>>> = Mutex::new(None);

use super::service_tables::NEW_CLASSES;
use super::snapshotter::{
    green_color, map_annotation_visible_rect, map_annotations_in_rect, map_convert_coord_to_point,
    map_convert_point_to_coord, map_convert_rect_to_region, map_convert_region_to_rect, map_noop,
    map_set_boundary_animated, map_set_camera_animated, map_set_tracking_animated, map_set_zoom_animated,
    placemark_init, placemark_with_address, placemark_with_dictionary, point_ann_init_coord, point_ann_init_full,
    purple_color, red_color,
};

const EXTEND_EXISTING: &[Described] = &[
    Described {
        name: "MKMapView",
        properties: &[
            ("preferredConfiguration", Kind::Copied),
            ("selectableMapFeatures", Kind::Whole(0)),
            ("pointOfInterestFilter", Kind::Copied),
            ("cameraZoomRange", Kind::Copied),
            ("cameraBoundary", Kind::Copied),
            ("pitchButtonVisibility", Kind::Whole(0)),
            ("showsUserTrackingButton", Kind::Flag(false)),
        ],
        ..BARE
    },
    Described {
        name: "MKMapItem",
        properties: &[
            ("identifier", Kind::Strong),
            ("alternateIdentifiers", Kind::Copied),
            ("address", Kind::Strong),
            ("addressRepresentations", Kind::Strong),
            ("location", Kind::Strong),
            ("isCurrentLocation", Kind::Flag(false)),
            ("pointOfInterestCategory", Kind::Copied),
            ("timeZone", Kind::Copied),
        ],
        of_class: &[(
            "openMapsWithItems:launchOptions:fromScene:completionHandler:",
            Answer::Tell(3, &[Told::Whole(0)]),
        )],
        of_object: &[
            ("initWithLocation:address:", Answer::Fill(&["location", "address"])),
            (
                "openInMapsWithLaunchOptions:fromScene:completionHandler:",
                Answer::Tell(2, &[Told::Whole(0)]),
            ),
        ],
        ..BARE
    },
    Described {
        name: "MKAnnotationView",
        properties: &[
            ("centerOffset", Kind::Pair("centerOffsetY")),
            ("calloutOffset", Kind::Pair("calloutOffsetY")),
            ("accessoryOffset", Kind::Pair("accessoryOffsetY")),
            ("detailCalloutAccessoryView", Kind::Strong),
            ("dragState", Kind::Whole(0)),
            ("clusteringIdentifier", Kind::Copied),
            ("clusterAnnotationView", Kind::Weak),
            ("displayPriority", Kind::Single(1000.0)),
            ("zPriority", Kind::Single(0.0)),
            ("selectedZPriority", Kind::Single(1000.0)),
            ("collisionMode", Kind::Whole(0)),
        ],
        of_object: &[
            ("prepareForDisplay", Answer::Nothing),
            ("setSelected:animated:", Answer::Set("selected", 1)),
            ("setDragState:animated:", Answer::Nothing),
        ],
        ..BARE
    },
    Described {
        name: "MKLocalSearchRequest",
        properties: &[
            ("pointOfInterestFilter", Kind::Copied),
            ("addressFilter", Kind::Copied),
            ("regionPriority", Kind::Whole(0)),
        ],
        of_object: &[
            ("initWithCompletion:", Answer::Itself),
            (
                "initWithNaturalLanguageQuery:region:",
                Answer::Fill(&["naturalLanguageQuery"]),
            ),
        ],
        ..BARE
    },
    Described {
        name: "MKLocalSearch",
        of_object: &[("initWithPointsOfInterestRequest:", Answer::Itself)],
        ..BARE
    },
    Described {
        name: "MKDirections",
        of_object: &[
            (
                "calculateDirectionsWithCompletionHandler:",
                Answer::Tell(0, &[Told::Whole(0), NO_MAP_SERVICE]),
            ),
            (
                "calculateETAWithCompletionHandler:",
                Answer::Tell(0, &[Told::Whole(0), NO_MAP_SERVICE]),
            ),
            ("cancel", Answer::Nothing),
            ("isCalculating", Answer::Whole(0)),
        ],
        ..BARE
    },
    Described {
        name: "MKPlacemark",
        properties: &[("countryCode", Kind::Copied)],
        ..BARE
    },
];

/// Registers all MapKit configurations, controls, cameras, map view state, and service classes.
pub(super) fn register() {
    describe(NEW_CLASSES);
    extend(EXTEND_EXISTING);

    register_map_view_methods();
    super::snapshotter::register_camera_and_filters();
    super::snapshotter::register_snapshotter();

    let pin = runtime::class_named("MKPinAnnotationView");
    class_methods(
        pin,
        &[
            ("redPinColor", red_color as usize),
            ("greenPinColor", green_color as usize),
            ("purplePinColor", purple_color as usize),
        ],
    );

    let point_ann = runtime::class_named("MKPointAnnotation");
    methods(
        point_ann,
        &[
            ("initWithCoordinate:", point_ann_init_coord as usize),
            ("initWithCoordinate:title:subtitle:", point_ann_init_full as usize),
        ],
    );

    let placemark = runtime::class_named("MKPlacemark");
    methods(
        placemark,
        &[
            ("initWithCoordinate:", placemark_init as usize),
            (
                "initWithCoordinate:addressDictionary:",
                placemark_with_dictionary as usize,
            ),
            ("initWithCoordinate:postalAddress:", placemark_with_address as usize),
        ],
    );
}

fn register_map_view_methods() {
    let map = runtime::class_named("MKMapView");
    methods(
        map,
        &[
            ("annotations", map_annotations as usize),
            ("selectedAnnotations", map_selected_annotations as usize),
            ("overlays", map_overlays as usize),
            ("overlaysInLevel:", map_overlays_level as usize),
            ("addAnnotation:", map_add_annotation as usize),
            ("addAnnotations:", map_add_annotations as usize),
            ("removeAnnotation:", map_remove_annotation as usize),
            ("removeAnnotations:", map_remove_annotations as usize),
            ("selectAnnotation:animated:", map_select_annotation as usize),
            ("deselectAnnotation:animated:", map_deselect_annotation as usize),
            ("addOverlay:", map_add_overlay as usize),
            ("addOverlay:level:", map_add_overlay_level as usize),
            ("addOverlays:", map_add_overlays as usize),
            ("addOverlays:level:", map_add_overlays_level as usize),
            ("removeOverlay:", map_remove_overlay as usize),
            ("removeOverlays:", map_remove_overlays as usize),
            ("insertOverlay:atIndex:", map_insert_overlay_at as usize),
            ("insertOverlay:atIndex:level:", map_insert_overlay_at_level as usize),
            ("insertOverlay:aboveOverlay:", map_insert_overlay_above as usize),
            ("insertOverlay:belowOverlay:", map_insert_overlay_below as usize),
            ("exchangeOverlay:withOverlay:", map_exchange_overlays as usize),
            (
                "exchangeOverlayAtIndex:withOverlayAtIndex:",
                map_exchange_overlay_indexes as usize,
            ),
            ("rendererForOverlay:", map_renderer_for_overlay as usize),
            ("viewForOverlay:", map_renderer_for_overlay as usize),
            (
                "registerClass:forAnnotationViewWithReuseIdentifier:",
                map_register_view_class as usize,
            ),
            (
                "dequeueReusableAnnotationViewWithIdentifier:forAnnotation:",
                map_dequeue_for_annotation as usize,
            ),
            ("region", map_region as usize),
            ("setRegion:", map_set_region as usize),
            ("setRegion:animated:", map_set_region_animated as usize),
            ("centerCoordinate", map_center as usize),
            ("setCenterCoordinate:", map_set_center as usize),
            ("setCenterCoordinate:animated:", map_set_center_animated as usize),
            ("visibleMapRect", map_visible_rect as usize),
            ("setVisibleMapRect:", map_set_visible_rect as usize),
            ("setVisibleMapRect:animated:", map_set_visible_rect_animated as usize),
            (
                "setVisibleMapRect:edgePadding:animated:",
                map_set_visible_rect_padded as usize,
            ),
            ("regionThatFits:", map_region_that_fits as usize),
            ("mapRectThatFits:", map_rect_that_fits as usize),
            ("mapRectThatFits:edgePadding:", map_rect_that_fits_padded as usize),
            ("convertCoordinate:toPointToView:", map_convert_coord_to_point as usize),
            (
                "convertPoint:toCoordinateFromView:",
                map_convert_point_to_coord as usize,
            ),
            ("convertRegion:toRectToView:", map_convert_region_to_rect as usize),
            ("convertRect:toRegionFromView:", map_convert_rect_to_region as usize),
            ("annotationsInMapRect:", map_annotations_in_rect as usize),
            ("annotationVisibleRect", map_annotation_visible_rect as usize),
            ("setCamera:animated:", map_set_camera_animated as usize),
            ("setCameraBoundary:animated:", map_set_boundary_animated as usize),
            ("setCameraZoomRange:animated:", map_set_zoom_animated as usize),
            ("setUserTrackingMode:animated:", map_set_tracking_animated as usize),
            ("showAnnotations:animated:", map_noop as usize),
            ("dealloc", map_dealloc as usize),
        ],
    );
}

extern "C" fn map_dealloc(this: Id, _: Sel) {
    let removed = MAP_VIEWS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_mut()
        .and_then(|table| table.remove(&this));
    if let Some(state) = removed {
        for annotation in state.annotations {
            if annotation != 0 {
                counted::release(annotation);
            }
        }
        for overlay in state.overlays {
            if overlay != 0 {
                counted::release(overlay);
            }
        }
        for (_, renderer) in state.renderers {
            if renderer != 0 {
                counted::release(renderer);
            }
        }
    }
    call_nsobject_dealloc(this);
}

fn with_map<R>(map: Id, action: impl FnOnce(&mut MapViewState) -> R) -> R {
    let mut guard = MAP_VIEWS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let table = guard.get_or_insert_with(HashMap::new);
    let state = table.entry(map).or_insert_with(|| MapViewState {
        visible_rect: Rect::new(0.0, 0.0, WORLD_SIDE, WORLD_SIDE),
        ..MapViewState::default()
    });
    action(state)
}

pub(super) extern "C" fn map_annotations(this: Id, _: Sel) -> Id {
    let items = with_map(this, |state| state.annotations.clone());
    counted::autorelease(collections::array_from(&items))
}

extern "C" fn map_selected_annotations(this: Id, _: Sel) -> Id {
    let items = with_map(this, |state| state.selected_annotations.clone());
    counted::autorelease(collections::array_from(&items))
}

extern "C" fn map_overlays(this: Id, _: Sel) -> Id {
    let items = with_map(this, |state| state.overlays.clone());
    counted::autorelease(collections::array_from(&items))
}

extern "C" fn map_overlays_level(this: Id, selector: Sel, _level: isize) -> Id {
    map_overlays(this, selector)
}

extern "C" fn map_add_annotation(this: Id, _: Sel, annotation: Id) {
    if annotation == 0 {
        return;
    }
    with_map(this, |state| {
        if !state.annotations.contains(&annotation) {
            state.annotations.push(counted::retain(annotation));
        }
    });
}

extern "C" fn map_add_annotations(this: Id, selector: Sel, list: Id) {
    for item in collections::array_items(list) {
        map_add_annotation(this, selector, item);
    }
}

extern "C" fn map_remove_annotation(this: Id, _: Sel, annotation: Id) {
    let removed = with_map(this, |state| {
        let mut dropped = Vec::new();
        state.annotations.retain(|&item| {
            if item == annotation {
                dropped.push(item);
                false
            } else {
                true
            }
        });
        state.selected_annotations.retain(|&item| item != annotation);
        dropped
    });
    for item in removed {
        if item != 0 {
            counted::release(item);
        }
    }
}

extern "C" fn map_remove_annotations(this: Id, selector: Sel, list: Id) {
    for item in collections::array_items(list) {
        map_remove_annotation(this, selector, item);
    }
}

extern "C" fn map_select_annotation(this: Id, _: Sel, annotation: Id, _animated: u8) {
    if annotation != 0 {
        with_map(this, |state| {
            if !state.selected_annotations.contains(&annotation) {
                state.selected_annotations.push(annotation);
            }
        });
    }
}

extern "C" fn map_deselect_annotation(this: Id, _: Sel, annotation: Id, _animated: u8) {
    with_map(this, |state| {
        state.selected_annotations.retain(|&item| item != annotation);
    });
}

extern "C" fn map_add_overlay(this: Id, _: Sel, overlay: Id) {
    if overlay == 0 {
        return;
    }
    with_map(this, |state| {
        if !state.overlays.contains(&overlay) {
            state.overlays.push(counted::retain(overlay));
        }
    });
}

extern "C" fn map_add_overlay_level(this: Id, selector: Sel, overlay: Id, _level: isize) {
    map_add_overlay(this, selector, overlay);
}

extern "C" fn map_add_overlays(this: Id, selector: Sel, list: Id) {
    for item in collections::array_items(list) {
        map_add_overlay(this, selector, item);
    }
}

extern "C" fn map_add_overlays_level(this: Id, selector: Sel, list: Id, _level: isize) {
    map_add_overlays(this, selector, list);
}

extern "C" fn map_remove_overlay(this: Id, _: Sel, overlay: Id) {
    let (removed_overlays, removed_renderer) = with_map(this, |state| {
        let mut dropped = Vec::new();
        state.overlays.retain(|&item| {
            if item == overlay {
                dropped.push(item);
                false
            } else {
                true
            }
        });
        let renderer = state.renderers.remove(&overlay);
        (dropped, renderer)
    });
    for item in removed_overlays {
        if item != 0 {
            counted::release(item);
        }
    }
    if let Some(renderer) = removed_renderer {
        if renderer != 0 {
            counted::release(renderer);
        }
    }
}

extern "C" fn map_remove_overlays(this: Id, selector: Sel, list: Id) {
    for item in collections::array_items(list) {
        map_remove_overlay(this, selector, item);
    }
}

extern "C" fn map_insert_overlay_at(this: Id, _: Sel, overlay: Id, index: usize) {
    if overlay == 0 {
        return;
    }
    with_map(this, |state| {
        let clamped = index.min(state.overlays.len());
        state.overlays.insert(clamped, counted::retain(overlay));
    });
}

extern "C" fn map_insert_overlay_at_level(this: Id, selector: Sel, overlay: Id, index: usize, _level: isize) {
    map_insert_overlay_at(this, selector, overlay, index);
}

extern "C" fn map_insert_overlay_above(this: Id, _: Sel, overlay: Id, sibling: Id) {
    if overlay == 0 {
        return;
    }
    with_map(this, |state| {
        let position = state
            .overlays
            .iter()
            .position(|&item| item == sibling)
            .map_or(state.overlays.len(), |slot| slot + 1);
        state.overlays.insert(position, counted::retain(overlay));
    });
}

extern "C" fn map_insert_overlay_below(this: Id, _: Sel, overlay: Id, sibling: Id) {
    if overlay == 0 {
        return;
    }
    with_map(this, |state| {
        let position = state.overlays.iter().position(|&item| item == sibling).unwrap_or(0);
        state.overlays.insert(position, counted::retain(overlay));
    });
}

extern "C" fn map_exchange_overlays(this: Id, _: Sel, first: Id, second: Id) {
    with_map(this, |state| {
        if let (Some(left), Some(right)) = (
            state.overlays.iter().position(|&item| item == first),
            state.overlays.iter().position(|&item| item == second),
        ) {
            state.overlays.swap(left, right);
        }
    });
}

extern "C" fn map_exchange_overlay_indexes(this: Id, _: Sel, first: usize, second: usize) {
    with_map(this, |state| {
        if first < state.overlays.len() && second < state.overlays.len() {
            state.overlays.swap(first, second);
        }
    });
}

extern "C" fn map_renderer_for_overlay(this: Id, _: Sel, overlay: Id) -> Id {
    if overlay == 0 {
        return 0;
    }
    let existing = with_map(this, |state| state.renderers.get(&overlay).copied());
    if let Some(renderer) = existing {
        return renderer;
    }
    let delegate = property_get(this, "delegate").unwrap_or(0) as Id;
    if delegate != 0 && runtime::responds(delegate, "mapView:rendererForOverlay:") {
        let renderer = runtime::send(delegate, "mapView:rendererForOverlay:", &[this, overlay]);
        if renderer != 0 {
            let previous = with_map(this, |state| state.renderers.insert(overlay, counted::retain(renderer)));
            if let Some(old) = previous {
                if old != 0 {
                    counted::release(old);
                }
            }
            return renderer;
        }
    }
    0
}

extern "C" fn map_register_view_class(this: Id, _: Sel, view_class: Class, identifier: Id) {
    with_map(this, |state| {
        state.registered_classes.insert(string::get(identifier), view_class);
    });
}

extern "C" fn map_dequeue_for_annotation(this: Id, _: Sel, identifier: Id, annotation: Id) -> Id {
    let class = with_map(this, |state| {
        state.registered_classes.get(&string::get(identifier)).copied()
    })
    .unwrap_or_else(|| runtime::class_named("MKAnnotationView"));
    let view = runtime::send(
        runtime::alloc_instance(class),
        "initWithAnnotation:reuseIdentifier:",
        &[annotation, identifier],
    );
    counted::autorelease(view)
}

extern "C" fn map_region(this: Id, _: Sel) -> CoordinateRegion {
    with_map(this, |state| state.region)
}

extern "C" fn map_set_region(this: Id, _: Sel, region: CoordinateRegion) {
    with_map(this, |state| {
        state.region = region;
        state.visible_rect = map_rect_for_region(region);
    });
}

extern "C" fn map_set_region_animated(this: Id, selector: Sel, region: CoordinateRegion, _animated: u8) {
    map_set_region(this, selector, region);
}

extern "C" fn map_center(this: Id, _: Sel) -> Coordinate {
    with_map(this, |state| state.region.center)
}

extern "C" fn map_set_center(this: Id, _: Sel, center: Coordinate) {
    with_map(this, |state| {
        state.region.center = center;
        state.visible_rect = map_rect_for_region(state.region);
    });
}

extern "C" fn map_set_center_animated(this: Id, selector: Sel, center: Coordinate, _animated: u8) {
    map_set_center(this, selector, center);
}

pub(super) extern "C" fn map_visible_rect(this: Id, _: Sel) -> Rect {
    with_map(this, |state| state.visible_rect)
}

extern "C" fn map_set_visible_rect(this: Id, _: Sel, rect: Rect) {
    with_map(this, |state| {
        state.visible_rect = rect;
        state.region = region_for_map_rect(rect);
    });
}

extern "C" fn map_set_visible_rect_animated(this: Id, selector: Sel, rect: Rect, _animated: u8) {
    map_set_visible_rect(this, selector, rect);
}

extern "C" fn map_set_visible_rect_padded(this: Id, selector: Sel, rect: Rect, _padding: Rect, _animated: u8) {
    map_set_visible_rect(this, selector, rect);
}

extern "C" fn map_region_that_fits(_: Id, _: Sel, region: CoordinateRegion) -> CoordinateRegion {
    region
}

extern "C" fn map_rect_that_fits(_: Id, _: Sel, rect: Rect) -> Rect {
    rect
}

extern "C" fn map_rect_that_fits_padded(_: Id, _: Sel, rect: Rect, _padding: Rect) -> Rect {
    rect
}
