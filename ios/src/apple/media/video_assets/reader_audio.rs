//! Audio decoding, resampling, audio-mix volume ramps, and `MTAudioProcessingTap` execution for `AVAssetReader`.
//!
//! Used by `super::reader` so audio tracks read through `AVAssetReaderTrackOutput` and
//! `AVAssetReaderAudioMixOutput` decode cleanly and invoke taps outside any reader table lock.
//!
//! Uses `super::audio_mix`, `super::super::core_media`, `super::super::core_video`,
//! `crate::apple::audio::{audio_file, audio_queue}`, and `crate::apple::shared::counted`.
//!
//! Main parts, in order: `SoundReader` and `DecodedAudioChunk`, stored packet reading, decoded
//! float chunk reading, and lock-free mix/tap finalization.

use super::super::core_media::{process_tap, tap_is_post_effects, unprepare_tap};
use super::super::core_video::{self, CmTime, CmTimeRange};
use super::audio_mix::volume_at;
use super::compositions::AudioSegmentClip;
use crate::apple::audio::audio_file::{self, Asbd, Parsed};
use crate::apple::audio::audio_queue::{self, Decoder};
use crate::apple::shared::counted;
use crate::apple_objects::runtime::Id;

/// Frames of decoded sound emitted per `CMSampleBuffer`.
pub(super) const FRAMES_PER_SAMPLE: usize = 4096;

/// Active decoding state for one `AVAssetReaderTrackOutput` or `AVAssetReaderAudioMixOutput`.
pub(super) struct SoundReader {
    pub(super) parsed: Parsed,
    /// `None` when the game asked for no output settings and receives stored packets directly.
    pub(super) decoder: Option<Decoder>,
    pub(super) output_format: Asbd,
    pub(super) next_packet: u64,
    /// Decoded floats in source channel layout waiting to be resampled and emitted.
    pub(super) pending: Vec<f32>,
    /// Source frames to drop at the start and the exclusive end frame inside the source.
    pub(super) skip: u64,
    pub(super) end: u64,
    pub(super) decoded_frames: u64,
    pub(super) sent_frames: u64,
    /// Fractional resampling cursor in source frames into `pending`.
    pub(super) position: f64,
    pub(super) mix_parameters: Id,
    pub(super) tap: Id,
    pub(super) tap_started: bool,
}

impl Drop for SoundReader {
    fn drop(&mut self) {
        if self.tap != 0 {
            unprepare_tap(self.tap);
            counted::release(self.tap);
        }
        counted::release(self.mix_parameters);
    }
}

/// Segment-stepping decoded audio reader for edited `AVCompositionTrack` audio tracks.
pub(super) struct CompositionAudioReader {
    clips: Vec<AudioSegmentClip>,
    next_clip: usize,
    output_format: Asbd,
    range_start_seconds: f64,
    range_end_seconds: f64,
    active_source: Option<ActiveAudioClip>,
    silent_remaining: usize,
    sent_frames: u64,
    mix_parameters: Id,
    tap: Id,
    tap_started: bool,
}

struct ActiveAudioClip {
    parsed: Parsed,
    decoder: Decoder,
    next_packet: u64,
    pending: Vec<f32>,
    skip: u64,
    end: u64,
    decoded_frames: u64,
    position: f64,
    step: f64,
}

impl Drop for CompositionAudioReader {
    fn drop(&mut self) {
        if self.tap != 0 {
            unprepare_tap(self.tap);
            counted::release(self.tap);
        }
        counted::release(self.mix_parameters);
    }
}

impl CompositionAudioReader {
    /// Validates every segment source and constructs a composition audio reader.
    pub(super) fn open(
        clips: Vec<AudioSegmentClip>,
        output_format: Asbd,
        range: CmTimeRange,
        mix_parameters: Id,
        tap: Id,
    ) -> Result<Self, String> {
        for clip in &clips {
            if let Some(path) = clip.source_path.as_deref() {
                let parsed = audio_file::parse_path(path).map_err(|code| format!("{path}: parse error {code}"))?;
                let _ = Decoder::new(&parsed.format, &parsed.cookie)?;
            }
        }
        let range_start_seconds = if range.start.is_numeric() {
            range.start.seconds().max(0.0)
        } else {
            0.0
        };
        let range_end_seconds = if range.duration.is_numeric() {
            range_start_seconds + range.duration.seconds().max(0.0)
        } else {
            f64::INFINITY
        };
        let first_frame = (range_start_seconds * output_format.rate.max(1.0)).round() as u64;
        Ok(Self {
            clips,
            next_clip: 0,
            output_format,
            range_start_seconds,
            range_end_seconds,
            active_source: None,
            silent_remaining: 0,
            sent_frames: first_frame,
            mix_parameters: counted::retain(mix_parameters),
            tap: counted::retain(tap),
            tap_started: false,
        })
    }

    fn advance_clip(&mut self) -> bool {
        let out_rate = self.output_format.rate.max(1.0);
        while self.next_clip < self.clips.len() {
            let clip = self.clips[self.next_clip].clone();
            self.next_clip += 1;
            let clip_end = clip.target_start_seconds + clip.target_duration_seconds;
            if clip_end <= self.range_start_seconds || clip.target_start_seconds >= self.range_end_seconds {
                continue;
            }
            let clipped_start = clip.target_start_seconds.max(self.range_start_seconds);
            let clipped_end = clip_end.min(self.range_end_seconds);
            let visible_target = (clipped_end - clipped_start).max(0.0);
            if visible_target <= 0.0 {
                continue;
            }
            let Some(path) = clip.source_path.as_deref() else {
                self.silent_remaining = (visible_target * out_rate).round() as usize;
                if self.silent_remaining > 0 {
                    return true;
                }
                continue;
            };
            let Ok(parsed) = audio_file::parse_path(path) else {
                continue;
            };
            let Ok(decoder) = Decoder::new(&parsed.format, &parsed.cookie) else {
                continue;
            };
            let source_rate = decoder.rate.max(1.0);
            let speed_scale = Some(clip.source_duration_seconds / clip.target_duration_seconds)
                .filter(|ratio| ratio.is_finite() && *ratio > 0.0)
                .unwrap_or(1.0);
            let source_offset = clip.source_start_seconds + (clipped_start - clip.target_start_seconds) * speed_scale;
            let source_end_seconds = source_offset + visible_target * speed_scale;
            let skip = (source_offset * source_rate).round() as u64 + parsed.priming as u64;
            let end = ((source_end_seconds * source_rate).round() as u64 + parsed.priming as u64)
                .min(parsed.priming as u64 + parsed.valid_frames());
            self.active_source = Some(ActiveAudioClip {
                parsed,
                decoder,
                next_packet: 0,
                pending: Vec::new(),
                skip,
                end,
                decoded_frames: 0,
                position: 0.0,
                step: (source_rate / out_rate) * speed_scale,
            });
            return true;
        }
        false
    }

    /// Reads the next decoded chunk (or silence for empty segments) from the composition.
    pub(super) fn next_chunk(&mut self) -> Option<DecodedAudioChunk> {
        let out_channels = self.output_format.channels.max(1) as usize;
        loop {
            if self.silent_remaining > 0 {
                let count = self.silent_remaining.min(FRAMES_PER_SAMPLE);
                self.silent_remaining -= count;
                let frame_time = self.sent_frames;
                self.sent_frames += count as u64;
                let start_of_stream = !self.tap_started;
                self.tap_started = true;
                let end_of_stream = self.silent_remaining == 0 && self.next_clip >= self.clips.len();
                return Some(DecodedAudioChunk {
                    samples: vec![0.0; count * out_channels],
                    frames: count,
                    frame_time,
                    format: self.output_format,
                    mix_parameters: counted::retain(self.mix_parameters),
                    tap: counted::retain(self.tap),
                    start_of_stream,
                    end_of_stream,
                });
            }
            if let Some(active) = self.active_source.as_mut() {
                if let Some((remapped, made)) = read_active_clip_chunk(active, out_channels) {
                    let frame_time = self.sent_frames;
                    self.sent_frames += made as u64;
                    let start_of_stream = !self.tap_started;
                    self.tap_started = true;
                    let end_of_stream = active.decoded_frames >= active.end
                        && active.pending.is_empty()
                        && self.next_clip >= self.clips.len();
                    return Some(DecodedAudioChunk {
                        samples: remapped,
                        frames: made,
                        frame_time,
                        format: self.output_format,
                        mix_parameters: counted::retain(self.mix_parameters),
                        tap: counted::retain(self.tap),
                        start_of_stream,
                        end_of_stream,
                    });
                }
                self.active_source = None;
            }
            if !self.advance_clip() {
                return None;
            }
        }
    }
}

fn read_active_clip_chunk(active: &mut ActiveAudioClip, out_channels: usize) -> Option<(Vec<f32>, usize)> {
    let source_channels = active.parsed.format.channels.max(1) as usize;
    let mut frames = Vec::new();
    let mut made = 0;
    while made < FRAMES_PER_SAMPLE {
        // The source is decoded as far as this frame needs, keeping nothing already passed: a clip
        // played very fast would otherwise have the whole of it held.
        while active.pending.len() / source_channels < active.position as usize + 2
            && active.decoded_frames < active.end
        {
            let passed = (active.position as usize).min(active.pending.len() / source_channels);
            active.pending.drain(..passed * source_channels);
            active.position -= passed as f64;
            let Some(packet) = active.parsed.packet(active.next_packet) else {
                active.end = active.decoded_frames;
                break;
            };
            active.next_packet += 1;
            let mut decoded = Vec::new();
            active.decoder.decode(
                active
                    .parsed
                    .data
                    .get(packet.offset..packet.offset + packet.size as usize)
                    .unwrap_or(&[]),
                packet.frames,
                &mut decoded,
            );
            let frames = (decoded.len() / source_channels) as u64;
            let first = active.decoded_frames;
            active.decoded_frames += frames;
            let from = active.skip.saturating_sub(first).min(frames) as usize;
            let to = active.end.saturating_sub(first).min(frames) as usize;
            if to > from {
                active
                    .pending
                    .extend_from_slice(&decoded[from * source_channels..to * source_channels]);
            }
        }
        let available = active.pending.len() / source_channels;
        let index = active.position as usize;
        if index >= available {
            break;
        }
        let next = (index + 1).min(available - 1);
        let fraction = (active.position - index as f64) as f32;
        for channel in 0..source_channels {
            let first = active.pending[index * source_channels + channel];
            let second = active.pending[next * source_channels + channel];
            frames.push(first + (second - first) * fraction);
        }
        made += 1;
        active.position += active.step;
    }
    if made == 0 {
        return None;
    }
    let mut remapped = Vec::with_capacity(made * out_channels);
    audio_queue::remap(&frames, source_channels, out_channels, &mut remapped);
    Some((remapped, made))
}

/// Decoded float chunk ready for lock-free audio mix and tap processing.
pub(super) struct DecodedAudioChunk {
    pub(super) samples: Vec<f32>,
    pub(super) frames: usize,
    pub(super) frame_time: u64,
    pub(super) format: Asbd,
    pub(super) mix_parameters: Id,
    pub(super) tap: Id,
    pub(super) start_of_stream: bool,
    pub(super) end_of_stream: bool,
}

/// Reads stored sound inside the reader's time range as `(bytes, samples, frames, frame_time)`.
pub(super) fn next_stored(reader: &mut SoundReader) -> Option<(Vec<u8>, usize, usize, u64)> {
    if reader.parsed.format.format == audio_file::LPCM {
        let start = reader.decoded_frames.max(reader.skip);
        let stop = reader
            .end
            .min(reader.parsed.packet_count())
            .min(start + FRAMES_PER_SAMPLE as u64);
        if start >= stop {
            return None;
        }
        let (first, last) = (reader.parsed.packet(start)?, reader.parsed.packet(stop - 1)?);
        let bytes = reader
            .parsed
            .data
            .get(first.offset..last.offset + last.size as usize)?
            .to_vec();
        reader.decoded_frames = stop;
        let frames = (stop - start) as usize;
        return Some((bytes, frames, frames, start));
    }
    loop {
        if reader.decoded_frames >= reader.end {
            return None;
        }
        let packet = reader.parsed.packet(reader.next_packet)?;
        reader.next_packet += 1;
        let frame_time = reader.decoded_frames;
        reader.decoded_frames += packet.frames as u64;
        if reader.decoded_frames <= reader.skip && packet.frames > 0 {
            continue;
        }
        let bytes = reader
            .parsed
            .data
            .get(packet.offset..packet.offset + packet.size as usize)?
            .to_vec();
        return Some((
            bytes,
            1,
            packet.frames as usize,
            frame_time.saturating_sub(reader.parsed.priming as u64),
        ));
    }
}

/// Decodes, resamples, and channel-remaps up to `FRAMES_PER_SAMPLE` output frames into floats.
pub(super) fn next_decoded_floats(reader: &mut SoundReader) -> Option<DecodedAudioChunk> {
    let source_channels = reader.parsed.format.channels.max(1) as usize;
    let decoder = reader.decoder.as_mut()?;
    let step = decoder.rate / reader.output_format.rate.max(1.0);
    let wanted_source = (FRAMES_PER_SAMPLE as f64 * step).ceil() as usize + 2;
    while reader.pending.len() / source_channels < reader.position as usize + wanted_source
        && reader.decoded_frames < reader.end
    {
        let Some(packet) = reader.parsed.packet(reader.next_packet) else {
            break;
        };
        reader.next_packet += 1;
        let mut decoded = Vec::new();
        decoder.decode(
            reader
                .parsed
                .data
                .get(packet.offset..packet.offset + packet.size as usize)
                .unwrap_or(&[]),
            packet.frames,
            &mut decoded,
        );
        let frames = (decoded.len() / source_channels) as u64;
        let first = reader.decoded_frames;
        reader.decoded_frames += frames;
        let from = reader.skip.saturating_sub(first).min(frames) as usize;
        let to = reader.end.saturating_sub(first).min(frames) as usize;
        if to > from {
            reader
                .pending
                .extend_from_slice(&decoded[from * source_channels..to * source_channels]);
        }
    }
    let available = reader.pending.len() / source_channels;
    let mut frames = Vec::new();
    let mut made = 0;
    while made < FRAMES_PER_SAMPLE {
        let cursor = reader.position + made as f64 * step;
        let index = cursor as usize;
        if index >= available || (index + 1 >= available && step != 1.0 && reader.decoded_frames < reader.end) {
            break;
        }
        let next = (index + 1).min(available - 1);
        let fraction = (cursor - index as f64) as f32;
        for channel in 0..source_channels {
            let first_sample = reader.pending[index * source_channels + channel];
            let second_sample = reader.pending[next * source_channels + channel];
            frames.push(first_sample + (second_sample - first_sample) * fraction);
        }
        made += 1;
    }
    if made == 0 {
        return None;
    }
    let end = reader.position + made as f64 * step;
    let used = (end as usize).min(available);
    reader.pending.drain(..used * source_channels);
    reader.position = end - used as f64;
    let mut remapped = Vec::with_capacity(made * reader.output_format.channels as usize);
    audio_queue::remap(
        &frames,
        source_channels,
        reader.output_format.channels as usize,
        &mut remapped,
    );
    let frame_time = reader.sent_frames;
    reader.sent_frames += made as u64;
    let start_of_stream = !reader.tap_started;
    reader.tap_started = true;
    let end_of_stream = reader.decoded_frames >= reader.end && reader.pending.is_empty();
    Some(DecodedAudioChunk {
        samples: remapped,
        frames: made,
        frame_time,
        format: reader.output_format,
        mix_parameters: counted::retain(reader.mix_parameters),
        tap: counted::retain(reader.tap),
        start_of_stream,
        end_of_stream,
    })
}

/// Packs interleaved float samples into interleaved or non-interleaved PCM bytes matching `format`.
fn pack_interleaved_pcm(samples: &[f32], frames: usize, format: &Asbd) -> Vec<u8> {
    if format.flags & audio_file::FLAG_NON_INTERLEAVED == 0 {
        let mut bytes = vec![0u8; frames * format.bytes_per_frame as usize];
        audio_queue::write_pcm(samples, format, &mut bytes);
        return bytes;
    }
    let channels = format.channels.max(1) as usize;
    let plane_bytes = frames * format.bytes_per_frame.max(1) as usize;
    let mono_format = Asbd {
        flags: format.flags & !audio_file::FLAG_NON_INTERLEAVED,
        channels: 1,
        ..*format
    };
    let mut bytes = vec![0u8; channels * plane_bytes];
    let mut channel_floats = vec![0.0f32; frames];
    for channel in 0..channels {
        for frame in 0..frames {
            channel_floats[frame] = samples[frame * channels + channel];
        }
        let start = channel * plane_bytes;
        audio_queue::write_pcm(&channel_floats, &mono_format, &mut bytes[start..start + plane_bytes]);
    }
    bytes
}

/// Packs planar per-channel float buffers into interleaved or non-interleaved PCM bytes matching `format`.
fn pack_planar_pcm(planar: &[Vec<f32>], frames: usize, format: &Asbd) -> Vec<u8> {
    if format.flags & audio_file::FLAG_NON_INTERLEAVED != 0 {
        let channels = format.channels.max(1) as usize;
        let plane_bytes = frames * format.bytes_per_frame.max(1) as usize;
        let mono_format = Asbd {
            flags: format.flags & !audio_file::FLAG_NON_INTERLEAVED,
            channels: 1,
            ..*format
        };
        let mut bytes = vec![0u8; channels * plane_bytes];
        for (channel, plane) in planar.iter().take(channels).enumerate() {
            let start = channel * plane_bytes;
            audio_queue::write_pcm(&plane[..frames], &mono_format, &mut bytes[start..start + plane_bytes]);
        }
        return bytes;
    }
    let channels = format.channels.max(1) as usize;
    let mut interleaved = Vec::with_capacity(frames * channels);
    for frame in 0..frames {
        for channel_buffer in planar.iter().take(channels) {
            interleaved.push(channel_buffer[frame]);
        }
    }
    let mut bytes = vec![0u8; frames * format.bytes_per_frame as usize];
    audio_queue::write_pcm(&interleaved, format, &mut bytes);
    bytes
}

/// Applies audio-mix volume ramps and `MTAudioProcessingTap` outside any lock, then packs PCM.
pub(super) fn finalize_audio_chunk(chunk: DecodedAudioChunk) -> Id {
    let rate = chunk.format.rate.max(1.0);
    let scale = rate.round().clamp(1.0, i32::MAX as f64) as i32;
    if chunk.mix_parameters == 0 && chunk.tap == 0 {
        let bytes = pack_interleaved_pcm(&chunk.samples, chunk.frames, &chunk.format);
        return core_video::make_audio_sample(
            bytes,
            chunk.format,
            chunk.frames,
            chunk.frames,
            CmTime::new(chunk.frame_time as i64, scale),
        );
    }
    let channels = chunk.format.channels.max(1) as usize;
    let mut planar = vec![vec![0.0f32; chunk.frames]; channels];
    for frame in 0..chunk.frames {
        for (channel, plane) in planar.iter_mut().enumerate() {
            plane[frame] = chunk.samples[frame * channels + channel];
        }
    }
    let apply_volume = |buffers: &mut [Vec<f32>]| {
        if chunk.mix_parameters == 0 {
            return;
        }
        let count = buffers.first().map_or(0, Vec::len);
        for frame in 0..count {
            let seconds = (chunk.frame_time as f64 + frame as f64) / rate;
            let gain = volume_at(chunk.mix_parameters, seconds);
            for channel_buffer in buffers.iter_mut() {
                channel_buffer[frame] *= gain;
            }
        }
    };
    if chunk.tap != 0 {
        let post_effects = tap_is_post_effects(chunk.tap);
        if post_effects {
            apply_volume(&mut planar);
        }
        let _ = process_tap(
            chunk.tap,
            &mut planar,
            rate,
            chunk.frame_time as i64,
            chunk.start_of_stream,
            chunk.end_of_stream,
        );
        if !post_effects {
            apply_volume(&mut planar);
        }
    } else {
        apply_volume(&mut planar);
    }
    counted::release(chunk.mix_parameters);
    counted::release(chunk.tap);

    let out_frames = planar.first().map_or(0, Vec::len);
    let bytes = pack_planar_pcm(&planar, out_frames, &chunk.format);
    core_video::make_audio_sample(
        bytes,
        chunk.format,
        out_frames,
        out_frames,
        CmTime::new(chunk.frame_time as i64, scale),
    )
}
