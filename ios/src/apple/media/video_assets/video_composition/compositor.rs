//! Draws the frames of a video composition.
//!
//! By instructions, Core Image handlers or a custom compositor, with the Core Animation tool;
//! also behind `AVAssetReaderVideoCompositionOutput`.
//!
//! Used by `super::{export_session, image_generator, mod}`, `crate::apple::media::video_assets::reader`,
//! and `crate::apple::media::media::composition_layer`.
//!
//! Uses `super::{composed_pixels, instructions, requests, CompositionSnapshot}`, the composed
//! tracks and assets, Video Toolbox streams and the runtime.
//!
//! Main parts, in order: `VideoCompositorSession`, `VideoCompositionReader` and asset readings. Pixel work is in `super::composed_pixels`.

use std::collections::HashMap;

use super::composed_pixels::{
    apply_post_processing_layers, composite_rgba_layer, fill_surface, render_layer_to_bgra_buffer,
    rgba_surface_to_bgra_buffer, RgbaSurface,
};
use super::instructions::{
    evaluate_instruction, read_instruction_source_tracks, read_instruction_time_range, EvaluatedLayer,
};
use super::requests::{
    allocate_bgra_pixel_buffer, frame_size, make_async_request, make_filter_request, make_render_context,
    wait_async_request, wait_filter_request,
};
use super::{snapshot_composition, AnimationToolKind, CompositionSnapshot};
use crate::apple::graphics::drawing;
use crate::apple::graphics::geometry::{Size, Transform};
use crate::apple::media::core_video::{self, time_from_seconds, CmTime, CmTimeRange};
use crate::apple::media::video_assets::compositions::{
    composition_duration_seconds, composition_video_track_ids, is_composition, resolve_composition_video_time_for_track,
};
use crate::apple::media::video_assets::tracks::{asset_path, asset_tracks, track_of};
use crate::apple::media::video_assets::VIDEO;
use crate::apple::media::video_toolbox::{pictures, pixel_buffer_from_frame, VideoStream};
use crate::apple::shared::counted;
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::apple_system::mach::BlockHeader;

const DEFAULT_TIMESCALE: i32 = 600;

/// Reusable single-frame video composition renderer for an `(asset, video_composition)` pair.
pub(in crate::apple::media) struct VideoCompositorSession {
    asset: Id,
    video_composition: Id,
    snapshot: CompositionSnapshot,
    streams: HashMap<(String, Option<i32>), Option<VideoStream>>,
    custom_compositor: Id,
    render_context: Id,
    apply_animation_tool: bool,
}

impl Drop for VideoCompositorSession {
    fn drop(&mut self) {
        if self.custom_compositor != 0
            && runtime::responds(self.custom_compositor, "cancelAllPendingVideoCompositionRequests")
        {
            runtime::send(self.custom_compositor, "cancelAllPendingVideoCompositionRequests", &[]);
        }
        counted::release(self.custom_compositor);
        counted::release(self.render_context);
        counted::release(self.video_composition);
        counted::release(self.asset);
    }
}

impl VideoCompositorSession {
    /// Creates a new compositor session for `asset` and `video_composition`.
    pub(in crate::apple::media) fn new(
        asset: Id,
        video_composition: Id,
        apply_animation_tool: bool,
        high_quality: bool,
    ) -> Result<Self, String> {
        let Some(snapshot) = snapshot_composition(video_composition) else {
            return Err("Invalid AVVideoComposition".into());
        };
        let render_size = effective_render_size(asset, snapshot.render_size);
        let render_context = make_render_context(render_size, snapshot.render_scale, high_quality, video_composition);
        let custom_compositor = instantiate_custom_compositor(snapshot.custom_compositor_class, render_context);
        Ok(Self {
            asset: counted::retain(asset),
            video_composition: counted::retain(video_composition),
            snapshot,
            streams: HashMap::new(),
            custom_compositor,
            render_context,
            apply_animation_tool,
        })
    }

    /// Returns the instantiated custom `AVVideoCompositing` object, or 0 if built-in compositing is used.
    pub(in crate::apple::media) fn custom_compositor(&self) -> Id {
        self.custom_compositor
    }

    /// Returns the output pixel dimensions `(width, height)` after applying `renderScale`.
    pub(in crate::apple::media) fn output_dimensions(&self) -> Result<(usize, usize), String> {
        let base = effective_render_size(self.asset, self.snapshot.render_size);
        let scale = f64::from(self.snapshot.render_scale.max(0.01));
        frame_size(base.width * scale, base.height * scale)
            .ok_or_else(|| "The render size is too large for a picture".to_string())
    }

    /// Returns the configured frame duration in seconds (defaulting to 1/30 s).
    pub(in crate::apple::media) fn frame_duration_seconds(&self) -> f64 {
        let duration = self.snapshot.frame_duration.seconds();
        if duration.is_finite() && duration > 1e-4 {
            duration
        } else {
            1.0 / 30.0
        }
    }

    /// Renders a single composed BGRA `CVPixelBuffer` (+1 retained) at `seconds`.
    pub(in crate::apple::media) fn render_pixel_buffer(&mut self, seconds: f64) -> Result<Id, String> {
        let clamped_time = seconds.max(0.0);
        let composition_time = time_from_seconds(clamped_time, DEFAULT_TIMESCALE);
        let (out_width, out_height) = self.output_dimensions()?;
        let scale = f64::from(self.snapshot.render_scale.max(0.01));
        // Time no instruction covers is an empty, black picture.
        let gap = !self.snapshot.instructions.is_empty() && self.find_instruction(clamped_time).is_none();

        let composed_buffer = if gap {
            rgba_surface_to_bgra_buffer(&black_surface(out_width, out_height))
        } else if self.snapshot.ci_filter_block != 0 {
            self.render_with_ci_filter(clamped_time, composition_time, out_width, out_height)?
        } else if self.custom_compositor != 0 {
            self.render_with_custom_compositor(clamped_time, composition_time, out_width, out_height)?
        } else {
            self.render_with_instructions(clamped_time, out_width, out_height, scale)?
        };
        if composed_buffer == 0 {
            return Err("No memory for a composed frame".into());
        }

        if self.apply_animation_tool {
            if let Some(AnimationToolKind::PostProcessing {
                animation_layer,
                video_layers,
            }) = self.snapshot.animation_tool.as_ref()
            {
                let overlaid = apply_post_processing_layers(
                    composed_buffer,
                    *animation_layer,
                    video_layers,
                    out_width,
                    out_height,
                );
                core_video::released(composed_buffer);
                if overlaid == 0 {
                    return Err("The animation tool's layers could not be drawn".into());
                }
                return Ok(overlaid);
            }
        }
        Ok(composed_buffer)
    }

    /// The instruction whose time range, without its end, holds `seconds`.
    fn find_instruction(&self, seconds: f64) -> Option<Id> {
        self.snapshot.instructions.iter().copied().find(|&instruction| {
            let range = read_instruction_time_range(instruction);
            // A duration may be endless; anything else that is no number covers nothing.
            let (start, length) = (range.start.seconds(), range.duration.seconds());
            start.is_finite() && seconds + 1e-4 >= start.max(0.0) && seconds + 1e-4 < start.max(0.0) + length
        })
    }

    fn decode_track_pixel_buffer(&mut self, track_id: i32, seconds: f64) -> Option<Id> {
        if self.apply_animation_tool {
            if let Some(AnimationToolKind::AdditionalLayer {
                layer,
                track_id: tool_track,
            }) = self.snapshot.animation_tool.as_ref()
            {
                if *tool_track == track_id {
                    let (width, height) = self.output_dimensions().ok()?;
                    let rendered = render_layer_to_bgra_buffer(*layer, width, height);
                    if rendered != 0 {
                        return Some(rendered);
                    }
                }
            }
        }
        let (path, wanted_track, source_seconds) = self.resolve_track_source(track_id, seconds)?;
        let key = (path.clone(), wanted_track);
        let stream_entry = self.streams.entry(key).or_insert_with(|| {
            VideoStream::open(&path, wanted_track, true)
                .map_err(|error| crate::log!("AVVideoComposition: open {path} track {wanted_track:?}: {error}"))
                .ok()
        });
        let stream = stream_entry.as_mut()?;
        let (frame, _) = stream.frame_at_seconds(source_seconds)?;
        pixel_buffer_from_frame(&frame, core_video::FORMAT_BGRA)
    }

    fn resolve_track_source(&self, track_id: i32, seconds: f64) -> Option<(String, Option<i32>, f64)> {
        if is_composition(self.asset) {
            let mapped = resolve_composition_video_time_for_track(self.asset, track_id, seconds)?;
            let (path, source_track, source_seconds) = mapped?;
            return Some((path, (source_track > 0).then_some(source_track), source_seconds));
        }
        let path = asset_path(self.asset)?;
        let wanted = (track_id > 0).then_some(track_id);
        Some((path, wanted, seconds))
    }

    fn primary_video_track_id(&self) -> i32 {
        if is_composition(self.asset) {
            return composition_video_track_ids(self.asset).into_iter().next().unwrap_or(0);
        }
        asset_tracks(self.asset)
            .into_iter()
            .filter_map(track_of)
            .find(|(_, info)| info.media == VIDEO)
            .map_or(0, |(_, info)| info.id)
    }

    fn render_with_ci_filter(
        &mut self,
        seconds: f64,
        composition_time: CmTime,
        out_width: usize,
        out_height: usize,
    ) -> Result<Id, String> {
        let track_id = self
            .find_instruction(seconds)
            .and_then(|instruction| read_instruction_source_tracks(instruction).into_iter().next())
            .unwrap_or_else(|| self.primary_video_track_id());
        let source_buffer = self
            .decode_track_pixel_buffer(track_id, seconds)
            .unwrap_or_else(|| allocate_bgra_pixel_buffer(out_width, out_height));
        let request = make_filter_request(
            source_buffer,
            composition_time,
            Size {
                width: out_width as f64,
                height: out_height as f64,
            },
        );
        core_video::released(source_buffer);
        let block = self.snapshot.ci_filter_block;
        let header = block as *const BlockHeader;
        let invoke: extern "C" fn(usize, Id) = unsafe { std::mem::transmute((*header).invoke) };
        invoke(block, request);
        let result = wait_filter_request(request);
        counted::release(request);
        result
    }

    fn render_with_custom_compositor(
        &mut self,
        seconds: f64,
        composition_time: CmTime,
        out_width: usize,
        out_height: usize,
    ) -> Result<Id, String> {
        let instruction = self.find_instruction(seconds).unwrap_or(0);
        let mut track_ids = if instruction != 0 {
            read_instruction_source_tracks(instruction)
        } else {
            Vec::new()
        };
        if track_ids.is_empty() {
            let primary = self.primary_video_track_id();
            if primary > 0 {
                track_ids.push(primary);
            }
        }
        let mut source_frames = HashMap::new();
        for &track_id in &track_ids {
            if let Some(buffer) = self.decode_track_pixel_buffer(track_id, seconds) {
                source_frames.insert(track_id, buffer);
            }
        }
        let request = make_async_request(
            self.render_context,
            composition_time,
            instruction,
            source_frames,
            track_ids,
        );
        if runtime::responds(self.custom_compositor, "startVideoCompositionRequest:") {
            runtime::send(self.custom_compositor, "startVideoCompositionRequest:", &[request]);
            let result = wait_async_request(request);
            counted::release(request);
            return result;
        }
        counted::release(request);
        Ok(allocate_bgra_pixel_buffer(out_width, out_height))
    }

    fn render_with_instructions(
        &mut self,
        seconds: f64,
        out_width: usize,
        out_height: usize,
        scale: f64,
    ) -> Result<Id, String> {
        let mut canvas = black_surface(out_width, out_height);
        let (background_rgba, layers) = match self
            .find_instruction(seconds)
            .and_then(|instruction| evaluate_instruction(instruction, seconds))
        {
            Some((background_color, layers)) => {
                let rgba = if background_color != 0 {
                    let parsed = drawing::color_rgba(background_color).unwrap_or([0.0, 0.0, 0.0, 1.0]);
                    counted::release(background_color);
                    parsed
                } else {
                    [0.0, 0.0, 0.0, 1.0]
                };
                (rgba, layers)
            }
            None => {
                let primary = self.primary_video_track_id();
                let default_layers = if primary > 0 {
                    vec![EvaluatedLayer {
                        track_id: primary,
                        opacity: 1.0,
                        transform: crate::apple::graphics::geometry::IDENTITY,
                        crop_rectangle: None,
                    }]
                } else {
                    Vec::new()
                };
                ([0.0, 0.0, 0.0, 1.0], default_layers)
            }
        };

        fill_surface(&mut canvas, background_rgba);
        // Apple's `layerInstructions` lists the top-most layer first, so paint back-to-front.
        for layer in layers.into_iter().rev() {
            if layer.opacity <= 0.001 {
                continue;
            }
            let Some(source_buffer) = self.decode_track_pixel_buffer(layer.track_id, seconds) else {
                continue;
            };
            let source_picture = pictures::read(source_buffer);
            core_video::released(source_buffer);
            let Some(picture) = source_picture else {
                continue;
            };
            let scaled_transform = Transform {
                a: layer.transform.a * scale,
                b: layer.transform.b * scale,
                c: layer.transform.c * scale,
                d: layer.transform.d * scale,
                tx: layer.transform.tx * scale,
                ty: layer.transform.ty * scale,
            };
            composite_rgba_layer(
                &mut canvas,
                &picture.rgba,
                picture.width,
                picture.height,
                scaled_transform,
                layer.opacity.clamp(0.0, 1.0),
                layer.crop_rectangle,
            );
        }
        Ok(rgba_surface_to_bgra_buffer(&canvas))
    }
}

/// Frame-by-frame reader backing `AVAssetReaderVideoCompositionOutput`.
pub(in crate::apple::media) struct VideoCompositionReader {
    session: VideoCompositorSession,
    cursor_seconds: f64,
    end_seconds: f64,
    frame_step: f64,
}

impl VideoCompositionReader {
    /// Opens a composed video reader for `asset` + `video_composition` across `range`.
    pub(in crate::apple::media) fn open(asset: Id, video_composition: Id, range: CmTimeRange) -> Result<Self, String> {
        let session = VideoCompositorSession::new(asset, video_composition, false, true)?;
        let asset_duration = asset_duration_seconds(asset);
        let start = if range.start.is_numeric() {
            range.start.seconds().max(0.0)
        } else {
            0.0
        };
        let end = if range.duration.is_numeric() && range.duration.seconds().is_finite() {
            (start + range.duration.seconds().max(0.0)).min(asset_duration)
        } else {
            asset_duration
        };
        let frame_step = session.frame_duration_seconds();
        Ok(Self {
            session,
            cursor_seconds: start,
            end_seconds: end,
            frame_step,
        })
    }

    /// Returns the custom `AVVideoCompositing` instance owned by this reader, if any.
    pub(in crate::apple::media) fn custom_compositor(&self) -> Id {
        self.session.custom_compositor()
    }

    /// Produces the next composed `CMSampleBuffer`, or `None` when the time range ends.
    pub(in crate::apple::media) fn next_sample_buffer(&mut self) -> Result<Option<Id>, String> {
        if self.cursor_seconds >= self.end_seconds - 1e-4 {
            return Ok(None);
        }
        let timestamp = self.cursor_seconds;
        self.cursor_seconds += self.frame_step;
        let pixel_buffer = self.session.render_pixel_buffer(timestamp)?;
        let pts = time_from_seconds(timestamp, DEFAULT_TIMESCALE);
        let duration = time_from_seconds(self.frame_step, DEFAULT_TIMESCALE);
        let sample = core_video::make_image_sample(pixel_buffer, pts, duration);
        core_video::released(pixel_buffer);
        Ok(Some(sample))
    }
}

fn black_surface(width: usize, height: usize) -> RgbaSurface {
    let mut surface = RgbaSurface {
        width,
        height,
        pixels: vec![0u8; width * height * 4],
    };
    fill_surface(&mut surface, [0.0, 0.0, 0.0, 1.0]);
    surface
}

fn instantiate_custom_compositor(custom_class: Class, render_context: Id) -> Id {
    if custom_class == 0 {
        return 0;
    }
    let instance = runtime::send(runtime::alloc_instance(custom_class), "init", &[]);
    if instance != 0 && runtime::responds(instance, "renderContextChanged:") {
        runtime::send(instance, "renderContextChanged:", &[render_context]);
    }
    instance
}

fn effective_render_size(asset: Id, configured: Size) -> Size {
    if configured.width > 0.0 && configured.height > 0.0 {
        return configured;
    }
    if asset != 0 {
        let selector = runtime::sel("naturalSize");
        if let Some(implementation) = runtime::imp_for(asset, selector) {
            let query: extern "C" fn(Id, Sel) -> Size = unsafe { std::mem::transmute(implementation) };
            let size = query(asset, selector);
            if size.width > 0.0 && size.height > 0.0 {
                return size;
            }
        }
    }
    Size {
        width: 640.0,
        height: 480.0,
    }
}

fn asset_duration_seconds(asset: Id) -> f64 {
    if is_composition(asset) {
        return composition_duration_seconds(asset);
    }
    if asset == 0 {
        return 0.0;
    }
    let selector = runtime::sel("duration");
    if let Some(implementation) = runtime::imp_for(asset, selector) {
        let query: extern "C" fn(Id, Sel) -> CmTime = unsafe { std::mem::transmute(implementation) };
        let seconds = query(asset, selector).seconds();
        if seconds.is_finite() && seconds > 0.0 {
            return seconds;
        }
    }
    0.0
}
