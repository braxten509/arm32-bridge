//! AudioUnit render, property, and mixer parameter C ABI entry points.
//!
//! Used by `sound::graph::register` for `AudioUnitRender`, `AudioUnit{Get,Set}Property`, and
//! `AudioUnit{Get,Set}Parameter`. Uses `sound::graph` state, `sound::graph_render::MAX_RENDER_BYTES`,
//! and `sound::four_cc`.
//!
//! Main parts, in order: thread-local render scratch buffer, `unit_render()`, property getters and
//! setters, parameter getters and setters, and private format/decibel helpers.

use std::cell::RefCell;

use crate::apple::audio::audio_units::unit_parameters::{parameter_info, parameters_for_subtype};
use crate::apple::audio::engine::{handle_parameter, set_handle_parameter};
use crate::apple::core_data::string;
use crate::apple::shared::counted;
use crate::apple_objects::runtime::Id;

use super::four_cc;
use super::graph::{
    next_generation, with_graph, with_input, Input, Kind, DEFAULT_MAX_FRAMES, ELEMENT_COUNT, FLAG_BIG_ENDIAN,
    FLAG_FLOAT, FLAG_NON_INTERLEAVED, FLAG_SIGNED, FORMAT_NOT_SUPPORTED, INPUT_SCOPE, INVALID_PROPERTY,
    MAXIMUM_FRAMES_PER_SLICE, MAX_CHANNELS, OUTPUT_IS_SILENCE, OUTPUT_SCOPE, PARAMETER_ERROR, SET_RENDER_CALLBACK,
    STREAM_FORMAT,
};
use super::graph_render::{render_unit, MAX_RENDER_BYTES};
use super::input_unit;

const ASBD_SIZE: u32 = 40;
const GLOBAL_SCOPE: u32 = 0;
const PARAMETER_LIST: u32 = 3;
const PARAMETER_INFO: u32 = 4;
/// `kAudioUnitProperty_ShouldAllocateBuffer`.
const SHOULD_ALLOCATE: u32 = 51;

#[repr(C)]
struct AudioUnitParameterInfo {
    name: [u8; 52],
    unit_name: Id,
    clump_id: u32,
    cf_name_string: Id,
    unit: u32,
    min_value: f32,
    max_value: f32,
    default_value: f32,
    flags: u32,
}

thread_local! {
    static RENDER_SCRATCH: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
}

/// `AudioUnitRender(unit, *flags, timeStamp, bus, frames, list)`.
///
/// Pulls the unit output. Microphone input produces silence.
pub(super) extern "C" fn unit_render(
    unit: usize,
    flags: *mut u32,
    stamp: *const u8,
    bus: u32,
    frames: u32,
    list: *mut u8,
) -> i32 {
    let Some(kind) = with_graph(|state| state.units.get(&unit).map(|unit_entry| unit_entry.kind)) else {
        return INVALID_PROPERTY;
    };
    if list.is_null() {
        return PARAMETER_ERROR;
    }
    let frames = frames as usize;
    // Refused before anything is allocated or taken from a source.
    // SAFETY: a buffer list begins with its count.
    let buffers = unsafe { list.cast::<u32>().read_unaligned() } as usize;
    if frames as u64 > MAX_RENDER_BYTES / 8 || buffers > MAX_CHANNELS {
        return PARAMETER_ERROR;
    }
    let microphone = kind == Kind::Output && bus == 1;
    if microphone {
        let refused = input_unit::refusal(unit, frames, list);
        if let Some(status) = refused.or_else(|| input_unit::render(unit, flags, frames, list)) {
            return status;
        }
    }
    let mut samples = vec![0.0; if microphone { 0 } else { frames * 2 }];
    if !microphone {
        let time = if stamp.is_null() {
            0.0
        } else {
            unsafe { stamp.cast::<f64>().read_unaligned() }
        };
        render_unit(unit, &mut samples, 44100.0, time);
    }
    unsafe {
        let count = buffers;
        // Buffers the caller asked the unit to supply: sized all at once, so
        // growing the scratch never moves memory already handed out.
        let wants: Vec<(usize, usize)> = (0..count)
            .filter(|&buffer_index| (*(list.add(8 + 16 * buffer_index + 8) as *const usize)) == 0)
            .map(|buffer_index| {
                let entry = list.add(8 + 16 * buffer_index);
                let channels = (*(entry as *const u32)).max(1) as u64;
                let asked = (frames as u64 * channels * 4).min(MAX_RENDER_BYTES);
                (
                    buffer_index,
                    asked
                        .max(u64::from(*(entry.add(4) as *const u32)))
                        .min(MAX_RENDER_BYTES) as usize,
                )
            })
            .collect();
        if !wants.is_empty() {
            let total: usize = wants.iter().map(|entry| entry.1).sum();
            let base = RENDER_SCRATCH.with(|scratch| {
                let mut scratch = scratch.borrow_mut();
                if scratch.len() < total {
                    scratch.resize(total, 0);
                }
                scratch.as_mut_ptr()
            });
            let mut at = 0;
            for &(buffer_index, want) in &wants {
                let entry = list.add(8 + 16 * buffer_index);
                *(entry.add(4) as *mut u32) = want as u32;
                *(entry.add(8) as *mut usize) = base.add(at) as usize;
                at += want;
            }
        }
        for buffer_index in 0..count {
            let entry = list.add(8 + 16 * buffer_index);
            let data = *(entry.add(8) as *const usize) as *mut u8;
            let capacity = (*(entry.add(4) as *const u32)) as usize;
            let channels = (*(entry as *const u32)).clamp(1, MAX_CHANNELS as u32) as usize;
            let copied = frames.min(capacity / (4 * channels));
            for frame in 0..copied {
                for channel in 0..channels {
                    let side = if count > 1 { buffer_index } else { channel };
                    let value = if microphone || side > 1 {
                        0.0
                    } else if count == 1 && channels == 1 {
                        (samples[frame * 2] + samples[frame * 2 + 1]) * 0.5
                    } else {
                        samples[frame * 2 + side]
                    };
                    data.cast::<f32>()
                        .add(frame * channels + channel)
                        .write_unaligned(value);
                }
            }
            *(entry.add(4) as *mut u32) = (copied * 4 * channels) as u32;
        }
        if !flags.is_null() {
            if samples.iter().all(|&sample| sample == 0.0) {
                *flags |= OUTPUT_IS_SILENCE;
            } else {
                *flags &= !OUTPUT_IS_SILENCE;
            }
        }
    }
    0
}

/// `AudioUnitSetProperty(unit, id, scope, element, data, size)`.
pub(super) extern "C" fn unit_set_property(
    unit: usize,
    id: u32,
    scope: u32,
    element: u32,
    data: *const u8,
    size: u32,
) -> i32 {
    if let Some(status) = input_unit::set_property(unit, id, scope, element, data, size) {
        return status;
    }
    match id {
        // AudioUnitConnection: source unit, source output, destination input.
        1 if scope == INPUT_SCOPE && !data.is_null() && size >= 16 => {
            let (source, output, input) = unsafe {
                (
                    data.cast::<usize>().read_unaligned(),
                    data.add(8).cast::<u32>().read_unaligned(),
                    data.add(12).cast::<u32>().read_unaligned(),
                )
            };
            if input_unit::connect(source, output, unit, input) {
                return 0;
            }
            with_graph(|state| {
                if !state.units.contains_key(&unit) || (source != 0 && !state.units.contains_key(&source)) {
                    return INVALID_PROPERTY;
                }
                if source == 0 {
                    state.unit_connections.remove(&(unit, input));
                } else {
                    state.unit_connections.insert((unit, input), (source, output));
                }
                0
            })
        }
        STREAM_FORMAT if scope == INPUT_SCOPE && !data.is_null() && size >= ASBD_SIZE => {
            let rate = unsafe { *(data as *const f64) };
            let words = unsafe { std::slice::from_raw_parts(data.add(8) as *const u32, 7) };
            let (format, flags, bytes_per_frame, channels, bits) = (words[0], words[1], words[4], words[5], words[6]);
            if four_cc(format) != "lpcm" || !readable(flags, bits) || channels == 0 || channels as usize > MAX_CHANNELS
            {
                crate::log!(
                    "audio: input format {} flags {flags:#x} {bits} bits isn't supported",
                    four_cc(format)
                );
                return FORMAT_NOT_SUPPORTED;
            }
            let sample = bits / 8;
            let packed = if flags & FLAG_NON_INTERLEAVED != 0 {
                sample
            } else {
                sample * channels
            };
            with_input(unit, element, |input| {
                input.rate = if rate > 0.0 { rate } else { 44100.0 };
                input.flags = flags;
                input.channels = channels;
                input.bits = bits;
                input.stride = bytes_per_frame.max(packed);
                input.generation = next_generation();
            });
            0
        }
        MAXIMUM_FRAMES_PER_SLICE if !data.is_null() && size >= 4 => {
            let frames = unsafe { *(data as *const u32) }.max(1);
            with_graph(|state| {
                state
                    .units
                    .get_mut(&unit)
                    .map(|unit_entry| unit_entry.max_frames = frames)
            });
            0
        }
        SHOULD_ALLOCATE if !data.is_null() && size >= 4 => {
            let on = unsafe { data.cast::<u32>().read_unaligned() } != 0;
            with_graph(|state| {
                if let Some(entry) = state.units.get_mut(&unit) {
                    entry.not_allocating.retain(|&side| side != (scope, element));
                    entry.not_allocating.extend((!on).then_some((scope, element)));
                }
            });
            0
        }
        SET_RENDER_CALLBACK if !data.is_null() && size >= 16 => {
            let (function, refcon) = unsafe { (*(data as *const usize), *(data as *const usize).add(1)) };
            with_input(unit, element, |input| {
                input.callback = function;
                input.data = refcon;
                input.generation = next_generation();
            });
            0
        }
        _ => 0,
    }
}

/// `AudioUnitGetProperty(unit, id, scope, element, data, *size)`.
pub(super) extern "C" fn unit_get_property(
    unit: usize,
    id: u32,
    scope: u32,
    element: u32,
    data: *mut u8,
    size: *mut u32,
) -> i32 {
    if data.is_null() || size.is_null() {
        return PARAMETER_ERROR;
    }
    if let Some(status) = input_unit::get_property(unit, id, scope, element, data, size) {
        return status;
    }
    match id {
        STREAM_FORMAT if unsafe { *size } >= ASBD_SIZE => {
            let input = if scope == INPUT_SCOPE {
                with_input(unit, element, |entry| entry.clone()).unwrap_or_default()
            } else {
                Input {
                    bits: 32,
                    flags: FLAG_FLOAT | 0x8,
                    stride: 8,
                    ..Input::default()
                }
            };
            unsafe {
                *(data as *mut f64) = input.rate;
                let words = std::slice::from_raw_parts_mut(data.add(8) as *mut u32, 8);
                words.copy_from_slice(&[
                    u32::from_be_bytes(*b"lpcm"),
                    input.flags,
                    input.stride,
                    1,
                    input.stride,
                    input.channels,
                    input.bits,
                    0,
                ]);
                *size = ASBD_SIZE;
            }
            0
        }
        ELEMENT_COUNT if unsafe { *size } >= 4 => {
            unsafe {
                *(data as *mut u32) = with_graph(|state| {
                    state
                        .units
                        .get(&unit)
                        .map(|unit_entry| unit_entry.inputs.len().max(1) as u32)
                })
                .unwrap_or(1)
            };
            0
        }
        MAXIMUM_FRAMES_PER_SLICE if unsafe { *size } >= 4 => {
            unsafe {
                *(data as *mut u32) =
                    with_graph(|state| state.units.get(&unit).map(|unit_entry| unit_entry.max_frames))
                        .unwrap_or(DEFAULT_MAX_FRAMES);
                *size = 4;
            }
            0
        }
        SHOULD_ALLOCATE if unsafe { *size } >= 4 => {
            let on = with_graph(|state| {
                let known = state.units.get(&unit);
                known.map(|entry| !entry.not_allocating.contains(&(scope, element)))
            });
            let Some(on) = on else {
                return INVALID_PROPERTY;
            };
            unsafe {
                data.cast::<u32>().write_unaligned(u32::from(on));
                *size = 4;
            }
            0
        }
        PARAMETER_LIST if scope == GLOBAL_SCOPE => {
            let Some((kind, subtype)) = with_graph(|state| {
                state
                    .units
                    .get(&unit)
                    .map(|unit_entry| (unit_entry.description[0], unit_entry.description[1]))
            }) else {
                return INVALID_PROPERTY;
            };
            let list = parameters_for_subtype(kind, subtype);
            let capacity = (unsafe { *size } as usize) / std::mem::size_of::<u32>();
            let count = list.len().min(capacity);
            let out = unsafe { std::slice::from_raw_parts_mut(data.cast::<u32>(), count) };
            for (slot, entry) in out.iter_mut().zip(list.iter()) {
                *slot = entry.id;
            }
            unsafe { *size = (count * std::mem::size_of::<u32>()) as u32 };
            0
        }
        PARAMETER_INFO
            if scope == GLOBAL_SCOPE && unsafe { *size } as usize >= std::mem::size_of::<AudioUnitParameterInfo>() =>
        {
            let Some((kind, subtype)) = with_graph(|state| {
                state
                    .units
                    .get(&unit)
                    .map(|unit_entry| (unit_entry.description[0], unit_entry.description[1]))
            }) else {
                return INVALID_PROPERTY;
            };
            let Some(found) = parameter_info(kind, subtype, element) else {
                return INVALID_PROPERTY;
            };
            let mut info = AudioUnitParameterInfo {
                name: [0; 52],
                unit_name: 0,
                clump_id: 0,
                cf_name_string: 0,
                unit: found.unit,
                min_value: found.min,
                max_value: found.max,
                default_value: found.default,
                flags: found.flags,
            };
            let bytes = found.name.as_bytes();
            let copy_len = bytes.len().min(info.name.len() - 1);
            info.name[..copy_len].copy_from_slice(&bytes[..copy_len]);
            let cf_name = string::make(found.name);
            counted::keep(cf_name);
            info.cf_name_string = cf_name;
            unsafe {
                data.cast::<AudioUnitParameterInfo>().write_unaligned(info);
                *size = std::mem::size_of::<AudioUnitParameterInfo>() as u32;
            }
            0
        }
        _ => {
            crate::log!("AudioUnitGetProperty {id} scope {scope}: not known");
            INVALID_PROPERTY
        }
    }
}

/// The range and display flags of a unit's parameter.
pub(crate) fn unit_parameter_range(unit: usize, id: u32, scope: u32) -> Option<(f32, f32, u32)> {
    let (kind, description) = with_graph(|state| {
        state
            .units
            .get(&unit)
            .map(|unit_entry| (unit_entry.kind, unit_entry.description))
    })?;
    if scope == GLOBAL_SCOPE {
        if let Some(found) = parameter_info(description[0], description[1], id) {
            return Some((found.min, found.max, found.flags));
        }
    }
    let (least, most) = match (kind, id) {
        _ if scope == OUTPUT_SCOPE && (kind, id) == (Kind::Mixer3D, 3) => (-120.0, 20.0),
        (Kind::Mixer3D, 0) => (-180.0, 180.0),
        (Kind::Mixer3D, 2) => (0.0, 10_000.0),
        (Kind::Mixer3D, 3) => (-120.0, 20.0),
        (Kind::Mixer3D, 4) => (0.5, 2.0),
        (Kind::Mixer3D, 5) | (Kind::MixerMulti, 0 | 1) => (0.0, 1.0),
        (Kind::MixerMulti, 2) => (-1.0, 1.0),
        _ => return None,
    };
    Some((least, most, 0))
}

/// `AudioUnitSetParameter(unit, id, scope, element, value, frames)`.
pub(super) extern "C" fn unit_set_parameter(
    unit: usize,
    id: u32,
    scope: u32,
    element: u32,
    value: f32,
    _frames: u32,
) -> i32 {
    if set_handle_parameter(unit, id, value) {
        return 0;
    }
    let Some(kind) = with_graph(|state| state.units.get(&unit).map(|unit_entry| unit_entry.kind)) else {
        return INVALID_PROPERTY;
    };
    if scope == OUTPUT_SCOPE {
        let master = match (kind, id) {
            (Kind::Mixer3D, 3) => Some(decibels_to_linear(value)),
            (Kind::MixerMulti, 0) => Some(value),
            _ => None,
        };
        if let Some(master) = master {
            with_graph(|state| state.units.get_mut(&unit).map(|unit_entry| unit_entry.master = master));
        }
        return 0;
    }
    with_input(unit, element, |input| match (kind, id) {
        // 3D mixer: azimuth (degrees), distance, gain (dB), playback rate, enable.
        (Kind::Mixer3D, 0) => input.azimuth = value,
        (Kind::Mixer3D, 2) => input.distance = value.max(0.0),
        (Kind::Mixer3D, 3) => input.gain = decibels_to_linear(value),
        (Kind::Mixer3D, 4) => input.speed = value.clamp(0.25, 4.0),
        (Kind::Mixer3D, 5) | (Kind::MixerMulti, 1) => {
            let enabled = value != 0.0;
            if enabled && !input.enabled {
                input.generation = next_generation();
            }
            input.enabled = enabled;
        }
        // Multichannel mixer: volume (linear), pan.
        (Kind::MixerMulti, 0) => input.gain = value,
        (Kind::MixerMulti, 2) => input.pan = value.clamp(-1.0, 1.0),
        _ => {}
    });
    0
}

/// `AudioUnitGetParameter(unit, id, scope, element, *value)`.
pub(super) extern "C" fn unit_get_parameter(unit: usize, id: u32, scope: u32, element: u32, value: *mut f32) -> i32 {
    if value.is_null() {
        return PARAMETER_ERROR;
    }
    if let Some(found) = handle_parameter(unit, id) {
        unsafe { *value = found };
        return 0;
    }
    let Some((kind, master)) = with_graph(|state| {
        state
            .units
            .get(&unit)
            .map(|unit_entry| (unit_entry.kind, unit_entry.master))
    }) else {
        return INVALID_PROPERTY;
    };
    let found = if scope == OUTPUT_SCOPE {
        match (kind, id) {
            (Kind::Mixer3D, 3) => linear_to_decibels(master),
            (Kind::MixerMulti, 0) => master,
            _ => 0.0,
        }
    } else {
        with_input(unit, element, |input| match (kind, id) {
            (Kind::Mixer3D, 0) => input.azimuth,
            (Kind::Mixer3D, 2) => input.distance,
            (Kind::Mixer3D, 3) => linear_to_decibels(input.gain),
            (Kind::Mixer3D, 4) => input.speed,
            (Kind::Mixer3D, 5) | (Kind::MixerMulti, 1) => input.enabled as u32 as f32,
            (Kind::MixerMulti, 0) => input.gain,
            (Kind::MixerMulti, 2) => input.pan,
            _ => 0.0,
        })
        .unwrap_or(0.0)
    };
    unsafe { *value = found };
    0
}

/// Reports whether this layer reads the given native-endian linear PCM layout.
///
/// Accepts 32/64-bit float, signed 16/32-bit integer (including 8.24 fixed point), and unsigned
/// 8-bit integer formats.
fn readable(flags: u32, bits: u32) -> bool {
    if flags & FLAG_BIG_ENDIAN != 0 {
        return false;
    }
    matches!(
        (flags & FLAG_FLOAT != 0, flags & FLAG_SIGNED != 0, bits),
        (true, _, 32 | 64) | (false, true, 16 | 32) | (false, false, 8)
    )
}

fn decibels_to_linear(value: f32) -> f32 {
    10f32.powf(value / 20.0)
}

fn linear_to_decibels(value: f32) -> f32 {
    20.0 * value.max(1e-6).log10()
}
