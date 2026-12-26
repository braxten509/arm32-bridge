//! Apple `VideoToolbox`, CoreMedia video format descriptions, and H.264/HEVC video decoding.
//!
//! Used by `crate::apple::register`, `super::video_assets::{reader, tracks}`, and
//! `super::media::video_output`. Uses Android system `AMediaCodec` (`libmediandk.so`) exclusively
//! on Android for H.264 and HEVC, and `openh264` only in non-Android PC test builds (`ios-run`).
//!
//! Main parts, in order: job submodules (`bitstream`, `decoder`, `format_description`,
//! `mediacodec`, `mp4_video`, `refusals`, `sample_buffers`, `session`, `session_properties`,
//! `video_stream`, `yuv`), public re-exports, and `register`.

pub mod bitstream;
pub mod decoder;
pub mod format_description;
pub mod mediacodec;
#[cfg(target_os = "android")]
mod mediacodec_api;
pub mod mp4_video;
mod refusals;
pub mod sample_buffers;
pub mod session;
mod session_properties;
pub mod video_stream;
pub mod yuv;

use crate::loader::symbols::Registry;

pub use decoder::{CodecConfig, VideoCodec, VideoDecoder};
pub use mp4_video::{Mp4VideoTrack, VideoPacket};
pub use sample_buffers::make_compressed_video_sample;
pub use video_stream::VideoStream;
pub use yuv::{pixel_buffer_from_frame, requested_pixel_format, ColorMatrix, DecodedFrame};

/// Registers CoreMedia video format/sample helpers and `VideoToolbox` decompression C APIs.
pub fn register(registry: &mut Registry) {
    format_description::register(registry);
    sample_buffers::register(registry);
    session::register(registry);
    refusals::register(registry);
}
