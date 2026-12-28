//! Apple Core Image on the processor: `CIImage`, `CIFilter`, `CIContext`, `CIColor`, `CIVector`.
//!
//! Used by `graphics::drawing::register`; adds `CIImage` methods to `UIImage` and `UIColor`.
//! Uses `drawing` for pictures, `core_video` for pixel buffers, `shared::counted` to free
//! objects, `apple_objects` and `loader::symbols`. A `CIImage` is a recipe rendered on demand.
//!
//! Main parts, in order: submodules, the `Payload` each object carries, `register`, and helpers
//! that define the classes and make, read and free their objects.

pub(crate) mod accumulator;
mod barcode_aztec;
mod barcode_aztec_decode;
mod barcode_code_families;
mod barcode_datamatrix;
mod barcode_datamatrix_decode;
mod barcode_datamatrix_text;
mod barcode_formats;
mod barcode_linear;
mod barcode_one_dimension;
mod barcode_pdf417;
mod barcode_pdf417_table;
mod barcode_qr;
mod barcode_qr_tables;
mod barcode_retail;
mod barcode_rs;
pub mod barcodes;
mod catalogue;
mod color;
mod color_additions;
mod context;
mod context_export;
mod context_render;
mod convolutions_extra;
mod custom_kernels;
pub(crate) mod detector;
mod edges_and_heights;
mod effect;
mod extra_filters;
mod extra_warps;
mod filter;
mod filter_generator;
mod filter_list;
mod generators_and_halftones;
mod geometry_extra;
mod gl_draw;
mod image;
mod image_extras;
mod kernel_ast;
mod kernel_bitcode;
mod kernel_effects;
mod kernel_eval;
mod kernel_language;
mod kernel_lexer;
mod kernels;
mod lab_and_depth;
mod lens_distortions;
mod looks;
mod more_filters;
mod neighbors;
mod palette_and_kmeans;
mod patterns;
mod pixels;
mod processor;
mod quad_corners;
mod raster;
mod raw_and_extras;
mod recipe;
mod reductions_extra;
mod render_target;
mod shapes;
mod tiles_extra;
mod typed_filter_names;
mod typed_filters;
mod variable_blur;
mod warmth;
mod warps;

pub(crate) use raster::{to_encoded, to_linear};

pub(crate) use pixels::bitmap_of_buffer;

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use crate::apple::core_data::string;
use crate::apple::shared::counted;
use crate::apple::shared::object::{define_class, methods};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::loader::symbols::{leak, Registry};

/// Standard `kCIInput*Key` and newer Core Image constants not already listed in `sdk_constants.tsv`.
const INPUT_KEY_CONSTANTS: &[(&str, &str)] = &[
    ("CIRAWDecoderVersion9", "9"),
    ("CIRAWDecoderVersion9DNG", "9.dng"),
    ("kCIContextCVMetalTextureCache", "kCIContextCVMetalTextureCache"),
    ("kCIDynamicRangeStandard", "standard"),
    ("kCIDynamicRangeConstrainedHigh", "constrainedHigh"),
    ("kCIDynamicRangeHigh", "high"),
    ("kCIImageApplyCleanAperture", "kCIImageApplyCleanAperture"),
    ("kCIImageContentAverageLightLevel", "kCIImageContentAverageLightLevel"),
    ("kCIImageSubsampleFactor", "kCIImageSubsampleFactor"),
    ("kCIImageTypeIdentifierHint", "kCIImageTypeIdentifierHint"),
    ("kCIImageUseHardwareAcceleration", "kCIImageUseHardwareAcceleration"),
    ("kCIInputAngleKey", "inputAngle"),
    ("kCIInputAspectRatioKey", "inputAspectRatio"),
    ("kCIInputBacksideImageKey", "inputBacksideImage"),
    ("kCIInputBiasVectorKey", "inputBiasVector"),
    ("kCIInputBrightnessKey", "inputBrightness"),
    ("kCIInputCenterKey", "inputCenter"),
    ("kCIInputColor0Key", "inputColor0"),
    ("kCIInputColor1Key", "inputColor1"),
    ("kCIInputColorKey", "inputColor"),
    ("kCIInputColorSpaceKey", "inputColorSpace"),
    ("kCIInputContrastKey", "inputContrast"),
    ("kCIInputCountKey", "inputCount"),
    ("kCIInputEVKey", "inputEV"),
    ("kCIInputExtentKey", "inputExtent"),
    ("kCIInputExtrapolateKey", "inputExtrapolate"),
    ("kCIInputGradientImageKey", "inputGradientImage"),
    ("kCIInputIntensityKey", "inputIntensity"),
    ("kCIInputMaskImageKey", "inputMaskImage"),
    ("kCIInputPaletteImageKey", "inputPaletteImage"),
    ("kCIInputPerceptualKey", "inputPerceptual"),
    ("kCIInputPoint0Key", "inputPoint0"),
    ("kCIInputPoint1Key", "inputPoint1"),
    ("kCIInputRadius0Key", "inputRadius0"),
    ("kCIInputRadius1Key", "inputRadius1"),
    ("kCIInputRadiusKey", "inputRadius"),
    ("kCIInputRefractionKey", "inputRefraction"),
    ("kCIInputSaturationKey", "inputSaturation"),
    ("kCIInputScaleKey", "inputScale"),
    ("kCIInputShadingImageKey", "inputShadingImage"),
    ("kCIInputSharpnessKey", "inputSharpness"),
    ("kCIInputTargetImageKey", "inputTargetImage"),
    ("kCIInputThresholdKey", "inputThreshold"),
    ("kCIInputTimeKey", "inputTime"),
    ("kCIInputTransformKey", "inputTransform"),
    ("kCIInputWidthKey", "inputWidth"),
];

use context::ContextState;
use recipe::Recipe;

/// What a Core Image object holds, kept beside it so game subclasses work too.
#[derive(Clone)]
enum Payload {
    Image {
        recipe: Arc<Recipe>,
        /// The `CGImage` or pixel buffer the image was made from, kept alive with it.
        source: Id,
    },
    /// Straight red, green, blue and alpha in sRGB.
    Color(Arc<[f64; 4]>),
    Vector(Arc<Vec<f64>>),
    Context(ContextState),
}

static PAYLOADS: Mutex<Option<HashMap<Id, Payload>>> = Mutex::new(None);

/// Defines the Core Image classes and registers standard filter input key constants.
pub fn register(registry: &mut Registry) {
    for &(symbol, value) in INPUT_KEY_CONSTANTS {
        registry.data(symbol, leak(string::make(value)));
    }
    color::register();
    image::register();
    shapes::register();
    filter::register();
    context::register();
    custom_kernels::register();
    processor::register();
    render_target::register();
    barcodes::register();
    detector::register();
    raw_and_extras::register();
    typed_filters::register();
}

/// Defines one of the classes: its objects are counted and freed at their last release.
fn counted_class(name: &str) -> Class {
    let class = define_class(name, "NSObject", 8);
    counted::count_class(class);
    methods(
        class,
        &[
            ("retain", retain as usize),
            ("release", release as usize),
            ("autorelease", autorelease as usize),
            ("retainCount", retain_count as usize),
        ],
    );
    class
}

/// A new object of `class` holding `payload`, with the one reference the caller owns.
fn make(class: Class, payload: Payload) -> Id {
    let object = runtime::alloc_instance(class);
    adopt(object, payload)
}

/// Gives an object from `alloc` its contents, as the `init` methods do.
fn adopt(object: Id, payload: Payload) -> Id {
    if object == 0 {
        return 0;
    }
    let old = PAYLOADS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_or_insert_with(HashMap::new)
        .insert(object, payload);
    if !counted::is_tracked(object) {
        counted::track(object, free);
    }
    // Outside the lock: dropping a payload may release other objects.
    if let Some(old) = old {
        let_go(old);
    }
    object
}

fn payload(object: Id) -> Option<Payload> {
    PAYLOADS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()?
        .get(&object)
        .cloned()
}

fn free(object: Id) {
    let old = PAYLOADS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_mut()
        .and_then(|table| table.remove(&object));
    if let Some(old) = old {
        let_go(old);
    }
}

/// Releases the references a payload holds.
fn let_go(payload: Payload) {
    match payload {
        Payload::Image { source, .. } => release_object(source),
        Payload::Context(state) => state.release(),
        Payload::Color(_) | Payload::Vector(_) => {}
    }
}

/// Releases a picture, pixel buffer or context, whichever way its kind is counted.
fn release_object(object: Id) {
    if object != 0 {
        crate::apple::media::core_video::released(object);
        counted::release(object);
    }
}

/// Keeps a picture, pixel buffer or context alive.
fn retain_object(object: Id) -> Id {
    if object != 0 {
        crate::apple::media::core_video::retained(object);
        counted::keep(object);
    }
    object
}

extern "C" fn retain(this: Id, _: Sel) -> Id {
    counted::root_retain(this)
}

extern "C" fn release(this: Id, _: Sel) {
    counted::root_release(this);
}

extern "C" fn autorelease(this: Id, _: Sel) -> Id {
    counted::autorelease(this)
}

extern "C" fn retain_count(this: Id, _: Sel) -> usize {
    counted::count(this).unwrap_or(1)
}

extern "C" fn copy_is_self(this: Id, _: Sel, _zone: usize) -> Id {
    counted::retain(this)
}
