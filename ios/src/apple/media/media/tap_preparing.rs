//! What a film's sound is made of, and the taps in its audio mix that are told so before it plays.
//!
//! Used by `super::{audio_mix_player, video_playback}`. Uses `super::audio_mix_decode`,
//! `crate::apple::{audio::audio_file, core_data::run_loop, media::{core_media, video_assets}, shared}`.
//!
//! Main parts, in order: the pieces of an item's sound, preparing a tap, and preparing a ready item.

use super::audio_mix_decode::{probe_clip_format, resolve_relative_uri, MAX_CHANNELS, SCRATCH_FRAMES};
use super::audio_mix_player::chosen_sound;
use crate::apple::audio::audio_file::{self, Asbd};
use crate::apple::core_data::run_loop;
use crate::apple::media::core_media::prepare_tap;
use crate::apple::media::video_assets::{
    asset_path, audio_mix_parameters_for_item, composition_audio_segments, AudioSegmentClip,
};
use crate::apple::shared::counted;
use crate::apple::shared::properties::property_get;
use crate::apple_objects::runtime::Id;

const FLOAT_BITS: u32 = 32;

/// Where the sound of `item` comes from, piece by piece.
pub(super) fn sound_pieces(item: Id, chosen: Option<&str>) -> Option<Vec<AudioSegmentClip>> {
    let asset = property_get(item, "asset").unwrap_or(0) as Id;
    if let Some(pieces) = composition_audio_segments(asset) {
        return Some(pieces);
    }
    let path = match (chosen, asset_path(asset)) {
        (Some(uri), Some(base)) => resolve_relative_uri(&base, uri),
        (Some(uri), None) => uri.to_string(),
        (None, base) => base?,
    };
    Some(vec![AudioSegmentClip {
        source_path: Some(path),
        source_start_seconds: 0.0,
        source_duration_seconds: f64::INFINITY,
        target_start_seconds: 0.0,
        target_duration_seconds: f64::INFINITY,
    }])
}

/// Tells `tap` what sound will come, unless it knows; answers the sound's rate and channels.
pub(super) fn prepare_for(tap: Id, pieces: &[AudioSegmentClip]) -> (f64, usize) {
    let (rate, channels) = probe_clip_format(pieces).unwrap_or((44_100.0, 2));
    let channels = channels.clamp(1, MAX_CHANNELS);
    if tap != 0 {
        let processing_format = Asbd {
            rate,
            format: audio_file::LPCM,
            flags: audio_file::FLAG_FLOAT | audio_file::FLAG_PACKED | audio_file::FLAG_NON_INTERLEAVED,
            bytes_per_packet: 4,
            frames_per_packet: 1,
            bytes_per_frame: 4,
            channels: channels as u32,
            bits: FLOAT_BITS,
            reserved: 0,
        };
        prepare_tap(tap, SCRATCH_FRAMES as isize, &processing_format);
    }
    (rate, channels)
}

/// Prepares the tap in the audio mix of an `item` that is ready to play, soon and before it plays.
///
/// Unity plays a film only once its taps are prepared.
pub(super) fn prepare_ready_item(item: Id) {
    if audio_mix_parameters_for_item(item).is_none_or(|(_, tap)| tap == 0) {
        return;
    }
    counted::retain(item);
    run_loop::post(run_loop::Work::Native(Box::new(move || {
        if let Some((_, tap)) = audio_mix_parameters_for_item(item).filter(|&(_, tap)| tap != 0) {
            if let Some(pieces) = sound_pieces(item, chosen_sound(item).as_deref()) {
                prepare_for(tap, &pieces);
            }
        }
        counted::release(item);
    })));
}
