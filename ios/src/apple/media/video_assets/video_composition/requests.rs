//! The objects handed to a game's own compositor and Core Image handler.
//!
//! `AVVideoCompositionRenderContext`, `AVAsynchronousVideoCompositionRequest` and
//! `AVAsynchronousCIImageFilteringRequest`.
//!
//! Used by `super::compositor` to drive custom `AVVideoCompositing` implementations and
//! Core Image video-filtering handlers (`videoCompositionWithAsset:applyingCIFiltersWithHandler:`)
//! both synchronously and asynchronously via `Condvar` completion tracking.
//!
//! Uses `crate::apple::core_data::collections`, `crate::apple::graphics::{drawing, geometry}`,
//! `crate::apple::media::core_video`, `crate::apple::shared`, and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: ABI geometry structs, render-context and request state tables, `register`,
//! creation and wait helpers for the compositor, and Objective-C handlers.

use std::collections::HashMap;
use std::sync::{Condvar, Mutex};
use std::time::Duration;

use crate::apple::core_data::collections;
use crate::apple::graphics::drawing;
use crate::apple::graphics::geometry::{self, Point, Rect, Size, Transform};
use crate::apple::media::core_video::{self, CmTime, PixelBuffer};
use crate::apple::shared::counted;
use crate::apple::shared::held::Kind;
use crate::apple::shared::object::methods;
use crate::apple_objects::runtime::{self, Id, Sel};

const REQUEST_TIMEOUT: Duration = Duration::from_secs(10);
/// The most pixels of one composed frame, past 8K.
const MOST_PIXELS: f64 = (1u64 << 26) as f64;

/// `AVPixelAspectRatio` matching Apple's C struct layout.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub(super) struct PixelAspectRatio {
    pub(super) horizontal_spacing: isize,
    pub(super) vertical_spacing: isize,
}

/// `AVEdgeWidths` matching Apple's C struct layout.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct EdgeWidths {
    pub(super) left: f64,
    pub(super) top: f64,
    pub(super) right: f64,
    pub(super) bottom: f64,
}

struct RenderContextState {
    size: Size,
    render_transform: Transform,
    render_scale: f32,
    high_quality_rendering: bool,
    video_composition: Id,
}

impl Drop for RenderContextState {
    fn drop(&mut self) {
        counted::release(self.video_composition);
    }
}

/// Completion outcome reported by a custom compositor or Core Image filter handler.
pub(super) enum RequestOutcome {
    Pending,
    Finished(Id),
    Failed(Id),
    Cancelled,
    /// The waiter has its answer; nothing later counts.
    Taken,
}

struct AsyncRequestState {
    render_context: Id,
    composition_time: CmTime,
    instruction: Id,
    source_frames: HashMap<i32, Id>,
    source_track_ids: Vec<i32>,
    outcome: Mutex<RequestOutcome>,
    completed: Condvar,
}

impl Drop for AsyncRequestState {
    fn drop(&mut self) {
        counted::release(self.render_context);
        counted::release(self.instruction);
        for (_, buffer) in self.source_frames.drain() {
            core_video::released(buffer);
        }
        let outcome = self.outcome.get_mut().unwrap_or_else(|poisoned| poisoned.into_inner());
        match std::mem::replace(outcome, RequestOutcome::Pending) {
            RequestOutcome::Finished(buffer) => core_video::released(buffer),
            RequestOutcome::Failed(error) => counted::release(error),
            RequestOutcome::Pending | RequestOutcome::Cancelled | RequestOutcome::Taken => {}
        }
    }
}

struct FilterRequestState {
    source_image: Id,
    composition_time: CmTime,
    render_size: Size,
    outcome: Mutex<RequestOutcome>,
    completed: Condvar,
}

impl Drop for FilterRequestState {
    fn drop(&mut self) {
        counted::release(self.source_image);
        let outcome = self.outcome.get_mut().unwrap_or_else(|poisoned| poisoned.into_inner());
        match std::mem::replace(outcome, RequestOutcome::Pending) {
            RequestOutcome::Finished(buffer) => core_video::released(buffer),
            RequestOutcome::Failed(error) => counted::release(error),
            RequestOutcome::Pending | RequestOutcome::Cancelled | RequestOutcome::Taken => {}
        }
    }
}

static RENDER_CONTEXTS: Kind<RenderContextState> = Kind::new("AVVideoCompositionRenderContext");
static ASYNC_REQUESTS: Kind<AsyncRequestState> = Kind::new("AVAsynchronousVideoCompositionRequest");
static FILTER_REQUESTS: Kind<FilterRequestState> = Kind::new("AVAsynchronousCIImageFilteringRequest");

/// Registers `AVVideoCompositionRenderContext`, `AVAsynchronousVideoCompositionRequest`, and
/// `AVAsynchronousCIImageFilteringRequest`.
pub(super) fn register() {
    RENDER_CONTEXTS.define();
    methods(
        RENDER_CONTEXTS.class(),
        &[
            ("size", context_size as usize),
            ("renderTransform", context_transform as usize),
            ("renderScale", context_scale as usize),
            ("pixelAspectRatio", context_pixel_aspect as usize),
            ("edgeWidths", context_edge_widths as usize),
            ("highQualityRendering", context_high_quality as usize),
            ("videoComposition", context_video_composition as usize),
            ("newPixelBuffer", context_new_pixel_buffer as usize),
        ],
    );

    ASYNC_REQUESTS.define();
    methods(
        ASYNC_REQUESTS.class(),
        &[
            ("renderContext", request_render_context as usize),
            ("compositionTime", request_composition_time as usize),
            ("sourceTrackIDs", request_source_track_ids as usize),
            ("sourceSampleDataTrackIDs", request_empty_array as usize),
            ("videoCompositionInstruction", request_instruction as usize),
            ("sourceFrameByTrackID:", request_source_frame as usize),
            ("sourceSampleBufferByTrackID:", request_source_sample_buffer as usize),
            ("finishWithComposedVideoFrame:", request_finish_frame as usize),
            ("finishWithError:", request_finish_error as usize),
            ("finishCancelledRequest", request_finish_cancelled as usize),
            ("copyWithZone:", request_copy as usize),
        ],
    );

    FILTER_REQUESTS.define();
    methods(
        FILTER_REQUESTS.class(),
        &[
            ("sourceImage", filter_source_image as usize),
            ("compositionTime", filter_composition_time as usize),
            ("renderSize", filter_render_size as usize),
            ("finishWithImage:context:", filter_finish_image as usize),
            ("finishWithError:", filter_finish_error as usize),
            ("copyWithZone:", request_copy as usize),
        ],
    );
}

/// Creates a `+1` retained `AVVideoCompositionRenderContext`.
pub(super) fn make_render_context(
    size: Size,
    render_scale: f32,
    high_quality_rendering: bool,
    video_composition: Id,
) -> Id {
    let clamped_scale = if render_scale.is_finite() && render_scale > 0.0 {
        render_scale
    } else {
        1.0
    };
    RENDER_CONTEXTS.make(RenderContextState {
        size,
        render_transform: Transform {
            a: f64::from(clamped_scale),
            b: 0.0,
            c: 0.0,
            d: f64::from(clamped_scale),
            tx: 0.0,
            ty: 0.0,
        },
        render_scale: clamped_scale,
        high_quality_rendering,
        video_composition: counted::retain(video_composition),
    })
}

/// Whole pixel counts for a frame of `width` by `height`; `None` when that can't be a picture.
pub(super) fn frame_size(width: f64, height: f64) -> Option<(usize, usize)> {
    if !(width.is_finite() && height.is_finite() && width > 0.0 && height > 0.0) {
        return None;
    }
    let (width, height) = (width.round().max(1.0), height.round().max(1.0));
    (width * height <= MOST_PIXELS).then_some((width as usize, height as usize))
}

/// Allocates a `+1` retained BGRA `CVPixelBuffer` sized for `width x height`; 0 when it can't.
pub(super) fn allocate_bgra_pixel_buffer(width: usize, height: usize) -> Id {
    if width as f64 * height as f64 > MOST_PIXELS {
        return 0;
    }
    PixelBuffer::new(core_video::FORMAT_BGRA, width.max(1), height.max(1)).map_or(0, core_video::make_buffer)
}

/// Creates a `+1` retained `AVAsynchronousVideoCompositionRequest` holding retained source frames.
pub(super) fn make_async_request(
    render_context: Id,
    composition_time: CmTime,
    instruction: Id,
    source_frames: HashMap<i32, Id>,
    source_track_ids: Vec<i32>,
) -> Id {
    ASYNC_REQUESTS.make(AsyncRequestState {
        render_context: counted::retain(render_context),
        composition_time,
        instruction: counted::retain(instruction),
        source_frames,
        source_track_ids,
        outcome: Mutex::new(RequestOutcome::Pending),
        completed: Condvar::new(),
    })
}

/// Waits for a custom compositor to finish `request` and returns a `+1` retained `CVPixelBuffer` or error.
pub(super) fn wait_async_request(request: Id) -> Result<Id, String> {
    let Some(state) = ASYNC_REQUESTS.value(request) else {
        return Err("Video composition request is invalid".into());
    };
    let guard = state.outcome.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let (mut guard, _) = state
        .completed
        .wait_timeout_while(guard, REQUEST_TIMEOUT, |outcome| {
            matches!(outcome, RequestOutcome::Pending)
        })
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    match std::mem::replace(&mut *guard, RequestOutcome::Taken) {
        RequestOutcome::Finished(buffer) if buffer != 0 => Ok(buffer),
        RequestOutcome::Failed(error) => {
            counted::release(error);
            Err("Custom video compositor reported an error".into())
        }
        RequestOutcome::Cancelled => Err("Custom video compositor cancelled the request".into()),
        _ => Err("Custom video compositor did not finish the request".into()),
    }
}

/// Creates a `+1` retained `AVAsynchronousCIImageFilteringRequest` wrapping `source_pixel_buffer`.
pub(super) fn make_filter_request(source_pixel_buffer: Id, composition_time: CmTime, render_size: Size) -> Id {
    let ci_image = runtime::send(
        runtime::class_named("CIImage"),
        "imageWithCVPixelBuffer:",
        &[source_pixel_buffer],
    );
    FILTER_REQUESTS.make(FilterRequestState {
        source_image: counted::retain(ci_image),
        composition_time,
        render_size,
        outcome: Mutex::new(RequestOutcome::Pending),
        completed: Condvar::new(),
    })
}

/// Waits for a Core Image filtering handler to finish `request` and returns a `+1` retained `CVPixelBuffer`.
pub(super) fn wait_filter_request(request: Id) -> Result<Id, String> {
    let Some(state) = FILTER_REQUESTS.value(request) else {
        return Err("CIImage filtering request is invalid".into());
    };
    let guard = state.outcome.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let (mut guard, _) = state
        .completed
        .wait_timeout_while(guard, REQUEST_TIMEOUT, |outcome| {
            matches!(outcome, RequestOutcome::Pending)
        })
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    match std::mem::replace(&mut *guard, RequestOutcome::Taken) {
        RequestOutcome::Finished(buffer) if buffer != 0 => Ok(buffer),
        RequestOutcome::Failed(error) => {
            counted::release(error);
            Err("Core Image filtering handler failed".into())
        }
        _ => Err("Core Image filtering handler did not finish".into()),
    }
}

extern "C" fn context_size(this: Id, _: Sel) -> Size {
    RENDER_CONTEXTS
        .value(this)
        .map_or_else(Size::default, |state| state.size)
}

extern "C" fn context_transform(this: Id, _: Sel) -> Transform {
    RENDER_CONTEXTS
        .value(this)
        .map_or(geometry::IDENTITY, |state| state.render_transform)
}

extern "C" fn context_scale(this: Id, _: Sel) -> f32 {
    RENDER_CONTEXTS.value(this).map_or(1.0, |state| state.render_scale)
}

extern "C" fn context_pixel_aspect(_this: Id, _: Sel) -> PixelAspectRatio {
    PixelAspectRatio {
        horizontal_spacing: 1,
        vertical_spacing: 1,
    }
}

extern "C" fn context_edge_widths(_this: Id, _: Sel) -> EdgeWidths {
    EdgeWidths::default()
}

extern "C" fn context_high_quality(this: Id, _: Sel) -> bool {
    RENDER_CONTEXTS
        .value(this)
        .is_some_and(|state| state.high_quality_rendering)
}

extern "C" fn context_video_composition(this: Id, _: Sel) -> Id {
    RENDER_CONTEXTS.value(this).map_or(0, |state| state.video_composition)
}

extern "C" fn context_new_pixel_buffer(this: Id, _: Sel) -> Id {
    let Some(state) = RENDER_CONTEXTS.value(this) else {
        return 0;
    };
    let scale = f64::from(state.render_scale);
    frame_size(state.size.width * scale, state.size.height * scale)
        .map_or(0, |(width, height)| allocate_bgra_pixel_buffer(width, height))
}

extern "C" fn request_render_context(this: Id, _: Sel) -> Id {
    ASYNC_REQUESTS.value(this).map_or(0, |state| state.render_context)
}

extern "C" fn request_composition_time(this: Id, _: Sel) -> CmTime {
    ASYNC_REQUESTS
        .value(this)
        .map_or(CmTime::INVALID, |state| state.composition_time)
}

extern "C" fn request_source_track_ids(this: Id, _: Sel) -> Id {
    let Some(state) = ASYNC_REQUESTS.value(this) else {
        return collections::array_autoreleased(&[]);
    };
    let numbers: Vec<Id> = state
        .source_track_ids
        .iter()
        .map(|&track_id| collections::number_int(i64::from(track_id)))
        .collect();
    let array = collections::array_autoreleased(&numbers);
    for number in numbers {
        counted::release(number);
    }
    array
}

extern "C" fn request_empty_array(_this: Id, _: Sel) -> Id {
    collections::array_autoreleased(&[])
}

extern "C" fn request_instruction(this: Id, _: Sel) -> Id {
    ASYNC_REQUESTS.value(this).map_or(0, |state| state.instruction)
}

extern "C" fn request_source_frame(this: Id, _: Sel, track_id: i32) -> Id {
    ASYNC_REQUESTS
        .value(this)
        .and_then(|state| state.source_frames.get(&track_id).copied())
        .unwrap_or(0)
}

extern "C" fn request_source_sample_buffer(this: Id, _: Sel, track_id: i32) -> Id {
    let Some(state) = ASYNC_REQUESTS.value(this) else {
        return 0;
    };
    let Some(&buffer) = state.source_frames.get(&track_id) else {
        return 0;
    };
    let sample = core_video::make_image_sample(buffer, state.composition_time, CmTime::new(1, 30));
    counted::autorelease(sample)
}

extern "C" fn request_finish_frame(this: Id, _: Sel, composed_frame: Id) {
    let Some(state) = ASYNC_REQUESTS.value(this) else {
        return;
    };
    if composed_frame != 0 {
        core_video::retained(composed_frame);
    }
    settle(
        &state.outcome,
        &state.completed,
        RequestOutcome::Finished(composed_frame),
    );
}

extern "C" fn request_finish_error(this: Id, _: Sel, error: Id) {
    let Some(state) = ASYNC_REQUESTS.value(this) else {
        return;
    };
    let failed = RequestOutcome::Failed(counted::retain(error));
    settle(&state.outcome, &state.completed, failed);
}

extern "C" fn request_finish_cancelled(this: Id, _: Sel) {
    let Some(state) = ASYNC_REQUESTS.value(this) else {
        return;
    };
    settle(&state.outcome, &state.completed, RequestOutcome::Cancelled);
}

/// Keeps the first answer a request is given; a later one is let go of.
fn settle(outcome: &Mutex<RequestOutcome>, completed: &Condvar, answer: RequestOutcome) {
    let mut guard = outcome.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if matches!(*guard, RequestOutcome::Pending) {
        *guard = answer;
        completed.notify_all();
        return;
    }
    drop(guard);
    match answer {
        RequestOutcome::Finished(buffer) if buffer != 0 => core_video::released(buffer),
        RequestOutcome::Failed(error) => counted::release(error),
        _ => {}
    }
}

extern "C" fn request_copy(this: Id, _: Sel, _zone: usize) -> Id {
    counted::retain(this)
}

extern "C" fn filter_source_image(this: Id, _: Sel) -> Id {
    FILTER_REQUESTS.value(this).map_or(0, |state| state.source_image)
}

extern "C" fn filter_composition_time(this: Id, _: Sel) -> CmTime {
    FILTER_REQUESTS
        .value(this)
        .map_or(CmTime::INVALID, |state| state.composition_time)
}

extern "C" fn filter_render_size(this: Id, _: Sel) -> Size {
    FILTER_REQUESTS
        .value(this)
        .map_or_else(Size::default, |state| state.render_size)
}

extern "C" fn filter_finish_image(this: Id, _: Sel, filtered_image: Id, context: Id) {
    let Some(state) = FILTER_REQUESTS.value(this) else {
        return;
    };
    // Only the first answer is drawn.
    if !matches!(
        *state.outcome.lock().unwrap_or_else(|poisoned| poisoned.into_inner()),
        RequestOutcome::Pending
    ) {
        return;
    }
    let (width, height) = frame_size(state.render_size.width, state.render_size.height).unwrap_or((0, 0));
    let target_buffer = if width > 0 {
        allocate_bgra_pixel_buffer(width, height)
    } else {
        0
    };
    if filtered_image != 0 && target_buffer != 0 {
        let active_context = if context != 0 {
            counted::retain(context)
        } else {
            counted::retain(runtime::send(runtime::class_named("CIContext"), "context", &[]))
        };
        let bounds = Rect {
            origin: Point { x: 0.0, y: 0.0 },
            size: Size {
                width: width as f64,
                height: height as f64,
            },
        };
        let color_space = drawing::space_create_rgb();
        let selector = runtime::sel("render:toCVPixelBuffer:bounds:colorSpace:");
        if let Some(implementation) = runtime::imp_for(active_context, selector) {
            let render: extern "C" fn(Id, Sel, Id, Id, Rect, Id) = unsafe { std::mem::transmute(implementation) };
            render(
                active_context,
                selector,
                filtered_image,
                target_buffer,
                bounds,
                color_space,
            );
        } else {
            runtime::send(
                active_context,
                "render:toCVPixelBuffer:",
                &[filtered_image, target_buffer],
            );
        }
        counted::release(color_space);
        counted::release(active_context);
    }
    settle(
        &state.outcome,
        &state.completed,
        RequestOutcome::Finished(target_buffer),
    );
}

extern "C" fn filter_finish_error(this: Id, _: Sel, error: Id) {
    let Some(state) = FILTER_REQUESTS.value(this) else {
        return;
    };
    let failed = RequestOutcome::Failed(counted::retain(error));
    settle(&state.outcome, &state.completed, failed);
}
