//! `AVPlayerItemVideoOutput`, delivering decoded `CVPixelBuffer` video frames to games.
//!
//! Used by `super::register` so games rendering movies onto OpenGL ES or Metal textures via
//! `AVPlayerItemVideoOutput` and `CVOpenGLESTextureCache` receive real decoded H.264/HEVC frames
//! from local MP4/MOV assets.
//!
//! Uses `crate::apple::core_data::{collections, run_loop, string}`, `crate::apple::shared`,
//! `crate::apple::media::{core_video, video_toolbox}`, `runtime`, and the queues of
//! `crate::apple_system::mach`.
//!
//! Main parts, in order: property-key constants and active output table, `OutputVideoState`,
//! `register`, stream lifecycle helpers, output Objective-C methods, and `AVPlayerItem` attachment
//! methods.

use crate::apple::core_data::{collections, run_loop, string};
use crate::apple::media::core_video::CmTime;
use crate::apple::media::video_toolbox::{pixel_buffer_from_frame, requested_pixel_format, VideoStream};
use crate::apple::shared::counted;
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::{define_property, property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};
use crate::apple_system::mach::{closure_block, send_copied};
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard};

/// The item an output is attached to, unretained.
const ITEM: &str = "outputItem";
/// The array of outputs attached to an item.
const OUTPUTS: &str = "videoOutputs";
const BOOL_BYTE_MASK: usize = 0xFF;
/// Outputs keeping a file and decoder open at once. Games drop outputs without removing them,
/// and phones have few hardware decoders; a closed output reopens when it is asked again.
const MAX_OPEN_STREAMS: usize = 4;

static OUTPUT_STREAMS: Mutex<Option<HashMap<Id, OutputVideoState>>> = Mutex::new(None);

struct OutputVideoState {
    item: Id,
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

fn item_file_path(item: Id) -> Option<String> {
    if item == 0 {
        return None;
    }
    let asset = property_get(item, "asset").unwrap_or(0) as Id;
    if asset == 0 {
        return None;
    }
    let url = property_get(asset, "url").unwrap_or(0) as Id;
    if url == 0 || runtime::send(url, "isFileURL", &[]) & BOOL_BYTE_MASK == 0 {
        return None;
    }
    let path = string::get(runtime::send(url, "path", &[]));
    (!path.is_empty()).then_some(path)
}

fn output_streams() -> MutexGuard<'static, Option<HashMap<Id, OutputVideoState>>> {
    OUTPUT_STREAMS.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn open_output_stream(output: Id, item: Id) -> bool {
    let now = USE_CLOCK.fetch_add(1, Ordering::Relaxed);
    if let Some(state) = output_streams().as_mut().and_then(|table| table.get_mut(&output)) {
        if state.item == item {
            state.last_used = now;
            return state.stream.is_some();
        }
    }
    let Some(path) = item_file_path(item) else {
        return false;
    };
    let stream = VideoStream::open(&path, None, true)
        .map_err(|error| crate::log!("AVPlayerItemVideoOutput: could not open video stream for {path}: {error}"))
        .ok();
    let opened = stream.is_some();
    let state = OutputVideoState {
        item,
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
    // Closing decoders takes time; it happens after the table is free again.
    drop(dropped);
    opened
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
}

extern "C" fn init_with_settings(this: Id, _: Sel, settings: Id) -> Id {
    property_set_object(this, "outputSettings", settings);
    this
}

/// The attached item's current time; `kCMTimeInvalid` with no item.
fn item_time(output: Id) -> CmTime {
    let Some(item) = property_get(output, ITEM).filter(|&item| item != 0) else {
        return CmTime::INVALID;
    };
    let selector = runtime::sel("currentTime");
    match runtime::imp_for(item as Id, selector) {
        Some(implementation) => {
            let current: extern "C" fn(Id, Sel) -> CmTime = unsafe { std::mem::transmute(implementation) };
            current(item as Id, selector)
        }
        None => CmTime::INVALID,
    }
}

extern "C" fn item_time_for_host_time(this: Id, _: Sel, _host_time: f64) -> CmTime {
    item_time(this)
}

extern "C" fn item_time_for_machine_time(this: Id, _: Sel, _machine_time: i64) -> CmTime {
    item_time(this)
}

/// The picture to show now, as a pixel buffer to let go of; `None` when it was handed out before.
pub fn newest_video_frame(output: Id) -> Option<Id> {
    let time = item_time(output);
    let buffer = has_new_buffer(output, 0, time).then(|| copy_buffer(output, 0, time, std::ptr::null_mut()))?;
    (buffer != 0).then_some(buffer)
}

extern "C" fn has_new_buffer(this: Id, _: Sel, time: CmTime) -> bool {
    if !time.is_numeric() || !ensure_output_stream(this) {
        return false;
    }
    let guard = output_streams();
    let Some(state) = guard.as_ref().and_then(|table| table.get(&this)) else {
        return false;
    };
    let Some(sample_index) = state
        .stream
        .as_ref()
        .and_then(|stream| stream.track.sample_index_at_time(time.seconds().max(0.0)))
    else {
        return false;
    };
    state.last_delivered_sample != Some(sample_index)
}

/// Decodes and returns a retained `CVPixelBuffer` for `time`, writing its PTS to `shown_at`.
extern "C" fn copy_buffer(this: Id, _: Sel, time: CmTime, shown_at: *mut CmTime) -> Id {
    if !time.is_numeric() || !ensure_output_stream(this) {
        return 0;
    }
    let target_seconds = time.seconds().max(0.0);
    let decoded = {
        let mut guard = output_streams();
        let Some(state) = guard.as_mut().and_then(|table| table.get_mut(&this)) else {
            return 0;
        };
        let Some(stream) = state.stream.as_mut() else {
            return 0;
        };
        let target_sample = stream.track.sample_index_at_time(target_seconds);
        let result = stream.frame_at_seconds(target_seconds);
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
        unsafe { *shown_at = display_time };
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
    property_set_object(this, OUTPUTS, collections::array_from(&list));
    property_set(output, ITEM, this as u64);
    let _ = open_output_stream(output, this);
}

extern "C" fn remove_output(this: Id, _: Sel, output: Id) {
    let mut list = attached(this);
    list.retain(|&existing| existing != output);
    property_set_object(this, OUTPUTS, collections::array_from(&list));
    if property_get(output, ITEM) == Some(this as u64) {
        property_set(output, ITEM, 0);
    }
    close_output_stream(output);
}

extern "C" fn outputs(this: Id, _: Sel) -> Id {
    collections::array_autoreleased(&attached(this))
}
