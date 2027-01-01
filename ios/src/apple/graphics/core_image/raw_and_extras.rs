//! Core Image `CIRAWFilter`, `CIFilterGenerator`, `CIPlugIn`, and extended `CIImage` and `CIFilter` methods.
//!
//! Used by `super::register`. Uses `super::{filter, image, shapes, kernels, raster, recipe}`,
//! `core_data`, `graphics::{drawing, geometry}`, `services::extras`, and `apple_objects::runtime`.
//!
//! Main parts, in order: `CIRAWFilter`, `CIFilterGenerator`, `CIPlugIn`, extended `CIImage`
//! methods, extended `CIFilter` class methods, and `NSUserActivity.detectedBarcodeDescriptor`.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use super::image::{new_image, recipe_of};
use super::image_extras::{
    activity_barcode_descriptor, image_by_cg_orientation, image_by_transform_hq, image_definition, image_empty_list,
    image_false, image_init_bitmap, image_init_nil, image_init_surface, image_init_surface_options,
    image_init_surface_plane, image_nil, image_one_float, image_roi_for_image, image_self, image_surface,
    image_transform_cg_orientation, image_with_bitmap, image_with_surface, image_with_surface_options,
    image_zero_float, register_filter_extensions, solid_black, solid_blue, solid_clear, solid_cyan, solid_gray,
    solid_green, solid_magenta, solid_red, solid_white, solid_yellow,
};
use super::kernels::Kernel;
use super::recipe::Recipe;
use crate::apple::core_data::{collections, string};
use crate::apple::graphics::geometry::{Size, Transform};
use crate::apple::shared::counted;
use crate::apple::shared::described::{describe, Answer, Described, Kind, BARE};
use crate::apple::shared::object::{class_methods, methods};
use crate::apple::shared::properties::{property_get, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

const RAW_VERSION_NONE: &str = "None";
const RAW_VERSION_8: &str = "8";

pub(super) struct GeneratorState {
    pub(super) exported: HashMap<String, (Id, String)>,
    pub(super) class_attributes: Id,
}

pub(super) static GENERATORS: Mutex<Option<HashMap<Id, GeneratorState>>> = Mutex::new(None);
pub(super) static CUSTOM_CONSTRUCTORS: Mutex<Option<HashMap<String, Id>>> = Mutex::new(None);

const RAW_PROPERTIES: &[(&str, Kind)] = &[
    ("decoderVersion", Kind::Text(RAW_VERSION_8)),
    ("scaleFactor", Kind::Single(1.0)),
    ("exposure", Kind::Single(0.0)),
    ("baselineExposure", Kind::Single(0.0)),
    ("shadowBias", Kind::Single(0.0)),
    ("boostAmount", Kind::Single(1.0)),
    ("boostShadowAmount", Kind::Single(0.0)),
    ("isDraftModeEnabled", Kind::Flag(false)),
    ("isGamutMappingEnabled", Kind::Flag(true)),
    ("isLensCorrectionEnabled", Kind::Flag(false)),
    ("isHighlightRecoveryEnabled", Kind::Flag(false)),
    ("orientation", Kind::Whole(1)),
    ("luminanceNoiseReductionAmount", Kind::Single(0.0)),
    ("colorNoiseReductionAmount", Kind::Single(0.0)),
    ("sharpnessAmount", Kind::Single(0.0)),
    ("contrastAmount", Kind::Single(0.0)),
    ("detailAmount", Kind::Single(0.0)),
    ("moireReductionAmount", Kind::Single(0.0)),
    ("localToneMapAmount", Kind::Single(0.0)),
    ("extendedDynamicRangeAmount", Kind::Single(0.0)),
    ("despeckleAmount", Kind::Single(0.0)),
    ("neutralTemperature", Kind::Single(6500.0)),
    ("neutralTint", Kind::Single(0.0)),
    ("neutralChromaticity", Kind::Pair("neutralChromaticityY")),
    ("neutralLocation", Kind::Pair("neutralLocationY")),
    ("linearSpaceFilter", Kind::Strong),
    ("previewImage", Kind::Strong),
    ("properties", Kind::Copied),
    ("portraitEffectsMatte", Kind::Strong),
    ("semanticSegmentationSkinMatte", Kind::Strong),
    ("semanticSegmentationHairMatte", Kind::Strong),
    ("semanticSegmentationGlassesMatte", Kind::Strong),
    ("semanticSegmentationSkyMatte", Kind::Strong),
    ("semanticSegmentationTeethMatte", Kind::Strong),
];

const EXTRA_CLASSES: &[Described] = &[
    Described {
        name: "CIRAWFilter",
        parent: "CIFilter",
        properties: RAW_PROPERTIES,
        of_class: &[
            ("supportedCameraModels", Answer::EmptyList),
            ("supportedCameraModelsWithVersion:", Answer::EmptyList),
            ("supportedDecoderVersions", Answer::EmptyList),
        ],
        of_object: &[
            ("isColorNoiseReductionSupported", Answer::Whole(1)),
            ("isContrastSupported", Answer::Whole(1)),
            ("isDespeckleSupported", Answer::Whole(0)),
            ("isDetailSupported", Answer::Whole(1)),
            ("isHighlightRecoverySupported", Answer::Whole(0)),
            ("isLensCorrectionSupported", Answer::Whole(0)),
            ("isLocalToneMapSupported", Answer::Whole(0)),
            ("isLuminanceNoiseReductionSupported", Answer::Whole(1)),
            ("isMoireReductionSupported", Answer::Whole(0)),
            ("isSharpnessSupported", Answer::Whole(1)),
            (
                "downloadResourcesWithTimeout:completionHandler:",
                Answer::Tell(1, &[crate::apple::shared::described::Told::Whole(0)]),
            ),
            (
                "downloadAllResourcesWithTimeout:completionHandler:",
                Answer::Tell(1, &[crate::apple::shared::described::Told::Whole(0)]),
            ),
        ],
    },
    Described {
        name: "CIPlugIn",
        of_class: &[
            ("loadAllPlugIns", Answer::Nothing),
            ("loadNonExecutablePlugIns", Answer::Nothing),
            ("loadPlugIn:allowNonExecutable:", Answer::Nothing),
            ("loadPlugIn:allowExecutableCode:", Answer::Nothing),
            ("loadNonExecutablePlugIn:", Answer::Nothing),
        ],
        ..BARE
    },
];

/// Registers `CIRAWFilter`, `CIFilterGenerator`, `CIPlugIn`, and additional methods on `CIImage`,
/// `CIFilter`, and `NSUserActivity`.
pub(super) fn register() {
    describe(EXTRA_CLASSES);
    let raw = runtime::class_named("CIRAWFilter");
    class_methods(
        raw,
        &[
            ("filterWithImageURL:", raw_with_url as usize),
            ("filterWithImageData:identifierHint:", raw_with_data as usize),
            ("filterWithCVPixelBuffer:properties:", raw_with_buffer as usize),
            ("supportedDecoderVersions", raw_decoder_versions as usize),
        ],
    );
    methods(
        raw,
        &[
            ("nativeSize", raw_native_size as usize),
            ("outputImage", raw_output_image as usize),
            ("setDraftModeEnabled:", raw_set_draft as usize),
            ("setGamutMappingEnabled:", raw_set_gamut as usize),
            ("setLensCorrectionEnabled:", raw_set_lens as usize),
            ("setHighlightRecoveryEnabled:", raw_set_highlight as usize),
        ],
    );

    super::filter_generator::register_filter_generator();
    register_image_extensions();
    register_filter_extensions();

    let activity = runtime::class_named("NSUserActivity");
    if activity != 0 {
        methods(
            activity,
            &[("detectedBarcodeDescriptor", activity_barcode_descriptor as usize)],
        );
    }
}

/// Looks up a user-registered `CIFilterConstructor` by filter name.
pub(super) fn custom_filter_named(name: &str) -> Option<Id> {
    let constructor = CUSTOM_CONSTRUCTORS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()?
        .get(name)
        .copied()?;
    let key = counted::autorelease(string::make(name));
    let built = runtime::send(constructor, "filterWithName:", &[key]);
    (built != 0).then_some(built)
}

fn raw_from_image(class: Class, source_image: Id) -> Id {
    if source_image == 0 {
        return 0;
    }
    let filter = counted::autorelease(runtime::alloc_instance(class));
    property_set_object(filter, "previewImage", source_image);
    property_set_object(filter, "rawSource", source_image);
    filter
}

extern "C" fn raw_with_url(class: Class, _: Sel, url: Id) -> Id {
    let image = runtime::send(runtime::class_named("CIImage"), "imageWithContentsOfURL:", &[url]);
    raw_from_image(class, image)
}

extern "C" fn raw_with_data(class: Class, _: Sel, bytes: Id, _hint: Id) -> Id {
    let image = runtime::send(runtime::class_named("CIImage"), "imageWithData:", &[bytes]);
    raw_from_image(class, image)
}

extern "C" fn raw_with_buffer(class: Class, _: Sel, buffer: Id, properties: Id) -> Id {
    let image = runtime::send(runtime::class_named("CIImage"), "imageWithCVPixelBuffer:", &[buffer]);
    let filter = raw_from_image(class, image);
    if filter != 0 && properties != 0 {
        property_set_object(filter, "properties", properties);
    }
    filter
}

extern "C" fn raw_decoder_versions(_: Class, _: Sel) -> Id {
    let items = [string::make(RAW_VERSION_8), string::make(RAW_VERSION_NONE)];
    counted::autorelease(collections::array_from(&items))
}

extern "C" fn raw_native_size(this: Id, _: Sel) -> Size {
    let source = property_get(this, "rawSource").unwrap_or(0) as Id;
    recipe_of(source).map_or_else(Size::default, |recipe| recipe.extent().size)
}

extern "C" fn raw_output_image(this: Id, _: Sel) -> Id {
    let source = property_get(this, "rawSource").unwrap_or(0) as Id;
    let Some(mut recipe) = recipe_of(source) else { return 0 };
    let exposure = property_get(this, "exposure").map_or(0.0, f64::from_bits) as f32;
    if exposure.abs() > 1.0e-5 {
        recipe = Arc::new(Recipe::Adjusted(recipe, Kernel::Exposure(exposure)));
    }
    let scale = property_get(this, "scaleFactor").map_or(1.0, f64::from_bits);
    if (scale - 1.0).abs() > 1.0e-4 && scale > 0.01 {
        let transform = Transform {
            a: scale,
            b: 0.0,
            c: 0.0,
            d: scale,
            tx: 0.0,
            ty: 0.0,
        };
        recipe = Arc::new(Recipe::Transformed(recipe, transform));
    }
    new_image(recipe)
}

extern "C" fn raw_set_draft(this: Id, _: Sel, flag: u8) {
    crate::apple::shared::properties::property_set(this, "isDraftModeEnabled", u64::from(flag != 0));
}

extern "C" fn raw_set_gamut(this: Id, _: Sel, flag: u8) {
    crate::apple::shared::properties::property_set(this, "isGamutMappingEnabled", u64::from(flag != 0));
}

extern "C" fn raw_set_lens(this: Id, _: Sel, flag: u8) {
    crate::apple::shared::properties::property_set(this, "isLensCorrectionEnabled", u64::from(flag != 0));
}

extern "C" fn raw_set_highlight(this: Id, _: Sel, flag: u8) {
    crate::apple::shared::properties::property_set(this, "isHighlightRecoveryEnabled", u64::from(flag != 0));
}

fn register_image_extensions() {
    let class = runtime::class_named("CIImage");
    class_methods(
        class,
        &[
            ("blackImage", solid_black as usize),
            ("whiteImage", solid_white as usize),
            ("grayImage", solid_gray as usize),
            ("redImage", solid_red as usize),
            ("greenImage", solid_green as usize),
            ("blueImage", solid_blue as usize),
            ("cyanImage", solid_cyan as usize),
            ("magentaImage", solid_magenta as usize),
            ("yellowImage", solid_yellow as usize),
            ("clearImage", solid_clear as usize),
            (
                "imageWithBitmapData:bytesPerRow:size:format:colorSpace:",
                image_with_bitmap as usize,
            ),
            ("imageWithIOSurface:", image_with_surface as usize),
            ("imageWithIOSurface:options:", image_with_surface_options as usize),
            ("imageWithMTLTexture:options:", image_nil as usize),
            ("imageWithCGImageSource:index:options:", image_nil as usize),
            ("imageWithCGLayer:", image_nil as usize),
            ("imageWithCGLayer:options:", image_nil as usize),
            ("imageWithTexture:size:flipped:colorSpace:", image_nil as usize),
            ("imageWithTexture:size:flipped:options:", image_nil as usize),
            (
                "imageWithImageProvider:size:width:format:colorSpace:options:",
                image_nil as usize,
            ),
            ("imageWithDepthData:", image_nil as usize),
            ("imageWithDepthData:options:", image_nil as usize),
            ("imageWithPortaitEffectsMatte:", image_nil as usize),
            ("imageWithPortaitEffectsMatte:options:", image_nil as usize),
            ("imageWithSemanticSegmentationMatte:", image_nil as usize),
            ("imageWithSemanticSegmentationMatte:options:", image_nil as usize),
        ],
    );
    methods(
        class,
        &[
            (
                "initWithBitmapData:bytesPerRow:size:format:colorSpace:",
                image_init_bitmap as usize,
            ),
            ("initWithIOSurface:", image_init_surface as usize),
            ("initWithIOSurface:options:", image_init_surface_options as usize),
            (
                "initWithIOSurface:plane:format:options:",
                image_init_surface_plane as usize,
            ),
            ("initWithMTLTexture:options:", image_init_nil as usize),
            ("initWithCGImageSource:index:options:", image_init_nil as usize),
            ("initWithCGLayer:", image_init_nil as usize),
            ("initWithCGLayer:options:", image_init_nil as usize),
            ("initWithTexture:size:flipped:colorSpace:", image_init_nil as usize),
            ("initWithTexture:size:flipped:options:", image_init_nil as usize),
            (
                "initWithImageProvider:size:width:format:colorSpace:options:",
                image_init_nil as usize,
            ),
            ("initWithDepthData:", image_init_nil as usize),
            ("initWithDepthData:options:", image_init_nil as usize),
            ("initWithPortaitEffectsMatte:", image_init_nil as usize),
            ("initWithPortaitEffectsMatte:options:", image_init_nil as usize),
            ("initWithSemanticSegmentationMatte:", image_init_nil as usize),
            ("initWithSemanticSegmentationMatte:options:", image_init_nil as usize),
            ("imageByApplyingCGOrientation:", image_by_cg_orientation as usize),
            (
                "imageTransformForCGOrientation:",
                image_transform_cg_orientation as usize,
            ),
            (
                "imageByApplyingTransform:highQualityDownsample:",
                image_by_transform_hq as usize,
            ),
            ("imageByPremultiplyingAlpha", image_self as usize),
            ("imageByUnpremultiplyingAlpha", image_self as usize),
            ("imageBySettingAlphaOneInExtent:", image_self as usize),
            ("imageBySettingProperties:", image_self as usize),
            ("imageBySamplingLinear", image_self as usize),
            ("imageBySamplingNearest", image_self as usize),
            ("imageByInsertingIntermediate", image_self as usize),
            ("imageByInsertingIntermediate:", image_self as usize),
            ("imageByInsertingTiledIntermediate", image_self as usize),
            ("imageByColorMatchingColorSpaceToWorkingSpace:", image_self as usize),
            ("imageByColorMatchingWorkingSpaceToColorSpace:", image_self as usize),
            ("imageByConvertingLabToWorkingSpace", image_self as usize),
            ("imageByConvertingWorkingSpaceToLab", image_self as usize),
            ("imageBySettingContentHeadroom:", image_self as usize),
            ("imageBySettingContentAverageLightLevel:", image_self as usize),
            ("imageByApplyingGainMap:", image_self as usize),
            ("imageByApplyingGainMap:headroom:", image_self as usize),
            ("autoAdjustmentFilters", image_empty_list as usize),
            ("autoAdjustmentFiltersWithOptions:", image_empty_list as usize),
            ("definition", image_definition as usize),
            ("isOpaque", image_false as usize),
            ("url", image_nil as usize),
            ("IOSurface", image_surface as usize),
            ("metalTexture", image_nil as usize),
            ("depthData", image_nil as usize),
            ("portraitEffectsMatte", image_nil as usize),
            ("semanticSegmentationMatte", image_nil as usize),
            ("contentHeadroom", image_one_float as usize),
            ("contentAverageLightLevel", image_zero_float as usize),
            ("regionOfInterestForImage:inRect:", image_roi_for_image as usize),
        ],
    );
}
