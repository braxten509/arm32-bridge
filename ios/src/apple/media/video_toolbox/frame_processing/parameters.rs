//! `VTFrameProcessorFrame`, `VTFrameProcessorOpticalFlow`, and per-step parameter classes.
//!
//! Used by `super::processor`. Uses `crate::apple::media::core_video` and
//! `crate::apple::shared::{held, counted, object}`.
//!
//! Main parts, in order: the frame, the flow, `Parameters`, their initializers, `register`.

use crate::apple::media::core_video::{buffer_of, released, retained, CmTime};
use crate::apple::shared::counted;
use crate::apple::shared::held::Kind;
use crate::apple::shared::object::methods;
use crate::apple_objects::runtime::{Id, Sel};

pub(super) struct Frame {
    pub(super) buffer: Id,
    pub(super) time: CmTime,
}

impl Drop for Frame {
    fn drop(&mut self) {
        released(self.buffer);
    }
}

pub(super) struct Flow {
    pub(super) forward: Id,
    pub(super) backward: Id,
}

impl Drop for Flow {
    fn drop(&mut self) {
        released(self.forward);
        released(self.backward);
    }
}

pub(super) static FRAMES: Kind<Frame> = Kind::new("VTFrameProcessorFrame");
pub(super) static FLOWS: Kind<Flow> = Kind::new("VTFrameProcessorOpticalFlow");

/// Which processing a parameter object asks for.
#[derive(Clone, Copy, Default, PartialEq)]
pub(super) enum Effect {
    #[default]
    Convert,
    OpticalFlow,
    MotionBlur,
    SuperResolve,
    Denoise,
    Interpolate,
    Enlarge,
}

/// Everything any parameter object holds; each class fills the part it has. Every object is held.
#[derive(Default)]
pub(super) struct Parameters {
    pub(super) effect: Effect,
    pub(super) source: Id,
    pub(super) next: Id,
    pub(super) previous: Id,
    pub(super) previous_output: Id,
    pub(super) flow: Id,
    pub(super) previous_flow: Id,
    pub(super) destination_flow: Id,
    pub(super) destination: Id,
    pub(super) destinations: Id,
    pub(super) next_frames: Id,
    pub(super) previous_frames: Id,
    pub(super) phases: Id,
    pub(super) strength: isize,
    pub(super) filter_strength: f32,
    pub(super) discontinuity: bool,
    pub(super) submission_mode: isize,
}

impl Parameters {
    fn of(effect: Effect) -> Parameters {
        Parameters {
            effect,
            ..Parameters::default()
        }
    }
}

impl Drop for Parameters {
    fn drop(&mut self) {
        for held in [
            self.source,
            self.next,
            self.previous,
            self.previous_output,
            self.flow,
            self.previous_flow,
            self.destination_flow,
            self.destination,
            self.destinations,
            self.next_frames,
            self.previous_frames,
            self.phases,
        ] {
            counted::release(held);
        }
    }
}

static CONVERSIONS: Kind<Parameters> = Kind::new("VTFrameRateConversionParameters");
static OPTICAL_FLOWS: Kind<Parameters> = Kind::new("VTOpticalFlowParameters");
static BLURS: Kind<Parameters> = Kind::new("VTMotionBlurParameters");
static SUPER_RESOLUTIONS: Kind<Parameters> = Kind::new("VTSuperResolutionScalerParameters");
static DENOISINGS: Kind<Parameters> = Kind::new("VTTemporalNoiseFilterParameters");
static INTERPOLATIONS: Kind<Parameters> = Kind::new("VTLowLatencyFrameInterpolationParameters");
static ENLARGINGS: Kind<Parameters> = Kind::new("VTLowLatencySuperResolutionScalerParameters");

const KINDS: [&Kind<Parameters>; 7] = [
    &CONVERSIONS,
    &OPTICAL_FLOWS,
    &BLURS,
    &SUPER_RESOLUTIONS,
    &DENOISINGS,
    &INTERPOLATIONS,
    &ENLARGINGS,
];

pub(super) fn parameters(object: Id) -> Option<&'static Parameters> {
    KINDS.iter().find_map(|kind| kind.value(object))
}

extern "C" fn init_frame(this: Id, _: Sel, buffer: Id, time: CmTime) -> Id {
    if buffer_of(buffer).is_none() {
        return 0;
    }
    retained(buffer);
    FRAMES.adopt(this, Frame { buffer, time })
}

extern "C" fn frame_buffer(this: Id, _: Sel) -> Id {
    FRAMES.value(this).map_or(0, |frame| frame.buffer)
}

extern "C" fn frame_time(this: Id, _: Sel) -> CmTime {
    FRAMES.value(this).map_or(CmTime::INVALID, |frame| frame.time)
}

extern "C" fn init_flow(this: Id, _: Sel, forward: Id, backward: Id) -> Id {
    if buffer_of(forward).is_none() || buffer_of(backward).is_none() {
        return 0;
    }
    retained(forward);
    retained(backward);
    FLOWS.adopt(this, Flow { forward, backward })
}

extern "C" fn forward_flow(this: Id, _: Sel) -> Id {
    FLOWS.value(this).map_or(0, |flow| flow.forward)
}

extern "C" fn backward_flow(this: Id, _: Sel) -> Id {
    FLOWS.value(this).map_or(0, |flow| flow.backward)
}

extern "C" fn init_conversion(
    this: Id,
    _: Sel,
    source: Id,
    next: Id,
    flow: Id,
    phases: Id,
    submission_mode: isize,
    destinations: Id,
) -> Id {
    if source == 0 || next == 0 {
        return 0;
    }
    let mut made = Parameters::of(Effect::Convert);
    made.source = counted::retain(source);
    made.next = counted::retain(next);
    made.flow = counted::retain(flow);
    made.phases = counted::retain(phases);
    made.submission_mode = submission_mode;
    made.destinations = counted::retain(destinations);
    CONVERSIONS.adopt(this, made)
}

extern "C" fn init_optical_flow(this: Id, _: Sel, source: Id, next: Id, submission_mode: isize, destination: Id) -> Id {
    if source == 0 || next == 0 || destination == 0 {
        return 0;
    }
    let mut made = Parameters::of(Effect::OpticalFlow);
    made.source = counted::retain(source);
    made.next = counted::retain(next);
    made.submission_mode = submission_mode;
    made.destination_flow = counted::retain(destination);
    OPTICAL_FLOWS.adopt(this, made)
}

extern "C" fn init_blur(
    this: Id,
    _: Sel,
    source: Id,
    next: Id,
    previous: Id,
    next_flow: Id,
    previous_flow: Id,
    strength: isize,
    submission_mode: isize,
    destination: Id,
) -> Id {
    if source == 0 || destination == 0 || (next == 0 && previous == 0) {
        return 0;
    }
    let mut made = Parameters::of(Effect::MotionBlur);
    made.source = counted::retain(source);
    made.next = counted::retain(next);
    made.previous = counted::retain(previous);
    made.flow = counted::retain(next_flow);
    made.previous_flow = counted::retain(previous_flow);
    made.strength = strength;
    made.submission_mode = submission_mode;
    made.destination = counted::retain(destination);
    BLURS.adopt(this, made)
}

extern "C" fn init_super_resolution(
    this: Id,
    _: Sel,
    source: Id,
    previous: Id,
    previous_output: Id,
    flow: Id,
    submission_mode: isize,
    destination: Id,
) -> Id {
    if source == 0 || destination == 0 {
        return 0;
    }
    let mut made = Parameters::of(Effect::SuperResolve);
    made.source = counted::retain(source);
    made.previous = counted::retain(previous);
    made.previous_output = counted::retain(previous_output);
    made.flow = counted::retain(flow);
    made.submission_mode = submission_mode;
    made.destination = counted::retain(destination);
    SUPER_RESOLUTIONS.adopt(this, made)
}

extern "C" fn init_denoising(
    this: Id,
    _: Sel,
    source: Id,
    next_frames: Id,
    previous_frames: Id,
    destination: Id,
    filter_strength: f32,
    discontinuity: u8,
) -> Id {
    if source == 0 || destination == 0 {
        return 0;
    }
    let mut made = Parameters::of(Effect::Denoise);
    made.source = counted::retain(source);
    made.next_frames = counted::retain(next_frames);
    made.previous_frames = counted::retain(previous_frames);
    made.destination = counted::retain(destination);
    made.filter_strength = filter_strength;
    made.discontinuity = discontinuity != 0;
    DENOISINGS.adopt(this, made)
}

extern "C" fn init_interpolation(this: Id, _: Sel, source: Id, previous: Id, phases: Id, destinations: Id) -> Id {
    if source == 0 || previous == 0 {
        return 0;
    }
    let mut made = Parameters::of(Effect::Interpolate);
    made.source = counted::retain(source);
    made.previous = counted::retain(previous);
    made.phases = counted::retain(phases);
    made.destinations = counted::retain(destinations);
    INTERPOLATIONS.adopt(this, made)
}

extern "C" fn init_enlarging(this: Id, _: Sel, source: Id, destination: Id) -> Id {
    if source == 0 || destination == 0 {
        return 0;
    }
    let mut made = Parameters::of(Effect::Enlarge);
    made.source = counted::retain(source);
    made.destination = counted::retain(destination);
    ENLARGINGS.adopt(this, made)
}

/// One getter per thing a parameter object holds.
macro_rules! getters {
    ($($function:ident: $field:ident -> $kind:ty),* $(,)?) => {
        $(extern "C" fn $function(this: Id, _: Sel) -> $kind {
            parameters(this).map_or_else(Default::default, |held| held.$field)
        })*
    };
}

getters! {
    source_frame: source -> Id,
    next_frame: next -> Id,
    previous_frame: previous -> Id,
    previous_output_frame: previous_output -> Id,
    optical_flow: flow -> Id,
    previous_optical_flow: previous_flow -> Id,
    destination_optical_flow: destination_flow -> Id,
    destination_frame: destination -> Id,
    destination_frames: destinations -> Id,
    next_frames: next_frames -> Id,
    previous_frames: previous_frames -> Id,
    interpolation_phase: phases -> Id,
    motion_blur_strength: strength -> isize,
    submission_mode: submission_mode -> isize,
    filter_strength: filter_strength -> f32,
}

extern "C" fn has_discontinuity(this: Id, _: Sel) -> u8 {
    u8::from(parameters(this).is_some_and(|held| held.discontinuity))
}

/// Makes the frame, flow and parameter classes.
pub(super) fn register() {
    FRAMES.define();
    FLOWS.define();
    for kind in KINDS {
        kind.define();
    }
    methods(
        FRAMES.class(),
        &[
            ("initWithBuffer:presentationTimeStamp:", init_frame as usize),
            ("buffer", frame_buffer as usize),
            ("presentationTimeStamp", frame_time as usize),
        ],
    );
    methods(
        FLOWS.class(),
        &[
            ("initWithForwardFlow:backwardFlow:", init_flow as usize),
            ("forwardFlow", forward_flow as usize),
            ("backwardFlow", backward_flow as usize),
        ],
    );
    let source = ("sourceFrame", source_frame as usize);
    let mode = ("submissionMode", submission_mode as usize);
    let destination = ("destinationFrame", destination_frame as usize);
    methods(
        CONVERSIONS.class(),
        &[
            (
                "initWithSourceFrame:nextFrame:opticalFlow:interpolationPhase:submissionMode:destinationFrames:",
                init_conversion as usize,
            ),
            source,
            mode,
            ("nextFrame", next_frame as usize),
            ("opticalFlow", optical_flow as usize),
            ("interpolationPhase", interpolation_phase as usize),
            ("destinationFrames", destination_frames as usize),
        ],
    );
    methods(
        OPTICAL_FLOWS.class(),
        &[
            (
                "initWithSourceFrame:nextFrame:submissionMode:destinationOpticalFlow:",
                init_optical_flow as usize,
            ),
            source,
            mode,
            ("nextFrame", next_frame as usize),
            ("destinationOpticalFlow", destination_optical_flow as usize),
        ],
    );
    methods(
        BLURS.class(),
        &[
            (
                "initWithSourceFrame:nextFrame:previousFrame:nextOpticalFlow:previousOpticalFlow:\
                 motionBlurStrength:submissionMode:destinationFrame:",
                init_blur as usize,
            ),
            source,
            mode,
            destination,
            ("nextFrame", next_frame as usize),
            ("previousFrame", previous_frame as usize),
            ("nextOpticalFlow", optical_flow as usize),
            ("previousOpticalFlow", previous_optical_flow as usize),
            ("motionBlurStrength", motion_blur_strength as usize),
        ],
    );
    methods(
        SUPER_RESOLUTIONS.class(),
        &[
            (
                "initWithSourceFrame:previousFrame:previousOutputFrame:opticalFlow:submissionMode:destinationFrame:",
                init_super_resolution as usize,
            ),
            source,
            mode,
            destination,
            ("previousFrame", previous_frame as usize),
            ("previousOutputFrame", previous_output_frame as usize),
            ("opticalFlow", optical_flow as usize),
        ],
    );
    methods(
        DENOISINGS.class(),
        &[
            (
                "initWithSourceFrame:nextFrames:previousFrames:destinationFrame:filterStrength:hasDiscontinuity:",
                init_denoising as usize,
            ),
            source,
            destination,
            ("nextFrames", next_frames as usize),
            ("previousFrames", previous_frames as usize),
            ("filterStrength", filter_strength as usize),
            ("hasDiscontinuity", has_discontinuity as usize),
        ],
    );
    methods(
        INTERPOLATIONS.class(),
        &[
            (
                "initWithSourceFrame:previousFrame:interpolationPhase:destinationFrames:",
                init_interpolation as usize,
            ),
            source,
            ("previousFrame", previous_frame as usize),
            ("interpolationPhase", interpolation_phase as usize),
            ("destinationFrames", destination_frames as usize),
        ],
    );
    methods(
        ENLARGINGS.class(),
        &[
            ("initWithSourceFrame:destinationFrame:", init_enlarging as usize),
            source,
            destination,
        ],
    );
}
