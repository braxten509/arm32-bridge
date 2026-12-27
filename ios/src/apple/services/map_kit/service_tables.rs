//! MapKit controls, configurations, directions, search, and LookAround class tables.
//!
//! Used by `super::controls_and_services`. Uses `super::MAP_ERROR_DOMAIN` and
//! `shared::described::{Answer, Described, Kind, Told, BARE}`.
//!
//! Main parts, in order: `NO_MAP_SERVICE` error response and `NEW_CLASSES` table.

use super::MAP_ERROR_DOMAIN;
use crate::apple::shared::described::Told::Failure;
use crate::apple::shared::described::{Answer, Described, Kind, Told, BARE};

const NO_MAP_SERVICE: Told = Failure(MAP_ERROR_DOMAIN, 1, "Map network services are unavailable offline.");

pub(super) const NEW_CLASSES: &[Described] = &[
    Described {
        name: "MKMapCamera",
        properties: &[
            ("altitude", Kind::Real(1000.0)),
            ("centerCoordinateDistance", Kind::Real(1000.0)),
            ("heading", Kind::Real(0.0)),
            ("pitch", Kind::Real(0.0)),
        ],
        of_class: &[("camera", Answer::Make(&[]))],
        ..BARE
    },
    Described {
        name: "MKMapCameraBoundary",
        of_object: &[("initWithCoder:", Answer::Itself)],
        ..BARE
    },
    Described {
        name: "MKMapCameraZoomRange",
        properties: &[
            ("minCenterCoordinateDistance", Kind::Real(-1.0)),
            ("maxCenterCoordinateDistance", Kind::Real(-1.0)),
        ],
        of_object: &[
            (
                "initWithMinCenterCoordinateDistance:maxCenterCoordinateDistance:",
                Answer::Fill(&["minCenterCoordinateDistance", "maxCenterCoordinateDistance"]),
            ),
            (
                "initWithMinCenterCoordinateDistance:",
                Answer::Fill(&["minCenterCoordinateDistance"]),
            ),
            (
                "initWithMaxCenterCoordinateDistance:",
                Answer::Fill(&["maxCenterCoordinateDistance"]),
            ),
        ],
        ..BARE
    },
    Described {
        name: "MKMapConfiguration",
        properties: &[("elevationStyle", Kind::Whole(0))],
        ..BARE
    },
    Described {
        name: "MKStandardMapConfiguration",
        parent: "MKMapConfiguration",
        properties: &[
            ("emphasisStyle", Kind::Whole(0)),
            ("pointOfInterestFilter", Kind::Copied),
            ("showsTraffic", Kind::Flag(false)),
        ],
        of_object: &[
            ("initWithElevationStyle:", Answer::Fill(&["elevationStyle"])),
            (
                "initWithElevationStyle:emphasisStyle:",
                Answer::Fill(&["elevationStyle", "emphasisStyle"]),
            ),
            ("initWithEmphasisStyle:", Answer::Fill(&["emphasisStyle"])),
        ],
        ..BARE
    },
    Described {
        name: "MKHybridMapConfiguration",
        parent: "MKMapConfiguration",
        properties: &[
            ("pointOfInterestFilter", Kind::Copied),
            ("showsTraffic", Kind::Flag(false)),
        ],
        of_object: &[("initWithElevationStyle:", Answer::Fill(&["elevationStyle"]))],
        ..BARE
    },
    Described {
        name: "MKImageryMapConfiguration",
        parent: "MKMapConfiguration",
        of_object: &[("initWithElevationStyle:", Answer::Fill(&["elevationStyle"]))],
        ..BARE
    },
    Described {
        name: "MKPointOfInterestFilter",
        properties: &[
            ("includedCategories", Kind::Copied),
            ("excludedCategories", Kind::Copied),
            ("excludesAll", Kind::Flag(false)),
        ],
        ..BARE
    },
    Described {
        name: "MKAddressFilter",
        properties: &[("includedOptions", Kind::Whole(0)), ("excludedOptions", Kind::Whole(0))],
        ..BARE
    },
    Described {
        name: "MKCompassButton",
        parent: "UIView",
        properties: &[("mapView", Kind::Weak), ("compassVisibility", Kind::Whole(0))],
        of_class: &[("compassButtonWithMapView:", Answer::Make(&["mapView"]))],
        ..BARE
    },
    Described {
        name: "MKScaleView",
        parent: "UIView",
        properties: &[
            ("mapView", Kind::Weak),
            ("scaleVisibility", Kind::Whole(0)),
            ("legendAlignment", Kind::Whole(0)),
        ],
        of_class: &[("scaleViewWithMapView:", Answer::Make(&["mapView"]))],
        ..BARE
    },
    Described {
        name: "MKZoomControl",
        parent: "UIView",
        properties: &[("mapView", Kind::Weak)],
        of_class: &[("zoomControlWithMapView:", Answer::Make(&["mapView"]))],
        ..BARE
    },
    Described {
        name: "MKPitchControl",
        parent: "UIView",
        properties: &[("mapView", Kind::Weak)],
        of_class: &[("pitchControlWithMapView:", Answer::Make(&["mapView"]))],
        ..BARE
    },
    Described {
        name: "MKUserTrackingButton",
        parent: "UIView",
        properties: &[("mapView", Kind::Weak)],
        of_class: &[("userTrackingButtonWithMapView:", Answer::Make(&["mapView"]))],
        ..BARE
    },
    Described {
        name: "MKUserTrackingBarButtonItem",
        parent: "UIBarButtonItem",
        properties: &[("mapView", Kind::Strong)],
        of_object: &[("initWithMapView:", Answer::Fill(&["mapView"]))],
        ..BARE
    },
    Described {
        name: "MKUserLocation",
        properties: &[
            ("updating", Kind::Flag(false)),
            ("location", Kind::Strong),
            ("title", Kind::Copied),
            ("subtitle", Kind::Copied),
        ],
        ..BARE
    },
    Described {
        name: "MKUserLocationView",
        parent: "MKAnnotationView",
        ..BARE
    },
    Described {
        name: "MKMarkerAnnotationView",
        parent: "MKAnnotationView",
        properties: &[
            ("titleVisibility", Kind::Whole(0)),
            ("subtitleVisibility", Kind::Whole(0)),
            ("markerTintColor", Kind::Copied),
            ("glyphTintColor", Kind::Copied),
            ("glyphText", Kind::Copied),
            ("glyphImage", Kind::Copied),
            ("selectedGlyphImage", Kind::Copied),
            ("animatesWhenAdded", Kind::Flag(false)),
        ],
        ..BARE
    },
    Described {
        name: "MKClusterAnnotation",
        properties: &[
            ("title", Kind::Copied),
            ("subtitle", Kind::Copied),
            ("memberAnnotations", Kind::Copied),
        ],
        of_object: &[("initWithMemberAnnotations:", Answer::Fill(&["memberAnnotations"]))],
        ..BARE
    },
    Described {
        name: "MKIconStyle",
        properties: &[("backgroundColor", Kind::Strong), ("image", Kind::Strong)],
        ..BARE
    },
    Described {
        name: "MKMapFeatureAnnotation",
        properties: &[
            ("featureType", Kind::Whole(0)),
            ("iconStyle", Kind::Strong),
            ("pointOfInterestCategory", Kind::Copied),
            ("title", Kind::Copied),
            ("subtitle", Kind::Copied),
        ],
        ..BARE
    },
    Described {
        name: "MKMapItemAnnotation",
        properties: &[("mapItem", Kind::Strong)],
        of_object: &[("initWithMapItem:", Answer::Fill(&["mapItem"]))],
        ..BARE
    },
    Described {
        name: "MKAddress",
        properties: &[("fullAddress", Kind::Copied), ("shortAddress", Kind::Copied)],
        of_object: &[(
            "initWithFullAddress:shortAddress:",
            Answer::Fill(&["fullAddress", "shortAddress"]),
        )],
        ..BARE
    },
    Described {
        name: "MKAddressRepresentations",
        properties: &[
            ("cityName", Kind::Copied),
            ("cityWithContext", Kind::Copied),
            ("regionName", Kind::Copied),
            ("regionCode", Kind::Copied),
        ],
        of_object: &[
            ("fullAddressIncludingRegion:singleLine:", Answer::Text("")),
            ("cityWithContextUsingStyle:", Answer::Text("")),
        ],
        ..BARE
    },
    Described {
        name: "MKMapItemIdentifier",
        properties: &[("identifierString", Kind::Copied)],
        of_object: &[("initWithIdentifierString:", Answer::Fill(&["identifierString"]))],
        ..BARE
    },
    Described {
        name: "MKSelectionAccessory",
        of_class: &[("mapItemDetailWithPresentationStyle:", Answer::Make(&[]))],
        ..BARE
    },
    Described {
        name: "MKMapItemDetailSelectionAccessoryPresentationStyle",
        of_class: &[
            ("callout", Answer::Make(&[])),
            ("calloutWithCalloutStyle:", Answer::Make(&[])),
            ("openInMaps", Answer::Make(&[])),
            ("automaticWithPresentationViewController:", Answer::Make(&[])),
            (
                "sheetPresentedFromViewController:sheetPresentedFromViewController:",
                Answer::Make(&[]),
            ),
        ],
        ..BARE
    },
    Described {
        name: "MKMapItemDetailViewController",
        parent: "UIViewController",
        properties: &[("mapItem", Kind::Strong), ("delegate", Kind::Weak)],
        of_object: &[
            ("initWithMapItem:", Answer::Fill(&["mapItem"])),
            ("initWithMapItem:displaysMap:", Answer::Fill(&["mapItem"])),
        ],
        ..BARE
    },
    Described {
        name: "MKMapSnapshotOptions",
        properties: &[
            ("camera", Kind::Copied),
            ("mapType", Kind::Whole(0)),
            ("preferredConfiguration", Kind::Copied),
            ("pointOfInterestFilter", Kind::Copied),
            ("showsBuildings", Kind::Flag(true)),
            ("scale", Kind::Real(1.0)),
            ("traitCollection", Kind::Copied),
            ("size", Kind::Pair("sizeHeight")),
        ],
        ..BARE
    },
    Described {
        name: "MKMapSnapshot",
        properties: &[("image", Kind::Strong), ("traitCollection", Kind::Copied)],
        ..BARE
    },
    Described {
        name: "MKMapSnapshotter",
        properties: &[("options", Kind::Copied), ("loading", Kind::Flag(false))],
        of_object: &[
            ("initWithOptions:", Answer::Fill(&["options"])),
            ("cancel", Answer::Nothing),
        ],
        ..BARE
    },
    Described {
        name: "MKDirectionsRequest",
        properties: &[
            ("source", Kind::Strong),
            ("destination", Kind::Strong),
            ("transportType", Kind::Whole(1)),
            ("requestsAlternateRoutes", Kind::Flag(false)),
            ("departureDate", Kind::Copied),
            ("arrivalDate", Kind::Copied),
            ("tollPreference", Kind::Whole(0)),
            ("highwayPreference", Kind::Whole(0)),
        ],
        of_class: &[("isDirectionsRequestURL:", Answer::Whole(0))],
        of_object: &[("initWithContentsOfURL:", Answer::Itself)],
        ..BARE
    },
    Described {
        name: "MKDirectionsResponse",
        properties: &[
            ("source", Kind::Strong),
            ("destination", Kind::Strong),
            ("routes", Kind::Copied),
        ],
        ..BARE
    },
    Described {
        name: "MKRoute",
        properties: &[
            ("name", Kind::Copied),
            ("advisoryNotices", Kind::Copied),
            ("distance", Kind::Real(0.0)),
            ("expectedTravelTime", Kind::Real(0.0)),
            ("transportType", Kind::Whole(1)),
            ("polyline", Kind::Strong),
            ("steps", Kind::Copied),
            ("hasTolls", Kind::Flag(false)),
            ("hasHighways", Kind::Flag(false)),
        ],
        ..BARE
    },
    Described {
        name: "MKRouteStep",
        properties: &[
            ("instructions", Kind::Copied),
            ("notice", Kind::Copied),
            ("polyline", Kind::Strong),
            ("distance", Kind::Real(0.0)),
            ("transportType", Kind::Whole(1)),
        ],
        ..BARE
    },
    Described {
        name: "MKETAResponse",
        properties: &[
            ("source", Kind::Strong),
            ("destination", Kind::Strong),
            ("expectedTravelTime", Kind::Real(0.0)),
            ("distance", Kind::Real(0.0)),
            ("expectedArrivalDate", Kind::Strong),
            ("expectedDepartureDate", Kind::Strong),
            ("transportType", Kind::Whole(1)),
        ],
        ..BARE
    },
    Described {
        name: "MKLocalSearchResponse",
        properties: &[("mapItems", Kind::Copied)],
        ..BARE
    },
    Described {
        name: "MKLocalSearchCompletion",
        properties: &[
            ("title", Kind::Copied),
            ("titleHighlightRanges", Kind::Copied),
            ("subtitle", Kind::Copied),
            ("subtitleHighlightRanges", Kind::Copied),
        ],
        ..BARE
    },
    Described {
        name: "MKLocalSearchCompleter",
        properties: &[
            ("queryFragment", Kind::Copied),
            ("resultTypes", Kind::Whole(0)),
            ("pointOfInterestFilter", Kind::Copied),
            ("addressFilter", Kind::Copied),
            ("regionPriority", Kind::Whole(0)),
            ("delegate", Kind::Weak),
            ("searching", Kind::Flag(false)),
        ],
        of_object: &[("results", Answer::EmptyList), ("cancel", Answer::Nothing)],
        ..BARE
    },
    Described {
        name: "MKLocalPointsOfInterestRequest",
        properties: &[("radius", Kind::Real(0.0)), ("pointOfInterestFilter", Kind::Copied)],
        ..BARE
    },
    Described {
        name: "MKGeocodingRequest",
        properties: &[
            ("addressString", Kind::Copied),
            ("preferredLocale", Kind::Copied),
            ("cancelled", Kind::Flag(false)),
            ("loading", Kind::Flag(false)),
        ],
        of_object: &[
            ("initWithAddressString:", Answer::Fill(&["addressString"])),
            ("cancel", Answer::Set("cancelled", 1)),
            (
                "getMapItemsWithCompletionHandler:",
                Answer::Tell(0, &[Told::Whole(0), NO_MAP_SERVICE]),
            ),
        ],
        ..BARE
    },
    Described {
        name: "MKReverseGeocodingRequest",
        properties: &[
            ("location", Kind::Copied),
            ("preferredLocale", Kind::Copied),
            ("cancelled", Kind::Flag(false)),
            ("loading", Kind::Flag(false)),
        ],
        of_object: &[
            ("initWithLocation:", Answer::Fill(&["location"])),
            ("cancel", Answer::Set("cancelled", 1)),
            (
                "getMapItemsWithCompletionHandler:",
                Answer::Tell(0, &[Told::Whole(0), NO_MAP_SERVICE]),
            ),
        ],
        ..BARE
    },
    Described {
        name: "MKReverseGeocoder",
        properties: &[
            ("delegate", Kind::Weak),
            ("placemark", Kind::Strong),
            ("querying", Kind::Flag(false)),
        ],
        of_object: &[("start", Answer::Nothing), ("cancel", Answer::Nothing)],
        ..BARE
    },
    Described {
        name: "MKMapItemRequest",
        properties: &[
            ("mapItemIdentifier", Kind::Strong),
            ("mapFeatureAnnotation", Kind::Strong),
            ("featureAnnotation", Kind::Strong),
            ("cancelled", Kind::Flag(false)),
            ("loading", Kind::Flag(false)),
        ],
        of_object: &[
            ("initWithMapItemIdentifier:", Answer::Fill(&["mapItemIdentifier"])),
            ("initWithMapFeatureAnnotation:", Answer::Fill(&["mapFeatureAnnotation"])),
            ("cancel", Answer::Set("cancelled", 1)),
            (
                "getMapItemWithCompletionHandler:",
                Answer::Tell(0, &[Told::Whole(0), NO_MAP_SERVICE]),
            ),
        ],
        ..BARE
    },
    Described {
        name: "MKLookAroundScene",
        ..BARE
    },
    Described {
        name: "MKLookAroundSceneRequest",
        properties: &[
            ("mapItem", Kind::Strong),
            ("cancelled", Kind::Flag(false)),
            ("loading", Kind::Flag(false)),
        ],
        of_object: &[
            ("initWithMapItem:", Answer::Fill(&["mapItem"])),
            ("cancel", Answer::Set("cancelled", 1)),
            (
                "getSceneWithCompletionHandler:",
                Answer::Tell(0, &[Told::Whole(0), NO_MAP_SERVICE]),
            ),
        ],
        ..BARE
    },
    Described {
        name: "MKLookAroundSnapshotOptions",
        properties: &[
            ("pointOfInterestFilter", Kind::Copied),
            ("size", Kind::Pair("sizeHeight")),
            ("traitCollection", Kind::Copied),
        ],
        ..BARE
    },
    Described {
        name: "MKLookAroundSnapshot",
        properties: &[("image", Kind::Strong)],
        ..BARE
    },
    Described {
        name: "MKLookAroundSnapshotter",
        properties: &[("loading", Kind::Flag(false))],
        of_object: &[
            ("initWithScene:options:", Answer::Itself),
            ("cancel", Answer::Nothing),
            (
                "getSnapshotWithCompletionHandler:",
                Answer::Tell(0, &[Told::Whole(0), NO_MAP_SERVICE]),
            ),
        ],
        ..BARE
    },
    Described {
        name: "MKLookAroundViewController",
        parent: "UIViewController",
        properties: &[
            ("delegate", Kind::Weak),
            ("scene", Kind::Copied),
            ("navigationEnabled", Kind::Flag(true)),
            ("showsRoadLabels", Kind::Flag(true)),
            ("pointOfInterestFilter", Kind::Copied),
            ("badgePosition", Kind::Whole(0)),
        ],
        of_object: &[("initWithScene:", Answer::Fill(&["scene"]))],
        ..BARE
    },
];
