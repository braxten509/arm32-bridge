//! `AVSampleBufferDisplayLayer`, `AVSampleBufferVideoRenderer`, and `AVVideoPerformanceMetrics`.
//!
//! Used by `super::mod` so apps pushing decoded or H.264/HEVC `CMSampleBuffer` frames get live
//! display inside the `CALayer` tree, `copyDisplayedPixelBuffer`, flushing, and pull callbacks.
//!
//! Uses `crate::apple::graphics::{drawing, layers}`, `crate::apple::media::{core_video,
//! video_toolbox}`, `crate::apple::core_data::{collections, run_loop, string}`, and
//! `crate::apple::shared`.
//!
//! Main parts, in order: status/notification constants and `VideoRendererState`, `register`,
//! sample decoding and display helpers, `AVSampleBufferVideoRenderer` handlers, and
//! `AVSampleBufferDisplayLayer` handlers.

use std::sync::Mutex;

use crate::apple::core_data::{collections, run_loop, string};
use crate::apple::graphics::drawing::{make_image, Bitmap, Space, ALPHA_LAST};
use crate::apple::graphics::layers;
use crate::apple::media::core_video;
use crate::apple::media::video_toolbox::decoder::VideoDecoder;
use crate::apple::media::video_toolbox::format_description::codec_config_from_description;
use crate::apple::media::video_toolbox::pictures;
use crate::apple::media::video_toolbox::sample_buffers::read_sample_packet;
use crate::apple::media::video_toolbox::yuv::pixel_buffer_from_frame;
use crate::apple::shared::described::Kind::{Flag, Whole as Number};
use crate::apple::shared::described::{describe, Described, BARE};
use crate::apple::shared::done_blocks::DoneBlock;
use crate::apple::shared::held::Kind;
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::{define_property, property_get, property_set_object};
use crate::apple::shared::{counted, done_blocks};
use crate::apple_objects::runtime::{self, Id, Sel};

const STATUS_UNKNOWN: isize = 0;
const STATUS_RENDERING: isize = 1;
const STATUS_FAILED: isize = 2;
const LAYER_INSTANCE_SIZE: usize = 8;

const READY_FOR_DISPLAY_NOTIFICATION: &str = "AVSampleBufferDisplayLayerReadyForDisplayDidChangeNotification";
const DEFAULT_VIDEO_GRAVITY: &str = "AVLayerVideoGravityResizeAspect";

const METRICS_CLASS: &[Described] = &[Described {
    name: "AVVideoPerformanceMetrics",
    properties: &[
        ("totalNumberOfFrames", Number(0)),
        ("numberOfDroppedFrames", Number(0)),
        ("numberOfCorruptedFrames", Number(0)),
        ("numberOfFramesDisplayedUsingOptimizedCompositing", Number(0)),
        ("totalNumberOfVideoFrames", Number(0)),
        ("numberOfDroppedVideoFrames", Number(0)),
        ("numberOfCorruptedVideoFrames", Number(0)),
        ("numberOfDisplayCompositedVideoFrames", Number(0)),
        ("numberOfNonDisplayCompositedVideoFrames", Number(0)),
    ],
    ..BARE
}];

struct VideoRendererState {
    layer: Id,
    timebase: Id,
    control_timebase: Id,
    status: isize,
    error: Id,
    ready_for_display: bool,
    requires_flush: bool,
    requesting_media_data: bool,
    displayed_pixel_buffer: Id,
    decoder: Option<VideoDecoder>,
    total_frames: usize,
    corrupted_frames: usize,
}

impl Drop for VideoRendererState {
    fn drop(&mut self) {
        counted::release(self.timebase);
        counted::release(self.control_timebase);
        core_video::released(self.displayed_pixel_buffer);
        counted::release(self.error);
    }
}

static RENDERERS: Kind<Mutex<VideoRendererState>> = Kind::new("AVSampleBufferVideoRenderer");

/// Registers `AVVideoPerformanceMetrics`, `AVSampleBufferVideoRenderer`, and `AVSampleBufferDisplayLayer`.
pub(super) fn register() {
    describe(METRICS_CLASS);
    methods(
        runtime::class_named("AVVideoPerformanceMetrics"),
        &[("totalAccumulatedFrameDelay", zero_double as usize)],
    );

    RENDERERS.define();
    let renderer = RENDERERS.class();
    methods(
        renderer,
        &[
            ("init", renderer_init as usize),
            ("status", renderer_status as usize),
            ("error", renderer_error as usize),
            ("requiresFlushToResumeDecoding", renderer_requires_flush as usize),
            ("isReadyForMoreMediaData", renderer_is_ready_for_more as usize),
            ("hasSufficientMediaDataForReliablePlaybackStart", always_true as usize),
            ("timebase", renderer_timebase as usize),
            ("enqueueSampleBuffer:", renderer_enqueue as usize),
            ("flush", renderer_flush as usize),
            (
                "flushWithRemovalOfDisplayedImage:completionHandler:",
                renderer_flush_with_handler as usize,
            ),
            (
                "requestMediaDataWhenReadyOnQueue:usingBlock:",
                renderer_request_data as usize,
            ),
            ("stopRequestingMediaData", renderer_stop_requesting as usize),
            ("copyDisplayedPixelBuffer", renderer_copy_displayed as usize),
            (
                "loadVideoPerformanceMetricsWithCompletionHandler:",
                renderer_load_metrics as usize,
            ),
            ("recommendedPixelBufferAttributes", renderer_recommended_attrs as usize),
        ],
    );

    let layer = define_class("AVSampleBufferDisplayLayer", "CALayer", LAYER_INSTANCE_SIZE);
    let layer_flags = &[Described {
        name: "AVSampleBufferDisplayLayer",
        properties: &[
            ("preventsCapture", Flag(false)),
            ("preventsDisplaySleepDuringVideoPlayback", Flag(true)),
            ("preventsAutomaticBackgroundingDuringVideoPlayback", Flag(false)),
        ],
        ..BARE
    }];
    crate::apple::shared::described::extend(layer_flags);
    methods(
        layer,
        &[
            ("init", layer_init as usize),
            ("sampleBufferRenderer", layer_renderer as usize),
            ("controlTimebase", layer_control_timebase as usize),
            ("setControlTimebase:", layer_set_control_timebase as usize),
            ("timebase", layer_timebase as usize),
            ("videoGravity", layer_video_gravity as usize),
            ("setVideoGravity:", layer_set_video_gravity as usize),
            ("status", layer_status as usize),
            ("error", layer_error as usize),
            ("isReadyForDisplay", layer_ready_for_display as usize),
            ("isReadyForMoreMediaData", layer_ready_for_more as usize),
            ("requiresFlushToResumeDecoding", layer_requires_flush as usize),
            (
                "outputObscuredDueToInsufficientExternalProtection",
                always_false as usize,
            ),
            ("hasSufficientMediaDataForReliablePlaybackStart", always_true as usize),
            ("enqueueSampleBuffer:", layer_enqueue as usize),
            ("flush", layer_flush as usize),
            ("flushAndRemoveImage", layer_flush_and_remove as usize),
            (
                "flushWithRemovalOfDisplayedImage:completionHandler:",
                layer_flush_with_handler as usize,
            ),
            (
                "requestMediaDataWhenReadyOnQueue:usingBlock:",
                layer_request_data as usize,
            ),
            ("stopRequestingMediaData", layer_stop_requesting as usize),
            ("copyDisplayedPixelBuffer", layer_copy_displayed as usize),
        ],
    );
}

/// Binds a video renderer or display layer to `timebase` from `AVSampleBufferRenderSynchronizer`.
pub(super) fn attach_timebase(target: Id, timebase: Id) -> bool {
    let renderer = resolve_renderer(target);
    let Some(lock) = RENDERERS.value(renderer) else {
        return false;
    };
    let mut state = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let old = std::mem::replace(&mut state.timebase, counted::retain(timebase));
    counted::release(old);
    true
}

fn resolve_renderer(object: Id) -> Id {
    if RENDERERS.value(object).is_some() {
        return object;
    }
    if object != 0 && runtime::is_kind_of(object, runtime::class_named("AVSampleBufferDisplayLayer")) {
        return ensure_layer_renderer(object);
    }
    0
}

fn make_renderer(layer: Id) -> Id {
    let timebase = super::synchronizer::create_host_timebase();
    RENDERERS.make(Mutex::new(VideoRendererState {
        layer,
        timebase,
        control_timebase: 0,
        status: STATUS_RENDERING,
        error: 0,
        ready_for_display: false,
        requires_flush: false,
        requesting_media_data: false,
        displayed_pixel_buffer: 0,
        decoder: None,
        total_frames: 0,
        corrupted_frames: 0,
    }))
}

fn ensure_layer_renderer(layer: Id) -> Id {
    let existing = property_get(layer, "sampleBufferRenderer").unwrap_or(0) as Id;
    if existing != 0 {
        return existing;
    }
    let created = make_renderer(layer);
    property_set_object(layer, "sampleBufferRenderer", created);
    counted::release(created);
    created
}

fn post_notification(name: &str, object: Id) {
    if object == 0 {
        return;
    }
    counted::retain(object);
    let notice = name.to_string();
    run_loop::post(run_loop::Work::Native(Box::new(move || {
        let center = runtime::send(runtime::class_named("NSNotificationCenter"), "defaultCenter", &[]);
        let key = string::make(&notice);
        runtime::send(center, "postNotificationName:object:", &[key, object]);
        counted::release(key);
        counted::release(object);
    })));
}

fn extract_or_decode_pixel_buffer(state: &mut VideoRendererState, sample: Id) -> Option<Id> {
    let image = core_video::with_sample_ref(sample, |entry| entry.image).unwrap_or(0);
    if image != 0 {
        core_video::retained(image);
        return Some(image);
    }
    let (bytes, _, _, description) = read_sample_packet(sample)?;
    if bytes.is_empty() {
        return None;
    }
    if state.decoder.is_none() && description != 0 {
        if let Some(config) = codec_config_from_description(description) {
            state.decoder = VideoDecoder::new(config).ok();
        }
    }
    let decoder = state.decoder.as_mut()?;
    let frames = decoder.decode_packet(&bytes, 0).ok()?;
    let frame = frames.into_iter().last()?;
    pixel_buffer_from_frame(&frame, core_video::FORMAT_BGRA)
}

fn image_from_pixel_buffer(pixel_buffer: Id) -> Id {
    let Some(picture) = pictures::read(pixel_buffer) else {
        return 0;
    };
    let bitmap = Bitmap {
        width: picture.width,
        height: picture.height,
        bits_per_pixel: 32,
        bytes_per_row: picture.width * 4,
        info: ALPHA_LAST,
        space: Space::Rgb,
        data: picture.rgba,
    };
    make_image(bitmap)
}

fn enqueue_into_renderer(renderer: Id, sample: Id) {
    if sample == 0 {
        return;
    }
    let Some(lock) = RENDERERS.value(renderer) else {
        return;
    };
    let (layer, became_ready, pixel_buffer) = {
        let mut state = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        state.total_frames += 1;
        let Some(buffer) = extract_or_decode_pixel_buffer(&mut state, sample) else {
            state.corrupted_frames += 1;
            return;
        };
        let old = std::mem::replace(&mut state.displayed_pixel_buffer, buffer);
        core_video::released(old);
        state.status = STATUS_RENDERING;
        state.requires_flush = false;
        let became_ready = !state.ready_for_display;
        state.ready_for_display = true;
        core_video::retained(buffer);
        (state.layer, became_ready, buffer)
    };
    if layer != 0 {
        let cg_image = image_from_pixel_buffer(pixel_buffer);
        if cg_image != 0 {
            runtime::send(layer, "setContents:", &[cg_image]);
            counted::release(cg_image);
        }
        if became_ready {
            post_notification(READY_FOR_DISPLAY_NOTIFICATION, layer);
        }
    }
    core_video::released(pixel_buffer);
}

fn flush_renderer(renderer: Id, remove_image: bool, completion: usize) {
    let Some(lock) = RENDERERS.value(renderer) else {
        done_blocks::tell(completion, &[]);
        return;
    };
    let (layer, lost_ready) = {
        let mut state = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        state.decoder = None;
        state.requires_flush = false;
        if remove_image {
            let old = std::mem::replace(&mut state.displayed_pixel_buffer, 0);
            core_video::released(old);
            let lost = state.ready_for_display;
            state.ready_for_display = false;
            (state.layer, lost)
        } else {
            (0, false)
        }
    };
    if remove_image && layer != 0 {
        runtime::send(layer, "setContents:", &[0]);
        if lost_ready {
            post_notification(READY_FOR_DISPLAY_NOTIFICATION, layer);
        }
    }
    done_blocks::tell(completion, &[]);
}

extern "C" fn renderer_init(this: Id, _: Sel) -> Id {
    let timebase = super::synchronizer::create_host_timebase();
    RENDERERS.adopt(
        this,
        Mutex::new(VideoRendererState {
            layer: 0,
            timebase,
            control_timebase: 0,
            status: STATUS_UNKNOWN,
            error: 0,
            ready_for_display: false,
            requires_flush: false,
            requesting_media_data: false,
            displayed_pixel_buffer: 0,
            decoder: None,
            total_frames: 0,
            corrupted_frames: 0,
        }),
    )
}

extern "C" fn renderer_status(this: Id, _: Sel) -> isize {
    RENDERERS.value(this).map_or(STATUS_UNKNOWN, |lock| {
        lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).status
    })
}

extern "C" fn renderer_error(this: Id, _: Sel) -> Id {
    RENDERERS.value(this).map_or(0, |lock| {
        lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).error
    })
}

extern "C" fn renderer_requires_flush(this: Id, _: Sel) -> bool {
    RENDERERS.value(this).is_some_and(|lock| {
        lock.lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .requires_flush
    })
}

extern "C" fn renderer_is_ready_for_more(this: Id, _: Sel) -> bool {
    RENDERERS
        .value(this)
        .is_some_and(|lock| lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).status != STATUS_FAILED)
}

extern "C" fn renderer_timebase(this: Id, _: Sel) -> Id {
    RENDERERS.value(this).map_or(0, |lock| {
        let state = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if state.control_timebase != 0 {
            state.control_timebase
        } else {
            state.timebase
        }
    })
}

extern "C" fn renderer_enqueue(this: Id, _: Sel, sample: Id) {
    enqueue_into_renderer(this, sample);
}

extern "C" fn renderer_flush(this: Id, _: Sel) {
    flush_renderer(this, false, 0);
}

extern "C" fn renderer_flush_with_handler(this: Id, _: Sel, remove: bool, handler: usize) {
    flush_renderer(this, remove, handler);
}

extern "C" fn renderer_request_data(this: Id, _: Sel, queue: usize, block: usize) {
    if let Some(lock) = RENDERERS.value(this) {
        lock.lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .requesting_media_data = true;
    }
    if let Some(done) = DoneBlock::new(block, &[]) {
        done_blocks::run(queue, move || done.give(&[]));
    }
}

extern "C" fn renderer_stop_requesting(this: Id, _: Sel) {
    if let Some(lock) = RENDERERS.value(this) {
        lock.lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .requesting_media_data = false;
    }
}

extern "C" fn renderer_copy_displayed(this: Id, _: Sel) -> Id {
    let Some(lock) = RENDERERS.value(this) else {
        return 0;
    };
    let buffer = lock
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .displayed_pixel_buffer;
    if buffer != 0 {
        core_video::retained(buffer);
    }
    buffer
}

extern "C" fn renderer_load_metrics(this: Id, _: Sel, handler: usize) {
    let (total, corrupted) = RENDERERS.value(this).map_or((0, 0), |lock| {
        let state = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        (state.total_frames, state.corrupted_frames)
    });
    let metrics = runtime::send(
        runtime::alloc_instance(runtime::class_named("AVVideoPerformanceMetrics")),
        "init",
        &[],
    );
    runtime::send(metrics, "setTotalNumberOfFrames:", &[total]);
    runtime::send(metrics, "setTotalNumberOfVideoFrames:", &[total]);
    runtime::send(metrics, "setNumberOfCorruptedFrames:", &[corrupted]);
    runtime::send(metrics, "setNumberOfCorruptedVideoFrames:", &[corrupted]);
    done_blocks::tell(handler, &[metrics]);
    counted::release(metrics);
}

extern "C" fn renderer_recommended_attrs(_this: Id, _: Sel) -> Id {
    let dictionary = collections::dictionary_from(&[(
        string::make("PixelFormatType"),
        collections::number_int(i64::from(core_video::FORMAT_BGRA)),
    )]);
    counted::autorelease(dictionary)
}

define_property!(
    stored_video_gravity,
    layer_set_video_gravity,
    "sampleLayerVideoGravity",
    copy,
    0
);

extern "C" fn layer_init(this: Id, _: Sel) -> Id {
    layers::created(this);
    ensure_layer_renderer(this);
    this
}

extern "C" fn layer_renderer(this: Id, _: Sel) -> Id {
    ensure_layer_renderer(this)
}

extern "C" fn layer_control_timebase(this: Id, _: Sel) -> Id {
    let renderer = ensure_layer_renderer(this);
    RENDERERS.value(renderer).map_or(0, |lock| {
        lock.lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .control_timebase
    })
}

extern "C" fn layer_set_control_timebase(this: Id, _: Sel, timebase: Id) {
    let renderer = ensure_layer_renderer(this);
    if let Some(lock) = RENDERERS.value(renderer) {
        let mut state = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let old = std::mem::replace(&mut state.control_timebase, counted::retain(timebase));
        counted::release(old);
    }
}

extern "C" fn layer_timebase(this: Id, _: Sel) -> Id {
    renderer_timebase(ensure_layer_renderer(this), 0)
}

extern "C" fn layer_video_gravity(this: Id, selector: Sel) -> Id {
    let stored = stored_video_gravity(this, selector);
    if stored != 0 {
        stored
    } else {
        counted::autorelease(string::make(DEFAULT_VIDEO_GRAVITY))
    }
}

extern "C" fn layer_status(this: Id, _: Sel) -> isize {
    renderer_status(ensure_layer_renderer(this), 0)
}

extern "C" fn layer_error(this: Id, _: Sel) -> Id {
    renderer_error(ensure_layer_renderer(this), 0)
}

extern "C" fn layer_ready_for_display(this: Id, _: Sel) -> bool {
    let renderer = ensure_layer_renderer(this);
    RENDERERS.value(renderer).is_some_and(|lock| {
        lock.lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .ready_for_display
    })
}

extern "C" fn layer_ready_for_more(this: Id, _: Sel) -> bool {
    renderer_is_ready_for_more(ensure_layer_renderer(this), 0)
}

extern "C" fn layer_requires_flush(this: Id, _: Sel) -> bool {
    renderer_requires_flush(ensure_layer_renderer(this), 0)
}

extern "C" fn layer_enqueue(this: Id, _: Sel, sample: Id) {
    enqueue_into_renderer(ensure_layer_renderer(this), sample);
}

extern "C" fn layer_flush(this: Id, _: Sel) {
    flush_renderer(ensure_layer_renderer(this), false, 0);
}

extern "C" fn layer_flush_and_remove(this: Id, _: Sel) {
    flush_renderer(ensure_layer_renderer(this), true, 0);
}

extern "C" fn layer_flush_with_handler(this: Id, _: Sel, remove: bool, handler: usize) {
    flush_renderer(ensure_layer_renderer(this), remove, handler);
}

extern "C" fn layer_request_data(this: Id, _: Sel, queue: usize, block: usize) {
    renderer_request_data(ensure_layer_renderer(this), 0, queue, block);
}

extern "C" fn layer_stop_requesting(this: Id, _: Sel) {
    renderer_stop_requesting(ensure_layer_renderer(this), 0);
}

extern "C" fn layer_copy_displayed(this: Id, _: Sel) -> Id {
    renderer_copy_displayed(ensure_layer_renderer(this), 0)
}

extern "C" fn always_true(_this: Id, _: Sel) -> bool {
    true
}

extern "C" fn always_false(_this: Id, _: Sel) -> bool {
    false
}

extern "C" fn zero_double(_this: Id, _: Sel) -> f64 {
    0.0
}
