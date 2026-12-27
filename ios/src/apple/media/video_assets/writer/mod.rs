//! Movie file writing (`AVAssetWriter`), track inputs, adaptors, metadata items, and captions.
//!
//! Used by `super::register` to expose real MP4/QuickTime writing backed by `VideoEncoder`, timed
//! metadata groups, and caption adaptors.
//!
//! Uses `super::{AUDIO, ERROR_DOMAIN, ERROR_UNKNOWN, VIDEO}`, `crate::apple::media::video_toolbox`,
//! `crate::apple::audio`, and `crate::apple::shared`.
//!
//! Main parts, in order: submodule declarations, metadata decoding re-export, and `register`.

mod adaptors;
mod asset_writer;
mod boxes;
mod caption_adaptors;
mod captions;
mod encoding;
mod inputs;
mod metadata;
mod movie;
mod sound_track;

pub(crate) use metadata::decode_timed_group;

/// Registers `AVAssetWriter`, inputs, adaptors, `AVMetadataItem`, timed metadata groups, and captions.
pub(super) fn register() {
    metadata::register();
    asset_writer::register();
    inputs::register();
    adaptors::register();
    captions::register();
    caption_adaptors::register();
}
