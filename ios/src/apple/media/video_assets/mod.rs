//! AVFoundation asset tracks, sample readers, audio mixes, and camera stand-ins.
//!
//! Used by `crate::apple::register` to extend `AVAsset`, `AVURLAsset`, and `AVPlayerItem` and to
//! define `AVAssetTrack`, `AVAssetReader`, `AVAudioMix`, and `AVCapture*` classes. Sound and
//! H.264/HEVC video tracks decode for real while camera capture reports iOS-standard unavailability.
//!
//! Main parts, in order: job submodules (`audio_mix`, `camera`, `capture_discovery`, `capture_extras`,
//! `compositions`, `game_fed`, `later_answers`, `reader`, `reader_outputs`, `tracks`, `video_reader`,
//! `writer`), companion tests (`video_assets_tests`), shared error/media constants, and `register`.

mod audio_mix;
mod camera;
mod capture_discovery;
mod capture_extras;
pub(crate) mod compositions;
mod game_fed;
mod later_answers;
mod reader;
mod reader_outputs;
mod tracks;
mod video_reader;
pub(crate) mod writer;

#[cfg(test)]
mod video_assets_tests;

use crate::apple::core_data::string;
use crate::loader::symbols::{leak, Registry};

pub(super) use game_fed::{gather_then, is_ready};
pub(super) use tracks::asset_path;
pub use tracks::{file_tracks, mp4_tracks, TrackInfo};

pub(super) const VIDEO: &str = "vide";
pub(super) const AUDIO: &str = "soun";
pub(super) const ERROR_DOMAIN: &str = "AVFoundationErrorDomain";
pub(super) const ERROR_UNKNOWN: isize = -11800;
pub(super) const ERROR_DECODER_NOT_FOUND: isize = -11833;
pub(super) const ERROR_FILE_FAILED_TO_PARSE: isize = -11829;
pub(super) const ERROR_NOT_AUTHORIZED: isize = -11852;

/// Registers AVFoundation track, audio-mix, asset-reader, and camera classes and constants.
pub fn register(registry: &mut Registry) {
    tracks::register();
    game_fed::register();
    audio_mix::register();
    reader::register();
    reader_outputs::register();
    writer::register();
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
    ] {
        registry.data(name, leak(string::make(value)));
    }
}
