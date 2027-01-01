//! Starting, ending, failing, and resetting video playback for `AVPlayer` and `MPMoviePlayerController`.
//!
//! Used by `super::video_player`, `super::playback`, and `super::super::queue_player`.
//!
//! Uses `super::{playback, watching, CmTime, VIDEO_SCREEN}`, `super::super::{audio_mix_player,
//! composition_layer, movie_player, queue_player, streaming}`, `core_data::{collections,
//! foundation, run_loop, string}`, `media::video_assets`, `shared::{counted, object, properties}`,
//! and `apple_objects::runtime`.
//!
//! Main parts, in order: `ShowPreparation` and `prepare_show_video`, `playback_failed` and
//! failure notifications, loop time-range bounds and screen watcher, and normal end delivery.

use super::playback::{cancel_seek, duration_of, item_error, note_rate, seconds_now, set_clock, set_status, END_TOLD};
use super::{
    bump_skip_generation, cm_time_get_seconds, make_callback, player_item, player_rate, showing, watching, CmTime,
    VIDEO_SCREEN,
};
use crate::apple::core_data::{collections, foundation, run_loop, string};
use crate::apple::media::video_assets;
use crate::apple::shared::counted;
use crate::apple::shared::object::kvo_observes_key;
use crate::apple::shared::properties::{property_get, property_set};
use crate::apple_objects::runtime::{self, Id, Sel};

/// Delay between repeated end-of-video notices when a looping movie is skipped headlessly.
const REPEATED_VIDEO_SKIP_DELAY_SECONDS: f64 = 0.25;
const LOOP_END_PROPERTY: &str = "loopEndSeconds";
const SOONEST_LOOP_CHECK: f64 = 0.01;
const LATEST_LOOP_CHECK: f64 = 0.25;

/// Prepares audio-mix playback and validates edited composition playability before showing `item`.
pub(super) enum ShowPreparation {
    /// Proceed with normal `VideoScreen` or headless track playback (`bool` = audio mix owns sound).
    Normal(bool),
    /// Handled via composition/video-output playback (`bool` = should immediately end headlessly).
    CompositionHandled(bool),
    /// Cannot play; set error message and report failure.
    Failed(&'static str),
}

pub(super) fn prepare_show_video(
    player: Id,
    item: Id,
    path: &str,
    desired: f32,
    volume: f32,
    muted: bool,
) -> ShowPreparation {
    let asset = property_get(item, "asset").unwrap_or(0) as Id;
    let is_composition = video_assets::is_composition(asset);
    if is_composition {
        if let Err(reason) = video_assets::composition_validate_sources(asset) {
            return ShowPreparation::Failed(reason);
        }
    } else {
        let path_exists = !path.is_empty() && (path.contains("://") || std::fs::File::open(path).is_ok());
        if !path_exists {
            return ShowPreparation::Failed("The media file could not be opened");
        }
    }
    let start_seconds = property_get(item, "positionMicros").unwrap_or(0) as f64 * 1e-6;
    let mix_owns_sound =
        super::super::audio_mix_player::start_for_player(player, item, start_seconds, desired, volume, muted);
    super::super::audio_mix_player::set_rate_for_player(player, desired);
    super::super::audio_mix_player::set_volume_and_mute(player, volume, muted);
    let video_composition = property_get(item, "videoComposition").unwrap_or(0) as Id;
    if (is_composition && video_assets::composition_is_edited(asset)) || video_composition != 0 {
        let video_output_class = runtime::class_named("AVPlayerItemVideoOutput");
        let has_item_video_output = property_get(item, "videoOutputs").is_some_and(|list| {
            list != 0
                && collections::array_items(list as Id)
                    .into_iter()
                    .any(|output| runtime::is_kind_of(output, video_output_class))
        });
        let has_video_output = has_item_video_output || property_get(player, "playerVideoOutput").unwrap_or(0) != 0;
        let has_layer = !watching::layers_of(player).is_empty();
        set_status(item, None);
        watching::clear_waiting(player);
        note_rate(item, f64::from(desired));
        watching::settle(player);
        if VIDEO_SCREEN.get().is_some() || has_layer {
            let mut total_duration = if is_composition {
                video_assets::composition_duration_seconds(asset)
            } else {
                let selector = runtime::sel("duration");
                runtime::imp_for(item, selector)
                    .map(|imp| {
                        let query: extern "C" fn(Id, Sel) -> CmTime = unsafe { std::mem::transmute(imp) };
                        cm_time_get_seconds(query(item, selector))
                    })
                    .filter(|seconds| seconds.is_finite() && *seconds > 0.0)
                    .unwrap_or(0.0)
            };
            if let Some(limit) = loop_end_seconds(item) {
                total_duration = total_duration.min(limit);
            }
            if total_duration <= 0.0 {
                return ShowPreparation::CompositionHandled(true);
            }
            super::super::composition_layer::start(player, item, asset, video_composition, total_duration);
            return ShowPreparation::CompositionHandled(false);
        }
        return ShowPreparation::CompositionHandled(!has_video_output);
    }
    ShowPreparation::Normal(mix_owns_sound)
}

/// Bumps the monotonic playback generation for `player` whenever playback starts, pauses, or changes.
pub(super) fn bump_playback_generation(player: Id) -> u64 {
    if player == 0 {
        return 0;
    }
    let next = property_get(player, "playbackGeneration").unwrap_or(0).wrapping_add(1);
    property_set(player, "playbackGeneration", next);
    next
}

/// Returns the current playback generation of `player`.
pub(in crate::apple::media::media) fn playback_generation(player: Id) -> u64 {
    if player == 0 {
        return 0;
    }
    property_get(player, "playbackGeneration").unwrap_or(0)
}

/// Stops the native `VideoScreen` if `player` is currently showing `item` on it.
pub(super) fn stop_screen_if_active(player: Id, item: Id) -> bool {
    let closed = {
        let mut active = showing();
        if active.is_some_and(|current| current.player == player && current.item == item && !current.paused) {
            super::rebind::set_showing_path(None);
            active.take()
        } else {
            None
        }
    };
    if let Some(current) = closed {
        if let Some(screen) = VIDEO_SCREEN.get() {
            (screen.stop)(current.token);
        }
        true
    } else {
        false
    }
}

/// Handles a playback or decoder failure on `player`/`item`.
///
/// Sets failed status and posts `AVPlayerItemFailedToPlayToEndTimeNotification` as Apple does. If
/// nobody observes that notification or `status` on the item/player, also posts
/// `AVPlayerItemDidPlayToEndTimeNotification` afterwards so intro-video waiters never hang.
///
/// Guards player mutations by `(player, item, playback_number)` so an observer starting a newer
/// playback is never disturbed.
pub(super) fn playback_failed(player: Id, item: Id, reason: &str) {
    let playback_number = playback_generation(player);
    let watched_failure = foundation::has_observer("AVPlayerItemFailedToPlayToEndTimeNotification", item)
        || kvo_observes_key(item, "status")
        || kvo_observes_key(player, "status");
    super::super::composition_layer::stop(player);
    super::super::audio_mix_player::stop_for_player(player);
    watching::clear_waiting(player);
    note_rate(item, 0.0);
    set_status(item, Some(reason));
    cancel_seek(item, 0);
    let is_movie = property_get(player, "moviePlayer").is_some();
    let still_same = || playback_generation(player) == playback_number && (is_movie || player_item(player, 0) == item);
    if !still_same() {
        return;
    }
    if is_movie {
        watching::settle(player);
        super::super::movie_player::movie_player_ended(player, true, false);
        return;
    }
    let advances_queue = runtime::is_kind_of(player, runtime::class_named("AVQueuePlayer"))
        && runtime::send(player, "actionAtItemEnd", &[]) as isize == 0;
    post_failed_to_play_to_end(item);
    if !still_same() {
        return;
    }
    if !advances_queue {
        watching::set_rate(player, 0.0);
        if !still_same() {
            return;
        }
    }
    if !watched_failure {
        foundation::post("AVPlayerItemDidPlayToEndTimeNotification", item, 0);
        if !still_same() {
            return;
        }
    }
    if advances_queue {
        watching::settle(player);
        super::super::queue_player::skip_failed(player, item, playback_number);
    } else {
        watching::settle(player);
    }
}

/// Posts `AVPlayerItemFailedToPlayToEndTimeNotification` carrying the item's `NSError`.
pub(super) fn post_failed_to_play_to_end(item: Id) {
    if item == 0 {
        return;
    }
    let error = item_error(item, 0);
    if error != 0 {
        let key = string::make("AVPlayerItemFailedToPlayToEndTimeErrorKey");
        let info = collections::dictionary_from(&[(key, error)]);
        foundation::post("AVPlayerItemFailedToPlayToEndTimeNotification", item, info);
        counted::release(info);
        counted::release(key);
    } else {
        foundation::post("AVPlayerItemFailedToPlayToEndTimeNotification", item, 0);
    }
}

/// Records the forward end time in seconds for an `AVPlayerLooper` time-range copy (`None` clears).
pub(in crate::apple::media::media) fn set_loop_end_seconds(item: Id, end_seconds: Option<f64>) {
    if item == 0 {
        return;
    }
    let stored = match end_seconds {
        Some(seconds) if seconds.is_finite() && seconds > 0.0 => seconds.to_bits(),
        _ => 0,
    };
    property_set(item, LOOP_END_PROPERTY, stored);
}

/// Returns the configured loop end time in seconds for `item`, if any.
pub(in crate::apple::media::media) fn loop_end_seconds(item: Id) -> Option<f64> {
    let bits = property_get(item, LOOP_END_PROPERTY).filter(|&bits| bits != 0)?;
    let seconds = f64::from_bits(bits);
    (seconds.is_finite() && seconds > 0.0).then_some(seconds)
}

/// Returns the effective end time for `item`: the loop range end if shorter than the file duration.
pub(in crate::apple::media::media) fn effective_end_seconds(item: Id) -> f64 {
    let duration = duration_of(item);
    match (duration.is_finite() && duration > 0.0, loop_end_seconds(item)) {
        (true, Some(limit)) => duration.min(limit),
        (true, None) => duration,
        (false, Some(limit)) => limit,
        (false, None) => duration,
    }
}

/// Watches an on-screen `VideoScreen` item that has a loop range end, stopping it at `end_seconds`.
pub(super) fn watch_screen_end(player: Id, item: Id, playback_number: u64, end_seconds: f64) {
    if !end_seconds.is_finite() || end_seconds <= 0.0 {
        return;
    }
    let now = seconds_now(item);
    let rate = f64::from(player_rate(player, 0));
    let wait = if rate > 0.0 {
        ((end_seconds - now).max(0.0) / rate).clamp(SOONEST_LOOP_CHECK, LATEST_LOOP_CHECK)
    } else {
        LATEST_LOOP_CHECK
    };
    run_loop::post_after(
        wait,
        Box::new(move || {
            if player_item(player, 0) != item || playback_generation(player) != playback_number {
                return;
            }
            let rate = f64::from(player_rate(player, 0));
            if rate <= 0.0 {
                return;
            }
            if seconds_now(item) >= end_seconds {
                if stop_screen_if_active(player, item) {
                    set_clock(item, end_seconds, 0.0);
                    end(player, item, true);
                }
                return;
            }
            watch_screen_end(player, item, playback_number, end_seconds);
        }),
    );
}

/// Resets `item` to `start_seconds` (paused) so an `AVPlayerLooper` round starts cleanly from the beginning.
pub(in crate::apple::media::media) fn reset_for_loop(item: Id, start_seconds: f64) {
    if item == 0 {
        return;
    }
    set_clock(item, start_seconds, 0.0);
    property_set(item, END_TOLD, 0);
    property_set(item, "skipCount", 0);
    bump_skip_generation(item);
}

pub(in crate::apple::media::media) fn tell_ended(player: Id, item: Id) {
    if property_get(player, "moviePlayer").is_some() {
        return super::super::movie_player::movie_player_ended(player, false, false);
    }
    let prior_skips = property_get(item, "skipCount").unwrap_or(0);
    property_set(item, "skipCount", prior_skips.saturating_add(1));
    let generation = bump_skip_generation(item);
    if prior_skips > 0 {
        run_loop::post_after(
            REPEATED_VIDEO_SKIP_DELAY_SECONDS,
            Box::new(move || {
                if property_get(item, "skipGeneration").unwrap_or(0) == generation {
                    end(player, item, true);
                }
            }),
        );
        return;
    }
    struct Ended(Id, Id, u64);
    let ended = Box::into_raw(Box::new(Ended(player, item, generation))) as usize;
    let block = make_callback(ended, |data| {
        let Ended(player, item, expected) = *unsafe { Box::from_raw(data as *mut Ended) };
        if property_get(item, "skipGeneration").unwrap_or(0) == expected {
            end(player, item, true);
        }
    });
    run_loop::post(run_loop::Work::Block(block));
}

/// Finishes an active composition playback when its timeline reaches `clamped_seconds`.
pub(in crate::apple::media::media) fn finish_composition_playback(player: Id, item: Id, clamped_seconds: f64) {
    note_rate(item, 0.0);
    let micros = (clamped_seconds.max(0.0) * 1e6) as u64;
    property_set(item, "positionMicros", micros);
    // The end is told once each time it is played up to; a jump back allows it again.
    let news = property_get(item, END_TOLD) != Some(micros);
    property_set(item, END_TOLD, micros);
    end(player, item, news);
}

/// The video stopped by itself: the player's rate falls, the game hears of the end, then of the pause.
pub(in crate::apple::media::media) fn end(player: Id, item: Id, news: bool) {
    super::super::composition_layer::stop(player);
    super::super::audio_mix_player::stop_for_player(player);
    super::super::streaming::pause(player);
    note_rate(item, 0.0);
    watching::clear_waiting(player);
    if news {
        watching::reach_end(player, item);
    }
    watching::set_rate(player, 0.0);
    if news {
        super::super::queue_player::announce_end(player, item);
    }
    watching::settle(player);
}
