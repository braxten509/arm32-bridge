//! `AVVideoCompositionLayerInstruction` and its mutable subclass: per-track ramps.
//!
//! Used by `super::instructions`, `super::building` and, through them, the compositor.
//!
//! Uses the media clock types, Core Graphics geometry, `crate::apple::shared` and the runtime.
//!
//! Main parts, in order: ramp state, `register`, what the instructions ask about a layer,
//! ramp arithmetic, copying and the Objective-C handlers.

use std::sync::Mutex;

use crate::apple::graphics::geometry::{self, Point, Rect, Size, Transform};
use crate::apple::media::core_video::{time_from_seconds, CmTime, CmTimeRange};
use crate::apple::shared::counted;
use crate::apple::shared::held::Kind;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

const OBJECT_SIZE: usize = 16;
const DEFAULT_TIMESCALE: i32 = 600;

#[derive(Clone, Copy)]
struct OpacityRamp {
    start_value: f32,
    end_value: f32,
    range: CmTimeRange,
}

#[derive(Clone, Copy)]
struct TransformRamp {
    start_value: Transform,
    end_value: Transform,
    range: CmTimeRange,
}

#[derive(Clone, Copy)]
struct CropRamp {
    start_value: Rect,
    end_value: Rect,
    range: CmTimeRange,
}

struct LayerInstructionState {
    track_id: i32,
    opacity_ramps: Vec<OpacityRamp>,
    transform_ramps: Vec<TransformRamp>,
    crop_ramps: Vec<CropRamp>,
}

static LAYER_INSTRUCTIONS: Kind<Mutex<LayerInstructionState>> = Kind::new("AVVideoCompositionLayerInstruction");

/// Evaluated visual state for one source track at a given composition timestamp.
#[derive(Clone, Copy)]
pub(super) struct EvaluatedLayer {
    pub(super) track_id: i32,
    pub(super) opacity: f32,
    pub(super) transform: Transform,
    pub(super) crop_rectangle: Option<Rect>,
}

/// Registers both layer instruction classes.
pub(super) fn register() {
    LAYER_INSTRUCTIONS.define();
    let layer_class = LAYER_INSTRUCTIONS.class();
    methods(
        layer_class,
        &[
            ("trackID", layer_track_id as usize),
            (
                "getTransformRampForTime:startTransform:endTransform:timeRange:",
                layer_get_transform_ramp as usize,
            ),
            (
                "getOpacityRampForTime:startOpacity:endOpacity:timeRange:",
                layer_get_opacity_ramp as usize,
            ),
            (
                "getCropRectangleRampForTime:startCropRectangle:endCropRectangle:timeRange:",
                layer_get_crop_ramp as usize,
            ),
            ("copyWithZone:", layer_copy as usize),
            ("mutableCopyWithZone:", layer_mutable_copy as usize),
        ],
    );

    let mutable_layer = define_class(
        "AVMutableVideoCompositionLayerInstruction",
        "AVVideoCompositionLayerInstruction",
        OBJECT_SIZE,
    );
    class_methods(
        mutable_layer,
        &[
            ("videoCompositionLayerInstruction", mutable_layer_make as usize),
            (
                "videoCompositionLayerInstructionWithAssetTrack:",
                mutable_layer_with_track as usize,
            ),
        ],
    );
    methods(
        mutable_layer,
        &[
            ("setTrackID:", layer_set_track_id as usize),
            ("setTransform:atTime:", layer_set_transform as usize),
            (
                "setTransformRampFromStartTransform:toEndTransform:timeRange:",
                layer_set_transform_ramp as usize,
            ),
            ("setOpacity:atTime:", layer_set_opacity as usize),
            (
                "setOpacityRampFromStartOpacity:toEndOpacity:timeRange:",
                layer_set_opacity_ramp as usize,
            ),
            ("setCropRectangle:atTime:", layer_set_crop as usize),
            (
                "setCropRectangleRampFromStartCropRectangle:toEndCropRectangle:timeRange:",
                layer_set_crop_ramp as usize,
            ),
        ],
    );
}

/// Allocates a `+1` retained `AVMutableVideoCompositionLayerInstruction` for `track_id`.
pub(super) fn make_layer_instruction_for_track(track_id: i32, transform: Option<Transform>) -> Id {
    let instance = runtime::alloc_instance(runtime::class_named("AVMutableVideoCompositionLayerInstruction"));
    let mut transform_ramps = Vec::new();
    if let Some(matrix) = transform {
        transform_ramps.push(TransformRamp {
            start_value: matrix,
            end_value: matrix,
            range: CmTimeRange {
                start: CmTime::new(0, DEFAULT_TIMESCALE),
                duration: CmTime::new(0, DEFAULT_TIMESCALE),
            },
        });
    }
    LAYER_INSTRUCTIONS.adopt(
        instance,
        Mutex::new(LayerInstructionState {
            track_id,
            opacity_ramps: Vec::new(),
            transform_ramps,
            crop_ramps: Vec::new(),
        }),
    )
}

/// The track a layer shows when it draws it unchanged, so the frame can pass straight through.
pub(super) fn plain_track(layer: Id) -> Option<i32> {
    let lock = LAYER_INSTRUCTIONS.value(layer)?;
    let state = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let plain = state.opacity_ramps.is_empty() && state.transform_ramps.is_empty() && state.crop_ramps.is_empty();
    plain.then_some(state.track_id)
}

/// Whether any ramp of a layer starts and ends on different values.
pub(super) fn changes_over_time(layer: Id) -> bool {
    LAYER_INSTRUCTIONS.value(layer).is_some_and(|lock| {
        let state = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        state
            .opacity_ramps
            .iter()
            .any(|ramp| (ramp.start_value - ramp.end_value).abs() > 1e-6)
            || state.transform_ramps.iter().any(|ramp| {
                ramp.start_value.a != ramp.end_value.a
                    || ramp.start_value.b != ramp.end_value.b
                    || ramp.start_value.c != ramp.end_value.c
                    || ramp.start_value.d != ramp.end_value.d
                    || ramp.start_value.tx != ramp.end_value.tx
                    || ramp.start_value.ty != ramp.end_value.ty
            })
            || state.crop_ramps.iter().any(|ramp| {
                ramp.start_value.origin.x != ramp.end_value.origin.x
                    || ramp.start_value.origin.y != ramp.end_value.origin.y
                    || ramp.start_value.size.width != ramp.end_value.size.width
                    || ramp.start_value.size.height != ramp.end_value.size.height
            })
    })
}

/// Whether this is one of the layer instructions made here (not a program's own subclass).
pub(super) fn is_built_in(layer: Id) -> bool {
    LAYER_INSTRUCTIONS.value(layer).is_some()
}

/// The track a built-in or mutable layer instruction is for.
pub(super) fn track_of_layer(layer: Id) -> i32 {
    layer_track_id(layer, 0)
}

/// The state of one layer instruction, built in or a program's own, at `seconds`.
pub(super) fn evaluate_layer_instruction(layer: Id, seconds: f64) -> EvaluatedLayer {
    if let Some(lock) = LAYER_INSTRUCTIONS.value(layer) {
        let state = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let opacity = eval_opacity(&state.opacity_ramps, seconds);
        let transform = eval_transform(&state.transform_ramps, seconds);
        let crop_rectangle = eval_crop(&state.crop_ramps, seconds);
        return EvaluatedLayer {
            track_id: state.track_id,
            opacity,
            transform,
            crop_rectangle,
        };
    }
    let track_id = if runtime::responds(layer, "trackID") {
        runtime::send(layer, "trackID", &[]) as i32
    } else {
        0
    };
    let time = time_from_seconds(seconds, DEFAULT_TIMESCALE);
    let mut opacity = 1.0f32;
    let selector = runtime::sel("getOpacityRampForTime:startOpacity:endOpacity:timeRange:");
    if let Some(implementation) = runtime::imp_for(layer, selector) {
        let query: extern "C" fn(Id, Sel, CmTime, *mut f32, *mut f32, *mut CmTimeRange) -> bool =
            unsafe { std::mem::transmute(implementation) };
        let (mut start_value, mut end_value, mut range) = (1.0f32, 1.0f32, CmTimeRange::default());
        if query(layer, selector, time, &mut start_value, &mut end_value, &mut range) {
            let ratio = ramp_fraction(range, seconds);
            opacity = start_value + (end_value - start_value) * ratio as f32;
        }
    }
    let mut transform = geometry::IDENTITY;
    let selector = runtime::sel("getTransformRampForTime:startTransform:endTransform:timeRange:");
    if let Some(implementation) = runtime::imp_for(layer, selector) {
        let query: extern "C" fn(Id, Sel, CmTime, *mut Transform, *mut Transform, *mut CmTimeRange) -> bool =
            unsafe { std::mem::transmute(implementation) };
        let (mut start_value, mut end_value, mut range) =
            (geometry::IDENTITY, geometry::IDENTITY, CmTimeRange::default());
        if query(layer, selector, time, &mut start_value, &mut end_value, &mut range) {
            let ratio = ramp_fraction(range, seconds);
            transform = lerp_transform(start_value, end_value, ratio);
        }
    }
    let mut crop_rectangle = None;
    let selector = runtime::sel("getCropRectangleRampForTime:startCropRectangle:endCropRectangle:timeRange:");
    if let Some(implementation) = runtime::imp_for(layer, selector) {
        let query: extern "C" fn(Id, Sel, CmTime, *mut Rect, *mut Rect, *mut CmTimeRange) -> bool =
            unsafe { std::mem::transmute(implementation) };
        let (mut start_value, mut end_value, mut range) = (Rect::default(), Rect::default(), CmTimeRange::default());
        if query(layer, selector, time, &mut start_value, &mut end_value, &mut range) {
            let ratio = ramp_fraction(range, seconds);
            crop_rectangle = Some(lerp_rect(start_value, end_value, ratio));
        }
    }
    EvaluatedLayer {
        track_id,
        opacity,
        transform,
        crop_rectangle,
    }
}

fn ramp_fraction(range: CmTimeRange, seconds: f64) -> f64 {
    let start = range.start.seconds().max(0.0);
    let duration = range.duration.seconds();
    if !duration.is_finite() || duration <= 1e-9 {
        return 1.0;
    }
    ((seconds - start) / duration).clamp(0.0, 1.0)
}

fn lerp_transform(start: Transform, end: Transform, ratio: f64) -> Transform {
    Transform {
        a: start.a + (end.a - start.a) * ratio,
        b: start.b + (end.b - start.b) * ratio,
        c: start.c + (end.c - start.c) * ratio,
        d: start.d + (end.d - start.d) * ratio,
        tx: start.tx + (end.tx - start.tx) * ratio,
        ty: start.ty + (end.ty - start.ty) * ratio,
    }
}

fn lerp_rect(start: Rect, end: Rect, ratio: f64) -> Rect {
    Rect {
        origin: Point {
            x: start.origin.x + (end.origin.x - start.origin.x) * ratio,
            y: start.origin.y + (end.origin.y - start.origin.y) * ratio,
        },
        size: Size {
            width: start.size.width + (end.size.width - start.size.width) * ratio,
            height: start.size.height + (end.size.height - start.size.height) * ratio,
        },
    }
}

fn find_active_ramp<T: Copy>(ramps: &[T], time_of: impl Fn(&T) -> CmTimeRange, seconds: f64) -> Option<(T, f64)> {
    let mut best: Option<(T, f64)> = None;
    for &ramp in ramps {
        let range = time_of(&ramp);
        let start = range.start.seconds();
        if start <= seconds + 1e-6 {
            let end = start + range.duration.seconds().max(0.0);
            if seconds < end - 1e-6 {
                return Some((ramp, ramp_fraction(range, seconds)));
            }
            best = Some((ramp, 1.0));
        }
    }
    best
}

fn eval_opacity(ramps: &[OpacityRamp], seconds: f64) -> f32 {
    let Some((ramp, ratio)) = find_active_ramp(ramps, |item| item.range, seconds) else {
        return 1.0;
    };
    (ramp.start_value + (ramp.end_value - ramp.start_value) * ratio as f32).clamp(0.0, 1.0)
}

fn eval_transform(ramps: &[TransformRamp], seconds: f64) -> Transform {
    let Some((ramp, ratio)) = find_active_ramp(ramps, |item| item.range, seconds) else {
        return geometry::IDENTITY;
    };
    lerp_transform(ramp.start_value, ramp.end_value, ratio)
}

fn eval_crop(ramps: &[CropRamp], seconds: f64) -> Option<Rect> {
    let (ramp, ratio) = find_active_ramp(ramps, |item| item.range, seconds)?;
    Some(lerp_rect(ramp.start_value, ramp.end_value, ratio))
}

fn ensure_layer_state(object: Id) -> &'static Mutex<LayerInstructionState> {
    if let Some(lock) = LAYER_INSTRUCTIONS.value(object) {
        return lock;
    }
    LAYER_INSTRUCTIONS.adopt(
        object,
        Mutex::new(LayerInstructionState {
            track_id: 0,
            opacity_ramps: Vec::new(),
            transform_ramps: Vec::new(),
            crop_ramps: Vec::new(),
        }),
    );
    LAYER_INSTRUCTIONS
        .value(object)
        .expect("layer instruction just adopted")
}

/// A `+1` retained copy of a layer instruction.
pub(super) fn clone_layer(source: Id, mutable: bool) -> Id {
    let class_name = if mutable {
        "AVMutableVideoCompositionLayerInstruction"
    } else {
        "AVVideoCompositionLayerInstruction"
    };
    let state = ensure_layer_state(source)
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let copy = LayerInstructionState {
        track_id: state.track_id,
        opacity_ramps: state.opacity_ramps.clone(),
        transform_ramps: state.transform_ramps.clone(),
        crop_ramps: state.crop_ramps.clone(),
    };
    drop(state);
    let instance = runtime::alloc_instance(runtime::class_named(class_name));
    LAYER_INSTRUCTIONS.adopt(instance, Mutex::new(copy))
}

extern "C" fn mutable_layer_make(class: Class, _: Sel) -> Id {
    let instance = runtime::alloc_instance(class);
    ensure_layer_state(instance);
    counted::autorelease(instance)
}

extern "C" fn mutable_layer_with_track(class: Class, _: Sel, track: Id) -> Id {
    let instance = runtime::alloc_instance(class);
    let track_id = if track != 0 && runtime::responds(track, "trackID") {
        runtime::send(track, "trackID", &[]) as i32
    } else {
        0
    };
    ensure_layer_state(instance)
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .track_id = track_id;
    counted::autorelease(instance)
}

extern "C" fn layer_track_id(this: Id, _: Sel) -> i32 {
    ensure_layer_state(this)
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .track_id
}

extern "C" fn layer_set_track_id(this: Id, _: Sel, track_id: i32) {
    ensure_layer_state(this)
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .track_id = track_id;
}

extern "C" fn layer_set_transform(this: Id, _: Sel, transform: Transform, at_time: CmTime) {
    let range = CmTimeRange {
        start: at_time,
        duration: CmTime::new(0, at_time.timescale.max(DEFAULT_TIMESCALE)),
    };
    layer_set_transform_ramp(this, 0, transform, transform, range);
}

extern "C" fn layer_set_transform_ramp(
    this: Id,
    _: Sel,
    start_value: Transform,
    end_value: Transform,
    range: CmTimeRange,
) {
    let mut state = ensure_layer_state(this)
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    state.transform_ramps.push(TransformRamp {
        start_value,
        end_value,
        range,
    });
    state
        .transform_ramps
        .sort_by(|left, right| left.range.start.seconds().total_cmp(&right.range.start.seconds()));
}

extern "C" fn layer_set_opacity(this: Id, _: Sel, opacity: f32, at_time: CmTime) {
    let range = CmTimeRange {
        start: at_time,
        duration: CmTime::new(0, at_time.timescale.max(DEFAULT_TIMESCALE)),
    };
    layer_set_opacity_ramp(this, 0, opacity, opacity, range);
}

extern "C" fn layer_set_opacity_ramp(this: Id, _: Sel, start_value: f32, end_value: f32, range: CmTimeRange) {
    let mut state = ensure_layer_state(this)
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    state.opacity_ramps.push(OpacityRamp {
        start_value,
        end_value,
        range,
    });
    state
        .opacity_ramps
        .sort_by(|left, right| left.range.start.seconds().total_cmp(&right.range.start.seconds()));
}

extern "C" fn layer_set_crop(this: Id, _: Sel, crop: Rect, at_time: CmTime) {
    let range = CmTimeRange {
        start: at_time,
        duration: CmTime::new(0, at_time.timescale.max(DEFAULT_TIMESCALE)),
    };
    layer_set_crop_ramp(this, 0, crop, crop, range);
}

extern "C" fn layer_set_crop_ramp(this: Id, _: Sel, start_value: Rect, end_value: Rect, range: CmTimeRange) {
    let mut state = ensure_layer_state(this)
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    state.crop_ramps.push(CropRamp {
        start_value,
        end_value,
        range,
    });
    state
        .crop_ramps
        .sort_by(|left, right| left.range.start.seconds().total_cmp(&right.range.start.seconds()));
}

extern "C" fn layer_get_transform_ramp(
    this: Id,
    _: Sel,
    time: CmTime,
    start_out: *mut Transform,
    end_out: *mut Transform,
    range_out: *mut CmTimeRange,
) -> bool {
    let state = ensure_layer_state(this)
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let Some((ramp, _)) = find_active_ramp(&state.transform_ramps, |item| item.range, time.seconds()) else {
        return false;
    };
    if !start_out.is_null() {
        unsafe { *start_out = ramp.start_value };
    }
    if !end_out.is_null() {
        unsafe { *end_out = ramp.end_value };
    }
    if !range_out.is_null() {
        unsafe { *range_out = ramp.range };
    }
    true
}

extern "C" fn layer_get_opacity_ramp(
    this: Id,
    _: Sel,
    time: CmTime,
    start_out: *mut f32,
    end_out: *mut f32,
    range_out: *mut CmTimeRange,
) -> bool {
    let state = ensure_layer_state(this)
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let Some((ramp, _)) = find_active_ramp(&state.opacity_ramps, |item| item.range, time.seconds()) else {
        return false;
    };
    if !start_out.is_null() {
        unsafe { *start_out = ramp.start_value };
    }
    if !end_out.is_null() {
        unsafe { *end_out = ramp.end_value };
    }
    if !range_out.is_null() {
        unsafe { *range_out = ramp.range };
    }
    true
}

extern "C" fn layer_get_crop_ramp(
    this: Id,
    _: Sel,
    time: CmTime,
    start_out: *mut Rect,
    end_out: *mut Rect,
    range_out: *mut CmTimeRange,
) -> bool {
    let state = ensure_layer_state(this)
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let Some((ramp, _)) = find_active_ramp(&state.crop_ramps, |item| item.range, time.seconds()) else {
        return false;
    };
    if !start_out.is_null() {
        unsafe { *start_out = ramp.start_value };
    }
    if !end_out.is_null() {
        unsafe { *end_out = ramp.end_value };
    }
    if !range_out.is_null() {
        unsafe { *range_out = ramp.range };
    }
    true
}

extern "C" fn layer_copy(this: Id, _: Sel, _zone: usize) -> Id {
    clone_layer(this, false)
}

extern "C" fn layer_mutable_copy(this: Id, _: Sel, _zone: usize) -> Id {
    clone_layer(this, true)
}
