//! Spectral-peak constellation audio fingerprinting and time-offset matching for ShazamKit.
//!
//! Used by `super::{mod, matching}`. Pure Rust radix-2 FFT, logarithmic sub-band peak picking,
//! landmark hashing, and consistent time-offset histogram matching.
//!
//! Main parts, in order: `SpectralPeak` and `SignatureData`, FFT peak extraction, binary
//! serialization/validation (`SHSIG2`), and constellation matching returning `(confidence, offset)`.

use std::collections::HashMap;
use std::f32::consts::PI;

const MAGIC: &[u8; 8] = b"SHSIG2\0\0";
const FFT_SIZE: usize = 256;
const HOP_SIZE: usize = 256;
const BAND_RANGES: &[(usize, usize)] = &[(2, 8), (8, 20), (20, 50), (50, 120)];
const MAGNITUDE_FLOOR: f32 = 1.0e-3;
const MAX_DECODED_PEAKS: usize = 500_000;
const LANDMARK_MIN_DELTA: u16 = 1;
const LANDMARK_MAX_DELTA: u16 = 20;
const MIN_LANDMARK_VOTES: usize = 6;
const MIN_CONFIDENCE: f64 = 0.15;

/// A single time-frequency spectral peak picked from a Hann-windowed FFT frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct SpectralPeak {
    pub(super) frame: u16,
    pub(super) bin: u8,
    pub(super) band: u8,
}

/// Decoded ShazamKit spectral-peak signature.
#[derive(Clone, Debug)]
pub(super) struct SignatureData {
    pub(super) duration: f64,
    pub(super) frame_duration: f32,
    pub(super) peaks: Vec<SpectralPeak>,
}

/// Extracts spectral peaks from `mono` PCM frames starting at frame index `frame_offset`.
pub(super) fn extract_peaks(mono: &[f32], frame_offset: usize) -> (Vec<SpectralPeak>, usize) {
    if mono.len() < FFT_SIZE {
        return (Vec::new(), 0);
    }
    let mut peaks = Vec::new();
    let mut frames_emitted = 0usize;
    let mut real = [0.0f32; FFT_SIZE];
    let mut imag = [0.0f32; FFT_SIZE];
    let mut start = 0usize;
    while start + FFT_SIZE <= mono.len() {
        let frame_index = frame_offset.saturating_add(frames_emitted);
        if frame_index > u16::MAX as usize {
            break;
        }
        for slot in 0..FFT_SIZE {
            let window = 0.5 * (1.0 - (2.0 * PI * slot as f32 / (FFT_SIZE - 1) as f32).cos());
            real[slot] = mono[start + slot] * window;
            imag[slot] = 0.0;
        }
        fft_in_place(&mut real, &mut imag);
        for (band_index, &(low, high)) in BAND_RANGES.iter().enumerate() {
            let mut best_bin = 0usize;
            let mut best_mag = MAGNITUDE_FLOOR;
            for bin in low..high.min(FFT_SIZE / 2) {
                let mag = real[bin].hypot(imag[bin]) / (FFT_SIZE as f32);
                if mag > best_mag {
                    best_mag = mag;
                    best_bin = bin;
                }
            }
            if best_bin != 0 {
                peaks.push(SpectralPeak {
                    frame: frame_index as u16,
                    bin: best_bin as u8,
                    band: band_index as u8,
                });
            }
        }
        frames_emitted += 1;
        start += HOP_SIZE;
    }
    (peaks, frames_emitted)
}

pub(super) fn frame_duration_for_rate(sample_rate: f64) -> f32 {
    (HOP_SIZE as f64 / sample_rate.max(8000.0)) as f32
}

/// Encodes a spectral-peak signature in the `SHSIG2` wire format.
pub(super) fn encode_signature(peaks: &[SpectralPeak], duration: f64, frame_duration: f32) -> Vec<u8> {
    let count = peaks.len().min(MAX_DECODED_PEAKS);
    let mut bytes = Vec::with_capacity(24 + count * 4);
    bytes.extend_from_slice(MAGIC);
    bytes.extend_from_slice(&duration.to_le_bytes());
    bytes.extend_from_slice(&frame_duration.to_le_bytes());
    bytes.extend_from_slice(&(count as u32).to_le_bytes());
    for peak in peaks.iter().take(count) {
        bytes.extend_from_slice(&peak.frame.to_le_bytes());
        bytes.push(peak.bin);
        bytes.push(peak.band);
    }
    bytes
}

/// The part of a signature from `start` seconds on that lasts `duration`, with its own length;
/// `None` where the signature cannot be read or the part is empty or starts past its end.
pub(super) fn slice_signature(bytes: &[u8], start: f64, duration: f64) -> Option<(Vec<u8>, f64)> {
    let whole = decode_signature(bytes)?;
    if !(start >= 0.0 && duration > 0.0 && start < whole.duration) {
        return None;
    }
    let step = f64::from(whole.frame_duration);
    let first = (start / step).ceil();
    let past = ((start + duration) / step).ceil();
    let peaks: Vec<SpectralPeak> = whole
        .peaks
        .iter()
        .filter(|peak| f64::from(peak.frame) >= first && f64::from(peak.frame) < past)
        .map(|peak| SpectralPeak {
            frame: peak.frame - first as u16,
            ..*peak
        })
        .collect();
    let length = duration.min(whole.duration - start);
    Some((encode_signature(&peaks, length, whole.frame_duration), length))
}

/// Validates and decodes an `SHSIG2` signature payload; returns `None` on invalid or truncated data.
pub(super) fn decode_signature(bytes: &[u8]) -> Option<SignatureData> {
    if bytes.len() < 24 || &bytes[0..8] != MAGIC {
        return None;
    }
    let duration = f64::from_le_bytes(bytes[8..16].try_into().ok()?);
    let frame_duration = f32::from_le_bytes(bytes[16..20].try_into().ok()?);
    let count = u32::from_le_bytes(bytes[20..24].try_into().ok()?) as usize;
    if !duration.is_finite() || duration < 0.0 || !frame_duration.is_finite() || frame_duration <= 0.0 {
        return None;
    }
    if count > MAX_DECODED_PEAKS {
        return None;
    }
    let expected_len = 24usize.checked_add(count.checked_mul(4)?)?;
    if bytes.len() != expected_len {
        return None;
    }
    let mut peaks = Vec::with_capacity(count);
    for chunk in bytes[24..].chunks_exact(4) {
        let frame = u16::from_le_bytes([chunk[0], chunk[1]]);
        peaks.push(SpectralPeak {
            frame,
            bin: chunk[2],
            band: chunk[3],
        });
    }
    Some(SignatureData {
        duration,
        frame_duration,
        peaks,
    })
}

fn landmarks_of(peaks: &[SpectralPeak]) -> Vec<(u32, u16)> {
    let mut hashes = Vec::new();
    for (index, anchor) in peaks.iter().enumerate() {
        let mut paired = 0usize;
        for target in peaks.iter().skip(index + 1) {
            let delta = target.frame.saturating_sub(anchor.frame);
            if delta < LANDMARK_MIN_DELTA {
                continue;
            }
            if delta > LANDMARK_MAX_DELTA {
                break;
            }
            let hash = ((anchor.bin as u32) << 16) | ((target.bin as u32) << 8) | (delta as u32);
            hashes.push((hash, anchor.frame));
            paired += 1;
            if paired >= 5 {
                break;
            }
        }
    }
    hashes
}

/// Matches a query signature against a reference signature using constellation landmark offsets.
/// Returns `Some((confidence, match_offset_seconds))` when the time-offset vote peak passes threshold.
pub(super) fn match_signatures(query_bytes: &[u8], reference_bytes: &[u8]) -> Option<(f64, f64)> {
    let query = decode_signature(query_bytes)?;
    let reference = decode_signature(reference_bytes)?;
    if query.peaks.len() < 4 || reference.peaks.len() < 4 {
        return None;
    }
    let query_landmarks = landmarks_of(&query.peaks);
    let ref_landmarks = landmarks_of(&reference.peaks);
    if query_landmarks.is_empty() || ref_landmarks.is_empty() {
        return None;
    }
    let mut ref_index: HashMap<u32, Vec<u16>> = HashMap::new();
    for &(hash, frame) in &ref_landmarks {
        let entry = ref_index.entry(hash).or_default();
        if entry.len() < 64 {
            entry.push(frame);
        }
    }
    let mut offset_votes: HashMap<i32, usize> = HashMap::new();
    for &(hash, q_frame) in &query_landmarks {
        if let Some(ref_frames) = ref_index.get(&hash) {
            for &r_frame in ref_frames {
                let delta = r_frame as i32 - q_frame as i32;
                *offset_votes.entry(delta).or_insert(0) += 1;
            }
        }
    }
    let (&best_delta, &best_votes) = offset_votes.iter().max_by_key(|&(_, count)| count)?;
    let neighbors = offset_votes.get(&(best_delta - 1)).copied().unwrap_or(0)
        + offset_votes.get(&(best_delta + 1)).copied().unwrap_or(0);
    let cluster_votes = best_votes + neighbors;
    let confidence = (cluster_votes as f64 / query_landmarks.len() as f64).clamp(0.0, 1.0);
    if cluster_votes >= MIN_LANDMARK_VOTES && confidence >= MIN_CONFIDENCE {
        let offset_seconds = (best_delta as f64 * reference.frame_duration as f64).max(0.0);
        Some((confidence, offset_seconds))
    } else {
        None
    }
}

fn fft_in_place(real: &mut [f32; FFT_SIZE], imag: &mut [f32; FFT_SIZE]) {
    let mut j = 0usize;
    for i in 1..FFT_SIZE {
        let mut bit = FFT_SIZE >> 1;
        while j & bit != 0 {
            j ^= bit;
            bit >>= 1;
        }
        j ^= bit;
        if i < j {
            real.swap(i, j);
            imag.swap(i, j);
        }
    }
    let mut len = 2usize;
    while len <= FFT_SIZE {
        let half = len / 2;
        let angle = -2.0 * PI / len as f32;
        let step_re = angle.cos();
        let step_im = angle.sin();
        let mut start = 0usize;
        while start < FFT_SIZE {
            let mut twiddle_real = 1.0f32;
            let mut twiddle_imag = 0.0f32;
            for offset in 0..half {
                let even_real = real[start + offset];
                let even_imag = imag[start + offset];
                let odd_real = twiddle_real * real[start + offset + half] - twiddle_imag * imag[start + offset + half];
                let odd_imag = twiddle_real * imag[start + offset + half] + twiddle_imag * real[start + offset + half];
                real[start + offset] = even_real + odd_real;
                imag[start + offset] = even_imag + odd_imag;
                real[start + offset + half] = even_real - odd_real;
                imag[start + offset + half] = even_imag - odd_imag;
                let next_real = twiddle_real * step_re - twiddle_imag * step_im;
                twiddle_imag = twiddle_real * step_im + twiddle_imag * step_re;
                twiddle_real = next_real;
            }
            start += len;
        }
        len <<= 1;
    }
}
