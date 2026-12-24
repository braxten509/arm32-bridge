//! Video track decoding state for `AVAssetReaderTrackOutput`.
//!
//! Used by `super::reader` to read H.264 and HEVC frames (or compressed packets when output
//! settings are nil) from local MP4/MOV video tracks. Uses `crate::apple::media::core_video` and
//! `crate::apple::media::video_toolbox`.
//!
//! Main parts, in order: `VideoTrackReader` definition, `open`, `next_sample_buffer`, and `Drop`.

use crate::apple::media::core_video::{self, CmTimeRange};
use crate::apple::media::video_toolbox::{
    make_compressed_video_sample, pixel_buffer_from_frame, requested_pixel_format, VideoStream,
};
use crate::apple_objects::runtime::Id;

const TIME_EPSILON_SECONDS: f64 = 1e-4;

/// Active decoding or packet-reading state for one video `AVAssetReaderTrackOutput`.
pub(super) struct VideoTrackReader {
    stream: VideoStream,
    pixel_format: u32,
    compressed_only: bool,
    format_description: Id,
    start_seconds: f64,
    end_seconds: f64,
}

impl VideoTrackReader {
    /// Opens `track_id` from the MP4/MOV file at `path` for reading within `range`.
    pub(super) fn open(path: &str, track_id: i32, settings: Id, range: CmTimeRange) -> Result<Self, String> {
        let compressed_only = settings == 0;
        let mut stream = VideoStream::open(path, Some(track_id), !compressed_only)?;
        let start_seconds = if range.start.is_numeric() {
            range.start.seconds().max(0.0)
        } else {
            0.0
        };
        let end_seconds = if range.duration.is_numeric() {
            start_seconds + range.duration.seconds().max(0.0)
        } else {
            f64::INFINITY
        };
        if start_seconds > 0.0 {
            stream.seek_to_keyframe_before(start_seconds);
        }
        let pixel_format = requested_pixel_format(settings);
        let format_description = if compressed_only {
            stream.track.make_format_description()
        } else {
            0
        };
        Ok(Self {
            stream,
            pixel_format,
            compressed_only,
            format_description,
            start_seconds,
            end_seconds,
        })
    }

    /// Reads the next `CMSampleBuffer` (decoded `CVPixelBuffer` or compressed packet) inside range.
    pub(super) fn next_sample_buffer(&mut self) -> Option<Id> {
        if self.compressed_only {
            return self.next_compressed_sample();
        }
        self.next_decoded_sample()
    }

    fn next_compressed_sample(&mut self) -> Option<Id> {
        let (bytes, presentation_time, decode_time, duration, keyframe) = self.stream.next_compressed_packet()?;
        // Packets are in decode order, so only the decode time says that nothing earlier follows.
        if decode_time.seconds() >= self.end_seconds {
            return None;
        }
        Some(make_compressed_video_sample(
            bytes,
            self.format_description,
            presentation_time,
            decode_time,
            duration,
            keyframe,
        ))
    }

    fn next_decoded_sample(&mut self) -> Option<Id> {
        loop {
            let (frame, presentation_time, duration) = self.stream.next_decoded_frame()?;
            let seconds = presentation_time.seconds();
            if seconds + TIME_EPSILON_SECONDS < self.start_seconds {
                continue;
            }
            if seconds >= self.end_seconds {
                return None;
            }
            let Some(pixel_buffer) = pixel_buffer_from_frame(&frame, self.pixel_format) else {
                continue;
            };
            let sample = core_video::make_image_sample(pixel_buffer, presentation_time, duration);
            core_video::released(pixel_buffer);
            return Some(sample);
        }
    }
}

impl Drop for VideoTrackReader {
    fn drop(&mut self) {
        if self.format_description != 0 {
            core_video::released(self.format_description);
        }
    }
}
