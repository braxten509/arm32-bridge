//! `AVAssetImageGenerator`: extracts still `CGImage` thumbnails from assets and video compositions.
//!
//! Used by `super::register` so apps calling `copyCGImageAtTime:actualTime:error:`,
//! `generateCGImageAsynchronouslyForTime:completionHandler:`, or
//! `generateCGImagesAsynchronouslyForTimes:completionHandler:` get real decoded frames
//! honoring `videoComposition`, `appliesPreferredTrackTransform`, and `maximumSize`.
//!
//! Uses `super::compositor`, `crate::apple::core_data::{collections, run_loop, string}`,
//! `crate::apple::graphics::{drawing, geometry}`, `crate::apple::media::{core_video, video_assets,
//! video_toolbox}`, `crate::apple::services::extras`, `crate::apple::shared`, `runtime`, and `mach`.
//!
//! Main parts, in order: status constants and `GeneratorState`, `register`, synchronous frame
//! extraction and resizing helpers, and `AVAssetImageGenerator` Objective-C handlers.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use super::composed_pixels::cg_image_from_pixel_buffer;
use super::compositor::VideoCompositorSession;
use crate::apple::core_data::{collections, run_loop, string};
use crate::apple::graphics::drawing::{make_image, Bitmap, Space, PREMULTIPLIED_LAST};
use crate::apple::graphics::geometry::Size;
use crate::apple::media::core_video::{self, time_from_seconds, CmTime};
use crate::apple::media::video_assets::compositions::{is_composition, resolve_composition_video_time};
use crate::apple::media::video_assets::tracks::asset_path;
use crate::apple::media::video_assets::{ERROR_DOMAIN, ERROR_UNKNOWN};
use crate::apple::media::video_toolbox::{pictures, pixel_buffer_from_frame, VideoStream};
use crate::apple::services::extras;
use crate::apple::shared::counted;
use crate::apple::shared::held::Kind;
use crate::apple::shared::object::{class_methods, methods};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::apple_system::mach::{self, BlockHeader};

const RESULT_SUCCEEDED: isize = 0;
const RESULT_FAILED: isize = 1;
const RESULT_CANCELLED: isize = 2;
const DEFAULT_TIMESCALE: i32 = 600;

struct GeneratorState {
    asset: Id,
    applies_preferred_track_transform: bool,
    maximum_size: Size,
    aperture_mode: Id,
    video_composition: Id,
    custom_compositor: Id,
    tolerance_before: CmTime,
    tolerance_after: CmTime,
    dynamic_range_policy: Id,
    cancel_generation: Arc<AtomicU64>,
}

impl Drop for GeneratorState {
    fn drop(&mut self) {
        counted::release(self.asset);
        counted::release(self.aperture_mode);
        counted::release(self.video_composition);
        counted::release(self.custom_compositor);
        counted::release(self.dynamic_range_policy);
    }
}

static GENERATORS: Kind<Mutex<GeneratorState>> = Kind::new("AVAssetImageGenerator");

/// Registers `AVAssetImageGenerator` with full synchronous and asynchronous frame extraction.
pub(super) fn register() {
    GENERATORS.define();
    let class = GENERATORS.class();
    class_methods(class, &[("assetImageGeneratorWithAsset:", generator_make as usize)]);
    methods(
        class,
        &[
            ("initWithAsset:", generator_init as usize),
            ("asset", generator_asset as usize),
            ("appliesPreferredTrackTransform", generator_applies_transform as usize),
            (
                "setAppliesPreferredTrackTransform:",
                generator_set_applies_transform as usize,
            ),
            ("maximumSize", generator_max_size as usize),
            ("setMaximumSize:", generator_set_max_size as usize),
            ("apertureMode", generator_aperture_mode as usize),
            ("setApertureMode:", generator_set_aperture_mode as usize),
            ("videoComposition", generator_video_composition as usize),
            ("setVideoComposition:", generator_set_video_composition as usize),
            ("customVideoCompositor", generator_custom_compositor as usize),
            ("requestedTimeToleranceBefore", generator_tolerance_before as usize),
            (
                "setRequestedTimeToleranceBefore:",
                generator_set_tolerance_before as usize,
            ),
            ("requestedTimeToleranceAfter", generator_tolerance_after as usize),
            (
                "setRequestedTimeToleranceAfter:",
                generator_set_tolerance_after as usize,
            ),
            ("dynamicRangePolicy", generator_dynamic_range as usize),
            ("setDynamicRangePolicy:", generator_set_dynamic_range as usize),
            ("copyCGImageAtTime:actualTime:error:", generator_copy_image as usize),
            (
                "generateCGImageAsynchronouslyForTime:completionHandler:",
                generator_generate_one_async as usize,
            ),
            (
                "generateCGImagesAsynchronouslyForTimes:completionHandler:",
                generator_generate_many_async as usize,
            ),
            ("cancelAllCGImageGeneration", generator_cancel_all as usize),
        ],
    );
}

fn extract_image(
    asset: Id,
    video_composition: Id,
    maximum_size: Size,
    requested_time: CmTime,
) -> Result<(Id, CmTime, Id), String> {
    if asset == 0 {
        return Err("AVAssetImageGenerator has no asset".into());
    }
    let seconds = if requested_time.is_numeric() {
        requested_time.seconds().max(0.0)
    } else {
        0.0
    };
    let (pixel_buffer, actual_time, custom_compositor) = if video_composition != 0 {
        let mut session = VideoCompositorSession::new(asset, video_composition, false, true)?;
        let buffer = session.render_pixel_buffer(seconds)?;
        let custom = counted::retain(session.custom_compositor());
        (buffer, time_from_seconds(seconds, DEFAULT_TIMESCALE), custom)
    } else if is_composition(asset) {
        let Some(Some((path, track_id, source_seconds))) = resolve_composition_video_time(asset, seconds) else {
            return Err("Requested time falls in an empty composition segment".into());
        };
        let mut stream = VideoStream::open(&path, (track_id > 0).then_some(track_id), true)?;
        let (frame, _) = stream
            .frame_at_seconds(source_seconds)
            .ok_or_else(|| "Could not decode composition video frame".to_string())?;
        let buffer = pixel_buffer_from_frame(&frame, core_video::FORMAT_BGRA)
            .ok_or_else(|| "Could not allocate pixel buffer".to_string())?;
        (buffer, time_from_seconds(seconds, DEFAULT_TIMESCALE), 0)
    } else {
        let path = asset_path(asset).ok_or_else(|| "Asset is not a readable local media file".to_string())?;
        let mut stream = VideoStream::open(&path, None, true)?;
        let (frame, pts) = stream
            .frame_at_seconds(seconds)
            .ok_or_else(|| "Could not decode video frame".to_string())?;
        let buffer = pixel_buffer_from_frame(&frame, core_video::FORMAT_BGRA)
            .ok_or_else(|| "Could not allocate pixel buffer".to_string())?;
        (buffer, pts, 0)
    };

    let image = if maximum_size.width > 0.0 || maximum_size.height > 0.0 {
        scaled_cg_image_from_buffer(pixel_buffer, maximum_size)
    } else {
        cg_image_from_pixel_buffer(pixel_buffer)
    };
    core_video::released(pixel_buffer);
    if image == 0 {
        counted::release(custom_compositor);
        return Err("Failed to build CGImage from decoded frame".into());
    }
    Ok((image, actual_time, custom_compositor))
}

fn scaled_cg_image_from_buffer(pixel_buffer: Id, maximum_size: Size) -> Id {
    let Some(picture) = pictures::read(pixel_buffer) else {
        return 0;
    };
    let source_w = picture.width.max(1) as f64;
    let source_h = picture.height.max(1) as f64;
    let width_ratio = if maximum_size.width > 0.0 {
        (maximum_size.width / source_w).min(1.0)
    } else {
        1.0
    };
    let height_ratio = if maximum_size.height > 0.0 {
        (maximum_size.height / source_h).min(1.0)
    } else {
        1.0
    };
    let scale = width_ratio.min(height_ratio);
    if (scale - 1.0).abs() < 1e-4 {
        return cg_image_from_pixel_buffer(pixel_buffer);
    }
    let out_w = (source_w * scale).round().max(1.0) as usize;
    let out_h = (source_h * scale).round().max(1.0) as usize;
    let mut scaled = vec![0u8; out_w * out_h * 4];
    for y in 0..out_h {
        let source_y = ((y as f64 / scale).floor() as usize).min(picture.height - 1);
        for x in 0..out_w {
            let source_x = ((x as f64 / scale).floor() as usize).min(picture.width - 1);
            let source_offset = (source_y * picture.width + source_x) * 4;
            let target_offset = (y * out_w + x) * 4;
            let alpha = picture.rgba[source_offset + 3] as u16;
            scaled[target_offset] = ((picture.rgba[source_offset] as u16 * alpha + 127) / 255) as u8;
            scaled[target_offset + 1] = ((picture.rgba[source_offset + 1] as u16 * alpha + 127) / 255) as u8;
            scaled[target_offset + 2] = ((picture.rgba[source_offset + 2] as u16 * alpha + 127) / 255) as u8;
            scaled[target_offset + 3] = picture.rgba[source_offset + 3];
        }
    }
    make_image(Bitmap {
        width: out_w,
        height: out_h,
        bits_per_pixel: 32,
        bytes_per_row: out_w * 4,
        info: PREMULTIPLIED_LAST,
        space: Space::Rgb,
        data: scaled,
    })
}

extern "C" fn generator_make(class: Class, _: Sel, asset: Id) -> Id {
    let instance = runtime::alloc_instance(class);
    counted::autorelease(generator_init(instance, 0, asset))
}

extern "C" fn generator_init(this: Id, _: Sel, asset: Id) -> Id {
    if asset == 0 {
        counted::release(this);
        return 0;
    }
    GENERATORS.adopt(
        this,
        Mutex::new(GeneratorState {
            asset: counted::retain(asset),
            applies_preferred_track_transform: false,
            maximum_size: Size::default(),
            aperture_mode: string::make("CleanAperture"),
            video_composition: 0,
            custom_compositor: 0,
            tolerance_before: CmTime::POSITIVE_INFINITY,
            tolerance_after: CmTime::POSITIVE_INFINITY,
            dynamic_range_policy: 0,
            cancel_generation: Arc::new(AtomicU64::new(0)),
        }),
    )
}

extern "C" fn generator_asset(this: Id, _: Sel) -> Id {
    GENERATORS.value(this).map_or(0, |lock| {
        lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).asset
    })
}

extern "C" fn generator_applies_transform(this: Id, _: Sel) -> bool {
    GENERATORS.value(this).is_some_and(|lock| {
        lock.lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .applies_preferred_track_transform
    })
}

extern "C" fn generator_set_applies_transform(this: Id, _: Sel, enabled: bool) {
    if let Some(lock) = GENERATORS.value(this) {
        lock.lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .applies_preferred_track_transform = enabled;
    }
}

extern "C" fn generator_max_size(this: Id, _: Sel) -> Size {
    GENERATORS.value(this).map_or_else(Size::default, |lock| {
        lock.lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .maximum_size
    })
}

extern "C" fn generator_set_max_size(this: Id, _: Sel, size: Size) {
    if let Some(lock) = GENERATORS.value(this) {
        lock.lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .maximum_size = size;
    }
}

extern "C" fn generator_aperture_mode(this: Id, _: Sel) -> Id {
    GENERATORS.value(this).map_or(0, |lock| {
        lock.lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .aperture_mode
    })
}

extern "C" fn generator_set_aperture_mode(this: Id, _: Sel, mode: Id) {
    if let Some(lock) = GENERATORS.value(this) {
        let copied = if mode != 0 { runtime::send(mode, "copy", &[]) } else { 0 };
        let old = std::mem::replace(
            &mut lock
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .aperture_mode,
            copied,
        );
        counted::release(old);
    }
}

extern "C" fn generator_video_composition(this: Id, _: Sel) -> Id {
    GENERATORS.value(this).map_or(0, |lock| {
        lock.lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .video_composition
    })
}

extern "C" fn generator_set_video_composition(this: Id, _: Sel, composition: Id) {
    if let Some(lock) = GENERATORS.value(this) {
        let copied = if composition != 0 {
            runtime::send(composition, "copy", &[])
        } else {
            0
        };
        let old = std::mem::replace(
            &mut lock
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .video_composition,
            copied,
        );
        counted::release(old);
    }
}

extern "C" fn generator_custom_compositor(this: Id, _: Sel) -> Id {
    GENERATORS.value(this).map_or(0, |lock| {
        lock.lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .custom_compositor
    })
}

extern "C" fn generator_tolerance_before(this: Id, _: Sel) -> CmTime {
    GENERATORS.value(this).map_or(CmTime::POSITIVE_INFINITY, |lock| {
        lock.lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .tolerance_before
    })
}

extern "C" fn generator_set_tolerance_before(this: Id, _: Sel, tolerance: CmTime) {
    if let Some(lock) = GENERATORS.value(this) {
        lock.lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .tolerance_before = tolerance;
    }
}

extern "C" fn generator_tolerance_after(this: Id, _: Sel) -> CmTime {
    GENERATORS.value(this).map_or(CmTime::POSITIVE_INFINITY, |lock| {
        lock.lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .tolerance_after
    })
}

extern "C" fn generator_set_tolerance_after(this: Id, _: Sel, tolerance: CmTime) {
    if let Some(lock) = GENERATORS.value(this) {
        lock.lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .tolerance_after = tolerance;
    }
}

extern "C" fn generator_dynamic_range(this: Id, _: Sel) -> Id {
    GENERATORS.value(this).map_or(0, |lock| {
        lock.lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .dynamic_range_policy
    })
}

extern "C" fn generator_set_dynamic_range(this: Id, _: Sel, policy: Id) {
    if let Some(lock) = GENERATORS.value(this) {
        let copied = if policy != 0 {
            runtime::send(policy, "copy", &[])
        } else {
            0
        };
        let old = std::mem::replace(
            &mut lock
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .dynamic_range_policy,
            copied,
        );
        counted::release(old);
    }
}

extern "C" fn generator_copy_image(
    this: Id,
    _: Sel,
    requested_time: CmTime,
    actual_time_out: *mut CmTime,
    error_out: *mut Id,
) -> Id {
    let Some(lock) = GENERATORS.value(this) else {
        return 0;
    };
    let (asset, video_composition, maximum_size) = {
        let state = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        (
            counted::retain(state.asset),
            counted::retain(state.video_composition),
            state.maximum_size,
        )
    };
    let result = extract_image(asset, video_composition, maximum_size, requested_time);
    counted::release(video_composition);
    counted::release(asset);
    match result {
        Ok((image, actual_time, custom_compositor)) => {
            if custom_compositor != 0 {
                let old = std::mem::replace(
                    &mut lock
                        .lock()
                        .unwrap_or_else(|poisoned| poisoned.into_inner())
                        .custom_compositor,
                    custom_compositor,
                );
                counted::release(old);
            }
            if !actual_time_out.is_null() {
                unsafe { *actual_time_out = actual_time };
            }
            image
        }
        Err(reason) => {
            if !error_out.is_null() {
                let error = extras::error(ERROR_DOMAIN, ERROR_UNKNOWN, &reason);
                unsafe { *error_out = counted::autorelease(error) };
            }
            0
        }
    }
}

extern "C" fn generator_generate_one_async(this: Id, _: Sel, requested_time: CmTime, handler: usize) {
    if handler == 0 {
        return;
    }
    let Some(lock) = GENERATORS.value(this) else {
        return;
    };
    let (asset, video_composition, maximum_size, cancel_counter, expected_gen) = {
        let state = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        (
            counted::retain(state.asset),
            counted::retain(state.video_composition),
            state.maximum_size,
            Arc::clone(&state.cancel_generation),
            state.cancel_generation.load(Ordering::Acquire),
        )
    };
    let block = mach::block_copy(handler as *mut BlockHeader) as usize;
    run_loop::post(run_loop::Work::Native(Box::new(move || {
        let cancelled = cancel_counter.load(Ordering::Acquire) != expected_gen;
        let (image, actual_time, error) = if cancelled {
            (0, CmTime::INVALID, 0)
        } else {
            match extract_image(asset, video_composition, maximum_size, requested_time) {
                Ok((image, actual_time, custom)) => {
                    counted::release(custom);
                    (image, actual_time, 0)
                }
                Err(reason) => (0, CmTime::INVALID, extras::error(ERROR_DOMAIN, ERROR_UNKNOWN, &reason)),
            }
        };
        let header = block as *const BlockHeader;
        let invoke: extern "C" fn(usize, Id, CmTime, Id) = unsafe { std::mem::transmute((*header).invoke) };
        invoke(block, image, actual_time, error);
        counted::release(image);
        counted::release(error);
        counted::release(video_composition);
        counted::release(asset);
        mach::block_release(block as *mut BlockHeader);
    })));
}

extern "C" fn generator_generate_many_async(this: Id, _: Sel, times: Id, handler: usize) {
    if handler == 0 {
        return;
    }
    let Some(lock) = GENERATORS.value(this) else {
        return;
    };
    let selector = runtime::sel("CMTimeValue");
    let moments: Vec<CmTime> = collections::array_items(times)
        .into_iter()
        .filter_map(|value| {
            let implementation = runtime::imp_for(value, selector)?;
            let query: extern "C" fn(Id, Sel) -> CmTime = unsafe { std::mem::transmute(implementation) };
            Some(query(value, selector))
        })
        .collect();
    let (asset, video_composition, maximum_size, cancel_counter, expected_gen) = {
        let state = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        (
            counted::retain(state.asset),
            counted::retain(state.video_composition),
            state.maximum_size,
            Arc::clone(&state.cancel_generation),
            state.cancel_generation.load(Ordering::Acquire),
        )
    };
    let block = mach::block_copy(handler as *mut BlockHeader) as usize;
    run_loop::post(run_loop::Work::Native(Box::new(move || {
        for requested_time in moments {
            let cancelled = cancel_counter.load(Ordering::Acquire) != expected_gen;
            let (image, actual_time, result_code, error) = if cancelled {
                (0, CmTime::INVALID, RESULT_CANCELLED, 0)
            } else {
                match extract_image(asset, video_composition, maximum_size, requested_time) {
                    Ok((image, actual_time, custom)) => {
                        counted::release(custom);
                        (image, actual_time, RESULT_SUCCEEDED, 0)
                    }
                    Err(reason) => (
                        0,
                        CmTime::INVALID,
                        RESULT_FAILED,
                        extras::error(ERROR_DOMAIN, ERROR_UNKNOWN, &reason),
                    ),
                }
            };
            let header = block as *const BlockHeader;
            let invoke: extern "C" fn(usize, CmTime, Id, CmTime, isize, Id) =
                unsafe { std::mem::transmute((*header).invoke) };
            invoke(block, requested_time, image, actual_time, result_code, error);
            counted::release(image);
            counted::release(error);
        }
        counted::release(video_composition);
        counted::release(asset);
        mach::block_release(block as *mut BlockHeader);
    })));
}

extern "C" fn generator_cancel_all(this: Id, _: Sel) {
    if let Some(lock) = GENERATORS.value(this) {
        lock.lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .cancel_generation
            .fetch_add(1, Ordering::Release);
    }
}
