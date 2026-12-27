//! The frame processor's configuration classes: what each kind of processing takes and gives.
//!
//! Used by `super::processor`. Uses `super::parameters`, `crate::apple::core_data` and
//! `crate::apple::shared::{held, object}`.
//!
//! Main parts, in order: `Configuration`, its initializers, what an instance answers, what the
//! classes answer, `register`.

use super::parameters::Effect;
use crate::apple::core_data::{collections, string};
use crate::apple::media::core_video::{FORMAT_BGRA, FORMAT_YUV420_FULL_RANGE, FORMAT_YUV420_VIDEO_RANGE};
use crate::apple::shared::held::Kind;
use crate::apple::shared::object::{class_methods, methods};
use crate::apple_objects::runtime::{Id, Sel};

/// The work is all done on the processor's cores, so large pictures would take far too long.
const LARGEST: Dimensions = Dimensions {
    width: 4096,
    height: 2304,
};
const SMALLEST: Dimensions = Dimensions { width: 16, height: 16 };
const SCALE_FACTORS: [i64; 2] = [2, 4];
const LOW_LATENCY_SCALE_FACTOR: f32 = 2.0;
const PIXEL_FORMATS: [u32; 3] = [FORMAT_YUV420_VIDEO_RANGE, FORMAT_YUV420_FULL_RANGE, FORMAT_BGRA];
const MODEL_READY: isize = 2;

/// `CMVideoDimensions`.
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub(super) struct Dimensions {
    width: i32,
    height: i32,
}

#[derive(Default)]
pub(super) struct Configuration {
    effects: &'static [Effect],
    width: isize,
    height: isize,
    scale_factor: f32,
    frames_between: isize,
    precomputed_flow: bool,
    quality: isize,
    revision: isize,
    input_type: isize,
    source_format: u32,
}

impl Configuration {
    pub(super) fn accepts(&self, effect: Effect) -> bool {
        self.effects.contains(&effect)
    }

    /// The side of the blocks motion is followed in; finer at higher quality.
    pub(super) fn block_size(&self) -> usize {
        if self.quality >= 2 {
            8
        } else {
            16
        }
    }
}

static CONVERSION: Kind<Configuration> = Kind::new("VTFrameRateConversionConfiguration");
static OPTICAL_FLOW: Kind<Configuration> = Kind::new("VTOpticalFlowConfiguration");
static BLUR: Kind<Configuration> = Kind::new("VTMotionBlurConfiguration");
static SUPER_RESOLUTION: Kind<Configuration> = Kind::new("VTSuperResolutionScalerConfiguration");
static DENOISING: Kind<Configuration> = Kind::new("VTTemporalNoiseFilterConfiguration");
static INTERPOLATION: Kind<Configuration> = Kind::new("VTLowLatencyFrameInterpolationConfiguration");
static ENLARGING: Kind<Configuration> = Kind::new("VTLowLatencySuperResolutionScalerConfiguration");

const KINDS: [&Kind<Configuration>; 7] = [
    &CONVERSION,
    &OPTICAL_FLOW,
    &BLUR,
    &SUPER_RESOLUTION,
    &DENOISING,
    &INTERPOLATION,
    &ENLARGING,
];

pub(super) fn configuration(object: Id) -> Option<&'static Configuration> {
    KINDS.iter().find_map(|kind| kind.value(object))
}

fn fits(width: isize, height: isize) -> bool {
    let within = |side: isize, least: i32, most: i32| side >= least as isize && side <= most as isize;
    within(width, SMALLEST.width, LARGEST.width) && within(height, SMALLEST.height, LARGEST.width)
}

fn sized(effects: &'static [Effect], width: isize, height: isize) -> Option<Configuration> {
    fits(width, height).then(|| Configuration {
        effects,
        width,
        height,
        scale_factor: 1.0,
        ..Configuration::default()
    })
}

extern "C" fn init_motion(
    this: Id,
    _: Sel,
    width: isize,
    height: isize,
    precomputed_flow: u8,
    quality: isize,
    revision: isize,
) -> Id {
    let (kind, effects): (&Kind<Configuration>, &'static [Effect]) =
        if crate::apple_objects::runtime::is_kind_of(this, BLUR.class()) {
            (&BLUR, &[Effect::MotionBlur])
        } else {
            (&CONVERSION, &[Effect::Convert])
        };
    sized(effects, width, height).map_or(0, |mut made| {
        made.precomputed_flow = precomputed_flow != 0;
        made.quality = quality;
        made.revision = revision;
        kind.adopt(this, made)
    })
}

extern "C" fn init_optical_flow(this: Id, _: Sel, width: isize, height: isize, quality: isize, revision: isize) -> Id {
    sized(&[Effect::OpticalFlow], width, height).map_or(0, |mut made| {
        made.quality = quality;
        made.revision = revision;
        OPTICAL_FLOW.adopt(this, made)
    })
}

extern "C" fn init_super_resolution(
    this: Id,
    _: Sel,
    width: isize,
    height: isize,
    scale_factor: isize,
    input_type: isize,
    precomputed_flow: u8,
    quality: isize,
    revision: isize,
) -> Id {
    if !SCALE_FACTORS.contains(&(scale_factor as i64)) {
        return 0;
    }
    sized(&[Effect::SuperResolve], width, height).map_or(0, |mut made| {
        made.scale_factor = scale_factor as f32;
        made.input_type = input_type;
        made.precomputed_flow = precomputed_flow != 0;
        made.quality = quality;
        made.revision = revision;
        SUPER_RESOLUTION.adopt(this, made)
    })
}

extern "C" fn init_denoising(this: Id, _: Sel, width: isize, height: isize, source_format: u32) -> Id {
    if !PIXEL_FORMATS.contains(&source_format) {
        return 0;
    }
    sized(&[Effect::Denoise], width, height).map_or(0, |mut made| {
        made.source_format = source_format;
        DENOISING.adopt(this, made)
    })
}

/// Frame interpolation, with a number of frames to add between two.
extern "C" fn init_interpolation(this: Id, _: Sel, width: isize, height: isize, frames: isize) -> Id {
    if frames < 1 {
        return 0;
    }
    sized(&[Effect::Interpolate], width, height).map_or(0, |mut made| {
        made.frames_between = frames;
        INTERPOLATION.adopt(this, made)
    })
}

/// Frame interpolation that also enlarges, which makes one frame in between.
extern "C" fn init_scaled_interpolation(this: Id, _: Sel, width: isize, height: isize, factor: isize) -> Id {
    if factor != LOW_LATENCY_SCALE_FACTOR as isize {
        return 0;
    }
    sized(&[Effect::Interpolate], width, height).map_or(0, |mut made| {
        made.frames_between = 1;
        made.scale_factor = factor as f32;
        INTERPOLATION.adopt(this, made)
    })
}

extern "C" fn init_enlarging(this: Id, _: Sel, width: isize, height: isize, factor: f32) -> Id {
    if factor != LOW_LATENCY_SCALE_FACTOR {
        return 0;
    }
    sized(&[Effect::Enlarge], width, height).map_or(0, |mut made| {
        made.scale_factor = factor;
        ENLARGING.adopt(this, made)
    })
}

macro_rules! getters {
    ($($function:ident: $field:ident -> $kind:ty),* $(,)?) => {
        $(extern "C" fn $function(this: Id, _: Sel) -> $kind {
            configuration(this).map_or_else(Default::default, |held| held.$field)
        })*
    };
}

getters! {
    frame_width: width -> isize,
    frame_height: height -> isize,
    scale_factor: scale_factor -> f32,
    interpolated_frames: frames_between -> isize,
    quality: quality -> isize,
    revision: revision -> isize,
    input_type: input_type -> isize,
    source_format: source_format -> u32,
}

extern "C" fn spatial_scale_factor(this: Id, _: Sel) -> isize {
    configuration(this).map_or(1, |held| held.scale_factor as isize)
}

/// The super resolution scaler's factor is a whole number.
extern "C" fn whole_scale_factor(this: Id, _: Sel) -> isize {
    spatial_scale_factor(this, 0)
}

extern "C" fn uses_precomputed_flow(this: Id, _: Sel) -> u8 {
    u8::from(configuration(this).is_some_and(|held| held.precomputed_flow))
}

fn numbers(values: impl IntoIterator<Item = i64>) -> Id {
    let made: Vec<Id> = values.into_iter().map(collections::number_int).collect();
    crate::apple::shared::counted::autorelease(collections::array_from(&made))
}

extern "C" fn pixel_formats(_this: Id, _: Sel) -> Id {
    numbers(PIXEL_FORMATS.map(i64::from))
}

fn attributes(width: isize, height: isize) -> Id {
    let entry = |name: &str, value: Id| (string::hand_out(name), value);
    let formats: Vec<Id> = PIXEL_FORMATS
        .map(|format| collections::number_int(i64::from(format)))
        .to_vec();
    crate::apple::shared::counted::autorelease(collections::dictionary_from(&[
        entry("Width", collections::number_int(width as i64)),
        entry("Height", collections::number_int(height as i64)),
        entry("PixelFormatType", collections::array_autoreleased(&formats)),
    ]))
}

extern "C" fn source_attributes(this: Id, _: Sel) -> Id {
    configuration(this).map_or(0, |held| attributes(held.width, held.height))
}

extern "C" fn destination_attributes(this: Id, _: Sel) -> Id {
    configuration(this).map_or(0, |held| {
        let factor = held.scale_factor.max(1.0);
        attributes(
            (held.width as f32 * factor) as isize,
            (held.height as f32 * factor) as isize,
        )
    })
}

/// Frames the caller has to give after the current one.
extern "C" fn next_frame_count(this: Id, _: Sel) -> isize {
    configuration(this).map_or(0, |held| {
        let wants_next = [
            Effect::Convert,
            Effect::OpticalFlow,
            Effect::MotionBlur,
            Effect::Denoise,
        ];
        isize::from(wants_next.iter().any(|&effect| held.accepts(effect)))
    })
}

extern "C" fn previous_frame_count(this: Id, _: Sel) -> isize {
    configuration(this).map_or(0, |held| {
        let wants_previous = [
            Effect::MotionBlur,
            Effect::Denoise,
            Effect::Interpolate,
            Effect::SuperResolve,
        ];
        isize::from(wants_previous.iter().any(|&effect| held.accepts(effect)))
    })
}

/// The scaler needs no download, so its model always counts as present.
extern "C" fn model_status(_this: Id, _: Sel) -> isize {
    MODEL_READY
}

extern "C" fn model_progress(_this: Id, _: Sel) -> f32 {
    1.0
}

extern "C" fn download_model(_this: Id, _: Sel, handler: usize) {
    if handler != 0 {
        unsafe { super::processor::answer(handler, 0) };
    }
}

extern "C" fn supported(_class: Id, _: Sel) -> u8 {
    1
}

extern "C" fn maximum_dimensions(_class: Id, _: Sel) -> Dimensions {
    LARGEST
}

extern "C" fn minimum_dimensions(_class: Id, _: Sel) -> Dimensions {
    SMALLEST
}

extern "C" fn supported_revisions(_class: Id, _: Sel) -> Id {
    let set = crate::apple_objects::runtime::send(
        crate::apple_objects::runtime::class_named("NSIndexSet"),
        "indexSetWithIndex:",
        &[1],
    );
    set as Id
}

extern "C" fn default_revision(_class: Id, _: Sel) -> isize {
    1
}

extern "C" fn whole_scale_factors(_class: Id, _: Sel) -> Id {
    numbers(SCALE_FACTORS)
}

extern "C" fn low_latency_scale_factors(_class: Id, _: Sel) -> Id {
    let made = [collections::number_float(f64::from(LOW_LATENCY_SCALE_FACTOR))];
    crate::apple::shared::counted::autorelease(collections::array_from(&made))
}

extern "C" fn scale_factors_for_size(class: Id, selector: Sel, width: isize, height: isize) -> Id {
    if fits(width, height) {
        low_latency_scale_factors(class, selector)
    } else {
        numbers([])
    }
}

fn largest_side(factor: f32) -> isize {
    if factor == LOW_LATENCY_SCALE_FACTOR {
        LARGEST.width as isize
    } else {
        0
    }
}

extern "C" fn largest_dimension_whole(_class: Id, _: Sel, factor: isize) -> isize {
    largest_side(factor as f32)
}

extern "C" fn largest_count_whole(_class: Id, _: Sel, factor: isize) -> isize {
    largest_side(factor as f32) * LARGEST.height as isize
}

extern "C" fn largest_dimension(_class: Id, _: Sel, factor: f32) -> isize {
    largest_side(factor)
}

extern "C" fn largest_count(_class: Id, _: Sel, factor: f32) -> isize {
    largest_side(factor) * LARGEST.height as isize
}

/// Makes the configuration classes.
pub(super) fn register() {
    for kind in KINDS {
        kind.define();
        let class = kind.class();
        methods(
            class,
            &[
                ("frameWidth", frame_width as usize),
                ("frameHeight", frame_height as usize),
                ("frameSupportedPixelFormats", pixel_formats as usize),
                ("sourcePixelBufferAttributes", source_attributes as usize),
                ("destinationPixelBufferAttributes", destination_attributes as usize),
                ("nextFrameCount", next_frame_count as usize),
                ("previousFrameCount", previous_frame_count as usize),
            ],
        );
        class_methods(
            class,
            &[
                ("isSupported", supported as usize),
                ("maximumDimensions", maximum_dimensions as usize),
                ("minimumDimensions", minimum_dimensions as usize),
                ("supportedRevisions", supported_revisions as usize),
                ("defaultRevision", default_revision as usize),
            ],
        );
    }
    register_initializers();
    register_own_facts();
}

fn register_initializers() {
    let motion = (
        "initWithFrameWidth:frameHeight:usePrecomputedFlow:qualityPrioritization:revision:",
        init_motion as usize,
    );
    methods(CONVERSION.class(), &[motion]);
    methods(BLUR.class(), &[motion]);
    methods(
        OPTICAL_FLOW.class(),
        &[(
            "initWithFrameWidth:frameHeight:qualityPrioritization:revision:",
            init_optical_flow as usize,
        )],
    );
    methods(
        SUPER_RESOLUTION.class(),
        &[(
            "initWithFrameWidth:frameHeight:scaleFactor:inputType:usePrecomputedFlow:qualityPrioritization:revision:",
            init_super_resolution as usize,
        )],
    );
    methods(
        DENOISING.class(),
        &[(
            "initWithFrameWidth:frameHeight:sourcePixelFormat:",
            init_denoising as usize,
        )],
    );
    methods(
        INTERPOLATION.class(),
        &[
            (
                "initWithFrameWidth:frameHeight:numberOfInterpolatedFrames:",
                init_interpolation as usize,
            ),
            (
                "initWithFrameWidth:frameHeight:spatialScaleFactor:",
                init_scaled_interpolation as usize,
            ),
        ],
    );
    methods(
        ENLARGING.class(),
        &[("initWithFrameWidth:frameHeight:scaleFactor:", init_enlarging as usize)],
    );
}

/// What only some of the classes answer.
fn register_own_facts() {
    let flow = ("usesPrecomputedFlow", uses_precomputed_flow as usize);
    let prioritized = ("qualityPrioritization", quality as usize);
    let version = ("revision", revision as usize);
    methods(CONVERSION.class(), &[flow, prioritized, version]);
    methods(BLUR.class(), &[flow, prioritized, version]);
    methods(OPTICAL_FLOW.class(), &[prioritized, version]);
    methods(
        SUPER_RESOLUTION.class(),
        &[
            flow,
            prioritized,
            version,
            ("inputType", input_type as usize),
            ("scaleFactor", whole_scale_factor as usize),
            ("configurationModelStatus", model_status as usize),
            ("configurationModelPercentageAvailable", model_progress as usize),
            (
                "downloadConfigurationModelWithCompletionHandler:",
                download_model as usize,
            ),
        ],
    );
    methods(DENOISING.class(), &[("sourcePixelFormat", source_format as usize)]);
    methods(
        INTERPOLATION.class(),
        &[
            ("numberOfInterpolatedFrames", interpolated_frames as usize),
            ("spatialScaleFactor", spatial_scale_factor as usize),
        ],
    );
    methods(ENLARGING.class(), &[("scaleFactor", scale_factor as usize)]);
    class_methods(
        DENOISING.class(),
        &[("supportedSourcePixelFormats", pixel_formats as usize)],
    );
    class_methods(
        SUPER_RESOLUTION.class(),
        &[("supportedScaleFactors", whole_scale_factors as usize)],
    );
    class_methods(
        INTERPOLATION.class(),
        &[
            (
                "maximumDimensionForSpatialScaleFactor:",
                largest_dimension_whole as usize,
            ),
            ("maximumPixelCountForSpatialScaleFactor:", largest_count_whole as usize),
        ],
    );
    class_methods(
        ENLARGING.class(),
        &[
            ("supportedScaleFactors", low_latency_scale_factors as usize),
            (
                "supportedScaleFactorsForFrameWidth:frameHeight:",
                scale_factors_for_size as usize,
            ),
            ("maximumDimensionForSpatialScaleFactor:", largest_dimension as usize),
            ("maximumPixelCountForSpatialScaleFactor:", largest_count as usize),
        ],
    );
}
