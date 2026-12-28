//! Apple Vision framework (`VN*`): image analysis requests, observations, geometry, and handlers.
//!
//! Used by `crate::apple::register` (via `graphics::vision::register`). Uses `core_data`,
//! `graphics::{core_image, drawing, geometry}`, `media::core_video`, `services::extras`,
//! `shared::{counted, described, object, properties}`, `apple_objects::runtime`, and `loader`.
//!
//! Main parts, in order: submodules, Vision constants and error codes, `register`, shared Vision
//! error helper, and public C geometry and element-size functions.

mod algorithms;
mod contours;
mod execution;
mod geometry;
mod geometry_utilities;
mod handlers;
mod observation_tables;
mod observations;
mod outline_measures;
mod request_tables;
mod requests;

use crate::apple::graphics::geometry::{Point, Rect, Size};
use crate::apple::services::extras;
use crate::apple::shared::counted;
use crate::apple_objects::runtime::{self, Id, Sel};
use crate::loader::symbols::{leak, Registry};

pub(super) const VISION_ERROR_DOMAIN: &str = "com.apple.Vision";
/// `VNErrorInternalError` (9): a neural request with nothing to run its model on.
pub(super) const ERROR_INTERNAL: isize = 9;
/// `VNErrorInvalidImage` (13).
pub(super) const ERROR_INVALID_IMAGE: isize = 13;
/// `VNErrorUnsupportedRevision` (16), returned when a request requires a model revision unavailable here.
pub(super) const ERROR_UNSUPPORTED_REVISION: isize = 16;
/// `VNErrorInvalidArgument` (14).
pub(super) const ERROR_INVALID_ARGUMENT: isize = 14;
/// `VNErrorDataUnavailable` (17).
pub(super) const ERROR_DATA_UNAVAILABLE: isize = 17;

const NORMALIZED_IDENTITY: Rect = Rect {
    origin: Point { x: 0.0, y: 0.0 },
    size: Size {
        width: 1.0,
        height: 1.0,
    },
};
const VISION_VERSION_NUMBER: f64 = 8.0;

/// Registers all Vision classes, C geometry functions, and global data symbols.
pub fn register(registry: &mut Registry) {
    registry.data("VNNormalizedIdentityRect", leak(NORMALIZED_IDENTITY));
    registry.data("VNVisionVersionNumber", leak(VISION_VERSION_NUMBER));

    for (name, function) in [
        ("VNElementTypeSize", element_type_size as usize),
        ("VNNormalizedRectIsIdentityRect", normalized_rect_is_identity as usize),
        ("VNImagePointForNormalizedPoint", image_point_for_normalized as usize),
        (
            "VNImagePointForNormalizedPointUsingRegionOfInterest",
            image_point_for_normalized_roi as usize,
        ),
        ("VNNormalizedPointForImagePoint", normalized_point_for_image as usize),
        (
            "VNNormalizedPointForImagePointUsingRegionOfInterest",
            normalized_point_for_image_roi as usize,
        ),
        ("VNImageRectForNormalizedRect", image_rect_for_normalized as usize),
        (
            "VNImageRectForNormalizedRectUsingRegionOfInterest",
            image_rect_for_normalized_roi as usize,
        ),
        ("VNNormalizedRectForImageRect", normalized_rect_for_image as usize),
        (
            "VNNormalizedRectForImageRectUsingRegionOfInterest",
            normalized_rect_for_image_roi as usize,
        ),
        (
            "VNImagePointForFaceLandmarkPoint",
            image_point_for_face_landmark as usize,
        ),
        (
            "VNNormalizedFaceBoundingBoxPointForLandmarkPoint",
            normalized_face_point_for_landmark as usize,
        ),
    ] {
        registry.function(name, function);
    }

    geometry::register();
    observations::register();
    requests::register();
    handlers::register();
}

/// Invokes `-[NSObject dealloc]` after removing Vision side-table entries.
pub(super) fn call_nsobject_dealloc(this: Id) {
    let selector = runtime::sel("dealloc");
    let base_class = runtime::class_named("NSObject");
    let implementation = {
        let mut state = runtime::lock();
        state.lookup(base_class, selector)
    };
    if let Some(function) = implementation {
        let dealloc: extern "C" fn(Id, Sel) = unsafe { std::mem::transmute(function) };
        dealloc(this, selector);
    }
}

/// Writes an autoreleased `VNErrorDomain` `NSError` into `error_out` if non-null.
pub(super) fn write_vision_error(error_out: *mut Id, code: isize, message: &str) {
    if !error_out.is_null() {
        let error = counted::autorelease(extras::error(VISION_ERROR_DOMAIN, code, message));
        unsafe { *error_out = error };
    }
}

/// `VNElementTypeSize`: byte width of `VNElementTypeFloat` (1) or `VNElementTypeDouble` (2).
extern "C" fn element_type_size(element_type: usize) -> usize {
    match element_type {
        1 => std::mem::size_of::<f32>(),
        2 => std::mem::size_of::<f64>(),
        _ => 0,
    }
}

extern "C" fn normalized_rect_is_identity(rect: Rect) -> bool {
    (rect.origin.x - 0.0).abs() < 1.0e-9
        && (rect.origin.y - 0.0).abs() < 1.0e-9
        && (rect.size.width - 1.0).abs() < 1.0e-9
        && (rect.size.height - 1.0).abs() < 1.0e-9
}

extern "C" fn image_point_for_normalized(normalized: Point, width: usize, height: usize) -> Point {
    Point {
        x: normalized.x * width as f64,
        y: normalized.y * height as f64,
    }
}

extern "C" fn image_point_for_normalized_roi(normalized: Point, width: usize, height: usize, roi: Rect) -> Point {
    let full_x = roi.origin.x + normalized.x * roi.size.width;
    let full_y = roi.origin.y + normalized.y * roi.size.height;
    Point {
        x: full_x * width as f64,
        y: full_y * height as f64,
    }
}

extern "C" fn normalized_point_for_image(image_point: Point, width: usize, height: usize) -> Point {
    if width == 0 || height == 0 {
        return Point { x: 0.0, y: 0.0 };
    }
    Point {
        x: image_point.x / width as f64,
        y: image_point.y / height as f64,
    }
}

extern "C" fn normalized_point_for_image_roi(image_point: Point, width: usize, height: usize, roi: Rect) -> Point {
    let full = normalized_point_for_image(image_point, width, height);
    Point {
        x: (full.x - roi.origin.x) / roi.size.width,
        y: (full.y - roi.origin.y) / roi.size.height,
    }
}

extern "C" fn image_rect_for_normalized(normalized: Rect, width: usize, height: usize) -> Rect {
    Rect::new(
        normalized.origin.x * width as f64,
        normalized.origin.y * height as f64,
        normalized.size.width * width as f64,
        normalized.size.height * height as f64,
    )
}

extern "C" fn image_rect_for_normalized_roi(normalized: Rect, width: usize, height: usize, roi: Rect) -> Rect {
    let full = Rect::new(
        roi.origin.x + normalized.origin.x * roi.size.width,
        roi.origin.y + normalized.origin.y * roi.size.height,
        normalized.size.width * roi.size.width,
        normalized.size.height * roi.size.height,
    );
    image_rect_for_normalized(full, width, height)
}

extern "C" fn normalized_rect_for_image(image_rect: Rect, width: usize, height: usize) -> Rect {
    if width == 0 || height == 0 {
        return Rect::default();
    }
    Rect::new(
        image_rect.origin.x / width as f64,
        image_rect.origin.y / height as f64,
        image_rect.size.width / width as f64,
        image_rect.size.height / height as f64,
    )
}

extern "C" fn normalized_rect_for_image_roi(image_rect: Rect, width: usize, height: usize, roi: Rect) -> Rect {
    let origin = normalized_point_for_image_roi(image_rect.origin, width, height, roi);
    let opposite = normalized_point_for_image_roi(
        Point {
            x: image_rect.origin.x + image_rect.size.width,
            y: image_rect.origin.y + image_rect.size.height,
        },
        width,
        height,
        roi,
    );
    Rect::new(origin.x, origin.y, opposite.x - origin.x, opposite.y - origin.y)
}

fn unpack_vector2_float(packed: f64) -> (f64, f64) {
    let bits = packed.to_bits();
    let horizontal = f32::from_bits(bits as u32) as f64;
    let vertical = f32::from_bits((bits >> 32) as u32) as f64;
    (horizontal, vertical)
}

extern "C" fn image_point_for_face_landmark(landmark: f64, face_box: Rect, width: usize, height: usize) -> Point {
    let (landmark_x, landmark_y) = unpack_vector2_float(landmark);
    let normalized = Point {
        x: face_box.origin.x + landmark_x * face_box.size.width,
        y: face_box.origin.y + landmark_y * face_box.size.height,
    };
    image_point_for_normalized(normalized, width, height)
}

extern "C" fn normalized_face_point_for_landmark(landmark: f64, face_box: Rect, width: usize, height: usize) -> Point {
    let (landmark_x, landmark_y) = unpack_vector2_float(landmark);
    Point {
        x: landmark_x * face_box.size.width * width as f64,
        y: landmark_y * face_box.size.height * height as f64,
    }
}
