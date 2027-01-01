//! An `AVPlayer` that plays a file with only sound: nothing is shown, and several play at the same time.
//!
//! The phone's video window covers the game and holds one film, so sound goes to `audio_mix_player` instead.
//! The item's clock runs by itself; `watch` keeps it with what is really heard, notices the end, and stops the
//! sound when the game lets go of its player, as Apple's player does.
//!
//! Used by `super::{audio_mix_player, video_player, video_playback}`. Uses `super::audio_mix_decode` and
//! `crate::apple::media::video_assets` to look at the file, and `crate::apple::core_data::run_loop` to look again.
//!
//! Main parts, in order: `is_sound_only`, `plays`, and `watch` with its repeated look.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;

use super::audio_mix_decode::probe_clip_format;
use super::player_video_output::WeakSlot;
use super::tap_preparing::sound_pieces;
use super::{audio_mix_player, video_player};
use crate::apple::core_data::run_loop;
use crate::apple::media::video_assets::{asset_path, file_tracks, is_composition, AUDIO};
use crate::apple::shared::counted;
use crate::apple::shared::properties::{property_get, property_set};
use crate::apple_objects::runtime::Id;

/// The property of an asset that keeps the answer of `is_sound_only` (1: yes, 2: no).
const ANSWER: &str = "soundOnly";
/// The longest wait between two looks; a jump in the sound is noticed this soon.
const LOOK_SECONDS: f64 = 0.25;
/// The clock may be this far from what is heard.
const DRIFT_SECONDS: f64 = 0.08;

static NEXT_WATCH: AtomicU64 = AtomicU64::new(1);
/// The newest watch of each player; an older one stops by itself.
static WATCHES: Mutex<Option<HashMap<Id, u64>>> = Mutex::new(None);

/// Whether `item` plays a file on the phone that has sound this layer can play, and no picture.
pub(super) fn is_sound_only(item: Id) -> bool {
    let asset = property_get(item, "asset").unwrap_or(0) as Id;
    if asset == 0 || is_composition(asset) {
        return false;
    }
    if let Some(answer) = property_get(asset, ANSWER) {
        return answer == 1;
    }
    let Some(path) = asset_path(asset) else {
        return false;
    };
    let only_sound =
        file_tracks(&path).is_ok_and(|tracks| !tracks.is_empty() && tracks.iter().all(|track| track.media == AUDIO));
    let answer = only_sound && sound_pieces(item, None).is_some_and(|pieces| probe_clip_format(&pieces).is_some());
    property_set(asset, ANSWER, if answer { 1 } else { 2 });
    answer
}

/// Whether `player` plays `item` here, without the phone's video window.
pub(super) fn plays(player: Id, item: Id) -> bool {
    audio_mix_player::owns_audio(player) && is_sound_only(item)
}

/// Follows the sound of `player` from now on, until it ends or is taken away.
pub(super) fn watch(player: Id) {
    let number = NEXT_WATCH.fetch_add(1, Ordering::Relaxed);
    watches(|table| table.insert(player, number));
    look_again(player, WeakSlot::new(player), number, -1.0, 0.0);
}

fn watches<Answer>(work: impl FnOnce(&mut HashMap<Id, u64>) -> Answer) -> Answer {
    let mut table = WATCHES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    work(table.get_or_insert_with(HashMap::new))
}

/// Looks after `wait` seconds; `heard_before` is how far the sound was at the last look.
fn look_again(player: Id, kept: WeakSlot, number: u64, heard_before: f64, wait: f64) {
    run_loop::post_after(
        wait,
        Box::new(move || {
            if watches(|table| table.get(&player) != Some(&number)) {
                return;
            }
            let alive = kept.load_retained();
            let next = if alive == 0 {
                audio_mix_player::stop_for_player(player);
                None
            } else {
                look(player, heard_before)
            };
            match next {
                Some((heard, wait)) => look_again(player, kept, number, heard, wait),
                // The game may have started it again when it heard of the end: that watch stays.
                None => watches(|table| {
                    if table.get(&player) == Some(&number) {
                        table.remove(&player);
                    }
                }),
            }
            counted::release(alive);
        }),
    );
}

/// One look: how far the sound is and when to look next, or nothing once it is over.
fn look(player: Id, heard_before: f64) -> Option<(f64, f64)> {
    if !audio_mix_player::owns_audio(player) {
        return None;
    }
    let item = video_player::item_of(player);
    let rate = f64::from(video_player::rate_of(player));
    if item == 0 || rate <= 0.0 || video_player::watching::is_waiting(player) {
        return Some((heard_before, LOOK_SECONDS));
    }
    let heard = audio_mix_player::heard(player);
    let place = heard.as_ref().map_or(heard_before, |heard| heard.seconds);
    let mut now = video_player::seconds_now(item);
    // No sound comes while the phone has it turned off; the clock then goes on by itself.
    if place != heard_before && heard.is_some() && (place - now).abs() > DRIFT_SECONDS {
        video_player::set_clock(item, place, rate);
        now = place;
    }
    let left = video_player::effective_end_seconds(item) - now;
    if heard.is_some_and(|heard| heard.was_last) || left <= 0.0 {
        video_player::end(player, item, true);
        return None;
    }
    let left = if left.is_finite() { left / rate } else { LOOK_SECONDS };
    Some((place, left.min(LOOK_SECONDS)))
}
