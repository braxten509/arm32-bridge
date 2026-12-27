//! MapKit overlay and overlay-renderer class descriptor tables (`MKShape`, `MKOverlay*`).
//!
//! Used by `super::overlays`. Uses `shared::described::{Answer, Described, Kind, BARE}`.
//!
//! Main parts, in order: `OVERLAY_CLASSES` table.

use crate::apple::shared::described::{Answer, Described, Kind, BARE};

pub(super) const OVERLAY_CLASSES: &[Described] = &[
    Described {
        name: "MKShape",
        properties: &[("title", Kind::Copied), ("subtitle", Kind::Copied)],
        ..BARE
    },
    Described {
        name: "MKMultiPoint",
        parent: "MKShape",
        ..BARE
    },
    Described {
        name: "MKPolyline",
        parent: "MKMultiPoint",
        ..BARE
    },
    Described {
        name: "MKGeodesicPolyline",
        parent: "MKPolyline",
        ..BARE
    },
    Described {
        name: "MKPolygon",
        parent: "MKMultiPoint",
        ..BARE
    },
    Described {
        name: "MKMultiPolyline",
        parent: "MKShape",
        ..BARE
    },
    Described {
        name: "MKMultiPolygon",
        parent: "MKShape",
        ..BARE
    },
    Described {
        name: "MKCircle",
        parent: "MKShape",
        ..BARE
    },
    Described {
        name: "MKTileOverlay",
        properties: &[
            ("URLTemplate", Kind::Copied),
            ("minimumZ", Kind::Whole(0)),
            ("maximumZ", Kind::Whole(21)),
            ("geometryFlipped", Kind::Flag(false)),
            ("canReplaceMapContent", Kind::Flag(false)),
        ],
        ..BARE
    },
    Described {
        name: "MKOverlayRenderer",
        properties: &[
            ("overlay", Kind::Strong),
            ("alpha", Kind::Real(1.0)),
            ("contentScaleFactor", Kind::Real(1.0)),
            ("blendMode", Kind::Whole(0)),
        ],
        of_object: &[
            ("initWithOverlay:", Answer::Fill(&["overlay"])),
            ("setNeedsDisplay", Answer::Nothing),
            ("setNeedsDisplayInMapRect:", Answer::Nothing),
            ("setNeedsDisplayInMapRect:zoomScale:", Answer::Nothing),
        ],
        ..BARE
    },
    Described {
        name: "MKOverlayPathRenderer",
        parent: "MKOverlayRenderer",
        properties: &[
            ("fillColor", Kind::Strong),
            ("strokeColor", Kind::Strong),
            ("lineWidth", Kind::Real(0.0)),
            ("lineJoin", Kind::Whole(1)),
            ("lineCap", Kind::Whole(1)),
            ("miterLimit", Kind::Real(10.0)),
            ("lineDashPhase", Kind::Real(0.0)),
            ("lineDashPattern", Kind::Copied),
            ("shouldRasterize", Kind::Flag(false)),
            ("path", Kind::Whole(0)),
        ],
        of_object: &[("createPath", Answer::Nothing), ("invalidatePath", Answer::Nothing)],
        ..BARE
    },
    Described {
        name: "MKPolylineRenderer",
        parent: "MKOverlayPathRenderer",
        properties: &[("strokeStart", Kind::Real(0.0)), ("strokeEnd", Kind::Real(1.0))],
        of_object: &[
            ("initWithPolyline:", Answer::Fill(&["overlay"])),
            ("polyline", Answer::Same("overlay")),
        ],
        ..BARE
    },
    Described {
        name: "MKGradientPolylineRenderer",
        parent: "MKPolylineRenderer",
        properties: &[("colors", Kind::Copied), ("locations", Kind::Copied)],
        ..BARE
    },
    Described {
        name: "MKPolygonRenderer",
        parent: "MKOverlayPathRenderer",
        properties: &[("strokeStart", Kind::Real(0.0)), ("strokeEnd", Kind::Real(1.0))],
        of_object: &[
            ("initWithPolygon:", Answer::Fill(&["overlay"])),
            ("polygon", Answer::Same("overlay")),
        ],
        ..BARE
    },
    Described {
        name: "MKCircleRenderer",
        parent: "MKOverlayPathRenderer",
        properties: &[("strokeStart", Kind::Real(0.0)), ("strokeEnd", Kind::Real(1.0))],
        of_object: &[
            ("initWithCircle:", Answer::Fill(&["overlay"])),
            ("circle", Answer::Same("overlay")),
        ],
        ..BARE
    },
    Described {
        name: "MKMultiPolylineRenderer",
        parent: "MKOverlayPathRenderer",
        of_object: &[
            ("initWithMultiPolyline:", Answer::Fill(&["overlay"])),
            ("multiPolyline", Answer::Same("overlay")),
        ],
        ..BARE
    },
    Described {
        name: "MKMultiPolygonRenderer",
        parent: "MKOverlayPathRenderer",
        of_object: &[
            ("initWithMultiPolygon:", Answer::Fill(&["overlay"])),
            ("multiPolygon", Answer::Same("overlay")),
        ],
        ..BARE
    },
    Described {
        name: "MKTileOverlayRenderer",
        parent: "MKOverlayRenderer",
        of_object: &[
            ("initWithTileOverlay:", Answer::Fill(&["overlay"])),
            ("reloadData", Answer::Nothing),
        ],
        ..BARE
    },
    Described {
        name: "MKOverlayView",
        parent: "UIView",
        properties: &[("overlay", Kind::Strong)],
        of_object: &[
            ("initWithOverlay:", Answer::Fill(&["overlay"])),
            ("setNeedsDisplayInMapRect:", Answer::Nothing),
            ("setNeedsDisplayInMapRect:zoomScale:", Answer::Nothing),
        ],
        ..BARE
    },
    Described {
        name: "MKOverlayPathView",
        parent: "MKOverlayView",
        properties: &[
            ("fillColor", Kind::Strong),
            ("strokeColor", Kind::Strong),
            ("lineWidth", Kind::Real(0.0)),
            ("lineJoin", Kind::Whole(1)),
            ("lineCap", Kind::Whole(1)),
            ("miterLimit", Kind::Real(10.0)),
            ("lineDashPhase", Kind::Real(0.0)),
            ("lineDashPattern", Kind::Copied),
            ("path", Kind::Whole(0)),
        ],
        of_object: &[("createPath", Answer::Nothing), ("invalidatePath", Answer::Nothing)],
        ..BARE
    },
    Described {
        name: "MKPolylineView",
        parent: "MKOverlayPathView",
        of_object: &[
            ("initWithPolyline:", Answer::Fill(&["overlay"])),
            ("polyline", Answer::Same("overlay")),
        ],
        ..BARE
    },
    Described {
        name: "MKPolygonView",
        parent: "MKOverlayPathView",
        of_object: &[
            ("initWithPolygon:", Answer::Fill(&["overlay"])),
            ("polygon", Answer::Same("overlay")),
        ],
        ..BARE
    },
    Described {
        name: "MKCircleView",
        parent: "MKOverlayPathView",
        of_object: &[
            ("initWithCircle:", Answer::Fill(&["overlay"])),
            ("circle", Answer::Same("overlay")),
        ],
        ..BARE
    },
];
