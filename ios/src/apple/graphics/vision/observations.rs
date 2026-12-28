//! Vision `VNObservation` and all 29 concrete observation classes.
//!
//! Used by `super::{register, handlers}`. Uses `super::{algorithms, geometry}`, `core_data`,
//! `graphics::geometry`, `shared::{counted, described, object, properties}`, and
//! `apple_objects::runtime`.
//!
//! Main parts, in order: observation payload storage, class table `OBSERVATIONS`, `register`,
//! observation constructors used by handlers, and custom ABI methods (rects, transforms,
//! feature-print distances, contours, and pose queries).

use std::collections::HashMap;
use std::sync::Mutex;

use super::algorithms::Float3x3;
use super::geometry::Float4x4;
use super::{write_vision_error, ERROR_INVALID_ARGUMENT};
use crate::apple::core_data::{collections, data, string};
use crate::apple::graphics::geometry::{Point, Rect, Size, Transform, IDENTITY};
use crate::apple::shared::counted;
use crate::apple::shared::described::describe;
use crate::apple::shared::object::{class_methods, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple::shared::type_ids;
use crate::apple_objects::runtime::{self, Class, Id, Sel};

const ELEMENT_TYPE_FLOAT: usize = 1;

/// `CMTimeRange` ABI layout (48 bytes = two 24-byte `CMTime` structs).
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct TimeRange {
    start_value: i64,
    start_timescale: i32,
    start_flags: u32,
    start_epoch: i64,
    duration_value: i64,
    duration_timescale: i32,
    duration_flags: u32,
    duration_epoch: i64,
}

#[derive(Clone)]
struct ObservationExtra {
    bounding_box: Rect,
    top_left: Point,
    top_right: Point,
    bottom_right: Point,
    bottom_left: Point,
    alignment_transform: Transform,
    warp_transform: Float3x3,
    feature_print: Vec<f32>,
    contours: Vec<Id>,
    all_contours: Vec<Id>,
    pixel_buffer: Id,
}

impl Default for ObservationExtra {
    fn default() -> Self {
        Self {
            bounding_box: Rect::default(),
            top_left: Point::default(),
            top_right: Point::default(),
            bottom_right: Point::default(),
            bottom_left: Point::default(),
            alignment_transform: IDENTITY,
            warp_transform: Float3x3::default(),
            feature_print: Vec::new(),
            contours: Vec::new(),
            all_contours: Vec::new(),
            pixel_buffer: 0,
        }
    }
}

static EXTRAS: Mutex<Option<HashMap<Id, ObservationExtra>>> = Mutex::new(None);

use super::observation_tables::OBSERVATIONS;

/// Registers all Vision observation classes and custom struct-returning methods.
pub(super) fn register() {
    describe(OBSERVATIONS);
    for entry in OBSERVATIONS {
        let class = runtime::class_named(entry.name);
        if class != 0 {
            type_ids::bind_counted_class(class);
        }
    }

    methods(
        runtime::class_named("VNObservation"),
        &[("timeRange", obs_time_range as usize), ("uuid", obs_uuid as usize)],
    );

    let detected = runtime::class_named("VNDetectedObjectObservation");
    class_methods(
        detected,
        &[
            ("observationWithBoundingBox:", detected_with_box as usize),
            (
                "observationWithRequestRevision:boundingBox:",
                detected_with_revision_box as usize,
            ),
        ],
    );
    methods(detected, &[("boundingBox", obs_bounding_box as usize)]);

    let rect_obs = runtime::class_named("VNRectangleObservation");
    class_methods(
        rect_obs,
        &[
            (
                "rectangleObservationWithRequestRevision:topLeft:bottomLeft:bottomRight:topRight:",
                rect_obs_make_first as usize,
            ),
            (
                "rectangleObservationWithRequestRevision:topLeft:topRight:bottomRight:bottomLeft:",
                rect_obs_make_second as usize,
            ),
        ],
    );
    methods(
        rect_obs,
        &[
            ("topLeft", obs_top_left as usize),
            ("topRight", obs_top_right as usize),
            ("bottomRight", obs_bottom_right as usize),
            ("bottomLeft", obs_bottom_left as usize),
        ],
    );

    let face_obs = runtime::class_named("VNFaceObservation");
    class_methods(
        face_obs,
        &[
            (
                "faceObservationWithRequestRevision:boundingBox:roll:yaw:",
                face_obs_make_roll_yaw as usize,
            ),
            (
                "faceObservationWithRequestRevision:boundingBox:roll:yaw:pitch:",
                face_obs_make_roll_yaw_pitch as usize,
            ),
        ],
    );

    methods(
        runtime::class_named("VNPixelBufferObservation"),
        &[("pixelBuffer", obs_pixel_buffer as usize)],
    );

    methods(
        runtime::class_named("VNHorizonObservation"),
        &[
            ("transform", horizon_transform as usize),
            ("transformForImageWidth:height:", horizon_transform_for_size as usize),
        ],
    );

    methods(
        runtime::class_named("VNImageTranslationAlignmentObservation"),
        &[("alignmentTransform", obs_alignment_transform as usize)],
    );

    methods(
        runtime::class_named("VNImageHomographicAlignmentObservation"),
        &[("warpTransform", obs_warp_transform as usize)],
    );

    methods(
        runtime::class_named("VNFeaturePrintObservation"),
        &[
            ("elementType", fp_element_type as usize),
            ("elementCount", fp_element_count as usize),
            ("data", fp_data as usize),
            ("computeDistance:toFeaturePrintObservation:error:", fp_distance as usize),
        ],
    );

    methods(
        runtime::class_named("VNContoursObservation"),
        &[
            ("contourCount", contours_total_count as usize),
            ("topLevelContourCount", contours_top_level_count as usize),
            ("topLevelContours", contours_top_level as usize),
            ("contourAtIndex:error:", contours_at_index as usize),
            ("contourAtIndexPath:error:", contours_at_index_path as usize),
        ],
    );

    methods(
        runtime::class_named("VNHumanBodyPose3DObservation"),
        &[("cameraOriginMatrix", body_camera_origin as usize)],
    );

    methods(
        runtime::class_named("VNTrajectoryObservation"),
        &[("equationCoefficients", trajectory_coefficients as usize)],
    );
}

fn new_obs(class_name: &str, confidence: f32, extra: ObservationExtra) -> Id {
    let object = runtime::alloc_instance(runtime::class_named(class_name));
    property_set(object, "confidence", (confidence as f64).to_bits());
    property_set(object, "requestRevision", 1);
    EXTRAS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_or_insert_with(HashMap::new)
        .insert(object, extra);
    counted::track(object, free_observation);
    counted::autorelease(object)
}

fn free_observation(object: Id) {
    let removed = EXTRAS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_mut()
        .and_then(|table| table.remove(&object));
    if let Some(extra) = removed {
        for contour in extra.contours {
            if contour != 0 {
                counted::release(contour);
            }
        }
        for contour in extra.all_contours {
            if contour != 0 {
                counted::release(contour);
            }
        }
        if extra.pixel_buffer != 0 {
            counted::release(extra.pixel_buffer);
        }
    }
}

pub(super) fn make_detected_object(bounding_box: Rect, confidence: f32) -> Id {
    new_obs(
        "VNDetectedObjectObservation",
        confidence,
        ObservationExtra {
            bounding_box,
            ..ObservationExtra::default()
        },
    )
}

pub(super) fn make_rectangle_observation(
    bounding_box: Rect,
    top_left: Point,
    top_right: Point,
    bottom_right: Point,
    bottom_left: Point,
    confidence: f32,
) -> Id {
    new_obs(
        "VNRectangleObservation",
        confidence,
        ObservationExtra {
            bounding_box,
            top_left,
            top_right,
            bottom_right,
            bottom_left,
            ..ObservationExtra::default()
        },
    )
}

pub(super) fn make_barcode_observation(
    symbology: &str,
    payload_string: &str,
    payload_bytes: &[u8],
    descriptor: Id,
    is_inverted: bool,
    bounding_box: Rect,
    corners: [Point; 4],
) -> Id {
    let obs = new_obs(
        "VNBarcodeObservation",
        1.0,
        ObservationExtra {
            bounding_box,
            top_left: corners[0],
            top_right: corners[1],
            bottom_right: corners[2],
            bottom_left: corners[3],
            ..ObservationExtra::default()
        },
    );
    property_set_object(obs, "symbology", counted::autorelease(string::make(symbology)));
    property_set_object(
        obs,
        "payloadStringValue",
        counted::autorelease(string::make(payload_string)),
    );
    property_set_object(obs, "payloadData", counted::autorelease(data::make(payload_bytes)));
    property_set(obs, "isColorInverted", u64::from(is_inverted));
    if descriptor != 0 {
        property_set_object(obs, "barcodeDescriptor", descriptor);
    }
    obs
}

pub(super) fn make_horizon_observation(angle: f64, confidence: f32) -> Id {
    let obs = new_obs("VNHorizonObservation", confidence, ObservationExtra::default());
    property_set(obs, "angle", angle.to_bits());
    obs
}

pub(super) fn make_translation_observation(transform: Transform) -> Id {
    new_obs(
        "VNImageTranslationAlignmentObservation",
        1.0,
        ObservationExtra {
            alignment_transform: transform,
            ..ObservationExtra::default()
        },
    )
}

pub(super) fn make_feature_print_observation(values: Vec<f32>) -> Id {
    new_obs(
        "VNFeaturePrintObservation",
        1.0,
        ObservationExtra {
            feature_print: values,
            ..ObservationExtra::default()
        },
    )
}

pub(super) fn make_contours_observation(top_level: Vec<Id>, flat_all: Vec<Id>) -> Id {
    let kept_top: Vec<Id> = top_level.into_iter().map(counted::retain).collect();
    let kept_all: Vec<Id> = flat_all.into_iter().map(counted::retain).collect();
    new_obs(
        "VNContoursObservation",
        1.0,
        ObservationExtra {
            contours: kept_top,
            all_contours: kept_all,
            ..ObservationExtra::default()
        },
    )
}

pub(super) fn make_saliency_observation(pixel_buffer: Id, salient_boxes: Vec<Rect>) -> Id {
    // `salientObjects` holds rectangle observations: a box with its four corners.
    let objects: Vec<Id> = salient_boxes
        .into_iter()
        .map(|rect| {
            let (left, low) = (rect.origin.x, rect.origin.y);
            let (right, high) = (left + rect.size.width, low + rect.size.height);
            let corner = |x, y| Point { x, y };
            make_rectangle_observation(
                rect,
                corner(left, high),
                corner(right, high),
                corner(right, low),
                corner(left, low),
                0.9,
            )
        })
        .collect();
    let list = counted::autorelease(collections::array_from(&objects));
    let kept_buffer = if pixel_buffer != 0 {
        counted::retain(pixel_buffer)
    } else {
        0
    };
    let obs = new_obs(
        "VNSaliencyImageObservation",
        1.0,
        ObservationExtra {
            pixel_buffer: kept_buffer,
            ..ObservationExtra::default()
        },
    );
    property_set_object(obs, "salientObjects", list);
    obs
}

fn extra_of(object: Id) -> ObservationExtra {
    EXTRAS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|table| table.get(&object).cloned())
        .unwrap_or_default()
}

extern "C" fn obs_time_range(_: Id, _: Sel) -> TimeRange {
    TimeRange::default()
}

extern "C" fn obs_uuid(this: Id, _: Sel) -> Id {
    if let Some(existing) = property_get(this, "uuid").filter(|&value| value != 0) {
        return existing as Id;
    }
    let uuid = runtime::send(runtime::class_named("NSUUID"), "UUID", &[]);
    if uuid != 0 {
        property_set_object(this, "uuid", uuid);
    }
    uuid
}

extern "C" fn detected_with_box(_: Class, _: Sel, bounding_box: Rect) -> Id {
    make_detected_object(bounding_box, 1.0)
}

extern "C" fn detected_with_revision_box(_: Class, _: Sel, revision: usize, bounding_box: Rect) -> Id {
    let obs = make_detected_object(bounding_box, 1.0);
    property_set(obs, "requestRevision", revision as u64);
    obs
}

extern "C" fn obs_bounding_box(this: Id, _: Sel) -> Rect {
    extra_of(this).bounding_box
}

fn bounds_of_four(points: [Point; 4]) -> Rect {
    let min_x = points.iter().map(|point| point.x).fold(f64::MAX, f64::min);
    let max_x = points.iter().map(|point| point.x).fold(f64::MIN, f64::max);
    let min_y = points.iter().map(|point| point.y).fold(f64::MAX, f64::min);
    let max_y = points.iter().map(|point| point.y).fold(f64::MIN, f64::max);
    Rect {
        origin: Point { x: min_x, y: min_y },
        size: Size {
            width: (max_x - min_x).max(0.0),
            height: (max_y - min_y).max(0.0),
        },
    }
}

extern "C" fn rect_obs_make_first(
    _: Class,
    _: Sel,
    revision: usize,
    top_left: Point,
    bottom_left: Point,
    bottom_right: Point,
    top_right: Point,
) -> Id {
    let bounds = bounds_of_four([top_left, top_right, bottom_right, bottom_left]);
    let obs = make_rectangle_observation(bounds, top_left, top_right, bottom_right, bottom_left, 1.0);
    property_set(obs, "requestRevision", revision as u64);
    obs
}

extern "C" fn rect_obs_make_second(
    class: Class,
    selector: Sel,
    revision: usize,
    top_left: Point,
    top_right: Point,
    bottom_right: Point,
    bottom_left: Point,
) -> Id {
    rect_obs_make_first(
        class,
        selector,
        revision,
        top_left,
        bottom_left,
        bottom_right,
        top_right,
    )
}

extern "C" fn obs_top_left(this: Id, _: Sel) -> Point {
    extra_of(this).top_left
}

extern "C" fn obs_top_right(this: Id, _: Sel) -> Point {
    extra_of(this).top_right
}

extern "C" fn obs_bottom_right(this: Id, _: Sel) -> Point {
    extra_of(this).bottom_right
}

extern "C" fn obs_bottom_left(this: Id, _: Sel) -> Point {
    extra_of(this).bottom_left
}

extern "C" fn face_obs_make_roll_yaw(_: Class, _: Sel, revision: usize, bounding_box: Rect, roll: Id, yaw: Id) -> Id {
    let obs = new_obs(
        "VNFaceObservation",
        1.0,
        ObservationExtra {
            bounding_box,
            ..ObservationExtra::default()
        },
    );
    property_set(obs, "requestRevision", revision as u64);
    property_set_object(obs, "roll", roll);
    property_set_object(obs, "yaw", yaw);
    obs
}

extern "C" fn face_obs_make_roll_yaw_pitch(
    class: Class,
    selector: Sel,
    revision: usize,
    bounding_box: Rect,
    roll: Id,
    yaw: Id,
    pitch: Id,
) -> Id {
    let obs = face_obs_make_roll_yaw(class, selector, revision, bounding_box, roll, yaw);
    property_set_object(obs, "pitch", pitch);
    obs
}

extern "C" fn obs_pixel_buffer(this: Id, _: Sel) -> Id {
    extra_of(this).pixel_buffer
}

extern "C" fn horizon_transform(this: Id, _: Sel) -> Transform {
    let angle = property_get(this, "angle").map_or(0.0, f64::from_bits);
    let (sine, cosine) = angle.sin_cos();
    Transform {
        a: cosine,
        b: sine,
        c: -sine,
        d: cosine,
        tx: 0.0,
        ty: 0.0,
    }
}

extern "C" fn horizon_transform_for_size(this: Id, _: Sel, width: usize, height: usize) -> Transform {
    let angle = property_get(this, "angle").map_or(0.0, f64::from_bits);
    let (sine, cosine) = angle.sin_cos();
    let cx = width as f64 * 0.5;
    let cy = height as f64 * 0.5;
    Transform {
        a: cosine,
        b: sine,
        c: -sine,
        d: cosine,
        tx: cx - cosine * cx + sine * cy,
        ty: cy - sine * cx - cosine * cy,
    }
}

extern "C" fn obs_alignment_transform(this: Id, _: Sel) -> Transform {
    extra_of(this).alignment_transform
}

extern "C" fn obs_warp_transform(this: Id, _: Sel) -> Float3x3 {
    extra_of(this).warp_transform
}

extern "C" fn fp_element_type(_: Id, _: Sel) -> usize {
    ELEMENT_TYPE_FLOAT
}

extern "C" fn fp_element_count(this: Id, _: Sel) -> usize {
    extra_of(this).feature_print.len()
}

extern "C" fn fp_data(this: Id, _: Sel) -> Id {
    let values = extra_of(this).feature_print;
    let mut bytes = Vec::with_capacity(values.len() * 4);
    for value in values {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    counted::autorelease(data::make(&bytes))
}

extern "C" fn fp_distance(this: Id, _: Sel, out_distance: *mut f32, other: Id, error_out: *mut Id) -> bool {
    let first = extra_of(this).feature_print;
    let second = extra_of(other).feature_print;
    if first.is_empty() || first.len() != second.len() {
        write_vision_error(
            error_out,
            ERROR_INVALID_ARGUMENT,
            "feature print observations have incompatible lengths",
        );
        return false;
    }
    let squared: f32 = first
        .iter()
        .zip(second.iter())
        .map(|(left, right)| (left - right) * (left - right))
        .sum();
    if !out_distance.is_null() {
        unsafe { *out_distance = squared.sqrt() };
    }
    true
}

extern "C" fn contours_total_count(this: Id, _: Sel) -> isize {
    extra_of(this).all_contours.len() as isize
}

extern "C" fn contours_top_level_count(this: Id, _: Sel) -> isize {
    extra_of(this).contours.len() as isize
}

extern "C" fn contours_top_level(this: Id, _: Sel) -> Id {
    counted::autorelease(collections::array_from(&extra_of(this).contours))
}

extern "C" fn contours_at_index(this: Id, _: Sel, index: usize, error_out: *mut Id) -> Id {
    match extra_of(this).all_contours.get(index).copied() {
        Some(contour) => contour,
        None => {
            write_vision_error(error_out, ERROR_INVALID_ARGUMENT, "contour index out of range");
            0
        }
    }
}

extern "C" fn contours_at_index_path(this: Id, _: Sel, index_path: Id, error_out: *mut Id) -> Id {
    let length = if index_path != 0 {
        runtime::send(index_path, "length", &[])
    } else {
        0
    };
    if length == 0 {
        write_vision_error(error_out, ERROR_INVALID_ARGUMENT, "contour index path is empty");
        return 0;
    }
    let first = runtime::send(index_path, "indexAtPosition:", &[0]);
    let Some(mut current) = extra_of(this).contours.get(first).copied() else {
        write_vision_error(error_out, ERROR_INVALID_ARGUMENT, "contour index out of range");
        return 0;
    };
    for depth in 1..length {
        let step = runtime::send(index_path, "indexAtPosition:", &[depth]);
        let next = runtime::send(current, "childContourAtIndex:error:", &[step, error_out as usize]);
        if next == 0 {
            return 0;
        }
        current = next;
    }
    current
}

extern "C" fn body_camera_origin(_: Id, _: Sel) -> Float4x4 {
    Float4x4::default()
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Vector4Float {
    x: f32,
    y: f32,
    z: f32,
    w: f32,
}

extern "C" fn trajectory_coefficients(_: Id, _: Sel) -> Vector4Float {
    Vector4Float::default()
}
