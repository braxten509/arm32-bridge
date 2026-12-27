//! Apple `VideoToolbox`, CoreMedia video format descriptions, and H.264/HEVC video decoding.
//!
//! Used by `crate::apple::register`, `super::video_assets::{reader, tracks}`, and
//! `super::media::video_output`. Uses Android system `AMediaCodec` (`libmediandk.so`) exclusively
//! on Android for H.264 and HEVC, and `openh264` only in non-Android PC test builds (`ios-run`).
//!
//! Main parts, in order: job submodules (decoding, then encoding in `compression` and `encoder`,
//! the picture tools `converters`, `frame_processing`, `high_range`, `motion`, `pictures`, `silo`), re-exports, `register`.

pub mod bitstream;
mod compression;
mod converters;
pub mod decoder;
pub(crate) mod encoder;
pub mod format_description;
mod frame_processing;
mod high_range;
pub mod mediacodec;
#[cfg(target_os = "android")]
mod mediacodec_api;
mod motion;
pub mod mp4_video;
pub(crate) mod pictures;
pub mod sample_buffers;
pub mod session;
mod session_properties;
mod silo;
pub(crate) mod sound_encoder;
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
    compression::register(registry);
    converters::register(registry);
    silo::register(registry);
    motion::register(registry);
    frame_processing::register();
    high_range::register(registry);
}
