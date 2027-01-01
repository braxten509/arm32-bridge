//! Background audio decoding worker and lock-free SPSC ring buffer for `audio_mix_player`.
//!
//! Used by `super::audio_mix_player` so audio decoding, resampling, and composition segment
//! stepping happen on a worker thread and push PCM frames into a preallocated lock-free ring
//! buffer without ever allocating or locking on the audio render thread.
//!
//! Uses `crate::apple::audio::{audio_file, audio_queue}` and
//! `crate::apple::media::video_assets::AudioSegmentClip`.
//!
//! Main parts, in order: constants, `PcmRing` and `SharedControl`, format probing, and
//! `decode_worker_loop`.

use std::cell::UnsafeCell;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use crate::apple::audio::audio_file::{self, Parsed};
use crate::apple::audio::audio_queue::{self, Decoder};
use crate::apple::media::video_assets::AudioSegmentClip;

pub(super) const MAX_CHANNELS: usize = 8;
pub(super) const RING_FRAMES: usize = 16_384;
const RING_MASK: usize = RING_FRAMES - 1;
pub(super) const SCRATCH_FRAMES: usize = 512;

/// Single-producer single-consumer lock-free ring buffer of interleaved PCM frames.
pub(super) struct PcmRing {
    samples: Box<[UnsafeCell<f32>]>,
    channels: usize,
    write_frame: AtomicUsize,
    read_frame: AtomicUsize,
}

unsafe impl Sync for PcmRing {}
unsafe impl Send for PcmRing {}

impl PcmRing {
    pub(super) fn new(channels: usize) -> Self {
        let count = RING_FRAMES * channels;
        let mut storage = Vec::with_capacity(count);
        for _ in 0..count {
            storage.push(UnsafeCell::new(0.0));
        }
        Self {
            samples: storage.into_boxed_slice(),
            channels,
            write_frame: AtomicUsize::new(0),
            read_frame: AtomicUsize::new(0),
        }
    }

    pub(super) fn available_read(&self) -> usize {
        self.write_frame
            .load(Ordering::Acquire)
            .wrapping_sub(self.read_frame.load(Ordering::Relaxed))
    }

    pub(super) fn available_write(&self) -> usize {
        RING_FRAMES.saturating_sub(
            self.write_frame
                .load(Ordering::Relaxed)
                .wrapping_sub(self.read_frame.load(Ordering::Acquire)),
        )
    }

    pub(super) fn push_frames(&self, interleaved: &[f32]) -> usize {
        let frames = (interleaved.len() / self.channels).min(self.available_write());
        let mut write = self.write_frame.load(Ordering::Relaxed);
        for frame in 0..frames {
            let base = (write & RING_MASK) * self.channels;
            let source_base = frame * self.channels;
            for channel in 0..self.channels {
                unsafe {
                    *self.samples[base + channel].get() = interleaved[source_base + channel];
                }
            }
            write = write.wrapping_add(1);
        }
        self.write_frame.store(write, Ordering::Release);
        frames
    }

    pub(super) fn push_silence(&self, count: usize) -> usize {
        let frames = count.min(self.available_write());
        let mut write = self.write_frame.load(Ordering::Relaxed);
        for _ in 0..frames {
            let base = (write & RING_MASK) * self.channels;
            for channel in 0..self.channels {
                unsafe {
                    *self.samples[base + channel].get() = 0.0;
                }
            }
            write = write.wrapping_add(1);
        }
        self.write_frame.store(write, Ordering::Release);
        frames
    }

    pub(super) fn pop_planar(&self, planar: &mut [[f32; SCRATCH_FRAMES]; MAX_CHANNELS], max_frames: usize) -> usize {
        let frames = max_frames.min(SCRATCH_FRAMES).min(self.available_read());
        let start_read = self.read_frame.load(Ordering::Relaxed);
        for frame in 0..frames {
            let base = (start_read.wrapping_add(frame) & RING_MASK) * self.channels;
            for (channel, plane) in planar.iter_mut().take(self.channels).enumerate() {
                plane[frame] = unsafe { *self.samples[base + channel].get() };
            }
        }
        self.read_frame
            .store(start_read.wrapping_add(frames), Ordering::Release);
        frames
    }

    pub(super) fn clear_consumer(&self) {
        let write = self.write_frame.load(Ordering::Acquire);
        self.read_frame.store(write, Ordering::Release);
    }
}

/// Atomic state shared between the control thread, background decoder, and audio render thread.
pub(super) struct SharedControl {
    pub(super) ring: PcmRing,
    pub(super) source_rate: f64,
    pub(super) source_channels: usize,
    pub(super) paused: AtomicBool,
    pub(super) muted: AtomicBool,
    pub(super) selection_muted: AtomicBool,
    pub(super) stop: AtomicBool,
    pub(super) finished: AtomicBool,
    pub(super) rate_bits: AtomicU32,
    pub(super) volume_bits: AtomicU32,
    pub(super) seek_generation: AtomicU64,
    pub(super) seek_target_micros: AtomicU64,
    pub(super) rendered_frames: AtomicU64,
    /// The seek that `rendered_frames` belongs to.
    pub(super) rendered_seek: AtomicU64,
}

/// Probes the sample rate and channel count from the first playable clip in `clips`.
pub(super) fn probe_clip_format(clips: &[AudioSegmentClip]) -> Option<(f64, usize)> {
    for clip in clips {
        let Some(path) = clip.source_path.as_deref() else {
            continue;
        };
        let Ok(parsed) = audio_file::parse_path(path) else {
            continue;
        };
        let rate = Decoder::new(&parsed.format, &parsed.cookie)
            .map(|decoder| decoder.rate)
            .unwrap_or(parsed.format.rate)
            .max(1.0);
        return Some((rate, parsed.format.channels.max(1) as usize));
    }
    None
}

/// Resolves a relative HLS URI against `base_path`'s parent directory.
pub(super) fn resolve_relative_uri(base_path: &str, uri: &str) -> String {
    if uri.starts_with('/') {
        return uri.to_string();
    }
    let parent = std::path::Path::new(base_path)
        .parent()
        .map(|folder| folder.to_string_lossy().to_string())
        .unwrap_or_default();
    if parent.is_empty() {
        uri.to_string()
    } else {
        format!("{parent}/{uri}")
    }
}

/// Runs on the background worker thread, decoding clips into `control.ring` and honoring seeks.
pub(super) fn decode_worker_loop(control: Arc<SharedControl>, clips: Vec<AudioSegmentClip>) {
    let mut handled_seek = 0u64;
    let output_rate = control.source_rate;
    let output_channels = control.source_channels;

    'outer: while !control.stop.load(Ordering::Acquire) {
        let current_seek = control.seek_generation.load(Ordering::Acquire);
        let seek_seconds = if current_seek != handled_seek {
            handled_seek = current_seek;
            control.finished.store(false, Ordering::Release);
            control.seek_target_micros.load(Ordering::Acquire) as f64 * 1e-6
        } else {
            if control.finished.load(Ordering::Acquire) {
                thread::sleep(Duration::from_millis(8));
                continue;
            }
            0.0
        };

        for clip in &clips {
            if control.stop.load(Ordering::Acquire) {
                break 'outer;
            }
            if control.seek_generation.load(Ordering::Acquire) != handled_seek {
                continue 'outer;
            }
            let clip_end = clip.target_start_seconds + clip.target_duration_seconds;
            if clip_end <= seek_seconds {
                continue;
            }
            let local_start = (seek_seconds - clip.target_start_seconds).max(0.0);
            let remaining_target = (clip.target_duration_seconds - local_start).max(0.0);
            let Some(path) = clip.source_path.as_deref() else {
                let mut silent_left = if remaining_target.is_finite() {
                    (remaining_target * output_rate).round() as usize
                } else {
                    0
                };
                while silent_left > 0 && !control.stop.load(Ordering::Acquire) {
                    if control.seek_generation.load(Ordering::Acquire) != handled_seek {
                        continue 'outer;
                    }
                    let pushed = control.ring.push_silence(silent_left.min(SCRATCH_FRAMES));
                    silent_left -= pushed;
                    if pushed == 0 {
                        thread::sleep(Duration::from_millis(4));
                    }
                }
                continue;
            };
            let Ok(parsed) = audio_file::parse_path(path) else {
                continue;
            };
            let Ok(mut decoder) = Decoder::new(&parsed.format, &parsed.cookie) else {
                continue;
            };
            let source_channels = parsed.format.channels.max(1) as usize;
            let source_rate = decoder.rate.max(1.0);
            let speed_scale = if clip.target_duration_seconds.is_finite()
                && clip.source_duration_seconds.is_finite()
                && clip.target_duration_seconds > 0.0
            {
                (clip.source_duration_seconds / clip.target_duration_seconds).clamp(0.1, 16.0)
            } else {
                1.0
            };
            let source_offset_seconds = clip.source_start_seconds + local_start * speed_scale;
            let skip_frames = (source_offset_seconds.max(0.0) * source_rate).round() as u64 + parsed.priming as u64;
            let end_frames = if clip.source_duration_seconds.is_finite() {
                ((clip.source_start_seconds + clip.source_duration_seconds) * source_rate).round() as u64
                    + parsed.priming as u64
            } else {
                u64::MAX
            }
            .min(parsed.priming as u64 + parsed.valid_frames());

            let step = (source_rate / output_rate) * speed_scale;
            let mut next_packet = 0u64;
            let mut decoded_frames = 0u64;
            let mut pending: Vec<f32> = Vec::new();
            let mut cursor = 0.0f64;
            let mut remapped: Vec<f32> = Vec::new();
            let mut resampled: Vec<f32> = Vec::new();

            while !control.stop.load(Ordering::Acquire) {
                if control.seek_generation.load(Ordering::Acquire) != handled_seek {
                    continue 'outer;
                }
                if control.ring.available_write() < SCRATCH_FRAMES {
                    thread::sleep(Duration::from_millis(4));
                    continue;
                }
                if !decode_into_pending(
                    &parsed,
                    &mut decoder,
                    &mut next_packet,
                    &mut decoded_frames,
                    skip_frames,
                    end_frames,
                    source_channels,
                    &mut pending,
                    (SCRATCH_FRAMES as f64 * step).ceil() as usize + 4,
                ) && pending.is_empty()
                {
                    break;
                }
                let available = pending.len() / source_channels;
                if available == 0 {
                    break;
                }
                resampled.clear();
                let mut produced = 0usize;
                while produced < SCRATCH_FRAMES {
                    let position = cursor + produced as f64 * step;
                    let sample_index = position as usize;
                    if sample_index >= available
                        || (sample_index + 1 >= available && step != 1.0 && decoded_frames < end_frames)
                    {
                        break;
                    }
                    let next_index = (sample_index + 1).min(available - 1);
                    let fraction = (position - sample_index as f64) as f32;
                    for channel in 0..source_channels {
                        let first = pending[sample_index * source_channels + channel];
                        let second = pending[next_index * source_channels + channel];
                        resampled.push(first + (second - first) * fraction);
                    }
                    produced += 1;
                }
                if produced == 0 {
                    break;
                }
                let end_position = cursor + produced as f64 * step;
                let consumed = (end_position as usize).min(available);
                pending.drain(..consumed * source_channels);
                cursor = end_position - consumed as f64;
                remapped.clear();
                audio_queue::remap(&resampled, source_channels, output_channels, &mut remapped);
                let mut pushed_total = 0usize;
                while pushed_total < produced && !control.stop.load(Ordering::Acquire) {
                    if control.seek_generation.load(Ordering::Acquire) != handled_seek {
                        continue 'outer;
                    }
                    let pushed = control.ring.push_frames(&remapped[pushed_total * output_channels..]);
                    pushed_total += pushed;
                    if pushed == 0 {
                        thread::sleep(Duration::from_millis(4));
                    }
                }
            }
        }
        control.finished.store(true, Ordering::Release);
    }
}

#[allow(clippy::too_many_arguments)]
fn decode_into_pending(
    parsed: &Parsed,
    decoder: &mut Decoder,
    next_packet: &mut u64,
    decoded_frames: &mut u64,
    skip_frames: u64,
    end_frames: u64,
    source_channels: usize,
    pending: &mut Vec<f32>,
    wanted_frames: usize,
) -> bool {
    let mut made_progress = false;
    while pending.len() / source_channels < wanted_frames && *decoded_frames < end_frames {
        let Some(packet) = parsed.packet(*next_packet) else {
            break;
        };
        *next_packet += 1;
        made_progress = true;
        let mut decoded = Vec::new();
        decoder.decode(
            parsed
                .data
                .get(packet.offset..packet.offset + packet.size as usize)
                .unwrap_or(&[]),
            packet.frames,
            &mut decoded,
        );
        let frames = (decoded.len() / source_channels) as u64;
        let first = *decoded_frames;
        *decoded_frames += frames;
        let from = skip_frames.saturating_sub(first).min(frames) as usize;
        let to = end_frames.saturating_sub(first).min(frames) as usize;
        if to > from {
            pending.extend_from_slice(&decoded[from * source_channels..to * source_channels]);
        }
    }
    made_progress
}
