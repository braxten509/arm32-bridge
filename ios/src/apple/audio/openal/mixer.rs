//! OpenAL real-time stereo mixer, distance attenuation, panning, and resampled playback.
//!
//! Used by `sound::mix` on the audio output thread to blend all playing OpenAL sources into the
//! interleaved stereo buffer. Uses `openal` state, `openal::context`, and `resample`.
//!
//! Main parts, in order: public `mix()` entry point, internal `distance_gain()` and `mix_source()`
//! helpers, and private 3D vector, panning, and queued-frame lookup helpers.

use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use super::super::resample;
use super::context::has_current_context;
use super::{
    Listener, Samples, Source, State, AL_EXPONENT_DISTANCE, AL_EXPONENT_DISTANCE_CLAMPED, AL_INVERSE_DISTANCE,
    AL_INVERSE_DISTANCE_CLAMPED, AL_LINEAR_DISTANCE, AL_LINEAR_DISTANCE_CLAMPED, AL_PLAYING, AL_STOPPED, STATE,
};

const STATS_INTERVAL_SECONDS: u64 = 60;
const FIRST_AUDIO_THRESHOLD: f32 = 1e-3;
const MIN_PAN_DISTANCE: f32 = 1e-4;
const MIN_RIGHT_VECTOR_LENGTH: f32 = 1e-6;

/// Adds every playing OpenAL source to `out` (stereo, interleaved).
pub fn mix(out: &mut [f32], frames: usize, out_rate: f64) {
    // Never wait on a game thread holding the lock: skip a turn instead.
    let Ok(mut guard) = STATE.try_lock() else { return };
    let Some(state) = guard.as_mut() else { return };
    if !has_current_context() {
        return;
    }
    let State {
        buffers,
        sources,
        listener,
        distance_model,
        ..
    } = state;
    static HEARD: AtomicBool = AtomicBool::new(false);
    let heard = HEARD.load(Ordering::Relaxed);
    let before: f32 = if heard {
        0.0
    } else {
        out.iter().map(|sample| sample.abs()).sum()
    };
    let mut playing = 0;
    for source in sources.values_mut() {
        if source.state == AL_PLAYING {
            playing += 1;
            mix_source(source, buffers, listener, *distance_model, out, frames, out_rate);
        }
    }
    // Once a minute: the most sources playing at once (what mixing costs).
    static MOST: Mutex<Option<(Instant, usize, usize)>> = Mutex::new(None);
    if let Ok(mut most) = MOST.try_lock() {
        let (since, top, all) = most.get_or_insert((Instant::now(), 0, 0));
        *top = (*top).max(playing);
        *all = sources.len();
        if since.elapsed().as_secs() >= STATS_INTERVAL_SECONDS {
            crate::log!("OpenAL: at most {top} of {all} sources playing at once in the last minute");
            *most = None;
        }
    }
    if !heard && (out.iter().map(|sample| sample.abs()).sum::<f32>() - before).abs() > FIRST_AUDIO_THRESHOLD {
        HEARD.store(true, Ordering::Relaxed);
        crate::log!("OpenAL: first sound mixed into the output");
    }
}

/// Computes OpenAL 1.1 distance attenuation gain for `source` at `distance`.
pub(super) fn distance_gain(model: i32, distance: f32, source: &Source) -> f32 {
    let reference = source.reference_distance;
    let rolloff = source.rolloff;
    let max = source.max_distance;
    let clamped = matches!(
        model,
        AL_INVERSE_DISTANCE_CLAMPED | AL_LINEAR_DISTANCE_CLAMPED | AL_EXPONENT_DISTANCE_CLAMPED
    );
    let distance = if clamped {
        distance.max(reference).min(max)
    } else {
        distance
    };
    let gain = match model {
        AL_INVERSE_DISTANCE | AL_INVERSE_DISTANCE_CLAMPED => {
            let denominator = reference + rolloff * (distance - reference);
            if denominator > 0.0 {
                reference / denominator
            } else {
                1.0
            }
        }
        AL_LINEAR_DISTANCE | AL_LINEAR_DISTANCE_CLAMPED => {
            if max > reference {
                1.0 - rolloff * (distance.min(max) - reference) / (max - reference)
            } else {
                1.0
            }
        }
        AL_EXPONENT_DISTANCE | AL_EXPONENT_DISTANCE_CLAMPED => {
            if reference > 0.0 && distance > 0.0 {
                (distance / reference).powf(-rolloff)
            } else {
                1.0
            }
        }
        _ => 1.0,
    };
    if gain.is_finite() {
        gain.max(0.0)
    } else {
        1.0
    }
}

/// Adds one source's next `frames` frames to `out` and advances its queue cursor.
pub(super) fn mix_source(
    source: &mut Source,
    buffers: &HashMap<u32, Arc<Samples>>,
    listener: &Listener,
    model: i32,
    out: &mut [f32],
    frames: usize,
    out_rate: f64,
) {
    let mut made = 0;
    let mut guard = 0;
    while made < frames && source.state == AL_PLAYING {
        let Some(samples) = source.queue.get(source.current).and_then(|name| buffers.get(name)) else {
            source.state = AL_STOPPED;
            source.current = source.queue.len();
            break;
        };
        let total = samples.frames();
        if total == 0 || source.offset >= total as f64 {
            source.offset = 0.0;
            source.current += 1;
            if source.current >= source.queue.len() {
                if source.looping {
                    source.current = 0;
                } else {
                    source.state = AL_STOPPED;
                    break;
                }
            }
            guard += 1;
            if guard > source.queue.len() + 2 {
                // Every buffer is empty: nothing to play.
                break;
            }
            continue;
        }
        guard = 0;
        let stereo = samples.channels == 2;
        let (left, right) = volumes(source, listener, model, stereo);
        let step = samples.rate * source.pitch as f64 / out_rate;
        while made < frames && source.offset < total as f64 {
            let (sample_left, sample_right) = if left == 0.0 && right == 0.0 {
                // Not heard (gain 0): moved along without reading.
                (0.0, 0.0)
            } else if step == 1.0 && source.offset.fract() == 0.0 {
                frame_of(samples, source.offset as usize)
            } else if let Some(read) = resample::read_slice(&samples.data, samples.channels, source.offset, step) {
                read
            } else {
                let (queue, current, looping) = (&source.queue, source.current, source.looping);
                let total = total as isize;
                resample::read(source.offset, step, |i| {
                    if (0..total).contains(&i) {
                        frame_of(samples, i as usize)
                    } else {
                        queued_frame(queue, current, looping, buffers, i)
                    }
                })
            };
            out[made * 2] += sample_left * left;
            out[made * 2 + 1] += sample_right * right;
            made += 1;
            source.offset += step;
        }
    }
}

fn subtract_vector(first: [f32; 3], second: [f32; 3]) -> [f32; 3] {
    [first[0] - second[0], first[1] - second[1], first[2] - second[2]]
}

fn dot_product(first: [f32; 3], second: [f32; 3]) -> f32 {
    first[0] * second[0] + first[1] * second[1] + first[2] * second[2]
}

fn cross_product(first: [f32; 3], second: [f32; 3]) -> [f32; 3] {
    [
        first[1] * second[2] - first[2] * second[1],
        first[2] * second[0] - first[0] * second[2],
        first[0] * second[1] - first[1] * second[0],
    ]
}

fn vector_length(vector: [f32; 3]) -> f32 {
    dot_product(vector, vector).sqrt()
}

/// Computes left/right gains for `source` from gain, distance attenuation, and panning.
///
/// Only mono sources are spatially positioned around the listener, matching OpenAL 1.1.
fn volumes(source: &Source, listener: &Listener, model: i32, stereo: bool) -> (f32, f32) {
    let mut gain = source.gain;
    let mut pan = 0.0;
    if !stereo {
        let offset = if source.relative {
            source.position
        } else {
            subtract_vector(source.position, listener.position)
        };
        let distance = vector_length(offset);
        gain *= distance_gain(model, distance, source);
        if distance > MIN_PAN_DISTANCE {
            let right = cross_product(listener.at, listener.up);
            let right_length = vector_length(right);
            if right_length > MIN_RIGHT_VECTOR_LENGTH {
                pan = dot_product(offset, right) / (distance * right_length);
            }
        }
    }
    let gain = gain.clamp(source.min_gain, source.max_gain) * listener.gain;
    let angle = (pan.clamp(-1.0, 1.0) + 1.0) * std::f32::consts::FRAC_PI_4;
    if stereo || pan == 0.0 {
        (gain, gain)
    } else {
        let boost = std::f32::consts::SQRT_2;
        (
            (angle.cos() * boost).min(1.0) * gain,
            (angle.sin() * boost).min(1.0) * gain,
        )
    }
}

/// Frame `index` of a buffer as `(left, right)`.
fn frame_of(samples: &Samples, index: usize) -> (f32, f32) {
    if samples.channels == 2 {
        (samples.data[index * 2], samples.data[index * 2 + 1])
    } else {
        (samples.data[index], samples.data[index])
    }
}

/// Reads frame `index` relative to queue entry `current`, crossing into neighboring buffers.
///
/// Wraps around when `looping` is enabled and returns silence beyond non-looping queue ends.
fn queued_frame(
    queue: &VecDeque<u32>,
    current: usize,
    looping: bool,
    buffers: &HashMap<u32, Arc<Samples>>,
    index: isize,
) -> (f32, f32) {
    let frames_in = |entry: usize| {
        queue
            .get(entry)
            .and_then(|name| buffers.get(name))
            .map_or(0, |samples| samples.frames()) as isize
    };
    let (mut entry, mut index) = (current, index);
    // Every entry once each way at most (a queue of empty buffers ends it).
    for _ in 0..2 * queue.len() + 2 {
        if index < 0 {
            entry = match entry {
                0 if looping => queue.len() - 1,
                0 => return (0.0, 0.0),
                _ => entry - 1,
            };
            index += frames_in(entry);
        } else if index >= frames_in(entry) {
            index -= frames_in(entry);
            entry += 1;
            if entry >= queue.len() {
                if !looping {
                    return (0.0, 0.0);
                }
                entry = 0;
            }
        } else {
            let samples = &buffers[&queue[entry]];
            return frame_of(samples, index as usize);
        }
    }
    (0.0, 0.0)
}
