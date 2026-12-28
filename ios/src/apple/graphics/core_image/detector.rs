//! Core Image `CIDetector`, `CIFeature` hierarchy, and real QR, rectangle, and text detectors.
//!
//! Used by `super::register` and `graphics::vision::algorithms` (which shares rectangle and
//! grayscale extraction). Uses `super::{barcodes, image, quad_corners, raster, recipe}`, `core_data`,
//! `graphics::geometry`, and `apple_objects::runtime`.
//!
//! Main parts, in order: feature state types, `register`, public grayscale and rectangle
//! detection helpers, `CIDetector` methods, and `CIFeature` subclass accessors.

use std::collections::HashMap;
use std::sync::Mutex;

use super::barcodes::{descriptor_for, scan_barcodes};
use super::counted_class;
use super::image::recipe_of;
use super::quad_corners;
use super::raster::to_encoded;
use super::recipe::{covering, is_empty, is_endless, Recipe};
use crate::apple::core_data::{collections, string};
use crate::apple::graphics::geometry::{Point, Rect};
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, methods};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

const DETECTOR_QR: &str = "CIDetectorTypeQRCode";
const DETECTOR_RECTANGLE: &str = "CIDetectorTypeRectangle";
const DETECTOR_TEXT: &str = "CIDetectorTypeText";
const DETECTOR_FACE: &str = "CIDetectorTypeFace";

const FEATURE_QR: &str = "QRCode";
const FEATURE_RECTANGLE: &str = "Rectangle";
const FEATURE_TEXT: &str = "Text";
const FEATURE_FACE: &str = "Face";

/// Detected convex quadrilateral in bottom-up Core Image coordinates.
#[derive(Clone, Copy, Debug)]
pub(crate) struct DetectedQuad {
    pub(crate) bounds: Rect,
    pub(crate) top_left: Point,
    pub(crate) top_right: Point,
    pub(crate) bottom_right: Point,
    pub(crate) bottom_left: Point,
    pub(crate) confidence: f32,
}

#[derive(Clone)]
struct DetectorState {
    detector_type: String,
    return_sub_features: bool,
    min_feature_size: f64,
    max_feature_count: usize,
}

#[derive(Clone)]
struct FeatureState {
    feature_type: String,
    bounds: Rect,
    top_left: Point,
    top_right: Point,
    bottom_right: Point,
    bottom_left: Point,
    message: Option<String>,
    descriptor: Id,
    sub_features: Vec<Id>,
}

static DETECTORS: Mutex<Option<HashMap<Id, DetectorState>>> = Mutex::new(None);
static FEATURES: Mutex<Option<HashMap<Id, FeatureState>>> = Mutex::new(None);

/// Registers `CIDetector`, `CIFeature`, `CIFaceFeature`, `CIRectangleFeature`, `CIQRCodeFeature`,
/// and `CITextFeature`.
pub(super) fn register() {
    let detector = counted_class("CIDetector");
    class_methods(
        detector,
        &[("detectorOfType:context:options:", detector_of_type as usize)],
    );
    methods(
        detector,
        &[
            ("featuresInImage:", features_in_image as usize),
            ("featuresInImage:options:", features_in_image_options as usize),
        ],
    );

    let base = counted_class("CIFeature");
    methods(
        base,
        &[("type", feature_type as usize), ("bounds", feature_bounds as usize)],
    );

    let rect_class = subclass("CIRectangleFeature", "CIFeature");
    methods(
        rect_class,
        &[
            ("topLeft", feature_top_left as usize),
            ("topRight", feature_top_right as usize),
            ("bottomRight", feature_bottom_right as usize),
            ("bottomLeft", feature_bottom_left as usize),
        ],
    );

    let qr_class = subclass("CIQRCodeFeature", "CIFeature");
    methods(
        qr_class,
        &[
            ("topLeft", feature_top_left as usize),
            ("topRight", feature_top_right as usize),
            ("bottomRight", feature_bottom_right as usize),
            ("bottomLeft", feature_bottom_left as usize),
            ("messageString", feature_message as usize),
            ("symbolDescriptor", feature_descriptor as usize),
        ],
    );

    let text_class = subclass("CITextFeature", "CIFeature");
    methods(
        text_class,
        &[
            ("topLeft", feature_top_left as usize),
            ("topRight", feature_top_right as usize),
            ("bottomRight", feature_bottom_right as usize),
            ("bottomLeft", feature_bottom_left as usize),
            ("subFeatures", feature_sub_features as usize),
        ],
    );

    let face_class = subclass("CIFaceFeature", "CIFeature");
    methods(
        face_class,
        &[
            ("hasLeftEyePosition", face_false as usize),
            ("leftEyePosition", face_zero_point as usize),
            ("hasRightEyePosition", face_false as usize),
            ("rightEyePosition", face_zero_point as usize),
            ("hasMouthPosition", face_false as usize),
            ("mouthPosition", face_zero_point as usize),
            ("hasTrackingID", face_false as usize),
            ("trackingID", face_zero_int as usize),
            ("hasTrackingFrameCount", face_false as usize),
            ("trackingFrameCount", face_zero_int as usize),
            ("hasSmile", face_false as usize),
            ("leftEyeClosed", face_false as usize),
            ("rightEyeClosed", face_false as usize),
            ("hasFaceAngle", face_false as usize),
            ("faceAngle", face_zero_float as usize),
        ],
    );
}

/// Renders a `CIImage` to top-down 8-bit grayscale luminance bytes (`width * height`).
pub(crate) fn image_to_grayscale(image: Id) -> Option<(Vec<u8>, usize, usize, f64, f64)> {
    let recipe = recipe_of(image)?;
    recipe_to_grayscale(&recipe)
}

/// Renders a `Recipe` to top-down 8-bit grayscale luminance bytes (`width * height`).
pub(super) fn recipe_to_grayscale(recipe: &Recipe) -> Option<(Vec<u8>, usize, usize, f64, f64)> {
    let extent = recipe.extent();
    if is_endless(extent) || is_empty(extent) {
        return None;
    }
    let area = covering(extent);
    let raster = recipe.render(area, true)?;
    let mut gray = Vec::with_capacity(area.width * area.height);
    for row in raster.pixels.chunks_exact(area.width).rev() {
        for &pixel in row {
            let alpha = pixel[3].clamp(0.0, 1.0);
            let channel = |value: f32| {
                if alpha > 0.0 {
                    to_encoded((value / alpha).clamp(0.0, 1.0)) * alpha
                } else {
                    0.0
                }
            };
            let luma = 0.2126 * channel(pixel[0]) + 0.7152 * channel(pixel[1]) + 0.0722 * channel(pixel[2]);
            gray.push((luma.clamp(0.0, 1.0) * 255.0 + 0.5) as u8);
        }
    }
    Some((gray, area.width, area.height, area.x as f64, area.y as f64))
}

/// Finds high-contrast four-sided regions among connected Sobel edges, with their real corners.
pub(crate) fn detect_rectangles(
    gray: &[u8],
    width: usize,
    height: usize,
    min_size_ratio: f64,
    max_count: usize,
) -> Vec<DetectedQuad> {
    if width < 8 || height < 8 || gray.len() < width * height {
        return Vec::new();
    }
    let mut edges = vec![false; width * height];
    for y in 1..height - 1 {
        for x in 1..width - 1 {
            let at = |col: usize, row: usize| gray[row * width + col] as i32;
            let gx = -at(x - 1, y - 1) + at(x + 1, y - 1) - 2 * at(x - 1, y) + 2 * at(x + 1, y) - at(x - 1, y + 1)
                + at(x + 1, y + 1);
            let gy = -at(x - 1, y - 1) - 2 * at(x, y - 1) - at(x + 1, y - 1)
                + at(x - 1, y + 1)
                + 2 * at(x, y + 1)
                + at(x + 1, y + 1);
            if gx.abs() + gy.abs() > 140 {
                edges[y * width + x] = true;
            }
        }
    }
    let mut visited = vec![false; width * height];
    let min_side = (width.min(height) as f64 * min_size_ratio.max(0.08)).max(6.0);
    let mut candidates = Vec::new();
    for start_y in 1..height - 1 {
        for start_x in 1..width - 1 {
            let start = start_y * width + start_x;
            if !edges[start] || visited[start] {
                continue;
            }
            let mut stack = vec![(start_x, start_y)];
            visited[start] = true;
            let (mut min_x, mut max_x) = (start_x, start_x);
            let (mut min_y, mut max_y) = (start_y, start_y);
            let mut count = 0usize;
            let mut members = Vec::new();
            while let Some((px, py)) = stack.pop() {
                count += 1;
                members.push((px as i64, py as i64));
                min_x = min_x.min(px);
                max_x = max_x.max(px);
                min_y = min_y.min(py);
                max_y = max_y.max(py);
                for dy in -1isize..=1 {
                    for dx in -1isize..=1 {
                        let nx = px as isize + dx;
                        let ny = py as isize + dy;
                        if nx >= 1 && ny >= 1 && (nx as usize) < width - 1 && (ny as usize) < height - 1 {
                            let next = ny as usize * width + nx as usize;
                            if edges[next] && !visited[next] {
                                visited[next] = true;
                                stack.push((nx as usize, ny as usize));
                            }
                        }
                    }
                }
            }
            let box_w = (max_x - min_x + 1) as f64;
            let box_h = (max_y - min_y + 1) as f64;
            let perimeter = 2.0 * (box_w + box_h);
            if box_w >= min_side && box_h >= min_side && count as f64 >= perimeter * 0.45 {
                // A tilted shape's corners are not those of its bounding box.
                let (left, right) = (min_x as i64, max_x as i64);
                let (top, bottom) = (min_y as i64, max_y as i64);
                let square = [(left, top), (right, top), (right, bottom), (left, bottom)];
                let corners = quad_corners::four_corners(&members).unwrap_or(square);
                let all = corners.map(|(column, row)| Point {
                    x: column as f64,
                    y: (height as i64 - row - 1) as f64,
                });
                let low_x = all.iter().map(|corner| corner.x).fold(f64::MAX, f64::min);
                let low_y = all.iter().map(|corner| corner.y).fold(f64::MAX, f64::min);
                let high_x = all.iter().map(|corner| corner.x).fold(f64::MIN, f64::max);
                let high_y = all.iter().map(|corner| corner.y).fold(f64::MIN, f64::max);
                let [top_left, top_right, bottom_right, bottom_left] = all;
                candidates.push(DetectedQuad {
                    bounds: Rect::new(low_x, low_y, high_x - low_x, high_y - low_y),
                    top_left,
                    top_right,
                    bottom_right,
                    bottom_left,
                    confidence: (count as f64 / perimeter.max(1.0)).clamp(0.4, 1.0) as f32,
                });
            }
        }
    }
    candidates.sort_by(|left, right| {
        let area_left = left.bounds.size.width * left.bounds.size.height;
        let area_right = right.bounds.size.width * right.bounds.size.height;
        area_right.total_cmp(&area_left)
    });
    candidates.truncate(max_count.max(1));
    candidates
}

fn detect_text_boxes(gray: &[u8], width: usize, height: usize) -> Vec<Rect> {
    if width < 8 || height < 8 || gray.len() < width * height {
        return Vec::new();
    }
    let mut row_activity = vec![0usize; height];
    for y in 0..height {
        let mut transitions = 0usize;
        for x in 1..width {
            let diff = (gray[y * width + x] as i32 - gray[y * width + x - 1] as i32).abs();
            if diff > 45 {
                transitions += 1;
            }
        }
        row_activity[y] = transitions;
    }
    let mut bands = Vec::new();
    let mut y = 0usize;
    while y < height {
        if row_activity[y] >= 4 {
            let start = y;
            while y < height && row_activity[y] >= 2 {
                y += 1;
            }
            let band_height = y - start;
            if band_height >= 5 && band_height <= height / 2 {
                let mut min_x = width;
                let mut max_x = 0usize;
                for row in start..y {
                    for x in 1..width {
                        if (gray[row * width + x] as i32 - gray[row * width + x - 1] as i32).abs() > 45 {
                            min_x = min_x.min(x);
                            max_x = max_x.max(x);
                        }
                    }
                }
                if max_x > min_x + 4 {
                    bands.push(Rect::new(
                        min_x as f64,
                        (height - y) as f64,
                        (max_x - min_x) as f64,
                        band_height as f64,
                    ));
                }
            }
        } else {
            y += 1;
        }
    }
    bands
}

fn subclass(name: &str, parent: &str) -> Class {
    let class = crate::apple::shared::object::define_class(name, parent, 8);
    counted::count_class(class);
    class
}

fn store_feature(class_name: &str, state: FeatureState) -> Id {
    let object = runtime::alloc_instance(runtime::class_named(class_name));
    FEATURES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_or_insert_with(HashMap::new)
        .insert(object, state);
    if !counted::is_tracked(object) {
        counted::track(object, free_feature);
    }
    counted::autorelease(object)
}

fn free_feature(object: Id) {
    let old = FEATURES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_mut()
        .and_then(|table| table.remove(&object));
    if let Some(state) = old {
        if state.descriptor != 0 {
            counted::release(state.descriptor);
        }
        for sub in state.sub_features {
            counted::release(sub);
        }
    }
}

fn feature_of(object: Id) -> Option<FeatureState> {
    FEATURES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()?
        .get(&object)
        .cloned()
}

extern "C" fn detector_of_type(class: Class, _: Sel, kind: Id, _context: Id, options: Id) -> Id {
    let detector_type = string::get(kind);
    let mut return_sub_features = false;
    let mut min_feature_size = 0.2;
    let mut max_feature_count = 8usize;
    if options != 0 {
        for (key, value) in collections::dictionary_pairs(options) {
            match string::get(key).as_str() {
                "CIDetectorReturnSubFeatures" => {
                    return_sub_features = collections::number_as_f64(value) != 0.0;
                }
                "CIDetectorMinFeatureSize" => {
                    min_feature_size = collections::number_as_f64(value).clamp(0.01, 1.0);
                }
                "CIDetectorMaxFeatureCount" => {
                    max_feature_count = (collections::number_as_f64(value) as usize).max(1);
                }
                _ => {}
            }
        }
    }
    let object = runtime::alloc_instance(class);
    DETECTORS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_or_insert_with(HashMap::new)
        .insert(
            object,
            DetectorState {
                detector_type,
                return_sub_features,
                min_feature_size,
                max_feature_count,
            },
        );
    if !counted::is_tracked(object) {
        counted::track(object, free_detector);
    }
    counted::autorelease(object)
}

fn free_detector(object: Id) {
    if let Some(table) = DETECTORS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_mut()
    {
        table.remove(&object);
    }
}

extern "C" fn features_in_image(this: Id, selector: Sel, image: Id) -> Id {
    features_in_image_options(this, selector, image, 0)
}

extern "C" fn features_in_image_options(this: Id, _: Sel, image: Id, _options: Id) -> Id {
    let detector = DETECTORS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|table| table.get(&this).cloned());
    let Some(detector) = detector else {
        return counted::autorelease(collections::array_from(&[]));
    };
    let Some((gray, width, height, origin_x, origin_y)) = image_to_grayscale(image) else {
        return counted::autorelease(collections::array_from(&[]));
    };
    let shift_point = |point: Point| Point {
        x: point.x + origin_x,
        y: point.y + origin_y,
    };
    let shift_rect = |rect: Rect| {
        Rect::new(
            rect.origin.x + origin_x,
            rect.origin.y + origin_y,
            rect.size.width,
            rect.size.height,
        )
    };
    let items: Vec<Id> = match detector.detector_type.as_str() {
        DETECTOR_QR => scan_barcodes(&gray, width, height, true)
            .into_iter()
            .map(|code| {
                let descriptor = descriptor_for(&code);
                let kept_descriptor = if descriptor != 0 {
                    counted::retain(descriptor)
                } else {
                    0
                };
                store_feature(
                    "CIQRCodeFeature",
                    FeatureState {
                        feature_type: FEATURE_QR.to_string(),
                        bounds: shift_rect(code.bounds),
                        top_left: shift_point(code.top_left),
                        top_right: shift_point(code.top_right),
                        bottom_right: shift_point(code.bottom_right),
                        bottom_left: shift_point(code.bottom_left),
                        message: Some(code.message),
                        descriptor: kept_descriptor,
                        sub_features: Vec::new(),
                    },
                )
            })
            .collect(),
        DETECTOR_RECTANGLE => detect_rectangles(
            &gray,
            width,
            height,
            detector.min_feature_size,
            detector.max_feature_count,
        )
        .into_iter()
        .map(|quad| {
            store_feature(
                "CIRectangleFeature",
                FeatureState {
                    feature_type: FEATURE_RECTANGLE.to_string(),
                    bounds: shift_rect(quad.bounds),
                    top_left: shift_point(quad.top_left),
                    top_right: shift_point(quad.top_right),
                    bottom_right: shift_point(quad.bottom_right),
                    bottom_left: shift_point(quad.bottom_left),
                    message: None,
                    descriptor: 0,
                    sub_features: Vec::new(),
                },
            )
        })
        .collect(),
        DETECTOR_TEXT => detect_text_boxes(&gray, width, height)
            .into_iter()
            .map(|rect| {
                let shifted = shift_rect(rect);
                let left = shifted.origin.x;
                let bottom = shifted.origin.y;
                let right = left + shifted.size.width;
                let top = bottom + shifted.size.height;
                let _ = detector.return_sub_features;
                store_feature(
                    "CITextFeature",
                    FeatureState {
                        feature_type: FEATURE_TEXT.to_string(),
                        bounds: shifted,
                        top_left: Point { x: left, y: top },
                        top_right: Point { x: right, y: top },
                        bottom_right: Point { x: right, y: bottom },
                        bottom_left: Point { x: left, y: bottom },
                        message: None,
                        descriptor: 0,
                        sub_features: Vec::new(),
                    },
                )
            })
            .collect(),
        DETECTOR_FACE => {
            let _ = FEATURE_FACE;
            Vec::new()
        }
        _ => Vec::new(),
    };
    counted::autorelease(collections::array_from(&items))
}

extern "C" fn feature_type(this: Id, _: Sel) -> Id {
    let text = feature_of(this).map_or_else(String::new, |feature| feature.feature_type);
    counted::autorelease(string::make(&text))
}

extern "C" fn feature_bounds(this: Id, _: Sel) -> Rect {
    feature_of(this).map_or_else(Rect::default, |feature| feature.bounds)
}

extern "C" fn feature_top_left(this: Id, _: Sel) -> Point {
    feature_of(this).map_or_else(Point::default, |feature| feature.top_left)
}

extern "C" fn feature_top_right(this: Id, _: Sel) -> Point {
    feature_of(this).map_or_else(Point::default, |feature| feature.top_right)
}

extern "C" fn feature_bottom_right(this: Id, _: Sel) -> Point {
    feature_of(this).map_or_else(Point::default, |feature| feature.bottom_right)
}

extern "C" fn feature_bottom_left(this: Id, _: Sel) -> Point {
    feature_of(this).map_or_else(Point::default, |feature| feature.bottom_left)
}

extern "C" fn feature_message(this: Id, _: Sel) -> Id {
    feature_of(this)
        .and_then(|feature| feature.message)
        .map_or(0, |text| counted::autorelease(string::make(&text)))
}

extern "C" fn feature_descriptor(this: Id, _: Sel) -> Id {
    feature_of(this).map_or(0, |feature| feature.descriptor)
}

extern "C" fn feature_sub_features(this: Id, _: Sel) -> Id {
    let subs = feature_of(this).map_or_else(Vec::new, |feature| feature.sub_features);
    counted::autorelease(collections::array_from(&subs))
}

extern "C" fn face_false(_: Id, _: Sel) -> bool {
    false
}

extern "C" fn face_zero_point(_: Id, _: Sel) -> Point {
    Point::default()
}

extern "C" fn face_zero_int(_: Id, _: Sel) -> i32 {
    0
}

extern "C" fn face_zero_float(_: Id, _: Sel) -> f32 {
    0.0
}
