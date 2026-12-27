//! `AVAudioConverter` for packed formats: packets to samples, samples to packets, and passing on.
//!
//! Used by `super::register`, which lets this file answer the converter's making and converting and
//! hand plain sample conversions on to `super::converters`.
//!
//! Uses `super::{buffers, compressed_buffer, converters, formats, packet_encoders, trouble}`,
//! `crate::apple::audio::audio_queue::Decoder`, and `crate::apple::shared`.
//!
//! Main parts, in order: `CompressedConverter` and its kinds of work, `register`, making and
//! resetting, the cookie and packet size, then converting in each direction.

use std::cell::Cell;
use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard};

use super::buffers::{samples_of, Samples};
use super::compressed_buffer::compressed_of;
use super::converters::{self, Converter, END_OF_STREAM, FAILED, INPUT_RAN_DRY};
use super::formats::{format_of, is_sound, is_usable_rate, standard};
use super::packet_encoders::{PacketEncoder, Packets};
use super::trouble::report_system;
use crate::apple::audio::audio_file::Asbd;
use crate::apple::audio::audio_queue::Decoder;
use crate::apple::core_data::data;
use crate::apple::shared::counted;
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::{property_get, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};
use crate::apple_system::mach::BlockHeader;

pub(super) const DEFAULT_BIT_RATE: isize = 128_000;
const DEFAULT_MAX_PACKET_SIZE: usize = 4096;
const ERROR_PARAMETER: i32 = -50;
/// `kAudioConverterErr_InvalidInputSize`, for packets no decoder can read.
const ERROR_BAD_PACKETS: i32 = 0x696E_737A;
const HAVE_DATA: isize = 0;
/// `AVAudioConverterInputStatus`.
const INPUT_HAVE_DATA: isize = 0;
const INPUT_NO_DATA_NOW: isize = 1;
const INPUT_END_OF_STREAM: isize = 2;
/// Inputs in a row that may give no sound (a decoder warming up) before the input counts as dry.
const MOST_SILENT_INPUTS: u32 = 16;

enum Work {
    /// Packets to samples.
    Unpack {
        /// `None` until the magic cookie the format needs has been given.
        decoder: Option<Decoder>,
        stream: Converter,
    },
    /// Packets passed on as they are; `pending` did not fit the last output.
    Pass { pending: Packets },
    /// Samples to packets.
    Pack(Box<Packing>),
}

struct Packing {
    encoder: PacketEncoder,
    stream: Converter,
    /// Sound in the output's channels that does not fill a packet yet.
    ready: Vec<f32>,
    packets: Packets,
    fed: bool,
    finished: bool,
}

struct CompressedConverter {
    from: Asbd,
    into: Asbd,
    cookie: Vec<u8>,
    work: Work,
}

/// What the input block answered.
enum Input {
    Buffer(Id),
    Ended,
    Dry,
}

static COMPRESSED_CONVERTERS: Mutex<Option<HashMap<Id, CompressedConverter>>> = Mutex::new(None);

fn compressed_converters() -> MutexGuard<'static, Option<HashMap<Id, CompressedConverter>>> {
    COMPRESSED_CONVERTERS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Installs packed-format conversion and the extended properties on `AVAudioConverter`.
pub(super) fn register() {
    let converter = runtime::class_named("AVAudioConverter");
    if converter == 0 {
        return;
    }
    methods(
        converter,
        &[
            ("initFromFormat:toFormat:", converter_init_any as usize),
            ("reset", converter_reset_any as usize),
            (
                "convertToBuffer:error:withInputFromBlock:",
                converter_convert_any as usize,
            ),
        ],
    );
    super::converter_properties::register(converter);
}

extern "C" fn converter_init_any(this: Id, _: Sel, from: Id, to: Id) -> Id {
    let (Some(from_format), Some(to_format)) = (format_of(from), format_of(to)) else {
        return 0;
    };
    if is_sound(&from_format) && is_sound(&to_format) {
        return converters::init_pcm(this, from, to);
    }
    let work = match work_between(&from_format, &to_format) {
        Ok(work) => work,
        Err(why) => {
            crate::log!("AVAudioConverter: {why}");
            return 0;
        }
    };
    property_set_object(this, "from", from);
    property_set_object(this, "to", to);
    compressed_converters().get_or_insert_with(HashMap::new).insert(
        this,
        CompressedConverter {
            from: from_format,
            into: to_format,
            cookie: Vec::new(),
            work,
        },
    );
    if !counted::is_tracked(this) {
        counted::track(this, |gone| {
            let removed = compressed_converters().as_mut().and_then(|table| table.remove(&gone));
            drop(removed);
            super::converter_properties::forget(gone);
        });
    }
    this
}

/// What a conversion between two formats, at least one of them packed, does.
fn work_between(from: &Asbd, into: &Asbd) -> Result<Work, String> {
    match (is_sound(from), is_sound(into)) {
        (false, true) => {
            if !Decoder::supported(from) || !is_usable_rate(into.rate) {
                return Err("there is no decoder for this format".to_string());
            }
            Ok(Work::Unpack {
                decoder: Decoder::new(from, &[]).ok(),
                stream: Converter::default(),
            })
        }
        (true, false) => {
            if !is_usable_rate(from.rate) {
                return Err("the input rate is not usable".to_string());
            }
            Ok(Work::Pack(Box::new(Packing {
                encoder: PacketEncoder::new(into, DEFAULT_BIT_RATE as u32)?,
                stream: Converter::default(),
                ready: Vec::new(),
                packets: Packets::new(),
                fed: false,
                finished: false,
            })))
        }
        _ => {
            let alike = from.format == into.format && from.rate == into.rate && from.channels == into.channels;
            alike
                .then(|| Work::Pass {
                    pending: Packets::new(),
                })
                .ok_or_else(|| "one packed format can't be turned into another".to_string())
        }
    }
}

extern "C" fn converter_reset_any(this: Id, _: Sel) {
    let found = {
        let mut guard = compressed_converters();
        let converter = guard.as_mut().and_then(|table| table.get_mut(&this));
        if let Some(converter) = converter {
            restart(this, converter);
            true
        } else {
            false
        }
    };
    if !found {
        converters::reset_pcm(this);
    }
}

/// Forgets all sound in flight.
fn restart(this: Id, converter: &mut CompressedConverter) {
    match &mut converter.work {
        Work::Unpack { decoder, stream } => {
            *decoder = Decoder::new(&converter.from, &converter.cookie).ok();
            *stream = Converter::default();
        }
        Work::Pass { pending } => pending.clear(),
        Work::Pack(packing) => {
            // A finished encoder takes no more sound, so a fresh one is made.
            let bit_rate = property_get(this, "bitRate").unwrap_or(DEFAULT_BIT_RATE as u64);
            if let Ok(encoder) = PacketEncoder::new(&converter.into, bit_rate as u32) {
                packing.encoder = encoder;
            }
            packing.stream = Converter::default();
            packing.ready.clear();
            packing.packets.clear();
            (packing.fed, packing.finished) = (false, false);
        }
    }
}

/// Takes the magic cookie the game read from its file.
pub(super) fn set_cookie(this: Id, cookie: Id) {
    let bytes = data::bytes(cookie);
    let mut guard = compressed_converters();
    if let Some(converter) = guard.as_mut().and_then(|table| table.get_mut(&this)) {
        if let Work::Unpack { decoder, .. } = &mut converter.work {
            *decoder = Decoder::new(&converter.from, &bytes).ok();
        }
        converter.cookie = bytes;
    }
}

/// The cookie that belongs to the packets: the game's own, or the encoder's.
pub(super) fn cookie_of(this: Id) -> Option<Vec<u8>> {
    let guard = compressed_converters();
    let converter = guard.as_ref()?.get(&this)?;
    match &converter.work {
        Work::Pack(packing) => Some(packing.encoder.cookie()),
        _ => (!converter.cookie.is_empty()).then(|| converter.cookie.clone()),
    }
}

/// Takes a new bit rate, which an encoder that has had no sound yet can still follow.
pub(super) fn set_bit_rate(this: Id, bit_rate: u32) {
    let mut guard = compressed_converters();
    if let Some(converter) = guard.as_mut().and_then(|table| table.get_mut(&this)) {
        if let Work::Pack(packing) = &mut converter.work {
            if !packing.fed {
                if let Ok(encoder) = PacketEncoder::new(&converter.into, bit_rate) {
                    packing.encoder = encoder;
                }
            }
        }
    }
}

/// The largest packet this conversion may write.
pub(super) fn largest_packet(this: Id) -> usize {
    let guard = compressed_converters();
    let converter = guard.as_ref().and_then(|table| table.get(&this));
    if let Some(Work::Pack(packing)) = converter.map(|converter| &converter.work) {
        return packing.encoder.largest_packet();
    }
    let format = format_of(property_get(this, "to").unwrap_or(0) as Id);
    match format.map(|format| format.bytes_per_packet as usize) {
        Some(0) | None => DEFAULT_MAX_PACKET_SIZE,
        Some(bytes) => bytes,
    }
}

extern "C" fn converter_convert_any(
    this: Id,
    _: Sel,
    output_buffer: Id,
    error_out: *mut Id,
    input_block: usize,
) -> isize {
    // Out of the table while it works: the game's block may use other converters.
    let taken = compressed_converters().as_mut().and_then(|table| table.remove(&this));
    let Some(mut converter) = taken else {
        return converters::convert_pcm_with_block(this, output_buffer, error_out, input_block);
    };
    let status = convert(this, &mut converter, output_buffer, error_out, input_block);
    // The game's block may have let go of the converter meanwhile.
    if counted::is_tracked(this) {
        compressed_converters()
            .get_or_insert_with(HashMap::new)
            .insert(this, converter);
    }
    status
}

fn refuse_conversion(error_out: *mut Id, code: i32, why: &str) -> isize {
    report_system(error_out, code, why);
    FAILED
}

fn ask(input_block: usize, packets: u32) -> Input {
    type Block = extern "C" fn(usize, u32, *mut isize) -> Id;
    let code: Block = unsafe { std::mem::transmute((*(input_block as *const BlockHeader)).invoke) };
    let mut status = INPUT_NO_DATA_NOW;
    let buffer = code(input_block, packets, &mut status);
    match status {
        INPUT_END_OF_STREAM => Input::Ended,
        INPUT_HAVE_DATA if buffer != 0 => Input::Buffer(buffer),
        _ => Input::Dry,
    }
}

fn convert(
    this: Id,
    converter: &mut CompressedConverter,
    output_buffer: Id,
    error_out: *mut Id,
    input_block: usize,
) -> isize {
    if output_buffer == 0 || input_block == 0 {
        return refuse_conversion(
            error_out,
            ERROR_PARAMETER,
            "compressed conversion missing buffer or block",
        );
    }
    let downmix = property_get(this, "downmix").unwrap_or(0) != 0 && converter.into.channels == 1;
    let CompressedConverter { from, into, work, .. } = converter;
    match work {
        Work::Unpack { decoder, stream } => {
            let (Some(output), Some(decoder)) = (samples_of(output_buffer), decoder.as_mut()) else {
                return refuse_conversion(error_out, ERROR_PARAMETER, "no sample buffer, or no magic cookie yet");
            };
            unpack(decoder, stream, (from, into), &output, downmix, error_out, input_block)
        }
        Work::Pass { pending } => pass(pending, from, output_buffer, error_out, input_block),
        Work::Pack(packing) => pack(packing, (from, into), output_buffer, downmix, error_out, input_block),
    }
}

fn unpack(
    decoder: &mut Decoder,
    stream: &mut Converter,
    (from, into): (&Asbd, &Asbd),
    output: &Samples,
    downmix: bool,
    error_out: *mut Id,
    input_block: usize,
) -> isize {
    let channels = from.channels.max(1) as usize;
    let middle = converters::middle_channels(channels, into.channels as usize);
    let frames_per_packet = from.frames_per_packet.max(1);
    let step = Cell::new(decoder.rate / into.rate);
    let mut silent_inputs = 0;
    let mut failure = None;
    let status = converters::convert_stream(stream, output, &step, middle, &mut |missing| {
        let wanted = (missing as u32).div_ceil(frames_per_packet).max(1);
        let buffer = match ask(input_block, wanted) {
            Input::Buffer(buffer) => buffer,
            Input::Ended => return Err(END_OF_STREAM),
            Input::Dry => return Err(INPUT_RAN_DRY),
        };
        let Some(storage) = compressed_of(buffer) else {
            failure = Some("the input block did not give a compressed buffer");
            return Err(FAILED);
        };
        let Some(packets) = storage.packets() else {
            failure = Some("a packet description points outside its buffer");
            return Err(FAILED);
        };
        if packets.is_empty() {
            return Err(INPUT_RAN_DRY);
        }
        let mut samples = Vec::new();
        for packet in &packets {
            let frames = match packet.variable_frames {
                0 => frames_per_packet,
                frames => frames,
            };
            if !decoder.decode(storage.packet_bytes(packet), frames, &mut samples) {
                failure = Some("a packet could not be decoded");
                return Err(FAILED);
            }
        }
        step.set(decoder.rate / into.rate);
        if samples.is_empty() {
            silent_inputs += 1;
            if silent_inputs > MOST_SILENT_INPUTS {
                return Err(INPUT_RAN_DRY);
            }
        }
        Ok(converters::with_channels(samples, channels, middle, downmix))
    });
    match failure {
        Some(why) => refuse_conversion(error_out, ERROR_BAD_PACKETS, why),
        None => status,
    }
}

/// Passes packets of one format on, keeping what does not fit for the next call.
fn pass(pending: &mut Packets, from: &Asbd, output_buffer: Id, error_out: *mut Id, input_block: usize) -> isize {
    let Some(output) = compressed_of(output_buffer) else {
        return refuse_conversion(error_out, ERROR_PARAMETER, "packets need a compressed buffer");
    };
    output.clear();
    loop {
        while let Some((bytes, frames)) = pending.front() {
            if !output.push_packet(bytes, *frames) {
                if output.packet_count() == 0 {
                    return refuse_conversion(error_out, ERROR_PARAMETER, "a packet is larger than the buffer");
                }
                return HAVE_DATA;
            }
            pending.pop_front();
        }
        if output.packet_count() >= output.packet_capacity {
            return HAVE_DATA;
        }
        let why = match ask(input_block, output.packet_capacity - output.packet_count()) {
            Input::Ended => END_OF_STREAM,
            Input::Dry => INPUT_RAN_DRY,
            Input::Buffer(buffer) => {
                let storage = compressed_of(buffer).filter(|storage| storage.format.format == from.format);
                let Some((storage, packets)) =
                    storage.and_then(|storage| storage.packets().map(|packets| (storage, packets)))
                else {
                    return refuse_conversion(error_out, ERROR_BAD_PACKETS, "the input packets are not usable");
                };
                if packets.is_empty() {
                    INPUT_RAN_DRY
                } else {
                    pending.extend(
                        packets
                            .iter()
                            .map(|packet| (storage.packet_bytes(packet).to_vec(), packet.variable_frames)),
                    );
                    continue;
                }
            }
        };
        return match (output.packet_count(), why) {
            (0, why) => why,
            (_, END_OF_STREAM) => HAVE_DATA,
            (_, why) => why,
        };
    }
}

fn pack(
    packing: &mut Packing,
    (from, into): (&Asbd, &Asbd),
    output_buffer: Id,
    downmix: bool,
    error_out: *mut Id,
    input_block: usize,
) -> isize {
    let Some(output) = compressed_of(output_buffer) else {
        return refuse_conversion(error_out, ERROR_PARAMETER, "packets need a compressed buffer");
    };
    output.clear();
    let channels = into.channels.max(1) as usize;
    let block = packing.encoder.frames_per_packet() * channels;
    let mut reason = HAVE_DATA;
    loop {
        while let Some((bytes, frames)) = packing.packets.front() {
            if !output.push_packet(bytes, *frames) {
                if output.packet_count() == 0 {
                    return refuse_conversion(error_out, ERROR_PARAMETER, "a packet is larger than the buffer");
                }
                return HAVE_DATA;
            }
            packing.packets.pop_front();
        }
        if output.packet_count() >= output.packet_capacity {
            return HAVE_DATA;
        }
        if packing.finished {
            break;
        }
        while packing.ready.len() < block && !packing.stream.ended && reason == HAVE_DATA {
            let missing = (block - packing.ready.len()) / channels;
            reason = gather(packing, (from, into), missing, downmix, input_block);
        }
        let fed = if packing.ready.len() >= block {
            let full: Vec<f32> = packing.ready.drain(..block).collect();
            packing.fed = true;
            packing.encoder.feed(&full, &mut packing.packets)
        } else if packing.stream.ended {
            let rest: Vec<f32> = packing.ready.drain(..).collect();
            packing.finished = true;
            packing
                .encoder
                .feed(&rest, &mut packing.packets)
                .and_then(|()| packing.encoder.finish(&mut packing.packets))
        } else {
            break;
        };
        if let Err(why) = fed {
            return refuse_conversion(error_out, ERROR_PARAMETER, &why);
        }
    }
    match (output.packet_count(), packing.finished) {
        (0, true) => END_OF_STREAM,
        (0, false) => INPUT_RAN_DRY,
        (_, true) => HAVE_DATA,
        (_, false) => reason,
    }
}

/// Brings about `missing` more frames into `ready`; answers why when the input has none.
fn gather(
    packing: &mut Packing,
    (from, into): (&Asbd, &Asbd),
    missing: usize,
    downmix: bool,
    input_block: usize,
) -> isize {
    let in_channels = from.channels.max(1) as usize;
    let channels = into.channels.max(1) as usize;
    let bring = |wanted: usize, to_channels: usize| {
        let buffer = match ask(input_block, wanted as u32) {
            Input::Buffer(buffer) => buffer,
            Input::Ended => return Err(END_OF_STREAM),
            Input::Dry => return Err(INPUT_RAN_DRY),
        };
        let Some(input) = samples_of(buffer).filter(|input| input.length() > 0) else {
            return Err(INPUT_RAN_DRY);
        };
        let mut samples = vec![0.0; input.length() * in_channels];
        input.read(0, in_channels, &mut samples);
        Ok(converters::with_channels(samples, in_channels, to_channels, downmix))
    };
    if from.rate == into.rate {
        return match bring(missing, channels) {
            Ok(samples) => {
                packing.ready.extend(samples);
                HAVE_DATA
            }
            Err(why) => {
                packing.stream.ended = why == END_OF_STREAM;
                why
            }
        };
    }
    let Some(scratch) = Samples::new(standard(into.rate, into.channels), missing) else {
        return FAILED;
    };
    let middle = converters::middle_channels(in_channels, channels);
    let step = Cell::new(from.rate / into.rate);
    let status = converters::convert_stream(&mut packing.stream, &scratch, &step, middle, &mut |wanted| {
        bring(wanted, middle)
    });
    let mut samples = vec![0.0; scratch.length() * channels];
    scratch.read(0, channels, &mut samples);
    packing.ready.extend(samples);
    status
}
