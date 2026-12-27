//! Video track decoding state for `AVAssetReaderTrackOutput`.
//!
//! Used by `super::reader` to read H.264 and HEVC frames (or compressed packets when output
//! settings are nil) from local MP4/MOV video tracks. Uses `crate::apple::media::core_video` and
//! `crate::apple::media::video_toolbox`.
//!
//! Main parts, in order: `VideoTrackReader` definition, `open`, `next_sample_buffer`, and `Drop`.

use crate::apple::media::core_video::{self, time_from_seconds, CmTime, CmTimeRange};
use crate::apple::media::video_assets::compositions::VideoSegmentClip;
use crate::apple::media::video_toolbox::{
    make_compressed_video_sample, pixel_buffer_from_frame, requested_pixel_format, VideoStream,
};
use crate::apple_objects::runtime::Id;

const TIME_EPSILON_SECONDS: f64 = 1e-4;

struct ActiveSegmentVideo {
    stream: VideoStream,
    format_description: Id,
    source_start: f64,
    source_end: f64,
    target_start: f64,
    time_scale: f64,
}

impl Drop for ActiveSegmentVideo {
    fn drop(&mut self) {
        if self.format_description != 0 {
            core_video::released(self.format_description);
        }
    }
}

/// Active decoding or packet-reading state for one video `AVAssetReaderTrackOutput`.
pub(super) struct VideoTrackReader {
    clips: Vec<VideoSegmentClip>,
    next_clip: usize,
    active: Option<ActiveSegmentVideo>,
    pixel_format: u32,
    compressed_only: bool,
    start_seconds: f64,
    end_seconds: f64,
}

impl VideoTrackReader {
    /// Opens `track_id` from the MP4/MOV file at `path` for reading within `range`.
    pub(super) fn open(path: &str, track_id: i32, settings: Id, range: CmTimeRange) -> Result<Self, String> {
        let clip = VideoSegmentClip {
            source_path: Some(path.to_string()),
            source_track_id: track_id,
            source_start_seconds: 0.0,
            source_duration_seconds: f64::INFINITY,
            target_start_seconds: 0.0,
            target_duration_seconds: f64::INFINITY,
        };
        Self::open_segments(vec![clip], settings, range)
    }

    /// Opens a sequence of edited composition video segments for reading within `range`.
    pub(super) fn open_segments(
        clips: Vec<VideoSegmentClip>,
        settings: Id,
        range: CmTimeRange,
    ) -> Result<Self, String> {
        let compressed_only = settings == 0;
        let pixel_format = requested_pixel_format(settings);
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
        // Validate every non-empty segment eagerly so unplayable compositions fail startReading clearly.
        for clip in &clips {
            if let Some(path) = clip.source_path.as_deref() {
                let track_id = (clip.source_track_id > 0).then_some(clip.source_track_id);
                let _ = VideoStream::open(path, track_id, !compressed_only)?;
            }
        }
        let mut reader = Self {
            clips,
            next_clip: 0,
            active: None,
            pixel_format,
            compressed_only,
            start_seconds,
            end_seconds,
        };
        reader.advance_clip();
        Ok(reader)
    }

    /// Reads the next `CMSampleBuffer` (decoded `CVPixelBuffer` or compressed packet) inside range.
    pub(super) fn next_sample_buffer(&mut self) -> Option<Id> {
        loop {
            if self.active.is_none() && !self.advance_clip() {
                return None;
            }
            let sample = if self.compressed_only {
                self.next_compressed_sample()
            } else {
                self.next_decoded_sample()
            };
            if sample.is_some() {
                return sample;
            }
            self.active = None;
        }
    }

    fn advance_clip(&mut self) -> bool {
        while self.next_clip < self.clips.len() {
            let clip = self.clips[self.next_clip].clone();
            self.next_clip += 1;
            let Some(path) = clip.source_path.as_deref() else {
                continue;
            };
            let clip_end = clip.target_start_seconds + clip.target_duration_seconds;
            if clip_end <= self.start_seconds || clip.target_start_seconds >= self.end_seconds {
                continue;
            }
            let track_id = (clip.source_track_id > 0).then_some(clip.source_track_id);
            let Ok(mut stream) = VideoStream::open(path, track_id, !self.compressed_only) else {
                continue;
            };
            let time_scale = if clip.target_duration_seconds.is_finite()
                && clip.source_duration_seconds.is_finite()
                && clip.source_duration_seconds > 0.0
            {
                (clip.target_duration_seconds / clip.source_duration_seconds).clamp(0.05, 20.0)
            } else {
                1.0
            };
            let clipped_target_start = clip.target_start_seconds.max(self.start_seconds);
            let clipped_target_end = clip_end.min(self.end_seconds);
            let source_start =
                clip.source_start_seconds + (clipped_target_start - clip.target_start_seconds) / time_scale;
            let source_end = if clipped_target_end.is_finite() {
                clip.source_start_seconds + (clipped_target_end - clip.target_start_seconds) / time_scale
            } else {
                f64::INFINITY
            };
            if source_start > 0.0 {
                stream.seek_to_keyframe_before(source_start);
            }
            let format_description = if self.compressed_only {
                stream.track.make_format_description()
            } else {
                0
            };
            self.active = Some(ActiveSegmentVideo {
                stream,
                format_description,
                source_start,
                source_end,
                target_start: clipped_target_start,
                time_scale,
            });
            return true;
        }
        false
    }

    fn remap_time(active: &ActiveSegmentVideo, original: CmTime) -> CmTime {
        if (active.target_start - active.source_start).abs() <= 1e-6 && (active.time_scale - 1.0).abs() <= 1e-6 {
            return original;
        }
        let mapped_seconds = active.target_start + (original.seconds() - active.source_start) * active.time_scale;
        time_from_seconds(mapped_seconds.max(0.0), original.timescale.max(600))
    }

    fn next_compressed_sample(&mut self) -> Option<Id> {
        let active = self.active.as_mut()?;
        loop {
            let (bytes, presentation_time, decode_time, duration, keyframe) = active.stream.next_compressed_packet()?;
            if decode_time.seconds() + TIME_EPSILON_SECONDS < active.source_start {
                continue;
            }
            if decode_time.seconds() >= active.source_end {
                return None;
            }
            let mapped_pts = Self::remap_time(active, presentation_time);
            let mapped_dts = Self::remap_time(active, decode_time);
            let mapped_dur = if (active.time_scale - 1.0).abs() <= 1e-6 {
                duration
            } else {
                time_from_seconds(duration.seconds() * active.time_scale, duration.timescale.max(600))
            };
            return Some(make_compressed_video_sample(
                bytes,
                active.format_description,
                mapped_pts,
                mapped_dts,
                mapped_dur,
                keyframe,
            ));
        }
    }

    fn next_decoded_sample(&mut self) -> Option<Id> {
        let active = self.active.as_mut()?;
        loop {
            let (frame, presentation_time, duration) = active.stream.next_decoded_frame()?;
            let seconds = presentation_time.seconds();
            if seconds + TIME_EPSILON_SECONDS < active.source_start {
                continue;
            }
            if seconds >= active.source_end {
                return None;
            }
            let Some(pixel_buffer) = pixel_buffer_from_frame(&frame, self.pixel_format) else {
                continue;
            };
            let mapped_pts = Self::remap_time(active, presentation_time);
            let mapped_dur = if (active.time_scale - 1.0).abs() <= 1e-6 {
                duration
            } else {
                time_from_seconds(duration.seconds() * active.time_scale, duration.timescale.max(600))
            };
            let sample = core_video::make_image_sample(pixel_buffer, mapped_pts, mapped_dur);
            core_video::released(pixel_buffer);
            return Some(sample);
        }
    }
}
