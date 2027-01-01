//! Movie file writing (`AVAssetWriter`), track inputs, adaptors, metadata items, and captions.
//!
//! Used by `super::register` to expose real MP4/QuickTime writing backed by `VideoEncoder`, timed
//! metadata groups, and caption adaptors.
//!
//! Uses `super::{AUDIO, ERROR_DOMAIN, ERROR_UNKNOWN, VIDEO}`, `crate::apple::media::video_toolbox`,
//! `crate::apple::audio`, and `crate::apple::shared`.
//!
//! `sound_file` writes a recording's sound alone as MPEG-4, `film_file` a recorded film with its sound.
//!
//! Main parts, in order: submodule declarations, metadata decoding re-export, and `register`.

mod adaptors;
mod asset_writer;
mod boxes;
mod caption_adaptors;
mod captions;
mod clip_ring;
mod edit_list;
mod encoding;
mod film_file;
mod inputs;
mod metadata;
mod movie;
mod sound_file;
mod sound_track;
mod tagged_adaptor;
mod writing_planner;

pub(crate) use clip_ring::ClipRing;
pub(crate) use film_file::{turned, FilmFile, FilmShape};
pub(crate) use metadata::decode_timed_group;
pub(super) use metadata::extract_pairs as extract_metadata_pairs;
pub(crate) use movie::wave_header;
pub(crate) use sound_file::{AacFile, PacketFile};

/// Registers `AVAssetWriter`, inputs, adaptors, `AVMetadataItem`, timed metadata groups, and captions.
pub(super) fn register() {
    metadata::register();
    asset_writer::register();
    inputs::register();
    adaptors::register();
    tagged_adaptor::register();
    captions::register();
    caption_adaptors::register();
    writing_planner::register();
}
