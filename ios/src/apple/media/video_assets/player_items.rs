//! What an `AVPlayerItem` tells about its film, and `AVPlayerItemTrack`.
//!
//! Used by `super::register`. Uses `super::{audio_mix, compositions, tracks}`, `super::super::media` for
//! streamed films, and `crate::apple::shared`.
//!
//! Main parts, in order: `register`, length, tracks and size, sound mix and video composition, item tracks.

use super::super::core_video::{self, CmTime};
use super::super::media::{remote_url_of_asset, streaming_duration, streaming_size};
use super::audio_mix::volume_at;
use super::compositions;
use super::tracks::{remote_time, DURATION_READ};
use crate::apple::core_data::collections;
use crate::apple::graphics::geometry::Size;
use crate::apple::shared::asking::ask;
use crate::apple::shared::counted;
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_held};
use crate::apple::shared::stored_settings::{stored_settings, Setting};
use crate::apple_objects::runtime::{self, Id, Sel};

/// Adds the film answers to `AVPlayerItem` and registers `AVPlayerItemTrack`.
pub(super) fn register() {
    let item = runtime::class_named("AVPlayerItem");
    stored_settings(item, &[("audioTimePitchAlgorithm", Setting::Copied)]);
    methods(
        item,
        &[
            ("duration", item_duration as usize),
            ("tracks", item_tracks as usize),
            ("presentationSize", item_presentation_size as usize),
            ("audioMix", item_audio_mix as usize),
            ("setAudioMix:", item_set_audio_mix as usize),
            ("videoComposition", item_video_composition as usize),
            ("setVideoComposition:", item_set_video_composition as usize),
            ("customVideoCompositor", item_custom_compositor as usize),
        ],
    );
    let item_track = define_class("AVPlayerItemTrack", "NSObject", 8);
    methods(
        item_track,
        &[
            ("assetTrack", item_track_asset_track as usize),
            ("isEnabled", item_track_enabled as usize),
            ("setEnabled:", item_track_set_enabled as usize),
        ],
    );
}

fn item_is_ready(item: Id) -> bool {
    property_get(item, "loadStatus") == Some(1)
}

/// The item's duration, which its asset tells: a composition has its own way.
///
/// Before the item is ready it is known only for a composition, and for a file whose length was asked for already.
extern "C" fn item_duration(this: Id, _selector: Sel) -> CmTime {
    if let Some(duration) = streaming_duration(this) {
        return remote_time(duration);
    }
    let asset = property_get(this, "asset").unwrap_or(0) as Id;
    let is_known =
        item_is_ready(this) || compositions::is_composition(asset) || property_get(asset, DURATION_READ) == Some(1);
    // A remote item's length is unknown until it loads; asking must not wait for the network.
    if asset == 0 || !is_known || remote_url_of_asset(asset).is_some() {
        return CmTime {
            flags: core_video::TIME_VALID | core_video::TIME_INDEFINITE,
            ..CmTime::INVALID
        };
    }
    ask(asset, "duration")
}

/// The item's tracks: a composition's at once, a file's when the item is ready.
extern "C" fn item_tracks(this: Id, _selector: Sel) -> Id {
    let asset = property_get(this, "asset").unwrap_or(0) as Id;
    if !item_is_ready(this) && !compositions::is_composition(asset) {
        return collections::array_autoreleased(&[]);
    }
    if let Some(list) = property_get(this, "itemTracks") {
        return list as Id;
    }
    let list: Vec<Id> = collections::array_items(runtime::send(asset, "tracks", &[]))
        .into_iter()
        .map(|track| {
            let item_track = runtime::alloc_instance(runtime::class_named("AVPlayerItemTrack"));
            property_set(item_track, "assetTrack", track as u64);
            item_track
        })
        .collect();
    let array = collections::array_from(&list);
    property_set(this, "itemTracks", array as u64);
    array
}

extern "C" fn item_presentation_size(this: Id, _selector: Sel) -> Size {
    if let Some(size) = streaming_size(this) {
        return size;
    }
    let asset = property_get(this, "asset").unwrap_or(0) as Id;
    if asset == 0 || !item_is_ready(this) || remote_url_of_asset(asset).is_some() {
        Size {
            width: 0.0,
            height: 0.0,
        }
    } else {
        ask(asset, "naturalSize")
    }
}

extern "C" fn item_set_audio_mix(this: Id, _selector: Sel, mix: Id) {
    property_set_held(this, "audioMix", mix);
    crate::apple::media::media::audio_mix_set(this);
    let volumes: Vec<f32> = collections::array_items(property_get(mix, "inputParameters").unwrap_or(0) as Id)
        .into_iter()
        .map(|parameters| volume_at(parameters, 0.0))
        .collect();
    crate::log!(
        "AVPlayerItem: audio mix set (track volumes at the start: {volumes:?}); the phone's video player plays the movie's own sound level"
    );
}

extern "C" fn item_audio_mix(this: Id, _selector: Sel) -> Id {
    property_get(this, "audioMix").unwrap_or(0) as Id
}

extern "C" fn item_video_composition(this: Id, _selector: Sel) -> Id {
    property_get(this, "videoComposition").unwrap_or(0) as Id
}

extern "C" fn item_set_video_composition(this: Id, _selector: Sel, composition: Id) {
    let copied = if composition != 0 {
        runtime::send(composition, "copy", &[])
    } else {
        0
    };
    property_set_held(this, "videoComposition", copied);
    counted::release(copied);
}

extern "C" fn item_custom_compositor(this: Id, _selector: Sel) -> Id {
    property_get(this, "customVideoCompositor").unwrap_or(0) as Id
}

extern "C" fn item_track_asset_track(this: Id, _selector: Sel) -> Id {
    property_get(this, "assetTrack").unwrap_or(0) as Id
}

extern "C" fn item_track_enabled(this: Id, _selector: Sel) -> bool {
    property_get(this, "disabled").unwrap_or(0) == 0
}

extern "C" fn item_track_set_enabled(this: Id, _selector: Sel, enabled: bool) {
    property_set(this, "disabled", (!enabled) as u64);
}
