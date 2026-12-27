//! On-screen `AVPlayerLayer` frame playback for edited multi-segment `AVMutableComposition`s.
//!
//! Used by `super::{video_playback, video_player, video_watching}` when an `AVPlayer` plays an
//! edited `AVMutableComposition` without relying on the single-file platform `VideoScreen`.
//! Decodes one frame at a time on demand via `VideoStream`, clears layer contents during empty
//! gaps, honors rate scaling and seeks, and stops cleanly when the composition reaches its end.
//!
//! Uses `super::{player_video_output, video_player}`, `crate::apple::core_data::{collections,
//! run_loop, string}`, `crate::apple::graphics::drawing`, `crate::apple::media::{core_video,
//! video_assets, video_toolbox}`, `crate::apple::shared`, `runtime`, and `mach`.
//!
//! Main parts, in order: active playback table and state types, lifecycle hooks (`start`,
//! `pause`, `stop`, `did_seek`, `layer_attached`, `is_active_for_player`, `any_active`),
//! per-tick frame rendering (`render_step`), and single-frame `CGImage` / layer helpers.

use std::collections::HashMap;
use std::sync::Mutex;

use super::player_video_output::WeakSlot;
use super::video_player;
use crate::apple::core_data::{collections, run_loop, string};
use crate::apple::graphics::drawing::{make_image, Bitmap, Space, ALPHA_LAST};
use crate::apple::media::core_video;
use crate::apple::media::video_assets::{resolve_composition_video_time, VideoCompositorSession};
use crate::apple::media::video_toolbox::{pictures, pixel_buffer_from_frame, VideoStream};
use crate::apple::shared::counted;
use crate::apple::shared::properties::{property_get, property_set_held};
use crate::apple_objects::runtime::{self, Id};
use crate::apple_system::mach;

const FRAME_INTERVAL_SECONDS: f64 = 1.0 / 30.0;

struct DecodeCache {
    path: String,
    track_id: Option<i32>,
    stream: Option<VideoStream>,
}

struct LayerPlaybackState {
    player: WeakSlot,
    item_key: Id,
    item: WeakSlot,
    asset_key: Id,
    asset: WeakSlot,
    video_composition: Id,
    compositor_session: Option<VideoCompositorSession>,
    frame_interval: f64,
    generation: u64,
    paused: bool,
    total_duration: f64,
    decode_cache: Option<DecodeCache>,
    last_frame_key: Option<(String, Option<i32>, usize)>,
    last_composed_bucket: Option<i64>,
    cleared_gap: bool,
    last_layer_set: Vec<Id>,
    last_image: Id,
}

impl Drop for LayerPlaybackState {
    fn drop(&mut self) {
        counted::release(self.video_composition);
        counted::release(self.last_image);
    }
}

static PLAYBACKS: Mutex<Option<HashMap<Id, LayerPlaybackState>>> = Mutex::new(None);

/// Starts or resumes on-screen `AVPlayerLayer` frame playback for an edited or `AVVideoComposition` item.
pub(super) fn start(player: Id, item: Id, asset: Id, video_composition: Id, total_duration: f64) {
    if player == 0 || item == 0 || asset == 0 {
        return;
    }
    let compositor_session = if video_composition != 0 {
        match VideoCompositorSession::new(asset, video_composition, false, false) {
            Ok(session) => {
                let custom = session.custom_compositor();
                if custom != 0 {
                    property_set_held(item, "customVideoCompositor", custom);
                }
                Some(session)
            }
            Err(_) => None,
        }
    } else {
        None
    };
    let frame_interval = compositor_session.as_ref().map_or(FRAME_INTERVAL_SECONDS, |session| {
        session.frame_duration_seconds().clamp(1.0 / 120.0, 0.25)
    });
    let (generation, replaced) = {
        let mut guard = PLAYBACKS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let table = guard.get_or_insert_with(HashMap::new);
        if let Some(existing) = table.get_mut(&player) {
            if existing.item_key == item
                && existing.asset_key == asset
                && existing.video_composition == video_composition
            {
                existing.paused = false;
                existing.total_duration = total_duration;
                existing.frame_interval = frame_interval;
                existing.generation = existing.generation.wrapping_add(1);
                (existing.generation, None)
            } else {
                let next_generation = existing.generation.wrapping_add(1);
                let old = table.insert(
                    player,
                    LayerPlaybackState {
                        player: WeakSlot::new(player),
                        item_key: item,
                        item: WeakSlot::new(item),
                        asset_key: asset,
                        asset: WeakSlot::new(asset),
                        video_composition: counted::retain(video_composition),
                        compositor_session,
                        frame_interval,
                        generation: next_generation,
                        paused: false,
                        total_duration,
                        decode_cache: None,
                        last_frame_key: None,
                        last_composed_bucket: None,
                        cleared_gap: false,
                        last_layer_set: Vec::new(),
                        last_image: 0,
                    },
                );
                (next_generation, old)
            }
        } else {
            table.insert(
                player,
                LayerPlaybackState {
                    player: WeakSlot::new(player),
                    item_key: item,
                    item: WeakSlot::new(item),
                    asset_key: asset,
                    asset: WeakSlot::new(asset),
                    video_composition: counted::retain(video_composition),
                    compositor_session,
                    frame_interval,
                    generation: 1,
                    paused: false,
                    total_duration,
                    decode_cache: None,
                    last_frame_key: None,
                    last_composed_bucket: None,
                    cleared_gap: false,
                    last_layer_set: Vec::new(),
                    last_image: 0,
                },
            );
            (1, None)
        }
    };
    drop(replaced);
    render_step(player, generation, true);
}

/// Pauses the composition frame ticker while leaving the last decoded frame on screen.
pub(super) fn pause(player: Id) {
    if player == 0 {
        return;
    }
    let mut guard = PLAYBACKS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(entry) = guard.as_mut().and_then(|table| table.get_mut(&player)) {
        entry.paused = true;
        entry.generation = entry.generation.wrapping_add(1);
    }
}

/// Stops composition layer playback for `player` and releases its decoder stream and image.
pub(super) fn stop(player: Id) {
    if player == 0 {
        return;
    }
    let removed = PLAYBACKS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_mut()
        .and_then(|table| table.remove(&player));
    drop(removed);
}

/// Redraws the frame at the new seeked timestamp for any composition playback showing `item`.
pub(super) fn did_seek(item: Id) {
    if item == 0 {
        return;
    }
    let targets: Vec<(Id, u64)> = {
        let mut guard = PLAYBACKS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let Some(table) = guard.as_mut() else {
            return;
        };
        table
            .iter_mut()
            .filter(|(_, entry)| entry.item_key == item)
            .map(|(&player, entry)| {
                entry.last_frame_key = None;
                entry.last_composed_bucket = None;
                entry.cleared_gap = false;
                (player, entry.generation)
            })
            .collect()
    };
    for (player, generation) in targets {
        render_step(player, generation, false);
    }
}

/// Paints the current composition frame onto a newly attached `AVPlayerLayer`.
pub(super) fn layer_attached(player: Id, layer: Id) {
    if player == 0 || layer == 0 {
        return;
    }
    let snapshot = {
        let guard = PLAYBACKS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        guard
            .as_ref()
            .and_then(|table| table.get(&player))
            .map(|entry| (entry.generation, counted::retain(entry.last_image)))
    };
    let Some((generation, image)) = snapshot else {
        return;
    };
    if image != 0 {
        apply_image_to_layer(layer, image);
        counted::release(image);
    } else {
        render_step(player, generation, false);
    }
}

/// Reports whether `player` is currently presenting an edited composition via `AVPlayerLayer`.
pub(super) fn is_active_for_player(player: Id) -> bool {
    if player == 0 {
        return false;
    }
    PLAYBACKS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .is_some_and(|table| table.contains_key(&player))
}

/// Reports whether any player is currently presenting an edited composition via `AVPlayerLayer`.
pub(super) fn any_active() -> bool {
    PLAYBACKS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .is_some_and(|table| !table.is_empty())
}

struct StepSnapshot {
    player: Id,
    item: Id,
    asset: Id,
    total_duration: f64,
    frame_interval: f64,
    compositor_session: Option<VideoCompositorSession>,
    decode_cache: Option<DecodeCache>,
    last_frame_key: Option<(String, Option<i32>, usize)>,
    last_composed_bucket: Option<i64>,
    cleared_gap: bool,
    last_layer_set: Vec<Id>,
    cached_image: Id,
}

fn take_step_snapshot(player_key: Id, expected_generation: u64, schedule_next: bool) -> Option<StepSnapshot> {
    let mut dropped = None;
    let snapshot = {
        let mut guard = PLAYBACKS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        guard.as_mut().and_then(|table| {
            let entry = table.get_mut(&player_key)?;
            if entry.generation != expected_generation || (schedule_next && entry.paused) {
                return None;
            }
            let player = entry.player.load_retained();
            if player == 0 {
                dropped = table.remove(&player_key);
                return None;
            }
            let item = entry.item.load_retained();
            if item == 0 {
                counted::release(player);
                dropped = table.remove(&player_key);
                return None;
            }
            let asset = entry.asset.load_retained();
            if asset == 0 {
                counted::release(item);
                counted::release(player);
                dropped = table.remove(&player_key);
                return None;
            }
            Some(StepSnapshot {
                player,
                item,
                asset,
                total_duration: entry.total_duration,
                frame_interval: entry.frame_interval,
                compositor_session: entry.compositor_session.take(),
                decode_cache: entry.decode_cache.take(),
                last_frame_key: entry.last_frame_key.clone(),
                last_composed_bucket: entry.last_composed_bucket,
                cleared_gap: entry.cleared_gap,
                last_layer_set: entry.last_layer_set.clone(),
                cached_image: counted::retain(entry.last_image),
            })
        })
    };
    drop(dropped);
    snapshot
}

fn render_step(player_key: Id, expected_generation: u64, schedule_next: bool) {
    let Some(mut step) = take_step_snapshot(player_key, expected_generation, schedule_next) else {
        return;
    };

    let current_seconds = video_player::item_time_at_host(step.item, mach::now_nanos())
        .seconds()
        .max(0.0);
    let rate = video_player::rate_of(step.player);
    let reached_end = schedule_next
        && ((rate > 0.0 && step.total_duration > 0.0 && current_seconds >= step.total_duration)
            || (rate < 0.0 && current_seconds <= 0.0));
    if reached_end {
        let clamped_seconds = if rate < 0.0 { 0.0 } else { step.total_duration };
        drop(step.decode_cache);
        counted::release(step.cached_image);
        counted::release(step.asset);
        stop(player_key);
        video_player::finish_composition_playback(step.player, step.item, clamped_seconds);
        counted::release(step.item);
        counted::release(step.player);
        return;
    }

    let suppressed = item_suppresses_rendering(step.item);
    let live_layers = retained_layers_of(step.player);
    let current_layer_ids: Vec<Id> = live_layers.clone();
    let layers_changed = current_layer_ids != step.last_layer_set;

    if !suppressed && !live_layers.is_empty() {
        if let Some(session) = step.compositor_session.as_mut() {
            let bucket = (current_seconds / step.frame_interval.max(1e-3)).floor() as i64;
            if step.last_composed_bucket == Some(bucket) && step.cached_image != 0 {
                if layers_changed {
                    apply_image_to_layers(&live_layers, step.cached_image);
                }
            } else if let Ok(pixel_buffer) = session.render_pixel_buffer(current_seconds) {
                let image = image_from_pixel_buffer(pixel_buffer);
                core_video::released(pixel_buffer);
                if image != 0 {
                    apply_image_to_layers(&live_layers, image);
                    counted::release(step.cached_image);
                    step.cached_image = image;
                    step.last_composed_bucket = Some(bucket);
                    step.cleared_gap = false;
                }
            }
        } else {
            match resolve_composition_video_time(step.asset, current_seconds) {
                Some(Some((path, track_id, source_seconds))) => {
                    let wanted_track = (track_id > 0).then_some(track_id);
                    ensure_stream(&mut step.decode_cache, &path, wanted_track);
                    let sample_index = step
                        .decode_cache
                        .as_ref()
                        .and_then(|cache| cache.stream.as_ref())
                        .and_then(|stream| stream.track.sample_index_at_time(source_seconds));
                    let frame_key = sample_index.map(|index| (path.clone(), wanted_track, index));
                    if frame_key.is_some() && frame_key == step.last_frame_key && step.cached_image != 0 {
                        if layers_changed {
                            apply_image_to_layers(&live_layers, step.cached_image);
                        }
                    } else if let Some(stream) = step.decode_cache.as_mut().and_then(|cache| cache.stream.as_mut()) {
                        if let Some((frame, _)) = stream.frame_at_seconds(source_seconds) {
                            let image = image_from_decoded_frame(&frame);
                            if image != 0 {
                                apply_image_to_layers(&live_layers, image);
                                counted::release(step.cached_image);
                                step.cached_image = image;
                                step.last_frame_key = frame_key;
                                step.cleared_gap = false;
                            }
                        }
                    }
                }
                Some(None) => {
                    if !step.cleared_gap || layers_changed {
                        for &layer in &live_layers {
                            runtime::send(layer, "setContents:", &[0]);
                        }
                    }
                    counted::release(step.cached_image);
                    step.cached_image = 0;
                    step.last_frame_key = None;
                    step.cleared_gap = true;
                }
                None => {}
            }
        }
    }

    for layer in live_layers {
        counted::release(layer);
    }
    counted::release(step.asset);
    counted::release(step.item);
    counted::release(step.player);

    let (should_continue, next_delay, stale_session, stale_cache, stale_image) = {
        let mut guard = PLAYBACKS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        match guard
            .as_mut()
            .and_then(|table| table.get_mut(&player_key))
            .filter(|entry| entry.generation == expected_generation)
        {
            Some(entry) => {
                entry.compositor_session = step.compositor_session;
                entry.decode_cache = step.decode_cache;
                entry.last_frame_key = step.last_frame_key;
                entry.last_composed_bucket = step.last_composed_bucket;
                entry.cleared_gap = step.cleared_gap;
                entry.last_layer_set = current_layer_ids;
                let replaced_image = std::mem::replace(&mut entry.last_image, step.cached_image);
                (
                    schedule_next && !entry.paused,
                    entry.frame_interval,
                    None,
                    None,
                    replaced_image,
                )
            }
            None => (
                false,
                FRAME_INTERVAL_SECONDS,
                step.compositor_session,
                step.decode_cache,
                step.cached_image,
            ),
        }
    };
    drop(stale_session);
    drop(stale_cache);
    counted::release(stale_image);

    if should_continue {
        run_loop::post_after(
            next_delay,
            Box::new(move || render_step(player_key, expected_generation, true)),
        );
    }
}

fn ensure_stream(cache: &mut Option<DecodeCache>, path: &str, track_id: Option<i32>) {
    if let Some(existing) = cache.as_ref() {
        if existing.path == path && existing.track_id == track_id {
            return;
        }
    }
    let stream = VideoStream::open(path, track_id, true)
        .map_err(|error| crate::log!("AVPlayerLayer composition playback: could not open {path}: {error}"))
        .ok();
    *cache = Some(DecodeCache {
        path: path.to_string(),
        track_id,
        stream,
    });
}

fn image_from_pixel_buffer(pixel_buffer: Id) -> Id {
    let Some(picture) = pictures::read(pixel_buffer) else {
        return 0;
    };
    make_image(Bitmap {
        width: picture.width,
        height: picture.height,
        bits_per_pixel: 32,
        bytes_per_row: picture.width * 4,
        info: ALPHA_LAST,
        space: Space::Rgb,
        data: picture.rgba,
    })
}

pub(super) fn image_from_decoded_frame(frame: &crate::apple::media::video_toolbox::DecodedFrame) -> Id {
    let Some(pixel_buffer) = pixel_buffer_from_frame(frame, core_video::FORMAT_BGRA) else {
        return 0;
    };
    let image = image_from_pixel_buffer(pixel_buffer);
    core_video::released(pixel_buffer);
    image
}

pub(super) fn retained_layers_of(player: Id) -> Vec<Id> {
    video_player::watching::layers_of(player)
        .into_iter()
        .filter(|&layer| layer != 0 && counted::try_retain_live(layer) == Some(true))
        .collect()
}

pub(super) fn apply_image_to_layers(layers: &[Id], image: Id) {
    for &layer in layers {
        apply_image_to_layer(layer, image);
    }
}

fn apply_image_to_layer(layer: Id, image: Id) {
    let video_gravity = property_get(layer, "videoGravity").unwrap_or(0) as Id;
    let gravity_name = match string::get(video_gravity).as_str() {
        "AVLayerVideoGravityResizeAspectFill" => "resizeAspectFill",
        "AVLayerVideoGravityResize" => "resize",
        _ => "resizeAspect",
    };
    let gravity = counted::autorelease(string::make(gravity_name));
    runtime::send(layer, "setContentsGravity:", &[gravity]);
    runtime::send(layer, "setContents:", &[image]);
}

pub(super) fn item_suppresses_rendering(item: Id) -> bool {
    let Some(outputs) = property_get(item, "videoOutputs").filter(|&list| list != 0) else {
        return false;
    };
    let video_output_class = runtime::class_named("AVPlayerItemVideoOutput");
    collections::array_items(outputs as Id).into_iter().any(|output| {
        runtime::is_kind_of(output, video_output_class)
            && property_get(output, "suppressesPlayerRendering").unwrap_or(0) != 0
    })
}
