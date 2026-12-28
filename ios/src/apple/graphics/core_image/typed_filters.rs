//! Typed `CIFilter` class factories (`+[CIFilter gaussianBlurFilter]` and all 238 sisters) and their Objective-C protocol property getters and setters.
//!
//! Used by `super::register`. Uses `super::{color, filter}`, `core_data::{collections, string}`,
//! `graphics::geometry`, `shared::{counted, object, properties}`, and `apple_objects::runtime`.
//!
//! Main parts, in order: the factory and typed-property tables, `register`, the shared factory
//! dispatcher, and typed getter/setter families backed by `CIFilter`'s `input*` KVC storage.

use std::collections::HashMap;
use std::sync::OnceLock;

use super::color::{new_vector, values_of};
use super::filter::create_filter_named;
use crate::apple::core_data::{collections, string};
use crate::apple::graphics::geometry::{Point, Rect, Transform, IDENTITY};
use crate::apple::shared::counted;
use crate::apple::shared::object::{capitalized, class_methods, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

const TRANSFORM_ENCODING: &str = "{CGAffineTransform=dddddd}";

/// All 239 `CIFilter` typed class factory selectors from `CIFilterBuiltins.h`.
use super::typed_filter_names::TYPED_FACTORIES;

const FLOAT_PROPERTIES: &[&str] = &[
    "EV",
    "NRNoiseLevel",
    "NRSharpness",
    "acuteAngle",
    "amount",
    "angle",
    "aperture",
    "aspectRatio",
    "b",
    "barOffset",
    "barcodeHeight",
    "bias",
    "bottomHeight",
    "brightness",
    "centerSpaceSize",
    "centerStretchAmount",
    "closeness1",
    "closeness2",
    "closeness3",
    "compression",
    "concentration",
    "contrast",
    "contrast1",
    "contrast2",
    "contrast3",
    "cropAmount",
    "crossAngle",
    "crossOpacity",
    "crossScale",
    "crossWidth",
    "cubeDimension",
    "decay",
    "displayHeadroom",
    "edgeIntensity",
    "epsilon",
    "fadeThreshold",
    "falloff",
    "focalLength",
    "foldShadowAmount",
    "fontSize",
    "gCR",
    "gaussianSigma",
    "grayComponentReplacement",
    "haloOverlap",
    "haloRadius",
    "haloWidth",
    "height",
    "highLimit",
    "highlightAmount",
    "intensity",
    "levels",
    "lowLimit",
    "lumaNoiseScale",
    "lumaSigma",
    "maxHeight",
    "maxStriationRadius",
    "maxWidth",
    "maximumDistance",
    "maximumStop",
    "minHeight",
    "minWidth",
    "minimumStop",
    "noiseLevel",
    "opacity",
    "padding",
    "parameterB",
    "parameterC",
    "periodicity",
    "pitch",
    "power",
    "preferredAspectRatio",
    "quietSpace",
    "radius",
    "radius0",
    "radius1",
    "refraction",
    "ringAmount",
    "ringSize",
    "roll",
    "rotation",
    "saturation",
    "scale",
    "scaleFactor",
    "shadowAmount",
    "shadowDensity",
    "shadowRadius",
    "shadowSize",
    "sharpness",
    "sigma",
    "smoothness",
    "softness",
    "sourceHeadroom",
    "spatialSigma",
    "strands",
    "striationContrast",
    "striationStrength",
    "sunRadius",
    "targetHeadroom",
    "threshold",
    "thresholdHigh",
    "thresholdLow",
    "time",
    "uCR",
    "underColorRemoval",
    "unsharpMaskIntensity",
    "unsharpMaskRadius",
    "value",
    "width",
    "yaw",
    "zoom",
];

const POINT_PROPERTIES: &[&str] = &[
    "bottomLeft",
    "bottomRight",
    "breakpoint0",
    "breakpoint1",
    "center",
    "chinPositions",
    "growAmount",
    "insetPoint0",
    "insetPoint1",
    "leftEyePositions",
    "neutral",
    "nosePositions",
    "point",
    "point0",
    "point1",
    "point2",
    "point3",
    "point4",
    "rightEyePositions",
    "shadowOffset",
    "size",
    "targetNeutral",
    "topLeft",
    "topRight",
];

const RECT_PROPERTIES: &[&str] = &["extent", "focusRect", "rectangle", "shadowExtent"];

const BOOL_PROPERTIES: &[&str] = &[
    "alwaysSpecifyCompaction",
    "compactStyle",
    "crop",
    "dither",
    "extrapolate",
    "flipYTiles",
    "normalize",
    "perceptual",
    "roundedData",
    "roundedMarkers",
    "softmaxNormalization",
    "useInverseLookUpTable",
];

const INT_PROPERTIES: &[&str] = &[
    "compactionMode",
    "count",
    "dataColumns",
    "headIndex",
    "hysteresisPasses",
    "layers",
    "numberOfFolds",
    "passes",
    "qualityLevel",
    "rows",
];

const OBJECT_PROPERTIES: &[&str] = &[
    "AVector",
    "BVector",
    "GVector",
    "RVector",
    "aVCameraCalibrationData",
    "alphaCoefficients",
    "auxDataMetadata",
    "backgroundImage",
    "backsideImage",
    "barcodeDescriptor",
    "biasVector",
    "blueCoefficients",
    "calibrationData",
    "color",
    "color0",
    "color1",
    "colorSpace",
    "centerColor1",
    "centerColor2",
    "centerColor3",
    "correctionLevel",
    "cube0Data",
    "cube1Data",
    "cubeData",
    "curvesData",
    "curvesDomain",
    "disparityImage",
    "displacementImage",
    "fontName",
    "gainMap",
    "glassesImage",
    "gradientImage",
    "greenCoefficients",
    "guideImage",
    "hairImage",
    "image2",
    "inputImage",
    "inputImage2",
    "inputMeans",
    "lightPointsAt",
    "lightPosition",
    "mask",
    "maskImage",
    "matteImage",
    "maxComponents",
    "mesh",
    "message",
    "minComponents",
    "model",
    "paletteImage",
    "preferredDynamicRange",
    "redCoefficients",
    "replacementColor1",
    "replacementColor2",
    "replacementColor3",
    "shadingImage",
    "shape",
    "smallImage",
    "targetImage",
    "text",
    "texture",
    "textureImage",
    "weights",
];

/// Maps every typed getter/setter selector to its canonical `"input*"` KVC key.
fn key_table() -> &'static HashMap<Sel, &'static str> {
    static TABLE: OnceLock<HashMap<Sel, &'static str>> = OnceLock::new();
    TABLE.get_or_init(|| {
        let mut map = HashMap::new();
        for group in [
            FLOAT_PROPERTIES,
            POINT_PROPERTIES,
            RECT_PROPERTIES,
            BOOL_PROPERTIES,
            INT_PROPERTIES,
            OBJECT_PROPERTIES,
            &["transform"],
        ] {
            for &property in group {
                let kvc_key: &'static str = if property.starts_with("input") {
                    property
                } else {
                    Box::leak(format!("input{}", capitalized(property)).into_boxed_str())
                };
                map.insert(runtime::sel(property), kvc_key);
                let setter = format!("set{}:", capitalized(property));
                map.insert(runtime::sel(&setter), kvc_key);
            }
        }
        map
    })
}

/// Registers all 239 typed `CIFilter` class factories and their protocol property accessors.
pub(super) fn register() {
    let class = runtime::class_named("CIFilter");
    let factory_entries: Vec<(&str, usize)> = TYPED_FACTORIES
        .iter()
        .map(|&name| (name, make_typed_filter as usize))
        .collect();
    class_methods(class, &factory_entries);

    let mut accessors: Vec<(String, usize)> = Vec::new();
    let mut register_group = |names: &[&str], getter: usize, setter: usize| {
        for &name in names {
            accessors.push((name.to_string(), getter));
            accessors.push((format!("set{}:", capitalized(name)), setter));
        }
    };
    register_group(FLOAT_PROPERTIES, get_float as usize, set_float as usize);
    register_group(POINT_PROPERTIES, get_point as usize, set_point as usize);
    register_group(RECT_PROPERTIES, get_rect as usize, set_rect as usize);
    register_group(BOOL_PROPERTIES, get_bool as usize, set_bool as usize);
    register_group(INT_PROPERTIES, get_int as usize, set_int as usize);
    register_group(OBJECT_PROPERTIES, get_object as usize, set_object as usize);
    register_group(&["transform"], get_transform as usize, set_transform as usize);

    let method_refs: Vec<(&str, usize)> = accessors
        .iter()
        .map(|(name, function)| (name.as_str(), *function))
        .collect();
    methods(class, &method_refs);
    let _ = key_table();
}

fn factory_selector_to_filter_name(selector_name: &str) -> String {
    match selector_name {
        "CMYKHalftone" => "CICMYKHalftone".to_string(),
        "LabDeltaE" => "CILabDeltaE".to_string(),
        "PDF417BarcodeGenerator" => "CIPDF417BarcodeGenerator".to_string(),
        "QRCodeGenerator" => "CIQRCodeGenerator".to_string(),
        "KMeansFilter" => "CIKMeans".to_string(),
        "sRGBToneCurveToLinearFilter" => "CISRGBToneCurveToLinear".to_string(),
        "coreMLModelFilter" => "CICoreMLModelFilter".to_string(),
        "edgePreserveUpsampleFilter" => "CIEdgePreserveUpsampleFilter".to_string(),
        "guidedFilter" => "CIGuidedFilter".to_string(),
        "histogramDisplayFilter" => "CIHistogramDisplayFilter".to_string(),
        "medianFilter" => "CIMedianFilter".to_string(),
        "saliencyMapFilter" => "CISaliencyMapFilter".to_string(),
        "straightenFilter" => "CIStraightenFilter".to_string(),
        "xRayFilter" => "CIXRay".to_string(),
        other => {
            let stem = other.strip_suffix("Filter").unwrap_or(other);
            format!("CI{}", capitalized(stem))
        }
    }
}

extern "C" fn make_typed_filter(class: Class, selector: Sel) -> Id {
    let selector_name = runtime::lock().sel_name(selector);
    let filter_name = factory_selector_to_filter_name(&selector_name);
    create_filter_named(class, &filter_name)
}

fn kvc_key_for(selector: Sel) -> &'static str {
    key_table().get(&selector).copied().unwrap_or("inputValue")
}

extern "C" fn get_float(this: Id, selector: Sel) -> f32 {
    let key = kvc_key_for(selector);
    let stored = property_get(this, key).unwrap_or(0) as Id;
    if stored != 0 && collections::is_number(stored) {
        collections::number_as_f64(stored) as f32
    } else {
        0.0
    }
}

extern "C" fn set_float(this: Id, selector: Sel, value: f32) {
    let key = kvc_key_for(selector);
    let number = counted::autorelease(collections::number_float(value as f64));
    property_set_object(this, key, number);
}

extern "C" fn get_point(this: Id, selector: Sel) -> Point {
    let key = kvc_key_for(selector);
    let stored = property_get(this, key).unwrap_or(0) as Id;
    if let Some(values) = values_of(stored) {
        Point {
            x: values.first().copied().unwrap_or(0.0),
            y: values.get(1).copied().unwrap_or(0.0),
        }
    } else {
        Point::default()
    }
}

extern "C" fn set_point(this: Id, selector: Sel, point: Point) {
    let key = kvc_key_for(selector);
    let vector = new_vector(&[point.x, point.y]);
    property_set_object(this, key, vector);
}

extern "C" fn get_rect(this: Id, selector: Sel) -> Rect {
    let key = kvc_key_for(selector);
    let stored = property_get(this, key).unwrap_or(0) as Id;
    if let Some(values) = values_of(stored) {
        Rect::new(
            values.first().copied().unwrap_or(0.0),
            values.get(1).copied().unwrap_or(0.0),
            values.get(2).copied().unwrap_or(0.0),
            values.get(3).copied().unwrap_or(0.0),
        )
    } else {
        Rect::default()
    }
}

extern "C" fn set_rect(this: Id, selector: Sel, rect: Rect) {
    let key = kvc_key_for(selector);
    let vector = new_vector(&[rect.origin.x, rect.origin.y, rect.size.width, rect.size.height]);
    property_set_object(this, key, vector);
}

extern "C" fn get_bool(this: Id, selector: Sel) -> bool {
    let key = kvc_key_for(selector);
    let stored = property_get(this, key).unwrap_or(0) as Id;
    if stored != 0 && collections::is_number(stored) {
        collections::number_as_f64(stored) != 0.0
    } else {
        stored != 0
    }
}

extern "C" fn set_bool(this: Id, selector: Sel, value: u8) {
    let key = kvc_key_for(selector);
    let number = counted::autorelease(collections::number_bool(value != 0));
    property_set_object(this, key, number);
}

extern "C" fn get_int(this: Id, selector: Sel) -> isize {
    let key = kvc_key_for(selector);
    let stored = property_get(this, key).unwrap_or(0) as Id;
    if stored != 0 && collections::is_number(stored) {
        collections::number_as_f64(stored) as isize
    } else {
        0
    }
}

extern "C" fn set_int(this: Id, selector: Sel, value: isize) {
    let key = kvc_key_for(selector);
    let number = counted::autorelease(collections::number_int(value as i64));
    property_set_object(this, key, number);
}

extern "C" fn get_object(this: Id, selector: Sel) -> Id {
    let key = kvc_key_for(selector);
    property_get(this, key).unwrap_or(0) as Id
}

extern "C" fn set_object(this: Id, selector: Sel, value: Id) {
    let key = kvc_key_for(selector);
    property_set_object(this, key, value);
    let _ = property_set;
    let _ = string::make;
}

extern "C" fn get_transform(this: Id, selector: Sel) -> Transform {
    let key = kvc_key_for(selector);
    let stored = property_get(this, key).unwrap_or(0) as Id;
    if stored == 0 {
        return IDENTITY;
    }
    let read_sel = runtime::sel("CGAffineTransformValue");
    match runtime::imp_for(stored, read_sel) {
        Some(implementation) => {
            let call: extern "C" fn(Id, Sel) -> Transform = unsafe { std::mem::transmute(implementation) };
            call(stored, read_sel)
        }
        None => IDENTITY,
    }
}

extern "C" fn set_transform(this: Id, selector: Sel, transform: Transform) {
    let key = kvc_key_for(selector);
    let boxed = counted::autorelease(collections::value_with(TRANSFORM_ENCODING, &transform));
    property_set_object(this, key, boxed);
}
