//! AudioToolbox `AudioConverter` PCM/codec conversion lifecycle, properties, and callbacks.
//!
//! Used by `apple::register` to expose all `AudioConverter*` and `AudioFormat*` C symbols. Uses
//! `audio_format`, `audio_file`, `audio_queue`, `extended_audio_file`, and `loader::symbols`.
//!
//! Main parts, in order: status/property constants, converter state table, `register()`,
//! `AudioConverter*` C ABI entry points, and private sample-conversion helpers.

#[path = "converter_rate.rs"]
mod converter_rate;

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use super::audio_file::{four, Asbd, FLAG_NON_INTERLEAVED, LPCM as LINEAR_PCM};
use super::audio_format::{
    self, asbd_bytes, convert_interleaved_pcm, frame_stride, normalize_format, output_list_capacity_frames,
    read_buffer_list, set_output_list_bytes, transform_samples, write_buffer_list,
};
use super::audio_queue::{write_pcm, Decoder};
use super::extended_audio_file::{BUFFER_LIST_FIRST, BUFFER_SIZE};
use crate::loader::symbols::{leak, Registry};
use converter_rate::ConverterRate;

const PARAMETER_ERROR: i32 = -50;
const UNSUPPORTED_FORMAT: i32 = four(b"fmt?") as i32;
const PROPERTY_NOT_SUPPORTED: i32 = four(b"prop") as i32;
const BAD_PROPERTY_SIZE: i32 = four(b"!siz") as i32;
const PACKET_DESCRIPTION_SIZE: usize = 16;
const MAX_CHANNELS: u32 = 64;
const MAX_SAMPLE_RATE: f64 = 1e7;

const INPUT_FORMAT: u32 = four(b"acis");
const OUTPUT_FORMAT: u32 = four(b"acos");
const DECOMPRESSION_COOKIE: u32 = four(b"dmgc");
const COMPRESSION_COOKIE: u32 = four(b"cmgc");
const CHANNEL_MAP: u32 = four(b"chmp");
const MAX_OUTPUT_PACKET_SIZE: u32 = four(b"xops");
const MIN_INPUT_BUFFER_SIZE: u32 = four(b"mibs");
const MIN_OUTPUT_BUFFER_SIZE: u32 = four(b"mobs");
const SAMPLE_RATE_QUALITY: u32 = four(b"srcq");
const SAMPLE_RATE_COMPLEXITY: u32 = four(b"srcc");
const CODEC_QUALITY: u32 = four(b"cdqu");
const PRIME_METHOD: u32 = four(b"prmm");
const PRIME_INFO: u32 = four(b"prim");
const INPUT_CHANNEL_LAYOUT: u32 = four(b"icl ");
const OUTPUT_CHANNEL_LAYOUT: u32 = four(b"ocl ");
const ENCODE_BIT_RATE: u32 = four(b"brat");
const CAN_RESUME: u32 = four(b"crfi");

const DEFAULT_PRIME_METHOD: u32 = 2;
const DEFAULT_QUALITY: u32 = 0x7F;
const DEFAULT_COMPLEXITY: u32 = four(b"norm");
const DEFAULT_BIT_RATE: u32 = 128_000;

static CONVERTERS: Mutex<Option<HashMap<usize, Arc<Mutex<ConverterState>>>>> = Mutex::new(None);

type SimpleInputCallback = extern "C" fn(usize, *mut u32, *mut *mut u8, usize) -> i32;
type ComplexInputCallback = extern "C" fn(usize, *mut u32, *mut u8, *mut *mut u8, usize) -> i32;

struct ConverterState {
    source: Asbd,
    destination: Asbd,
    cookie: Vec<u8>,
    channel_map: Vec<i32>,
    input_layout: Vec<u8>,
    output_layout: Vec<u8>,
    decoder: Option<Decoder>,
    buffered_samples: Vec<f32>,
    rate_conversion: ConverterRate,
    sample_rate_quality: u32,
    sample_rate_complexity: u32,
    codec_quality: u32,
    prime_method: u32,
    prime_leading: u32,
    prime_trailing: u32,
    bit_rate: u32,
}

impl ConverterState {
    fn new(source: Asbd, destination: Asbd) -> Self {
        let output_channels = destination.channels.max(1) as usize;
        let input_channels = source.channels.max(1) as usize;
        let channel_map = (0..output_channels)
            .map(|channel| {
                if channel < input_channels {
                    channel as i32
                } else {
                    (input_channels - 1) as i32
                }
            })
            .collect();
        ConverterState {
            source,
            destination,
            cookie: Vec::new(),
            channel_map,
            input_layout: Vec::new(),
            output_layout: Vec::new(),
            decoder: None,
            buffered_samples: Vec::new(),
            rate_conversion: ConverterRate::default(),
            sample_rate_quality: DEFAULT_QUALITY,
            sample_rate_complexity: DEFAULT_COMPLEXITY,
            codec_quality: DEFAULT_QUALITY,
            prime_method: DEFAULT_PRIME_METHOD,
            prime_leading: 0,
            prime_trailing: 0,
            bit_rate: DEFAULT_BIT_RATE,
        }
    }

    fn reset(&mut self) {
        self.decoder = None;
        self.buffered_samples.clear();
        self.rate_conversion = ConverterRate::default();
    }

    fn max_output_packet_size(&self) -> u32 {
        if self.destination.bytes_per_packet > 0 {
            self.destination.bytes_per_packet
        } else {
            frame_stride(&self.destination).max(4) as u32
        }
    }
}

/// Registers all `AudioConverter*` and `AudioFormatGetProperty*` C functions.
pub fn register(registry: &mut Registry) {
    registry.function("AudioConverterNew", converter_new as usize);
    registry.function("AudioConverterNewSpecific", converter_new_specific as usize);
    registry.function("AudioConverterDispose", converter_dispose as usize);
    registry.function("AudioConverterReset", converter_reset as usize);
    registry.function("AudioConverterGetPropertyInfo", converter_get_property_info as usize);
    registry.function("AudioConverterGetProperty", converter_get_property as usize);
    registry.function("AudioConverterSetProperty", converter_set_property as usize);
    registry.function("AudioConverterFillBuffer", converter_fill_buffer as usize);
    registry.function("AudioConverterConvertBuffer", converter_convert_buffer as usize);
    registry.function(
        "AudioConverterFillComplexBuffer",
        converter_fill_complex_buffer as usize,
    );
    registry.function(
        "AudioConverterConvertComplexBuffer",
        converter_convert_complex_buffer as usize,
    );
    audio_format::register(registry);
}

fn find_converter(handle: usize) -> Option<Arc<Mutex<ConverterState>>> {
    CONVERTERS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()?
        .get(&handle)
        .cloned()
}

fn format_supported_as_pcm(format: &Asbd) -> bool {
    format.format == LINEAR_PCM
        && format.channels > 0
        && format.channels <= MAX_CHANNELS
        && format.rate > 0.0
        && format.rate < MAX_SAMPLE_RATE
        && matches!(
            (format.flags & super::audio_file::FLAG_FLOAT != 0, format.bits),
            (true, 32 | 64) | (false, 8 | 16 | 24 | 32)
        )
}

fn create_converter(source: *const u8, destination: *const u8, out_converter: *mut usize) -> i32 {
    if source.is_null() || destination.is_null() || out_converter.is_null() {
        return PARAMETER_ERROR;
    }
    let source_format = normalize_format(unsafe { Asbd::read(source) });
    let destination_format = normalize_format(unsafe { Asbd::read(destination) });
    let source_ok = format_supported_as_pcm(&source_format) || Decoder::supported(&source_format);
    if !source_ok || !format_supported_as_pcm(&destination_format) {
        return UNSUPPORTED_FORMAT;
    }
    let handle = leak([0usize; 2]);
    let state = Arc::new(Mutex::new(ConverterState::new(source_format, destination_format)));
    CONVERTERS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_or_insert_with(HashMap::new)
        .insert(handle, state);
    unsafe { *out_converter = handle };
    0
}

extern "C" fn converter_new(source: *const u8, destination: *const u8, out_converter: *mut usize) -> i32 {
    create_converter(source, destination, out_converter)
}

extern "C" fn converter_new_specific(
    source: *const u8,
    destination: *const u8,
    _class_count: u32,
    _class_descriptions: *const u8,
    out_converter: *mut usize,
) -> i32 {
    create_converter(source, destination, out_converter)
}

extern "C" fn converter_dispose(handle: usize) -> i32 {
    let removed = CONVERTERS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_mut()
        .and_then(|table| table.remove(&handle));
    if removed.is_some() {
        0
    } else {
        PARAMETER_ERROR
    }
}

extern "C" fn converter_reset(handle: usize) -> i32 {
    let Some(converter) = find_converter(handle) else {
        return PARAMETER_ERROR;
    };
    converter
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .reset();
    0
}

fn read_converter_property(state: &ConverterState, property_id: u32) -> Option<(Vec<u8>, bool)> {
    let entry = match property_id {
        INPUT_FORMAT => (asbd_bytes(&state.source).to_vec(), false),
        OUTPUT_FORMAT => (asbd_bytes(&state.destination).to_vec(), false),
        DECOMPRESSION_COOKIE | COMPRESSION_COOKIE => (state.cookie.clone(), true),
        CHANNEL_MAP => {
            let mut raw = Vec::with_capacity(state.channel_map.len() * 4);
            for &mapped in &state.channel_map {
                raw.extend_from_slice(&mapped.to_ne_bytes());
            }
            (raw, true)
        }
        MAX_OUTPUT_PACKET_SIZE | MIN_OUTPUT_BUFFER_SIZE => {
            (state.max_output_packet_size().to_ne_bytes().to_vec(), false)
        }
        MIN_INPUT_BUFFER_SIZE => (
            (frame_stride(&state.source).max(4) as u32).to_ne_bytes().to_vec(),
            false,
        ),
        SAMPLE_RATE_QUALITY => (state.sample_rate_quality.to_ne_bytes().to_vec(), true),
        SAMPLE_RATE_COMPLEXITY => (state.sample_rate_complexity.to_ne_bytes().to_vec(), true),
        CODEC_QUALITY => (state.codec_quality.to_ne_bytes().to_vec(), true),
        PRIME_METHOD => (state.prime_method.to_ne_bytes().to_vec(), true),
        PRIME_INFO => {
            let mut raw = Vec::with_capacity(8);
            raw.extend_from_slice(&state.prime_leading.to_ne_bytes());
            raw.extend_from_slice(&state.prime_trailing.to_ne_bytes());
            (raw, true)
        }
        INPUT_CHANNEL_LAYOUT => (state.input_layout.clone(), true),
        OUTPUT_CHANNEL_LAYOUT => (state.output_layout.clone(), true),
        ENCODE_BIT_RATE => (state.bit_rate.to_ne_bytes().to_vec(), true),
        CAN_RESUME => (1u32.to_ne_bytes().to_vec(), false),
        _ => return None,
    };
    Some(entry)
}

extern "C" fn converter_get_property_info(
    handle: usize,
    property_id: u32,
    out_size: *mut u32,
    out_writable: *mut u8,
) -> i32 {
    let Some(converter) = find_converter(handle) else {
        return PARAMETER_ERROR;
    };
    let state = converter.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let Some((value, writable)) = read_converter_property(&state, property_id) else {
        return PROPERTY_NOT_SUPPORTED;
    };
    if !out_size.is_null() {
        unsafe { *out_size = value.len() as u32 };
    }
    if !out_writable.is_null() {
        unsafe { *out_writable = u8::from(writable) };
    }
    0
}

extern "C" fn converter_get_property(handle: usize, property_id: u32, io_size: *mut u32, out_data: *mut u8) -> i32 {
    let Some(converter) = find_converter(handle) else {
        return PARAMETER_ERROR;
    };
    if io_size.is_null() || out_data.is_null() {
        return PARAMETER_ERROR;
    }
    let state = converter.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let Some((value, _)) = read_converter_property(&state, property_id) else {
        return PROPERTY_NOT_SUPPORTED;
    };
    let room = unsafe { *io_size } as usize;
    if room < value.len() && !matches!(property_id, DECOMPRESSION_COOKIE | COMPRESSION_COOKIE | CHANNEL_MAP) {
        return BAD_PROPERTY_SIZE;
    }
    let copied = room.min(value.len());
    unsafe {
        if copied > 0 {
            std::ptr::copy_nonoverlapping(value.as_ptr(), out_data, copied);
        }
        *io_size = copied as u32;
    }
    0
}

extern "C" fn converter_set_property(handle: usize, property_id: u32, data_size: u32, data: *const u8) -> i32 {
    let Some(converter) = find_converter(handle) else {
        return PARAMETER_ERROR;
    };
    let bytes = if data.is_null() || data_size == 0 {
        &[][..]
    } else {
        unsafe { std::slice::from_raw_parts(data, data_size as usize) }
    };
    let mut state = converter.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    match property_id {
        DECOMPRESSION_COOKIE | COMPRESSION_COOKIE => {
            state.cookie = bytes.to_vec();
            state.decoder = None;
        }
        CHANNEL_MAP => {
            if bytes.len() % 4 != 0 {
                return BAD_PROPERTY_SIZE;
            }
            state.channel_map = bytes
                .chunks_exact(4)
                .map(|chunk| i32::from_ne_bytes(chunk.try_into().unwrap()))
                .collect();
        }
        SAMPLE_RATE_QUALITY if bytes.len() >= 4 => {
            state.sample_rate_quality = u32::from_ne_bytes(bytes[..4].try_into().unwrap());
        }
        SAMPLE_RATE_COMPLEXITY if bytes.len() >= 4 => {
            state.sample_rate_complexity = u32::from_ne_bytes(bytes[..4].try_into().unwrap());
        }
        CODEC_QUALITY if bytes.len() >= 4 => {
            state.codec_quality = u32::from_ne_bytes(bytes[..4].try_into().unwrap());
        }
        PRIME_METHOD if bytes.len() >= 4 => {
            state.prime_method = u32::from_ne_bytes(bytes[..4].try_into().unwrap());
        }
        PRIME_INFO if bytes.len() >= 8 => {
            state.prime_leading = u32::from_ne_bytes(bytes[..4].try_into().unwrap());
            state.prime_trailing = u32::from_ne_bytes(bytes[4..8].try_into().unwrap());
        }
        INPUT_CHANNEL_LAYOUT => state.input_layout = bytes.to_vec(),
        OUTPUT_CHANNEL_LAYOUT => state.output_layout = bytes.to_vec(),
        ENCODE_BIT_RATE if bytes.len() >= 4 => {
            state.bit_rate = u32::from_ne_bytes(bytes[..4].try_into().unwrap());
        }
        _ => return PROPERTY_NOT_SUPPORTED,
    }
    0
}

extern "C" fn converter_convert_buffer(
    handle: usize,
    input_size: u32,
    input_data: *const u8,
    io_output_size: *mut u32,
    output_data: *mut u8,
) -> i32 {
    let Some(converter) = find_converter(handle) else {
        return PARAMETER_ERROR;
    };
    if input_data.is_null() || io_output_size.is_null() || output_data.is_null() {
        return PARAMETER_ERROR;
    }
    let state = converter.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if state.source.format != LINEAR_PCM || state.destination.format != LINEAR_PCM {
        return UNSUPPORTED_FORMAT;
    }
    let input_bytes = unsafe { std::slice::from_raw_parts(input_data, input_size as usize) };
    let converted = convert_interleaved_pcm(input_bytes, &state.source, &state.destination, &state.channel_map);
    let room = unsafe { *io_output_size } as usize;
    let out_stride = frame_stride(&state.destination).max(1);
    let dest_channels = state.destination.channels.max(1) as usize;
    let produced_frames = (converted.len() / dest_channels).min(room / out_stride);
    let byte_count = produced_frames * out_stride;
    let out_slice = unsafe { std::slice::from_raw_parts_mut(output_data, byte_count) };
    write_pcm(
        &converted[..produced_frames * dest_channels],
        &state.destination,
        out_slice,
    );
    unsafe { *io_output_size = byte_count as u32 };
    0
}

extern "C" fn converter_convert_complex_buffer(
    handle: usize,
    frame_count: u32,
    input_list: *const u8,
    output_list: *mut u8,
) -> i32 {
    let Some(converter) = find_converter(handle) else {
        return PARAMETER_ERROR;
    };
    if input_list.is_null() || output_list.is_null() {
        return PARAMETER_ERROR;
    }
    let state = converter.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if state.source.format != LINEAR_PCM || state.destination.format != LINEAR_PCM {
        return UNSUPPORTED_FORMAT;
    }
    let Some(floats) = read_buffer_list(input_list, &state.source, frame_count as usize) else {
        return PARAMETER_ERROR;
    };
    let converted = transform_samples(&floats, &state.source, &state.destination, &state.channel_map);
    if !write_buffer_list(output_list, &state.destination, &converted) {
        return PARAMETER_ERROR;
    }
    0
}

extern "C" fn converter_fill_buffer(
    handle: usize,
    input_proc: usize,
    user_data: usize,
    io_output_size: *mut u32,
    output_data: *mut u8,
) -> i32 {
    let Some(converter) = find_converter(handle) else {
        return PARAMETER_ERROR;
    };
    if input_proc == 0 || io_output_size.is_null() || output_data.is_null() {
        return PARAMETER_ERROR;
    }
    let (source, destination, channel_map) = {
        let state = converter.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        (state.source, state.destination, state.channel_map.clone())
    };
    let callback: SimpleInputCallback = unsafe { std::mem::transmute(input_proc) };
    let mut ask_bytes = unsafe { *io_output_size };
    let mut supplied_pointer = std::ptr::null_mut();
    let status = callback(handle, &mut ask_bytes, &mut supplied_pointer, user_data);
    if status != 0 || ask_bytes == 0 || supplied_pointer.is_null() {
        unsafe { *io_output_size = 0 };
        return status;
    }
    let input_bytes = unsafe { std::slice::from_raw_parts(supplied_pointer, ask_bytes as usize) };
    let converted = convert_interleaved_pcm(input_bytes, &source, &destination, &channel_map);
    let room = unsafe { *io_output_size } as usize;
    let out_stride = frame_stride(&destination).max(1);
    let dest_channels = destination.channels.max(1) as usize;
    let produced_frames = (converted.len() / dest_channels).min(room / out_stride);
    let byte_count = produced_frames * out_stride;
    let out_slice = unsafe { std::slice::from_raw_parts_mut(output_data, byte_count) };
    write_pcm(&converted[..produced_frames * dest_channels], &destination, out_slice);
    unsafe { *io_output_size = byte_count as u32 };
    0
}

extern "C" fn converter_fill_complex_buffer(
    handle: usize,
    input_proc: usize,
    user_data: usize,
    io_output_packets: *mut u32,
    output_list: *mut u8,
    _out_descriptions: *mut u8,
) -> i32 {
    let Some(converter) = find_converter(handle) else {
        return PARAMETER_ERROR;
    };
    if input_proc == 0 || io_output_packets.is_null() || output_list.is_null() {
        return PARAMETER_ERROR;
    }
    let wanted_frames = unsafe { *io_output_packets } as usize;
    let (source, destination, channel_map) = {
        let state = converter.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        (state.source, state.destination, state.channel_map.clone())
    };
    let wanted_frames = wanted_frames.min(output_list_capacity_frames(output_list, &destination));
    let dest_channels = destination.channels.max(1) as usize;
    let callback: ComplexInputCallback = unsafe { std::mem::transmute(input_proc) };

    loop {
        let buffered_frames = {
            let state = converter.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            if state.rate_conversion.finished() { break; }
            state.buffered_samples.len() / dest_channels
        };
        if buffered_frames >= wanted_frames {
            break;
        }
        let needed_out = wanted_frames - buffered_frames;
        let mut ask_packets = if source.format == LINEAR_PCM {
            ((needed_out as f64) * source.rate / destination.rate.max(1.0))
                .ceil()
                .max(1.0) as u32
        } else {
            1
        };
        let buffer_count = if source.format == LINEAR_PCM && source.flags & FLAG_NON_INTERLEAVED != 0 {
            source.channels.max(1) as usize
        } else {
            1
        };
        let mut input_list = vec![0u8; BUFFER_LIST_FIRST + buffer_count * BUFFER_SIZE];
        unsafe {
            *(input_list.as_mut_ptr() as *mut u32) = buffer_count as u32;
            for index in 0..buffer_count {
                let entry = input_list.as_mut_ptr().add(BUFFER_LIST_FIRST + index * BUFFER_SIZE);
                *(entry as *mut u32) = if buffer_count == 1 { source.channels } else { 1 };
            }
        }
        let mut packet_descriptions = std::ptr::null_mut::<u8>();
        let status = callback(
            handle,
            &mut ask_packets,
            input_list.as_mut_ptr(),
            &mut packet_descriptions,
            user_data,
        );
        if status != 0 {
            let drained = drain_converter_output(&converter, wanted_frames, &destination, output_list);
            unsafe { *io_output_packets = drained as u32 };
            return status;
        }
        if ask_packets == 0 {
            let mut state = converter.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            let ConverterState { rate_conversion, buffered_samples, .. } = &mut *state;
            rate_conversion.finish(dest_channels, buffered_samples);
            break;
        }
        let (rate, decoded) = decode_callback_input(
            &converter,
            &source,
            &destination,
            &channel_map,
            ask_packets,
            input_list.as_ptr(),
            packet_descriptions,
        );
        if decoded.is_empty() {
            break;
        }
        let mut state = converter.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let ConverterState { rate_conversion, buffered_samples, .. } = &mut *state;
        rate_conversion.push(&decoded, dest_channels, rate / destination.rate, buffered_samples);

    }

    let produced = drain_converter_output(&converter, wanted_frames, &destination, output_list);
    unsafe { *io_output_packets = produced as u32 };
    0
}

fn decode_callback_input(
    converter: &Arc<Mutex<ConverterState>>,
    source: &Asbd,
    destination: &Asbd,
    channel_map: &[i32],
    packet_count: u32,
    input_list: *const u8,
    packet_descriptions: *const u8,
) -> (f64, Vec<f32>) {
    let mut mapped_format = *destination;
    mapped_format.rate = source.rate;
    if source.format == LINEAR_PCM {
        let Some(samples) = read_buffer_list(input_list, source, packet_count as usize) else {
            return (source.rate, Vec::new());
        };
        return (source.rate, transform_samples(&samples, source, &mapped_format, channel_map));
    }
    let (data_pointer, byte_count) = unsafe {
        let entry = input_list.add(BUFFER_LIST_FIRST);
        (
            *(entry.add(8) as *const *const u8),
            *(entry.add(4) as *const u32) as usize,
        )
    };
    if data_pointer.is_null() || byte_count == 0 {
        return (source.rate, Vec::new());
    }
    let raw = unsafe { std::slice::from_raw_parts(data_pointer, byte_count) };
    let mut state = converter.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if state.decoder.is_none() {
        let Ok(decoder) = Decoder::new(source, &state.cookie) else {
            return (source.rate, Vec::new());
        };
        state.decoder = Some(decoder);
    }
    let decoder = state.decoder.as_mut().unwrap();
    let mut decoded = Vec::new();
    if !packet_descriptions.is_null() {
        for index in 0..packet_count as usize {
            let entry = unsafe { packet_descriptions.add(index * PACKET_DESCRIPTION_SIZE) };
            let offset = unsafe { (entry as *const i64).read_unaligned() }.max(0) as usize;
            let frames = unsafe { (entry.add(8) as *const u32).read_unaligned() };
            let size = unsafe { (entry.add(12) as *const u32).read_unaligned() } as usize;
            if let Some(slice) = raw.get(offset..offset.saturating_add(size)) {
                decoder.decode(slice, frames.max(source.frames_per_packet), &mut decoded);
            }
        }
    } else {
        decoder.decode(raw, source.frames_per_packet.max(1) * packet_count, &mut decoded);
    }
    let mut decoded_source = *source;
    decoded_source.rate = decoder.rate;
    drop(state);
    mapped_format.rate = decoded_source.rate;
    (decoded_source.rate, transform_samples(&decoded, &decoded_source, &mapped_format, channel_map))
}

fn drain_converter_output(
    converter: &Arc<Mutex<ConverterState>>,
    wanted_frames: usize,
    destination: &Asbd,
    output_list: *mut u8,
) -> usize {
    let dest_channels = destination.channels.max(1) as usize;
    let max_fit = output_list_capacity_frames(output_list, destination);
    let (take_frames, samples) = {
        let mut state = converter.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let take_frames = (state.buffered_samples.len() / dest_channels)
            .min(wanted_frames)
            .min(max_fit);
        let samples: Vec<f32> = state.buffered_samples.drain(..take_frames * dest_channels).collect();
        (take_frames, samples)
    };
    if take_frames == 0 {
        set_output_list_bytes(output_list, 0);
        return 0;
    }
    if write_buffer_list(output_list, destination, &samples) {
        take_frames
    } else {
        0
    }
}
