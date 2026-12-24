//! Additional AVFoundation capture classes: synchronized capture data and video preview layers.
//!
//! Used by `super::register` to provide `AVCaptureSynchronizedData`,
//! `AVCaptureSynchronizedDataCollection`, and `AVCaptureVideoPreviewLayer`. Because this host has
//! no camera, preview layers never preview frames and synchronized collections are always empty.
//!
//! Uses `super::super::core_video::CmTime`, `crate::apple::core_data::string`,
//! `crate::apple::graphics::geometry::{Point, Rect, Size}`, `crate::apple::graphics::layers`,
//! `crate::apple::shared::{counted, object, properties, stubs}`, and
//! `crate::apple_objects::runtime`.
//!
//! Main parts, in order: default constants, `register`, synchronized data handlers, and preview
//! layer initializers, properties, and coordinate conversions.

use crate::apple::core_data::string;
use crate::apple::graphics::geometry::{Point, Rect, Size};
use crate::apple::graphics::layers;
use crate::apple::media::core_video::CmTime;
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{define_property, property_get, property_set_object};
use crate::apple::shared::stubs::{return_false, return_nil};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

const OBJECT_INSTANCE_SIZE: usize = 8;
/// `AVCaptureVideoOrientationPortrait`.
const ORIENTATION_PORTRAIT: isize = 1;
const DEFAULT_VIDEO_GRAVITY: &str = "AVLayerVideoGravityResizeAspect";

/// Registers `AVCaptureSynchronizedData`, `AVCaptureSynchronizedDataCollection`, and
/// `AVCaptureVideoPreviewLayer`.
pub(super) fn register() {
    let synchronized_data = define_class("AVCaptureSynchronizedData", "NSObject", OBJECT_INSTANCE_SIZE);
    methods(synchronized_data, &[("timestamp", synchronized_timestamp as usize)]);

    let synchronized_collection = define_class("AVCaptureSynchronizedDataCollection", "NSObject", OBJECT_INSTANCE_SIZE);
    methods(
        synchronized_collection,
        &[
            ("count", collection_count as usize),
            ("synchronizedDataForCaptureOutput:", collection_data_for_output as usize),
            ("objectForKeyedSubscript:", collection_data_for_output as usize),
            (
                "countByEnumeratingWithState:objects:count:",
                collection_enumerate as usize,
            ),
        ],
    );

    let preview_layer = define_class("AVCaptureVideoPreviewLayer", "CALayer", OBJECT_INSTANCE_SIZE);
    class_methods(
        preview_layer,
        &[
            ("layerWithSession:", preview_layer_with_session as usize),
            (
                "layerWithSessionWithNoConnection:",
                preview_layer_with_session_no_connection as usize,
            ),
        ],
    );
    methods(
        preview_layer,
        &[
            ("init", preview_init as usize),
            ("initWithSession:", preview_init_with_session as usize),
            (
                "initWithSessionWithNoConnection:",
                preview_init_with_session_no_connection as usize,
            ),
            ("session", preview_session as usize),
            ("setSession:", preview_set_session as usize),
            ("setSessionWithNoConnection:", preview_set_session as usize),
            ("connection", return_nil as usize),
            ("videoGravity", preview_video_gravity as usize),
            ("setVideoGravity:", preview_set_video_gravity as usize),
            ("isPreviewing", return_false as usize),
            ("orientation", preview_orientation as usize),
            ("setOrientation:", preview_set_orientation as usize),
            ("isOrientationSupported", return_false as usize),
            ("automaticallyAdjustsVideoMirroring", preview_auto_mirroring as usize),
            (
                "setAutomaticallyAdjustsVideoMirroring:",
                preview_set_auto_mirroring as usize,
            ),
            ("isVideoMirrored", preview_video_mirrored as usize),
            ("setVideoMirrored:", preview_set_video_mirrored as usize),
            ("isMirroringSupported", return_false as usize),
            (
                "captureDevicePointOfInterestForPoint:",
                preview_device_point_for_point as usize,
            ),
            (
                "pointForCaptureDevicePointOfInterest:",
                preview_point_for_device_point as usize,
            ),
            (
                "metadataOutputRectOfInterestForRect:",
                preview_metadata_rect_for_rect as usize,
            ),
            (
                "rectForMetadataOutputRectOfInterest:",
                preview_rect_for_metadata_rect as usize,
            ),
            (
                "transformedMetadataObjectForMetadataObject:",
                preview_transformed_metadata as usize,
            ),
        ],
    );
}

extern "C" fn synchronized_timestamp(_this: Id, _selector: Sel) -> CmTime {
    CmTime::INVALID
}

extern "C" fn collection_count(_this: Id, _selector: Sel) -> usize {
    0
}

extern "C" fn collection_data_for_output(_this: Id, _selector: Sel, _output: Id) -> Id {
    0
}

/// Completes fast enumeration immediately for an empty synchronized-data collection.
extern "C" fn collection_enumerate(
    _this: Id,
    _selector: Sel,
    state: *mut [usize; 8],
    buffer: *mut Id,
    _length: usize,
) -> usize {
    if !state.is_null() {
        unsafe {
            (*state)[1] = buffer as usize;
            (*state)[2] = (&(*state)[3]) as *const usize as usize;
        }
    }
    0
}

define_property!(preview_session, preview_set_session, "session", id, 0);
define_property!(
    preview_orientation,
    preview_set_orientation,
    "orientation",
    isize,
    ORIENTATION_PORTRAIT
);
define_property!(
    preview_auto_mirroring,
    preview_set_auto_mirroring,
    "automaticallyAdjustsVideoMirroring",
    bool,
    true
);
define_property!(
    preview_video_mirrored,
    preview_set_video_mirrored,
    "videoMirrored",
    bool,
    false
);

fn initialize_preview_layer(this: Id, session: Id) -> Id {
    layers::created(this);
    property_set_object(this, "session", session);
    if property_get(this, "videoGravity").unwrap_or(0) == 0 {
        property_set_object(this, "videoGravity", string::make(DEFAULT_VIDEO_GRAVITY));
    }
    this
}

extern "C" fn preview_layer_with_session(class: Class, _selector: Sel, session: Id) -> Id {
    let instance = runtime::alloc_instance(class);
    counted::autorelease(initialize_preview_layer(instance, session))
}

extern "C" fn preview_layer_with_session_no_connection(class: Class, selector: Sel, session: Id) -> Id {
    preview_layer_with_session(class, selector, session)
}

extern "C" fn preview_init(this: Id, _selector: Sel) -> Id {
    initialize_preview_layer(this, 0)
}

extern "C" fn preview_init_with_session(this: Id, _selector: Sel, session: Id) -> Id {
    initialize_preview_layer(this, session)
}

extern "C" fn preview_init_with_session_no_connection(this: Id, _selector: Sel, session: Id) -> Id {
    initialize_preview_layer(this, session)
}

extern "C" fn preview_video_gravity(this: Id, _selector: Sel) -> Id {
    match property_get(this, "videoGravity") {
        Some(value) if value != 0 => value as Id,
        _ => string::make(DEFAULT_VIDEO_GRAVITY),
    }
}

extern "C" fn preview_set_video_gravity(this: Id, _selector: Sel, gravity: Id) {
    let copied = if gravity == 0 {
        0
    } else {
        runtime::send(gravity, "copy", &[])
    };
    property_set_object(this, "videoGravity", copied);
}

extern "C" fn preview_device_point_for_point(this: Id, _selector: Sel, point: Point) -> Point {
    let bounds = layers::bounds(this);
    if bounds.size.width <= 0.0 || bounds.size.height <= 0.0 {
        return Point::default();
    }
    Point {
        x: (point.x - bounds.origin.x) / bounds.size.width,
        y: (point.y - bounds.origin.y) / bounds.size.height,
    }
}

extern "C" fn preview_point_for_device_point(this: Id, _selector: Sel, point: Point) -> Point {
    let bounds = layers::bounds(this);
    Point {
        x: bounds.origin.x + point.x * bounds.size.width,
        y: bounds.origin.y + point.y * bounds.size.height,
    }
}

extern "C" fn preview_metadata_rect_for_rect(this: Id, _selector: Sel, rect: Rect) -> Rect {
    let bounds = layers::bounds(this);
    if bounds.size.width <= 0.0 || bounds.size.height <= 0.0 {
        return Rect::default();
    }
    Rect {
        origin: Point {
            x: (rect.origin.x - bounds.origin.x) / bounds.size.width,
            y: (rect.origin.y - bounds.origin.y) / bounds.size.height,
        },
        size: Size {
            width: rect.size.width / bounds.size.width,
            height: rect.size.height / bounds.size.height,
        },
    }
}

extern "C" fn preview_rect_for_metadata_rect(this: Id, _selector: Sel, rect: Rect) -> Rect {
    let bounds = layers::bounds(this);
    Rect {
        origin: Point {
            x: bounds.origin.x + rect.origin.x * bounds.size.width,
            y: bounds.origin.y + rect.origin.y * bounds.size.height,
        },
        size: Size {
            width: rect.size.width * bounds.size.width,
            height: rect.size.height * bounds.size.height,
        },
    }
}

extern "C" fn preview_transformed_metadata(_this: Id, _selector: Sel, _metadata: Id) -> Id {
    0
}
