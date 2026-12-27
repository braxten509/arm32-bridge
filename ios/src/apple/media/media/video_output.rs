//! `AVPlayerItemVideoOutput`, delivering decoded `CVPixelBuffer` video frames to games.
//!
//! Used by `super::register` so games rendering movies onto OpenGL ES or Metal textures via
//! `AVPlayerItemVideoOutput` and `CVOpenGLESTextureCache` receive real decoded H.264/HEVC frames
//! from local MP4/MOV assets.
//!
//! Uses `crate::apple::core_data::{collections, run_loop}`, `crate::apple::shared`,
//! `crate::apple::media::{core_video, video_toolbox}`, `runtime`, and the queues of
//! `crate::apple_system::mach`.
//!
//! Main parts, in order: property-key constants and active output table, `OutputVideoState`,
//! `register`, stream lifecycle helpers, output Objective-C methods, and `AVPlayerItem` attachment
//! methods.

use crate::apple::core_data::{collections, run_loop};
use crate::apple::media::core_video::{time_from_seconds, CmTime};
use crate::apple::media::video_assets::{asset_path, resolve_composition_video_time};
use crate::apple::media::video_toolbox::{pixel_buffer_from_frame, requested_pixel_format, VideoStream};
use crate::apple::shared::counted;
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::{
    define_property, property_get, property_set, property_set_new, property_set_object,
};
use crate::apple_objects::runtime::{self, Id, Sel};
use crate::apple_system::mach::{closure_block, send_copied};
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard};

/// The item an output is attached to, unretained.
const ITEM: &str = "outputItem";
/// The array of outputs attached to an item.
const OUTPUTS: &str = "videoOutputs";
/// Outputs keeping a file and decoder open at once. Games drop outputs without removing them,
/// and phones have few hardware decoders; a closed output reopens when it is asked again.
const MAX_OPEN_STREAMS: usize = 4;

static OUTPUT_STREAMS: Mutex<Option<HashMap<Id, OutputVideoState>>> = Mutex::new(None);

struct OutputVideoState {
    item: Id,
    stream_path: String,
    stream_track_id: Option<i32>,
    /// `None` when the item's file can't be opened, so it isn't tried again every frame.
    stream: Option<VideoStream>,
    last_delivered_sample: Option<usize>,
    last_used: u64,
}

/// Counts uses of the outputs, to find the one used longest ago.
static USE_CLOCK: AtomicU64 = AtomicU64::new(0);

/// Registers `AVPlayerItemOutput`, `AVPlayerItemVideoOutput`, and `AVPlayerItem` output methods.
pub(super) fn register() {
    let base = define_class("AVPlayerItemOutput", "NSObject", 8);
    methods(
        base,
        &[
            ("itemTimeForHostTime:", item_time_for_host_time as usize),
            ("itemTimeForMachAbsoluteTime:", item_time_for_machine_time as usize),
            ("suppressesPlayerRendering", suppresses_rendering as usize),
            ("setSuppressesPlayerRendering:", set_suppresses_rendering as usize),
        ],
    );
    let output = define_class("AVPlayerItemVideoOutput", "AVPlayerItemOutput", 8);
    methods(
        output,
        &[
            ("initWithPixelBufferAttributes:", init_with_settings as usize),
            ("initWithOutputSettings:", init_with_settings as usize),
            ("hasNewPixelBufferForItemTime:", has_new_buffer as usize),
            ("copyPixelBufferForItemTime:itemTimeForDisplay:", copy_buffer as usize),
            ("setDelegate:queue:", set_delegate_and_queue as usize),
            ("delegate", delegate as usize),
            ("delegateQueue", delegate_queue as usize),
            (
                "requestNotificationOfMediaDataChangeWithAdvanceInterval:",
                request_notification as usize,
            ),
        ],
    );
    let item = runtime::class_named("AVPlayerItem");
    methods(
        item,
        &[
            ("addOutput:", add_output as usize),
            ("removeOutput:", remove_output as usize),
            ("outputs", outputs as usize),
        ],
    );
}

define_property!(delegate, set_delegate, "delegate", assign, 0);
define_property!(delegate_queue, set_delegate_queue, "delegateQueue", assign, 0);
define_property!(
    suppresses_rendering,
    set_suppresses_rendering,
    "suppressesPlayerRendering",
    bool,
    false
);

fn output_streams() -> MutexGuard<'static, Option<HashMap<Id, OutputVideoState>>> {
    OUTPUT_STREAMS.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn resolve_item_source(item: Id, target_seconds: f64) -> Option<(String, Option<i32>, f64)> {
    if item == 0 {
        return None;
    }
    let asset = property_get(item, "asset").unwrap_or(0) as Id;
    if asset == 0 {
        return None;
    }
    if let Some(mapped) = resolve_composition_video_time(asset, target_seconds) {
        return mapped.map(|(path, track_id, source_time)| (path, (track_id > 0).then_some(track_id), source_time));
    }
    asset_path(asset)
        .filter(|path| !path.is_empty())
        .map(|path| (path, None, target_seconds))
}

fn open_output_stream_for(output: Id, item: Id, path: &str, track_id: Option<i32>) -> bool {
    let now = USE_CLOCK.fetch_add(1, Ordering::Relaxed);
    if let Some(state) = output_streams().as_mut().and_then(|table| table.get_mut(&output)) {
        if state.item == item && state.stream_path == path && state.stream_track_id == track_id {
            state.last_used = now;
            return state.stream.is_some();
        }
    }
    let stream = VideoStream::open(path, track_id, true)
        .map_err(|error| crate::log!("AVPlayerItemVideoOutput: could not open video stream for {path}: {error}"))
        .ok();
    let opened = stream.is_some();
    let state = OutputVideoState {
        item,
        stream_path: path.to_string(),
        stream_track_id: track_id,
        stream,
        last_delivered_sample: None,
        last_used: now,
    };
    let dropped = {
        let mut guard = output_streams();
        let table = guard.get_or_insert_with(HashMap::new);
        let replaced = table.insert(output, state);
        let open = table.values().filter(|state| state.stream.is_some()).count();
        let oldest = (open > MAX_OPEN_STREAMS)
            .then(|| {
                table
                    .iter()
                    .filter(|(_, state)| state.stream.is_some())
                    .min_by_key(|(_, state)| state.last_used)
                    .map(|(&output, _)| output)
            })
            .flatten();
        (replaced, oldest.and_then(|output| table.remove(&output)))
    };
    drop(dropped);
    opened
}

fn open_output_stream(output: Id, item: Id) -> bool {
    let Some((path, track_id, _)) = resolve_item_source(item, 0.0) else {
        return false;
    };
    open_output_stream_for(output, item, &path, track_id)
}

fn ensure_output_stream(output: Id) -> bool {
    let item = property_get(output, ITEM).unwrap_or(0) as Id;
    if item == 0 {
        return false;
    }
    open_output_stream(output, item)
}

fn close_output_stream(output: Id) {
    let removed = output_streams().as_mut().and_then(|table| table.remove(&output));
    drop(removed);
    super::composed_output::close(output);
}

extern "C" fn init_with_settings(this: Id, _: Sel, settings: Id) -> Id {
    property_set_object(this, "outputSettings", settings);
    this
}

/// The attached item's current time; `kCMTimeInvalid` with no item.
extern "C" fn item_time_for_host_time(this: Id, _: Sel, host_time: f64) -> CmTime {
    if !host_time.is_finite() || host_time < 0.0 {
        return CmTime::INVALID;
    }
    item_time_for_machine_time(this, 0, (host_time * 1e9) as i64)
}

extern "C" fn item_time_for_machine_time(this: Id, _: Sel, machine_time: i64) -> CmTime {
    let Some(item) = property_get(this, ITEM).filter(|&item| item != 0) else {
        return CmTime::INVALID;
    };
    super::video_player::item_time_at_host(item as Id, machine_time.max(0) as u64)
}

/// The picture to show now, as a pixel buffer to let go of; `None` when it was handed out before.
pub fn newest_video_frame(output: Id) -> Option<Id> {
    let time = item_time_for_machine_time(output, 0, crate::apple_system::mach::now_nanos() as i64);
    let buffer = has_new_buffer(output, 0, time).then(|| copy_buffer(output, 0, time, std::ptr::null_mut()))?;
    (buffer != 0).then_some(buffer)
}

extern "C" fn has_new_buffer(this: Id, _: Sel, time: CmTime) -> bool {
    if !time.is_numeric() {
        return false;
    }
    let item = property_get(this, ITEM).unwrap_or(0) as Id;
    let target_seconds = time.seconds().max(0.0);
    if let Some(answer) = super::streaming::has_new_picture(this, item) {
        return answer;
    }
    let video_composition = property_get(item, "videoComposition").unwrap_or(0) as Id;
    if video_composition != 0 {
        return super::composed_output::has_new(this, item, video_composition, target_seconds);
    }
    let Some((path, track_id, source_seconds)) = resolve_item_source(item, target_seconds) else {
        return false;
    };
    if !open_output_stream_for(this, item, &path, track_id) {
        return false;
    }
    let guard = output_streams();
    let Some(state) = guard.as_ref().and_then(|table| table.get(&this)) else {
        return false;
    };
    let Some(sample_index) = state
        .stream
        .as_ref()
        .and_then(|stream| stream.track.sample_index_at_time(source_seconds))
    else {
        return false;
    };
    state.last_delivered_sample != Some(sample_index)
}

/// Decodes and returns a retained `CVPixelBuffer` for `time`, writing its PTS to `shown_at`.
extern "C" fn copy_buffer(this: Id, _: Sel, time: CmTime, shown_at: *mut CmTime) -> Id {
    if !time.is_numeric() {
        return 0;
    }
    let item = property_get(this, ITEM).unwrap_or(0) as Id;
    let target_seconds = time.seconds().max(0.0);
    if let Some(picture) = super::streaming::copy_picture(this, item) {
        let Some((pixel_buffer, seconds)) = picture else {
            return 0;
        };
        if !shown_at.is_null() {
            unsafe { *shown_at = time_from_seconds(seconds, 600) };
        }
        return pixel_buffer;
    }
    let video_composition = property_get(item, "videoComposition").unwrap_or(0) as Id;
    if video_composition != 0 {
        let asset = property_get(item, "asset").unwrap_or(0) as Id;
        let pixel_buffer = super::composed_output::copy(this, item, asset, video_composition, target_seconds);
        if pixel_buffer != 0 && !shown_at.is_null() {
            unsafe { *shown_at = time_from_seconds(target_seconds, 600) };
        }
        return pixel_buffer;
    }
    let Some((path, track_id, source_seconds)) = resolve_item_source(item, target_seconds) else {
        return 0;
    };
    if !open_output_stream_for(this, item, &path, track_id) {
        return 0;
    }
    let is_remapped = (source_seconds - target_seconds).abs() > 1e-4;
    let decoded = {
        let mut guard = output_streams();
        let Some(state) = guard.as_mut().and_then(|table| table.get_mut(&this)) else {
            return 0;
        };
        let Some(stream) = state.stream.as_mut() else {
            return 0;
        };
        let target_sample = stream.track.sample_index_at_time(source_seconds);
        let result = stream.frame_at_seconds(source_seconds);
        if result.is_some() {
            state.last_delivered_sample = target_sample;
        }
        result
    };
    let Some((frame, display_time)) = decoded else {
        return 0;
    };
    let settings = property_get(this, "outputSettings").unwrap_or(0) as Id;
    let pixel_format = requested_pixel_format(settings);
    let Some(pixel_buffer) = pixel_buffer_from_frame(&frame, pixel_format) else {
        return 0;
    };
    if !shown_at.is_null() {
        let final_time = if is_remapped {
            time_from_seconds(target_seconds, 600)
        } else {
            display_time
        };
        unsafe { *shown_at = final_time };
    }
    pixel_buffer
}

extern "C" fn set_delegate_and_queue(this: Id, selector: Sel, delegate: Id, queue: Id) {
    set_delegate(this, selector, delegate);
    set_delegate_queue(this, selector, queue);
}

/// Tells the delegate, on its queue, once frames can be read from the attached item.
extern "C" fn request_notification(this: Id, _: Sel, _interval: f64) {
    if !ensure_output_stream(this) {
        return;
    }
    let target_delegate = property_get(this, "delegate").unwrap_or(0) as Id;
    if target_delegate == 0 || !runtime::responds(target_delegate, "outputMediaDataWillChange:") {
        return;
    }
    // Both stay alive until the message has been sent.
    counted::retain(this);
    counted::retain(target_delegate);
    let notify = move || {
        runtime::send(target_delegate, "outputMediaDataWillChange:", &[this]);
        counted::release(target_delegate);
        counted::release(this);
    };
    match property_get(this, "delegateQueue").unwrap_or(0) as usize {
        0 => run_loop::post(run_loop::Work::Native(Box::new(notify))),
        queue => send_copied(queue, closure_block(Box::new(notify))),
    }
}

fn attached(item: Id) -> Vec<Id> {
    property_get(item, OUTPUTS).map_or_else(Vec::new, |list| collections::array_items(list as Id))
}

extern "C" fn add_output(this: Id, _: Sel, output: Id) {
    let mut list = attached(this);
    if output == 0 || list.contains(&output) {
        return;
    }
    list.push(output);
    property_set_new(this, OUTPUTS, collections::array_from(&list));
    property_set(output, ITEM, this as u64);
    if runtime::is_kind_of(output, runtime::class_named("AVPlayerItemVideoOutput")) {
        let _ = open_output_stream(output, this);
    } else {
        super::legible_output::attach_output(output, this);
    }
}

extern "C" fn remove_output(this: Id, _: Sel, output: Id) {
    let mut list = attached(this);
    list.retain(|&existing| existing != output);
    property_set_new(this, OUTPUTS, collections::array_from(&list));
    if property_get(output, ITEM) == Some(this as u64) {
        property_set(output, ITEM, 0);
    }
    close_output_stream(output);
    super::legible_output::detach_output(output);
}

extern "C" fn outputs(this: Id, _: Sel) -> Id {
    collections::array_autoreleased(&attached(this))
}
