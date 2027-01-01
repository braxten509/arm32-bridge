//! AVFoundation asset tracks, sample readers, audio mixes, and camera stand-ins.
//!
//! Used by `crate::apple::register` to extend `AVAsset`, `AVURLAsset`, and `AVPlayerItem` and to
//! define `AVAssetTrack`, `AVAssetReader`, `AVAudioMix`, and `AVCapture*` classes. Sound and
//! H.264/HEVC video tracks decode for real while camera capture reports iOS-standard unavailability.
//!
//! Main parts, in order: job submodules (`audio_mix`, `camera`, `capture_discovery`, `capture_extras`,
//! `composition_sources`, `compositions`, `game_fed`, `later_answers`, `player_items`, `reader`, `reader_outputs`, `tracks`, `video_reader`,
//! `writer`), companion tests (`video_assets_tests`), shared error/media constants, and `register`.

mod asset_loading;
mod asset_metadata;
mod audio_mix;
mod camera;
pub mod capture;
mod capture_discovery;
mod capture_extras;
mod composition_sources;
mod composition_tracks;
pub(crate) mod compositions;
mod fragmented;
mod game_fed;
mod later_answers;
mod media_selection;
mod media_selection_options;
mod metadata_loading;
mod movie_header;
mod movie_header_write;
mod movie_metadata;
mod movie_samples;
mod movie_track_edits;
mod movie_tracks;
mod movies;
mod mutable_movies;
mod player_items;
mod reader;
mod reader_audio;
mod reader_outputs;
mod segments;
mod tracks;
mod variant_qualifiers;
mod variants;
pub(crate) mod video_composition;
mod video_reader;
pub(crate) mod writer;

#[cfg(feature = "own_tests")]
mod video_assets_tests;

use crate::apple::core_data::string;
use crate::loader::symbols::{leak, Registry};

pub(in crate::apple::media) use audio_mix::{
    eval_ramps as audio_mix_eval_ramps, parameters_for_item as audio_mix_parameters_for_item,
    snapshot_ramps as audio_mix_snapshot_ramps, VolumeRamp,
};
pub(in crate::apple::media) use compositions::{
    composition_audio_segments, composition_duration_seconds, composition_is_edited, composition_validate_sources,
    is_composition, resolve_composition_video_time, AudioSegmentClip,
};
pub(super) use game_fed::{gather_then, is_ready};
pub(in crate::apple::media) use movie_header::{aac_samples, SoundSample};
pub(super) use tracks::asset_path;
pub use tracks::{file_tracks, mp4_tracks, TrackInfo};
pub(in crate::apple::media) use video_composition::VideoCompositorSession;

pub(super) const VIDEO: &str = "vide";
pub(super) const AUDIO: &str = "soun";
pub(super) const ERROR_DOMAIN: &str = "AVFoundationErrorDomain";
pub(super) const ERROR_UNKNOWN: isize = -11800;
pub(super) const ERROR_DECODER_NOT_FOUND: isize = -11833;
pub(super) const ERROR_FILE_FAILED_TO_PARSE: isize = -11829;
pub(super) const ERROR_NOT_AUTHORIZED: isize = -11852;

/// Registers AVFoundation track, movie, composition, reader, writer, and capture classes.
pub fn register(registry: &mut Registry) {
    tracks::register();
    player_items::register();
    segments::register();
    compositions::register();
    movie_tracks::register();
    movies::register();
    fragmented::register();
    game_fed::register();
    audio_mix::register();
    reader::register();
    reader_outputs::register();
    writer::register();
    video_composition::register();
    asset_metadata::register();
    variants::register();
    media_selection::register();
    camera::register(registry);
    capture_discovery::register();
    capture_extras::register();
    later_answers::register();

    // Apple's own texts for these names.
    for (name, value) in [
        ("AVMediaTypeVideo", VIDEO),
        ("AVMediaTypeAudio", AUDIO),
        ("AVMediaTypeText", "text"),
        ("AVMediaTypeMuxed", "muxx"),
        ("AVMediaTypeMetadata", "meta"),
        ("AVFoundationErrorDomain", ERROR_DOMAIN),
        ("AVFormatIDKey", "AVFormatIDKey"),
        ("AVSampleRateKey", "AVSampleRateKey"),
        ("AVNumberOfChannelsKey", "AVNumberOfChannelsKey"),
        ("AVChannelLayoutKey", "AVChannelLayoutKey"),
        ("AVLinearPCMBitDepthKey", "AVLinearPCMBitDepthKey"),
        ("AVLinearPCMIsBigEndianKey", "AVLinearPCMIsBigEndianKey"),
        ("AVLinearPCMIsFloatKey", "AVLinearPCMIsFloatKey"),
        ("AVLinearPCMIsNonInterleaved", "AVLinearPCMIsNonInterleaved"),
        (
            "AVAssetExportSessionResumptionFailureReasonUnsupportedForPresetOnPlatform",
            "AVAssetExportSessionResumptionFailureReasonUnsupportedForPresetOnPlatform",
        ),
    ] {
        registry.data(name, leak(string::make(value)));
    }
}
