//! The input side of the output unit (RemoteIO and VoiceIO): the microphone on bus 1.
//!
//! Used by `graph` (starting, stopping, connecting) and `unit_controls` (properties and `AudioUnitRender`).
//! Uses `audio::microphone` for the sound. A game enables input on bus 1, sets the format it wants on that
//! bus's output, and either gives an input callback or renders bus 1 from its own callbacks; or it connects
//! bus 1 on to another unit. Where there is no microphone only the two sides are turned on and off here.
//!
//! Main parts, in order: `InputUnit`, properties, starting and stopping, hearing, rendering, and passing the
//! sound on to another unit.

use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard};

use super::graph::{
    next_generation, with_graph, with_input, FLAG_FLOAT, FLAG_NON_INTERLEAVED, FLAG_SIGNED, MAX_CHANNELS,
    OUTPUT_IS_SILENCE, PARAMETER_ERROR,
};
use super::{four_cc, start, MAX_RENDER_BYTES};
use crate::apple::audio::audio_file::{Asbd, FLAG_BIG_ENDIAN, FLAG_PACKED, LPCM};
use crate::apple::audio::audio_queue;
use crate::apple::audio::microphone::{self, Converter, Ear, Heard};

/// `kAudioOutputUnitProperty_EnableIO`, `..._HasIO` and `..._SetInputCallback`.
const ENABLE_IO: u32 = 2003;
const SET_INPUT_CALLBACK: u32 = 2005;
const STREAM_FORMAT: u32 = 8;
const INPUT_SCOPE: u32 = 1;
const OUTPUT_SCOPE: u32 = 2;
/// The bus the microphone is on.
const INPUT_BUS: u32 = 1;
const ASBD_SIZE: u32 = 40;
/// `kAudioUnitErr_InvalidElement`.
const INVALID_ELEMENT: i32 = -10877;
/// `kAudioUnitErr_Uninitialized`.
const UNINITIALIZED: i32 = -10867;
/// `kAudioUnitErr_FormatNotSupported`.
const FORMAT_NOT_SUPPORTED: i32 = -10868;
/// The most heard frames kept for a game that renders later, in blocks.
const KEPT_BLOCKS: usize = 4;
const TIMESTAMP_SIZE: usize = 64;
/// `kAudioTimeStampSampleTimeValid | kAudioTimeStampHostTimeValid`.
const TIMES_VALID: u32 = 3;

type InputCallback = extern "C" fn(usize, *mut u32, *const u8, u32, u32, *mut u8) -> i32;

struct InputUnit {
    enabled: bool,
    /// The speaker's side, which a game may turn off.
    output: bool,
    voice: bool,
    callback: usize,
    refcon: usize,
    /// What the game wants bus 1 to give.
    format: Asbd,
    /// Heard frames in that shape, interleaved floats.
    heard: Vec<f32>,
    frames: u64,
    ear: Option<Ear>,
    /// The inputs of other units this bus is connected to.
    passed_on: Vec<(usize, u32)>,
}

static UNITS: Mutex<Option<HashMap<usize, InputUnit>>> = Mutex::new(None);

fn units() -> MutexGuard<'static, Option<HashMap<usize, InputUnit>>> {
    UNITS.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Whether the unit is the phone's output unit, and then whether it is the one for talking.
fn io_unit(unit: usize) -> Option<bool> {
    let subtype = with_graph(|graph| graph.units.get(&unit).map(|unit| unit.description[1]))?;
    match &four_cc(subtype)[..] {
        "rioc" => Some(false),
        "vpio" => Some(true),
        _ => None,
    }
}

fn with_unit<Output>(unit: usize, work: impl FnOnce(&mut InputUnit) -> Output) -> Option<Output> {
    let voice = io_unit(unit)?;
    let mut units = units();
    let entry = units.get_or_insert_with(HashMap::new).entry(unit).or_insert_with(|| {
        let channels = if voice { 1 } else { 2 };
        InputUnit {
            enabled: false,
            output: true,
            voice,
            callback: 0,
            refcon: 0,
            format: Asbd {
                rate: microphone::RATE,
                format: LPCM,
                flags: FLAG_FLOAT | FLAG_PACKED | FLAG_NON_INTERLEAVED,
                bytes_per_packet: 4,
                frames_per_packet: 1,
                bytes_per_frame: 4,
                channels,
                bits: 32,
                reserved: 0,
            },
            heard: Vec::new(),
            frames: 0,
            ear: None,
            passed_on: Vec::new(),
        }
    });
    Some(work(entry))
}

// ----- Properties -----

/// `AudioUnitSetProperty` for what concerns the microphone; `None` for the rest.
pub(super) fn set_property(unit: usize, id: u32, scope: u32, element: u32, data: *const u8, size: u32) -> Option<i32> {
    if data.is_null() {
        return None;
    }
    // The two sides are turned on and off alike on a phone without a microphone.
    if id == ENABLE_IO && size >= 4 {
        // SAFETY: the game gives at least four bytes.
        let on = unsafe { data.cast::<u32>().read_unaligned() } != 0;
        io_unit(unit)?;
        return Some(match (scope, element) {
            (INPUT_SCOPE, INPUT_BUS) => with_unit(unit, |entry| entry.enabled = on).map(|()| 0)?,
            (OUTPUT_SCOPE, 0) => with_unit(unit, |entry| entry.output = on).map(|()| 0)?,
            _ => INVALID_ELEMENT,
        });
    }
    if !microphone::present() {
        return None;
    }
    match id {
        SET_INPUT_CALLBACK if size >= 16 => {
            // SAFETY: an `AURenderCallbackStruct` is a function and its value.
            let (callback, refcon) = unsafe {
                (
                    data.cast::<usize>().read_unaligned(),
                    data.add(8).cast::<usize>().read_unaligned(),
                )
            };
            with_unit(unit, |entry| (entry.callback, entry.refcon) = (callback, refcon)).map(|()| 0)
        }
        STREAM_FORMAT if scope == OUTPUT_SCOPE && element == INPUT_BUS && size >= ASBD_SIZE => {
            // SAFETY: the game gives a whole format description.
            let format = unsafe { Asbd::read(data) };
            let usable = format.format == LPCM
                && format.flags & FLAG_BIG_ENDIAN == 0
                && format.channels > 0
                && format.channels as usize <= MAX_CHANNELS
                && matches!(
                    (format.flags & FLAG_FLOAT != 0, format.bits),
                    (true, 32) | (false, 16 | 32)
                );
            io_unit(unit)?;
            if !usable {
                return Some(FORMAT_NOT_SUPPORTED);
            }
            with_unit(unit, |entry| {
                entry.format = format;
                if entry.format.rate <= 0.0 {
                    entry.format.rate = microphone::RATE;
                }
                entry.heard.clear();
            });
            Some(0)
        }
        _ => None,
    }
}

/// `AudioUnitGetProperty` for what concerns the microphone; `None` for the rest.
pub(super) fn get_property(
    unit: usize,
    id: u32,
    scope: u32,
    element: u32,
    data: *mut u8,
    size: *mut u32,
) -> Option<i32> {
    // SAFETY: the caller checked both pointers.
    let room = unsafe { *size };
    if id == ENABLE_IO && room >= 4 {
        io_unit(unit)?;
        let on = match (scope, element) {
            (INPUT_SCOPE, INPUT_BUS) => with_unit(unit, |entry| entry.enabled)?,
            (OUTPUT_SCOPE, 0) => with_unit(unit, |entry| entry.output)?,
            _ => return Some(INVALID_ELEMENT),
        };
        // SAFETY: there is room for four bytes.
        unsafe {
            data.cast::<u32>().write_unaligned(u32::from(on));
            *size = 4;
        }
        return Some(0);
    }
    if !microphone::present() {
        return None;
    }
    match id {
        STREAM_FORMAT if element == INPUT_BUS && room >= ASBD_SIZE => {
            let format = with_unit(unit, |entry| {
                if scope == OUTPUT_SCOPE {
                    entry.format
                } else {
                    // The microphone's own side.
                    Asbd {
                        channels: 1,
                        flags: FLAG_FLOAT | FLAG_PACKED | FLAG_NON_INTERLEAVED,
                        bits: 32,
                        bytes_per_packet: 4,
                        bytes_per_frame: 4,
                        rate: microphone::RATE,
                        ..entry.format
                    }
                }
            })?;
            // SAFETY: there is room for a whole description.
            unsafe {
                data.cast::<Asbd>().write_unaligned(format);
                *size = ASBD_SIZE;
            }
            Some(0)
        }
        _ => None,
    }
}

// ----- Starting and stopping -----

fn units_of(graph: usize) -> Vec<usize> {
    with_graph(|state| {
        let of_graph = state.units.iter().filter(|(_, unit)| unit.graph == graph);
        of_graph.map(|(&unit, _)| unit).collect()
    })
}

/// The graph, or the unit on its own, started: its input listens if the game enabled it.
pub(super) fn started(graph: usize) {
    if !microphone::present() {
        return;
    }
    for unit in units_of(graph) {
        let wanted = with_unit(unit, |entry| {
            (entry.enabled && entry.ear.is_none()).then_some((entry.voice, entry.format, entry.passed_on.clone()))
        });
        let Some(Some((voice, format, passed_on))) = wanted else {
            continue;
        };
        passed_on.into_iter().for_each(|to| lead(unit, to, &format));
        let mut converter = Converter::new(format.rate, format.channels as usize);
        let mut shape = (format.rate, format.channels);
        let ear = microphone::listen(voice, move |heard| hear(unit, &mut converter, &mut shape, heard));
        with_unit(unit, |entry| entry.ear = Some(ear));
        start();
    }
}

/// The graph stopped or goes.
pub(super) fn stopped(graph: usize) {
    for unit in units_of(graph) {
        let ear = units()
            .as_mut()
            .and_then(|units| units.get_mut(&unit))
            .and_then(|entry| {
                entry.heard.clear();
                entry.ear.take()
            });
        // Dropped with nothing locked: it waits for a call that is under way.
        drop(ear);
    }
}

/// Forgets the units of a graph that is disposed of.
pub(super) fn gone(graph: usize) {
    stopped(graph);
    for unit in units_of(graph) {
        units().as_mut().map(|units| units.remove(&unit));
    }
}

// ----- Hearing -----

fn hear(unit: usize, converter: &mut Converter, shape: &mut (f64, u32), heard: &Heard) {
    let wanted = units()
        .as_ref()
        .and_then(|units| units.get(&unit))
        .map(|entry| (entry.format.rate, entry.format.channels));
    let Some(wanted) = wanted else { return };
    if wanted != *shape {
        *shape = wanted;
        *converter = Converter::new(wanted.0, wanted.1 as usize);
    }
    let samples = converter.convert(heard.samples);
    let channels = wanted.1.max(1) as usize;
    let frames = samples.len() / channels;
    let call = units().as_mut().and_then(|units| units.get_mut(&unit)).map(|entry| {
        entry.heard.extend_from_slice(&samples);
        let most = frames * KEPT_BLOCKS * channels;
        let extra = entry.heard.len().saturating_sub(most);
        entry.heard.drain(..extra);
        let first = entry.frames;
        entry.frames += frames as u64;
        (entry.callback, entry.refcon, first)
    });
    let Some((callback, refcon, first)) = call else { return };
    if callback == 0 || frames == 0 {
        return;
    }
    let mut stamp = [0u8; TIMESTAMP_SIZE];
    stamp[0..8].copy_from_slice(&(first as f64).to_ne_bytes());
    stamp[8..16].copy_from_slice(&heard.host_time.to_ne_bytes());
    stamp[56..60].copy_from_slice(&TIMES_VALID.to_ne_bytes());
    let mut flags = 0u32;
    // SAFETY: the game gave this function for its input.
    let callback: InputCallback = unsafe { std::mem::transmute(callback) };
    callback(
        refcon,
        &mut flags,
        stamp.as_ptr(),
        INPUT_BUS,
        frames as u32,
        std::ptr::null_mut(),
    );
}

// ----- Rendering -----

/// Why bus 1 of an output unit can't be rendered: it isn't initialized, or a buffer is too small.
pub(super) fn refusal(unit: usize, frames: usize, list: *mut u8) -> Option<i32> {
    io_unit(unit)?;
    let initialized = with_graph(|state| {
        let graph = state.units.get(&unit).map_or(unit, |unit| unit.graph);
        let marked = |key| state.initialized.get(&key).copied().unwrap_or(false);
        marked(unit) || marked(graph)
    });
    if !initialized {
        return Some(UNINITIALIZED);
    }
    let format = with_unit(unit, |entry| entry.format)?;
    (!has_room(&format, frames, list)).then_some(PARAMETER_ERROR)
}

/// The next `frames` frames of bus 1 into a buffer list; `None` when the unit has no input to give.
pub(super) fn render(unit: usize, flags: *mut u32, frames: usize, list: *mut u8) -> Option<i32> {
    if !microphone::present() {
        return None;
    }
    let mut guard = units();
    let entry = guard.as_mut()?.get_mut(&unit)?;
    if !entry.enabled {
        return None;
    }
    let format = entry.format;
    let channels = format.channels.max(1) as usize;
    // Checked before anything heard is taken.
    if !has_room(&format, frames, list) {
        return Some(PARAMETER_ERROR);
    }
    let have = (entry.heard.len() / channels).min(frames);
    let mut samples: Vec<f32> = entry.heard.drain(..have * channels).collect();
    samples.resize(frames * channels, 0.0);
    drop(guard);
    let silent = samples.iter().all(|&sample| sample == 0.0);
    let result = write_list(&samples, &format, frames, list);
    if !flags.is_null() {
        // SAFETY: the game passes room for the flags.
        unsafe {
            if silent {
                *flags |= OUTPUT_IS_SILENCE;
            } else {
                *flags &= !OUTPUT_IS_SILENCE;
            }
        }
    }
    Some(result)
}

/// Whether `frames` frames of the format are few enough to make, and fit the buffers the game brought.
fn has_room(format: &Asbd, frames: usize, list: *mut u8) -> bool {
    let channels = format.channels.max(1) as u64;
    let apart = format.flags & FLAG_NON_INTERLEAVED != 0;
    let sample_bytes = u64::from(format.bits.div_ceil(8));
    let samples = (frames as u64).saturating_mul(channels);
    if samples.saturating_mul(sample_bytes.max(4)) > MAX_RENDER_BYTES {
        return false;
    }
    let bytes = frames as u64 * sample_bytes * if apart { 1 } else { channels };
    // SAFETY: the game gives a buffer list: a count, then buffers of 16 bytes.
    let count = unsafe { list.cast::<u32>().read_unaligned() } as usize;
    (1..=MAX_CHANNELS).contains(&count)
        && (0..count).all(|place| {
            // SAFETY: the list holds `count` buffers, each with channels, size and data pointer.
            let (data, room) = unsafe {
                let entry = list.add(8 + 16 * place);
                (
                    entry.add(8).cast::<usize>().read_unaligned(),
                    entry.add(4).cast::<u32>().read_unaligned(),
                )
            };
            // A buffer without memory asks the unit to lend its own.
            data == 0 || u64::from(room) >= bytes
        })
}

/// Writes interleaved floats into an `AudioBufferList` as the format has them.
fn write_list(samples: &[f32], format: &Asbd, frames: usize, list: *mut u8) -> i32 {
    use std::cell::RefCell;
    thread_local! {
        static LENT: RefCell<Vec<Vec<u64>>> = const { RefCell::new(Vec::new()) };
    }
    let channels = format.channels.max(1) as usize;
    let apart = format.flags & FLAG_NON_INTERLEAVED != 0;
    let per_buffer = if apart { 1 } else { channels };
    let sample_bytes = format.bits.div_ceil(8) as usize;
    let part = Asbd {
        flags: format.flags & !FLAG_NON_INTERLEAVED,
        channels: per_buffer as u32,
        bytes_per_frame: (sample_bytes * per_buffer) as u32,
        bytes_per_packet: (sample_bytes * per_buffer) as u32,
        ..*format
    };
    // SAFETY: the game gives a buffer list: a count, then buffers of 16 bytes.
    let count = unsafe { list.cast::<u32>().read_unaligned() } as usize;
    if count == 0 || count > MAX_CHANNELS {
        return PARAMETER_ERROR;
    }
    for place in 0..count {
        // SAFETY: the list holds `count` buffers.
        let entry = unsafe { list.add(8 + 16 * place) };
        let wanted: Vec<f32> = if apart {
            let channel = place.min(channels - 1);
            samples.iter().skip(channel).step_by(channels).copied().collect()
        } else {
            samples.to_vec()
        };
        let bytes = frames * sample_bytes * per_buffer;
        // SAFETY: each buffer holds its channels, size and data pointer.
        let (mut data, room) = unsafe {
            (
                entry.add(8).cast::<*mut u8>().read_unaligned(),
                entry.add(4).cast::<u32>().read_unaligned() as usize,
            )
        };
        let room = if data.is_null() {
            // The game asks the unit to lend its own memory, good until its next render.
            data = LENT.with(|lent| {
                let mut lent = lent.borrow_mut();
                let held = lent.len();
                lent.resize_with(count.max(held), Vec::new);
                lent[place].resize(bytes.div_ceil(8), 0);
                lent[place].as_mut_ptr().cast::<u8>()
            });
            // SAFETY: as above.
            unsafe { entry.add(8).cast::<*mut u8>().write_unaligned(data) };
            bytes
        } else {
            room
        };
        let size = bytes.min(room);
        // SAFETY: the buffer has `room` bytes.
        let out = unsafe { std::slice::from_raw_parts_mut(data, size) };
        audio_queue::write_pcm(&wanted, &part, out);
        // SAFETY: as above.
        unsafe { entry.add(4).cast::<u32>().write_unaligned(size as u32) };
    }
    0
}

// ----- Passing on -----

/// Feeds another unit's input from bus 1, in the shape bus 1 gives.
fn lead(unit: usize, (to, bus): (usize, u32), format: &Asbd) {
    let channels = format.channels.max(1);
    let apart = format.flags & FLAG_NON_INTERLEAVED != 0;
    let sample = format.bits.div_ceil(8);
    with_input(to, bus, |input| {
        input.callback = give as *const () as usize;
        input.data = unit;
        input.rate = format.rate;
        input.channels = channels;
        input.bits = format.bits;
        input.flags = format.flags & (FLAG_FLOAT | FLAG_SIGNED | FLAG_NON_INTERLEAVED | (0x3F << 7));
        input.stride = if apart { sample } else { sample * channels };
        input.generation = next_generation();
    });
}

/// Connects bus 1 of an output unit to another unit's input; `false` when `from` has no microphone bus.
pub(super) fn connect(from: usize, output: u32, to: usize, bus: u32) -> bool {
    if output != INPUT_BUS || !microphone::present() || io_unit(from).is_none() {
        return false;
    }
    let format = with_unit(from, |entry| {
        entry.passed_on.retain(|&known| known != (to, bus));
        entry.passed_on.push((to, bus));
        entry.format
    });
    if let Some(format) = format {
        lead(from, (to, bus), &format);
    }
    true
}

/// The render callback of an input fed by bus 1.
extern "C" fn give(unit: usize, flags: *mut u32, _: *const u8, _: u32, frames: u32, list: *mut u8) -> i32 {
    render(unit, flags, frames as usize, list).unwrap_or(PARAMETER_ERROR)
}
