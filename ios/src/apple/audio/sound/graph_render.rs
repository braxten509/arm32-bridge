//! Audio graph render pulling, streaming sample buffer, equal-power panning, and graph mixing.
//!
//! Used by `sound::mix`, `audio_queue` (`Stream` and `pan_gains`), `music_player` (`Stream` and
//! `pan_gains`), and `guest32::fw::audio` (`MAX_RENDER_BYTES`, plus `render_input` in tests).
//! Uses `sound::graph`.
//!
//! Main parts, in order: render constants and `MIXER` static, `Stream` and `Mixer` types,
//! crate-internal helpers (`pan_gains`, `render_input`), `mix_graph()`, and private `pull()`.

use std::collections::HashMap;
use std::sync::atomic::Ordering;
use std::sync::Mutex;

#[cfg(test)]
use super::graph::with_input;
use super::graph::{
    with_graph, Input, Kind, FLAG_FLOAT, FLAG_NON_INTERLEAVED, MAX_CHANNELS, OUTPUT_IS_SILENCE, RENDERING,
    RENDER_THREAD,
};

/// Upper bound on bytes requested from a single `AudioUnitRender` buffer list entry.
pub(crate) const MAX_RENDER_BYTES: u64 = 16 * 1024 * 1024;

const MIN_PULL_FRAMES: usize = 64;
const AUDIO_TIMESTAMP_SIZE: usize = 64;

static MIXER: Mutex<Option<Mixer>> = Mutex::new(None);

type RenderCallback = extern "C" fn(usize, *mut u32, *const u8, u32, u32, *mut u8) -> i32;

/// A source's stereo samples waiting to be mixed, plus its fractional playback cursor.
#[derive(Default)]
pub(crate) struct Stream {
    pub(crate) pending: Vec<f32>,
    position: f64,
    generation: u64,
    sample_time: f64,
}

impl Stream {
    pub(crate) fn frames(&self) -> usize {
        self.pending.len() / 2
    }

    /// Adds up to `frames` output frames to `out` at `step` source frames per output frame.
    ///
    /// Uses linear interpolation and returns the number of source frames consumed without reading
    /// past the buffered samples.
    pub(crate) fn mix_into(&mut self, out: &mut [f32], frames: usize, step: f64, left: f32, right: f32) -> f64 {
        let start = self.position;
        let mut made = 0;
        while made < frames {
            let at = self.position + made as f64 * step;
            let index = at as usize;
            if index + 1 >= self.frames() {
                break;
            }
            let part = (at - index as f64) as f32;
            let (first, second) = (index * 2, index * 2 + 2);
            out[made * 2] += (self.pending[first] + (self.pending[second] - self.pending[first]) * part) * left;
            out[made * 2 + 1] +=
                (self.pending[first + 1] + (self.pending[second + 1] - self.pending[first + 1]) * part) * right;
            made += 1;
        }
        let end = self.position + made as f64 * step;
        let used = (end as usize).min(self.frames());
        self.pending.drain(..used * 2);
        self.position = end - used as f64;
        end - start
    }

    /// Source frames needed to produce `frames` output frames.
    fn needed(&self, frames: usize, step: f64) -> usize {
        (self.position + frames as f64 * step) as usize + 2
    }
}

/// Sound-thread scratch state retained across mix turns to avoid per-callback allocations.
#[derive(Default)]
struct Mixer {
    streams: HashMap<(usize, u32), Stream>,
    scratch: Vec<u8>,
    sources: Vec<(usize, u32, Input, Kind, f32, u32)>,
}

/// Computes equal-power left/right gains for `pan` in `-1.0..=1.0` (center keeps full volume).
pub(crate) fn pan_gains(pan: f32, volume: f32, stereo_source: bool) -> (f32, f32) {
    if stereo_source || pan == 0.0 {
        return (volume, volume);
    }
    let angle = (pan.clamp(-1.0, 1.0) + 1.0) * std::f32::consts::FRAC_PI_4;
    let boost = std::f32::consts::SQRT_2;
    (
        (angle.cos() * boost).min(1.0) * volume,
        (angle.sin() * boost).min(1.0) * volume,
    )
}

/// Pulls one render slice of `unit`'s input `bus` as stereo floats for unit tests.
#[cfg(test)]
pub(crate) fn render_input(unit: usize, bus: u32, frames: usize) -> Vec<f32> {
    let input = with_input(unit, bus, |entry| entry.clone()).unwrap_or_default();
    let mut out = Vec::new();
    pull(&input, bus, frames, 0.0, &mut Vec::new(), &mut out);
    out
}

/// Pulls enabled inputs from every running audio graph and mixes them into `out`.
pub(super) fn mix_graph(out: &mut [f32], frames: usize, out_rate: f64) {
    let _rendering = RENDERING.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    RENDER_THREAD.store(unsafe { libc::gettid() } as u32, Ordering::Relaxed);
    let mut guard = MIXER.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let Mixer {
        streams,
        scratch,
        sources,
    } = guard.get_or_insert_with(Mixer::default);
    sources.clear();
    with_graph(|state| {
        // Streams of disposed units go.
        streams.retain(|(unit, _), _| state.units.contains_key(unit));
        let running = &state.running;
        sources.extend(
            state
                .units
                .iter()
                .filter(|(_, unit_entry)| {
                    matches!(unit_entry.kind, Kind::Mixer3D | Kind::MixerMulti | Kind::Output)
                        && running.get(&unit_entry.graph).copied().unwrap_or(false)
                })
                .flat_map(|(&unit, unit_entry)| {
                    unit_entry
                        .inputs
                        .iter()
                        .filter(|(_, input)| input.enabled && input.callback != 0)
                        .map(move |(&bus, input)| {
                            (
                                unit,
                                bus,
                                input.clone(),
                                unit_entry.kind,
                                unit_entry.master,
                                unit_entry.max_frames,
                            )
                        })
                }),
        )
    });
    for (unit, bus, input, kind, master, max_frames) in sources.drain(..) {
        let stream = streams.entry((unit, bus)).or_default();
        if stream.generation != input.generation {
            *stream = Stream {
                generation: input.generation,
                ..Stream::default()
            };
        }
        let step = input.rate * input.speed as f64 / out_rate;
        let want = stream.needed(frames, step).saturating_sub(stream.frames());
        // A callback can stop, change or dispose of its unit (or another one
        // in this list): check before every call that it is still wanted.
        let wanted = || {
            with_graph(|state| {
                state.units.get(&unit).is_some_and(|unit_entry| {
                    state.running.get(&unit_entry.graph).copied().unwrap_or(false)
                        && unit_entry.inputs.get(&bus).is_some_and(|current| {
                            current.enabled
                                && current.callback == input.callback
                                && current.generation == input.generation
                        })
                })
            })
        };
        if want > 0 {
            // Like iOS, never ask for more than the unit's maximum in one call.
            let mut left = want.max(MIN_PULL_FRAMES);
            while left > 0 {
                if !wanted() {
                    break;
                }
                let chunk = left.min(max_frames as usize);
                pull(&input, bus, chunk, stream.sample_time, scratch, &mut stream.pending);
                stream.sample_time += chunk as f64;
                left -= chunk;
            }
        }
        let (pan, volume) = input.placement(kind);
        let (left, right) = pan_gains(pan, volume * master, input.channels > 1);
        stream.mix_into(out, frames, step, left, right);
    }
    RENDER_THREAD.store(0, Ordering::Relaxed);
}

/// Invokes one input's render callback for `frames` frames and appends stereo floats to `out`.
///
/// Errors, silence flags, or short buffers leave zeroed frames so stream timing stays accurate.
fn pull(input: &Input, bus: u32, frames: usize, sample_time: f64, scratch: &mut Vec<u8>, out: &mut Vec<f32>) {
    let start = out.len();
    out.resize(start + frames * 2, 0.0);
    let callback: RenderCallback = unsafe { std::mem::transmute(input.callback) };
    let channels = input.channels.max(1) as usize;
    let sample = (input.bits / 8).max(1) as usize;
    let separate = input.flags & FLAG_NON_INTERLEAVED != 0;
    let buffers = if separate { channels } else { 1 };
    let stride = if separate {
        sample
    } else {
        (input.stride as usize).max(sample * channels)
    };
    let per_buffer = frames * stride;
    let list_size = 8 + 16 * buffers;
    scratch.clear();
    scratch.resize(list_size + per_buffer * buffers, 0);
    let (list, memory) = scratch.split_at_mut(list_size);
    // AudioBufferList: count, then {channels, byte size, data} per buffer.
    unsafe {
        *(list.as_mut_ptr() as *mut u32) = buffers as u32;
        for buffer_index in 0..buffers {
            let entry = list.as_mut_ptr().add(8 + 16 * buffer_index);
            *(entry as *mut u32) = if separate { 1 } else { channels as u32 };
            *(entry.add(4) as *mut u32) = per_buffer as u32;
            *(entry.add(8) as *mut usize) = memory.as_mut_ptr().add(buffer_index * per_buffer) as usize;
        }
    }
    // AudioTimeStamp: sample time valid.
    let mut stamp = [0u8; AUDIO_TIMESTAMP_SIZE];
    stamp[..8].copy_from_slice(&sample_time.to_ne_bytes());
    stamp[56..60].copy_from_slice(&1u32.to_ne_bytes());
    let mut action = 0u32;
    if callback(
        input.data,
        &mut action,
        stamp.as_ptr(),
        bus,
        frames as u32,
        list.as_mut_ptr(),
    ) != 0
        || action & OUTPUT_IS_SILENCE != 0
    {
        return;
    }
    // The game may have pointed the buffers at its own memory and size.
    if unsafe { *(list.as_ptr() as *const u32) } as usize != buffers {
        return;
    }
    let mut pointers = [std::ptr::null::<u8>(); MAX_CHANNELS];
    let mut available = frames;
    for (buffer_index, slot) in pointers.iter_mut().enumerate().take(buffers) {
        let entry = unsafe { list.as_ptr().add(8 + 16 * buffer_index) };
        let size = unsafe { *(entry.add(4) as *const u32) } as usize;
        let pointer = unsafe { *(entry.add(8) as *const usize) } as *const u8;
        if pointer.is_null() {
            return;
        }
        available = available.min(size / stride);
        *slot = pointer;
    }
    let float = input.flags & FLAG_FLOAT != 0;
    let fraction = (input.flags >> 7) & 0x3F;
    let read = |pointer: *const u8| -> f32 {
        unsafe {
            match (float, sample) {
                (true, 4) => (pointer as *const f32).read_unaligned(),
                (true, 8) => (pointer as *const f64).read_unaligned() as f32,
                (false, 2) => (pointer as *const i16).read_unaligned() as f32 / 32768.0,
                (false, 4) if fraction > 0 => {
                    (pointer as *const i32).read_unaligned() as f32 / (1u64 << fraction) as f32
                }
                (false, 4) => (pointer as *const i32).read_unaligned() as f32 / 2147483648.0,
                (false, 1) => (*pointer as f32 - 128.0) / 128.0,
                _ => 0.0,
            }
        }
    };
    for frame in 0..available {
        let at = |channel: usize| unsafe {
            if separate {
                read(pointers[channel].add(frame * stride))
            } else {
                read(pointers[0].add(frame * stride + channel * sample))
            }
        };
        let left = at(0);
        let right = if channels > 1 { at(1) } else { left };
        out[start + frame * 2] = left;
        out[start + frame * 2 + 1] = right;
    }
}
