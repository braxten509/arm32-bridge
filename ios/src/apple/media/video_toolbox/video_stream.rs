//! A seekable stream of decoded frames (or stored packets) from one MP4/MOV video track.
//!
//! Used by `crate::apple::media::video_assets::video_reader` and
//! `crate::apple::media::media::video_output`. Uses `super::{decoder, mp4_video, yuv}` and
//! `crate::apple::media::core_video::CmTime`.
//!
//! Main parts, in order: constants, `VideoStream` opening, seeking and stepping, and its private
//! frame-timing helpers.

use super::decoder::VideoDecoder;
use super::mp4_video::Mp4VideoTrack;
use super::yuv::DecodedFrame;
use crate::apple::media::core_video::CmTime;
use std::collections::VecDeque;
use std::fs::File;

/// Far above any decoder's reorder depth; older times belong to packets that gave no picture.
const MAX_PENDING_TIMES: usize = 64;

/// Active seekable video stream pairing an `Mp4VideoTrack` with an open file and `VideoDecoder`.
pub struct VideoStream {
    pub track: Mp4VideoTrack,
    file: File,
    decoder: Option<VideoDecoder>,
    next_packet_index: usize,
    flushed: bool,
    pending_times: Vec<(CmTime, CmTime, i64)>,
    ready_frames: VecDeque<(DecodedFrame, CmTime, CmTime)>,
    last_frame: Option<(DecodedFrame, CmTime, CmTime)>,
    last_frame_seconds: Option<f64>,
}

impl VideoStream {
    /// Opens an MP4/MOV video track at `path`, optionally creating a live video decoder.
    pub fn open(path: &str, wanted_track_id: Option<i32>, decode: bool) -> Result<Self, String> {
        let track = Mp4VideoTrack::open(path, wanted_track_id)?;
        let file = File::open(path).map_err(|error| format!("{path}: {error}"))?;
        let decoder = if decode {
            Some(VideoDecoder::new(track.config.clone())?)
        } else {
            None
        };
        Ok(Self {
            track,
            file,
            decoder,
            next_packet_index: 0,
            flushed: false,
            pending_times: Vec::new(),
            ready_frames: VecDeque::new(),
            last_frame: None,
            last_frame_seconds: None,
        })
    }

    /// Repositions the stream to the nearest keyframe at or before `start_seconds`.
    pub fn seek_to_keyframe_before(&mut self, start_seconds: f64) {
        let target_index = self.track.sample_index_at_time(start_seconds).unwrap_or(0);
        let keyframe_index = self.track.preceding_keyframe(target_index);
        self.reset_to_packet(keyframe_index);
    }

    /// Returns the next compressed video packet as `(bytes, pts, dts, duration, keyframe)`.
    pub fn next_compressed_packet(&mut self) -> Option<(Vec<u8>, CmTime, CmTime, CmTime, bool)> {
        let index = self.next_packet_index;
        let packet = *self.track.packets.get(index)?;
        self.next_packet_index += 1;
        let bytes = self.track.read_packet_bytes(&mut self.file, index).ok()?;
        Some((
            bytes,
            self.track.cm_time(packet.presentation_time),
            self.track.cm_time(packet.decode_time),
            self.track.cm_time(packet.duration),
            packet.keyframe,
        ))
    }

    /// Decodes and returns the next display-ordered frame as `(frame, pts, duration)`.
    pub fn next_decoded_frame(&mut self) -> Option<(DecodedFrame, CmTime, CmTime)> {
        if let Some(frame) = self.ready_frames.pop_front() {
            return Some(frame);
        }
        while self.next_packet_index < self.track.packets.len() {
            let index = self.next_packet_index;
            let packet = self.track.packets[index];
            self.next_packet_index += 1;
            let Ok(bytes) = self.track.read_packet_bytes(&mut self.file, index) else {
                continue;
            };
            let pts = self.track.cm_time(packet.presentation_time);
            let duration = self.track.cm_time(packet.duration);
            let pts_us = (pts.seconds() * 1_000_000.0).round() as i64;
            if self.pending_times.len() >= MAX_PENDING_TIMES {
                self.pending_times.remove(0);
            }
            self.pending_times.push((pts, duration, pts_us));
            let decoded = match self.decoder.as_mut() {
                Some(decoder) => decoder.decode_packet(&bytes, pts_us).unwrap_or_default(),
                None => return None,
            };
            self.enqueue_decoded_frames(decoded);
            if let Some(frame) = self.ready_frames.pop_front() {
                return Some(frame);
            }
        }
        if !self.flushed {
            self.flushed = true;
            let flushed = match self.decoder.as_mut() {
                Some(decoder) => decoder.flush().unwrap_or_default(),
                None => Vec::new(),
            };
            self.enqueue_decoded_frames(flushed);
            if let Some(frame) = self.ready_frames.pop_front() {
                return Some(frame);
            }
        }
        None
    }

    /// Steps or seeks to produce the decoded frame displayed at `target_seconds`.
    pub fn frame_at_seconds(&mut self, target_seconds: f64) -> Option<(DecodedFrame, CmTime)> {
        let clamped_target = target_seconds.max(0.0);
        let target_index = self.track.sample_index_at_time(clamped_target)?;
        let target_pts_seconds = self.track.packet_seconds(target_index);

        if let Some(last_seconds) = self.last_frame_seconds {
            if (last_seconds - target_pts_seconds).abs() < 1e-4 {
                if let Some((frame, pts, _)) = &self.last_frame {
                    return Some((frame.clone(), *pts));
                }
            }
            let keyframe_index = self.track.preceding_keyframe(target_index);
            if target_pts_seconds + 1e-4 < last_seconds || keyframe_index > self.next_packet_index {
                self.reset_to_packet(keyframe_index);
            }
        } else {
            let keyframe_index = self.track.preceding_keyframe(target_index);
            if keyframe_index > 0 {
                self.reset_to_packet(keyframe_index);
            }
        }

        loop {
            if let Some(last_seconds) = self.last_frame_seconds {
                if last_seconds + 1e-4 >= target_pts_seconds {
                    break;
                }
            }
            let Some((frame, pts, duration)) = self.next_decoded_frame() else {
                break;
            };
            let frame_seconds = pts.seconds();
            self.last_frame_seconds = Some(frame_seconds);
            self.last_frame = Some((frame, pts, duration));
        }

        self.last_frame.as_ref().map(|(frame, pts, _)| (frame.clone(), *pts))
    }

    fn reset_to_packet(&mut self, packet_index: usize) {
        self.next_packet_index = packet_index;
        self.flushed = false;
        self.pending_times.clear();
        self.ready_frames.clear();
        self.last_frame = None;
        self.last_frame_seconds = None;
        if let Some(decoder) = self.decoder.as_mut() {
            let _ = decoder.reset();
        }
    }

    fn enqueue_decoded_frames(&mut self, decoded: Vec<DecodedFrame>) {
        for frame in decoded {
            let (pts, duration) = self.take_matching_time(frame.presentation_time_us);
            self.ready_frames.push_back((frame, pts, duration));
        }
    }

    fn take_matching_time(&mut self, presentation_time_us: i64) -> (CmTime, CmTime) {
        if self.pending_times.is_empty() {
            return (CmTime::new(presentation_time_us.max(0), 1_000_000), CmTime::new(1, 30));
        }
        if let Some(position) = self
            .pending_times
            .iter()
            .position(|&(_, _, queued_us)| (queued_us - presentation_time_us).abs() <= 500)
        {
            let (pts, duration, _) = self.pending_times.remove(position);
            return (pts, duration);
        }
        let earliest = self
            .pending_times
            .iter()
            .enumerate()
            .min_by_key(|(_, (_, _, queued_us))| *queued_us)
            .map(|(index, _)| index)
            .unwrap_or(0);
        let (pts, duration, _) = self.pending_times.remove(earliest);
        (pts, duration)
    }
}
