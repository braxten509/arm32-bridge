//! AVFoundation asset tracks, sample readers, audio mixes, and camera stand-ins.
//!
//! Used by `crate::apple::register` to extend `AVAsset`, `AVURLAsset`, and `AVPlayerItem` and to
//! define `AVAssetTrack`, `AVAssetReader`, `AVAudioMix`, and `AVCapture*` classes. Sound and
//! H.264/HEVC video tracks decode for real while camera capture reports iOS-standard unavailability.
//!
//! Main parts, in order: job submodules (`audio_mix`, `camera`, `capture_extras`, `compositions`,
//! `game_fed`, `reader`, `tracks`, `video_reader`), companion tests (`video_assets_tests`), shared
//! error/media constants, `register`, and `call_later`.

mod audio_mix;
mod camera;
mod capture_extras;
pub(crate) mod compositions;
mod game_fed;
mod reader;
mod tracks;
mod video_reader;

#[cfg(test)]
mod video_assets_tests;

use crate::apple::core_data::run_loop;
use crate::apple::core_data::string;
use crate::apple_system::mach::{block_copy, block_release, BlockHeader};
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
    camera::register(registry);
    capture_extras::register();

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

/// Copies an Objective-C block and invokes `invoke_with(invoke_address, block)` later on the main loop.
pub(super) fn call_later(block: usize, invoke_with: fn(usize, usize)) {
    if block == 0 {
        return;
    }
    let copied = block_copy(block as *mut BlockHeader) as usize;
    run_loop::post(run_loop::Work::Native(Box::new(move || {
        let invoke = unsafe { (*(copied as *const BlockHeader)).invoke };
        invoke_with(invoke, copied);
        // The copy goes once the handler has run.
        block_release(copied as *mut BlockHeader);
    })));
}
