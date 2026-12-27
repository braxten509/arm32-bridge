//! The `AudioCodec*` C functions: one codec unit that unpacks compressed packets or packs sound.
//!
//! Registered by `crate::apple::audio::audio_units`. Uses `super::packet_encoders` for Apple
//! Lossless and AAC, `crate::apple::audio::audio_queue::Decoder` for unpacking, and
//! `crate::apple::audio::audio_file::Asbd`.
//!
//! Main parts, in order: status codes, `Unit` and its table, `register`, setting up, properties,
//! taking input, giving output, then the buffer-list forms.

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex};

use super::packet_encoders::{PacketEncoder, Packets};
use crate::apple::audio::audio_file::{four, Asbd, LPCM};
use crate::apple::audio::audio_queue::{read_pcm, remap, write_pcm, Decoder};
use crate::loader::symbols::Registry;

const PARAMETER_ERROR: i32 = -50;
/// `kAudioCodecUnsupportedFormatError`, `kAudioCodecStateError`, `kAudioCodecBadDataError` and
/// `kAudioCodecUnknownPropertyError`.
const UNSUPPORTED_FORMAT: i32 = four(b"!dat") as i32;
const STATE_ERROR: i32 = four(b"!stt") as i32;
const BAD_DATA: i32 = four(b"bada") as i32;
const UNKNOWN_PROPERTY: i32 = four(b"who?") as i32;
/// `kAudioCodecProduceOutputPacket...`: failure, success, more to come, wants input, finished.
const FAILURE: u32 = 1;
const SUCCESS: u32 = 2;
const SUCCESS_HAS_MORE: u32 = 3;
const NEEDS_MORE_INPUT: u32 = 4;
const AT_END: u32 = 5;
const DEFAULT_BIT_RATE: u32 = 128_000;

/// What a set up codec does.
enum Work {
    Unpack {
        decoder: Decoder,
        input: Asbd,
        /// Compressed packets not decoded yet.
        packets: VecDeque<Vec<u8>>,
        /// Decoded samples not given out yet.
        ready: VecDeque<f32>,
    },
    Pack {
        encoder: PacketEncoder,
        input: Asbd,
        /// Samples not yet a whole packet.
        samples: Vec<f32>,
        packets: Packets,
    },
}

#[derive(Default)]
struct Unit {
    work: Option<Work>,
    output: Asbd,
    /// Set by appending nothing: no more input comes.
    ended: bool,
    properties: HashMap<u32, Vec<u8>>,
}

static UNITS: Mutex<Option<HashMap<usize, Arc<Mutex<Unit>>>>> = Mutex::new(None);

/// The unit of a codec handle, locked on its own so that codecs do not wait for each other.
fn unit(codec: usize) -> Arc<Mutex<Unit>> {
    let mut table = UNITS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    table.get_or_insert_with(HashMap::new).entry(codec).or_default().clone()
}

fn with_unit(codec: usize, action: impl FnOnce(&mut Unit) -> i32) -> i32 {
    if codec == 0 {
        return PARAMETER_ERROR;
    }
    let unit = unit(codec);
    let mut unit = unit.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    action(&mut unit)
}

/// Registers the `AudioCodec*` functions.
pub fn register(registry: &mut Registry) {
    registry.function("AudioCodecInitialize", initialize as usize);
    registry.function("AudioCodecUninitialize", uninitialize as usize);
    registry.function("AudioCodecReset", reset as usize);
    registry.function("AudioCodecGetPropertyInfo", property_info as usize);
    registry.function("AudioCodecGetProperty", get_property as usize);
    registry.function("AudioCodecSetProperty", set_property as usize);
    registry.function("AudioCodecAppendInputData", append_input_data as usize);
    registry.function("AudioCodecProduceOutputPackets", produce_output_packets as usize);
    registry.function("AudioCodecAppendInputBufferList", append_input_buffer_list as usize);
    registry.function("AudioCodecProduceOutputBufferList", produce_output_buffer_list as usize);
}

/// The work for a pair of formats, or `None` when this codec cannot do it.
fn work_for(input: Asbd, output: Asbd, cookie: &[u8]) -> Option<Work> {
    let plain = |format: &Asbd| format.format == LPCM && Decoder::supported(format);
    if plain(&output) && input.format != LPCM && Decoder::supported(&input) {
        let decoder = Decoder::new(&input, cookie).ok()?;
        return Some(Work::Unpack {
            decoder,
            input,
            packets: VecDeque::new(),
            ready: VecDeque::new(),
        });
    }
    if plain(&input) && output.format != LPCM {
        let encoder = PacketEncoder::new(&output, DEFAULT_BIT_RATE).ok()?;
        return Some(Work::Pack {
            encoder,
            input,
            samples: Vec::new(),
            packets: Packets::new(),
        });
    }
    None
}

unsafe extern "C" fn initialize(
    codec: usize,
    input_format: *const u8,
    output_format: *const u8,
    cookie: *const u8,
    cookie_size: u32,
) -> i32 {
    if input_format.is_null() || output_format.is_null() {
        return PARAMETER_ERROR;
    }
    let (input, output) = (Asbd::read(input_format), Asbd::read(output_format));
    let cookie = match cookie.is_null() {
        true => &[],
        false => std::slice::from_raw_parts(cookie, cookie_size as usize),
    };
    with_unit(codec, |unit| {
        unit.work = work_for(input, output, cookie);
        unit.output = output;
        unit.ended = false;
        unit.work.as_ref().map_or(UNSUPPORTED_FORMAT, |_| 0)
    })
}

extern "C" fn uninitialize(codec: usize) -> i32 {
    with_unit(codec, |unit| {
        unit.work = None;
        0
    })
}

extern "C" fn reset(codec: usize) -> i32 {
    with_unit(codec, |unit| {
        unit.ended = false;
        match &mut unit.work {
            Some(Work::Unpack { packets, ready, .. }) => {
                packets.clear();
                ready.clear();
            }
            Some(Work::Pack { samples, packets, .. }) => {
                samples.clear();
                packets.clear();
            }
            None => {}
        }
        0
    })
}

unsafe extern "C" fn property_info(codec: usize, property: u32, out_size: *mut u32, out_writable: *mut u8) -> i32 {
    with_unit(codec, |unit| {
        let Some(bytes) = unit.properties.get(&property) else {
            return UNKNOWN_PROPERTY;
        };
        if !out_size.is_null() {
            out_size.write(bytes.len() as u32);
        }
        if !out_writable.is_null() {
            out_writable.write(1);
        }
        0
    })
}

unsafe extern "C" fn get_property(codec: usize, property: u32, io_size: *mut u32, out_data: *mut u8) -> i32 {
    if io_size.is_null() || out_data.is_null() {
        return PARAMETER_ERROR;
    }
    with_unit(codec, |unit| {
        let Some(bytes) = unit.properties.get(&property) else {
            return UNKNOWN_PROPERTY;
        };
        let length = (io_size.read() as usize).min(bytes.len());
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), out_data, length);
        io_size.write(length as u32);
        0
    })
}

unsafe extern "C" fn set_property(codec: usize, property: u32, size: u32, data: *const u8) -> i32 {
    if size > 0 && data.is_null() {
        return PARAMETER_ERROR;
    }
    let bytes = match size {
        0 => Vec::new(),
        size => std::slice::from_raw_parts(data, size as usize).to_vec(),
    };
    with_unit(codec, |unit| {
        unit.properties.insert(property, bytes);
        0
    })
}

/// The packets in `bytes`: as the descriptions say, else of the fixed size, else one.
unsafe fn packets_of(bytes: &[u8], input: &Asbd, descriptions: *const u8, count: u32) -> Option<Vec<Vec<u8>>> {
    if !descriptions.is_null() {
        // `AudioStreamPacketDescription`: a 64-bit start, the frames, then the bytes.
        return (0..count as usize)
            .map(|index| {
                let description = descriptions.add(index * 16);
                let start = usize::try_from(description.cast::<i64>().read_unaligned()).ok()?;
                let size = description.add(12).cast::<u32>().read_unaligned() as usize;
                bytes.get(start..start.checked_add(size)?).map(<[u8]>::to_vec)
            })
            .collect();
    }
    match input.bytes_per_packet as usize {
        0 => Some(vec![bytes.to_vec()]),
        size => Some(bytes.chunks_exact(size).map(<[u8]>::to_vec).collect()),
    }
}

/// Takes input; `io_size` and `io_packets` come back as what was used.
unsafe extern "C" fn append_input_data(
    codec: usize,
    data: *const u8,
    io_size: *mut u32,
    io_packets: *mut u32,
    descriptions: *const u8,
) -> i32 {
    if io_size.is_null() {
        return PARAMETER_ERROR;
    }
    let size = io_size.read() as usize;
    if size > 0 && data.is_null() {
        return PARAMETER_ERROR;
    }
    let bytes = match size {
        0 => &[],
        size => std::slice::from_raw_parts(data, size),
    };
    with_unit(codec, |unit| {
        let asked = if io_packets.is_null() { 0 } else { io_packets.read() };
        let ended = unit.ended;
        let (used, count) = match &mut unit.work {
            None => return STATE_ERROR,
            // Appending nothing says that no more comes.
            Some(_) if size == 0 => {
                unit.ended = true;
                (0, 0)
            }
            Some(_) if ended => return STATE_ERROR,
            Some(Work::Unpack { input, packets, .. }) => {
                let Some(taken) = packets_of(bytes, input, descriptions, asked) else {
                    return BAD_DATA;
                };
                let count = taken.len();
                packets.extend(taken);
                (size, count)
            }
            Some(Work::Pack { input, samples, .. }) => {
                let frame = (input.bytes_per_frame as usize).max(1);
                let used = size - size % frame;
                read_pcm(&bytes[..used], input, samples);
                (used, used / frame)
            }
        };
        io_size.write(used as u32);
        if !io_packets.is_null() {
            io_packets.write(count as u32);
        }
        0
    })
}

/// What one call may fill.
struct Room {
    data: *mut u8,
    bytes: usize,
    packets: usize,
    descriptions: *mut u8,
}

/// Fills `room` with decoded frames. Returns the bytes, the frames and the status.
unsafe fn unpacked(work: &mut Work, output: &Asbd, ended: bool, room: &Room) -> (usize, usize, u32) {
    let Work::Unpack {
        decoder,
        input,
        packets,
        ready,
    } = work
    else {
        return (0, 0, FAILURE);
    };
    let channels = input.channels.max(1) as usize;
    let frame_bytes = (output.bytes_per_frame as usize).max(1);
    let wanted = room.packets.min(room.bytes / frame_bytes);
    while ready.len() < wanted * channels {
        let Some(packet) = packets.pop_front() else {
            break;
        };
        let mut samples = Vec::new();
        if !decoder.decode(&packet, input.frames_per_packet.max(1), &mut samples) {
            return (0, 0, FAILURE);
        }
        ready.extend(samples);
    }
    let frames = wanted.min(ready.len() / channels);
    let taken: Vec<f32> = ready.drain(..frames * channels).collect();
    let mut shaped = Vec::new();
    let out_channels = output.channels.max(1) as usize;
    remap(&taken, channels, out_channels, &mut shaped);
    let bytes = frames * frame_bytes;
    write_pcm(&shaped, output, std::slice::from_raw_parts_mut(room.data, bytes));
    let more = !ready.is_empty() || !packets.is_empty();
    let status = match (frames, more, ended) {
        (_, false, true) => AT_END,
        (0, _, _) => NEEDS_MORE_INPUT,
        (_, true, _) => SUCCESS_HAS_MORE,
        _ => SUCCESS,
    };
    (bytes, frames, status)
}

/// Fills `room` with packed packets. Returns the bytes, the packets and the status.
unsafe fn packed(work: &mut Work, ended: bool, room: &Room) -> (usize, usize, u32) {
    let Work::Pack {
        encoder,
        input,
        samples,
        packets,
    } = work
    else {
        return (0, 0, FAILURE);
    };
    let block = encoder.frames_per_packet() * input.channels.max(1) as usize;
    while packets.len() < room.packets && (samples.len() >= block || (ended && !samples.is_empty())) {
        let taken: Vec<f32> = samples.drain(..block.min(samples.len())).collect();
        if encoder.feed(&taken, packets).is_err() {
            return (0, 0, FAILURE);
        }
    }
    if ended && samples.is_empty() && encoder.finish(packets).is_err() {
        return (0, 0, FAILURE);
    }
    let (mut bytes, mut count) = (0, 0);
    while count < room.packets {
        let Some((packet, frames)) = packets.front() else {
            break;
        };
        if bytes + packet.len() > room.bytes {
            break;
        }
        std::ptr::copy_nonoverlapping(packet.as_ptr(), room.data.add(bytes), packet.len());
        if !room.descriptions.is_null() {
            let description = room.descriptions.add(count * 16);
            description.cast::<i64>().write_unaligned(bytes as i64);
            description.add(8).cast::<u32>().write_unaligned(*frames);
            description.add(12).cast::<u32>().write_unaligned(packet.len() as u32);
        }
        bytes += packet.len();
        count += 1;
        packets.pop_front();
    }
    let more = !packets.is_empty() || samples.len() >= block;
    let status = match (count, more) {
        (_, false) if ended => AT_END,
        (0, false) => NEEDS_MORE_INPUT,
        // The next packet does not fit the room given.
        (0, true) => FAILURE,
        (_, true) => SUCCESS_HAS_MORE,
        _ => SUCCESS,
    };
    (bytes, count, status)
}

unsafe extern "C" fn produce_output_packets(
    codec: usize,
    data: *mut u8,
    io_size: *mut u32,
    io_packets: *mut u32,
    descriptions: *mut u8,
    out_status: *mut u32,
) -> i32 {
    if data.is_null() || io_size.is_null() || io_packets.is_null() {
        return PARAMETER_ERROR;
    }
    let room = Room {
        data,
        bytes: io_size.read() as usize,
        packets: io_packets.read() as usize,
        descriptions,
    };
    with_unit(codec, |unit| {
        let (output, ended) = (unit.output, unit.ended);
        let (bytes, count, status) = match &mut unit.work {
            None => return STATE_ERROR,
            Some(work @ Work::Unpack { .. }) => unpacked(work, &output, ended, &room),
            Some(work @ Work::Pack { .. }) => packed(work, ended, &room),
        };
        io_size.write(bytes as u32);
        io_packets.write(count as u32);
        if !out_status.is_null() {
            out_status.write(status);
        }
        if status == FAILURE {
            BAD_DATA
        } else {
            0
        }
    })
}

/// The first buffer of an `AudioBufferList`: its size field and its data.
unsafe fn first_buffer(list: *mut u8) -> Option<(*mut u32, *mut u8)> {
    if list.is_null() || list.cast::<u32>().read_unaligned() == 0 {
        return None;
    }
    let size = list.add(12).cast::<u32>();
    Some((size, list.add(16).cast::<*mut u8>().read_unaligned()))
}

unsafe extern "C" fn append_input_buffer_list(
    codec: usize,
    list: *const u8,
    io_packets: *mut u32,
    descriptions: *const u8,
    out_used: *mut u32,
) -> i32 {
    let Some((size, data)) = first_buffer(list.cast_mut()) else {
        return PARAMETER_ERROR;
    };
    let mut used = size.read_unaligned();
    let status = append_input_data(codec, data, &mut used, io_packets, descriptions);
    if !out_used.is_null() {
        out_used.write(used);
    }
    status
}

unsafe extern "C" fn produce_output_buffer_list(
    codec: usize,
    list: *mut u8,
    io_packets: *mut u32,
    descriptions: *mut u8,
    out_status: *mut u32,
) -> i32 {
    let Some((size, data)) = first_buffer(list) else {
        return PARAMETER_ERROR;
    };
    let mut bytes = size.read_unaligned();
    let status = produce_output_packets(codec, data, &mut bytes, io_packets, descriptions, out_status);
    size.write_unaligned(bytes);
    status
}
