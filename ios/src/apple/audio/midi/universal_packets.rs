//! MIDI 1.0 byte packets to and from the words of MIDI universal packets, for both protocols.
//!
//! Used by `super::delivery` when a sender's list kind or protocol differs from what a receiver asked for.
//! The word layouts and value scaling follow the MIDI Association's universal packet specification.
//!
//! Main parts, in order: value scaling, bytes to words (`packet_list_to_event_list`), words to bytes
//! (`event_list_to_packet_list`).

use super::packet_lists::{add_event_packet, add_packet, start_event_list, start_packets};
use super::{
    BYTES_OFFSET, EVENT_LIST_COUNT_OFFSET, EVENT_WORDS_OFFSET, EVENT_WORD_BYTES, EVENT_WORD_COUNT_OFFSET,
    FIRST_EVENT_PACKET, FIRST_PACKET, LENGTH_OFFSET, PACKET_STEP, SYSTEM_EXCLUSIVE,
};

const PROTOCOL_MIDI_2_0: i32 = 2;
const END_OF_EXCLUSIVE: u8 = 0xF7;
/// Universal packet message types: system, MIDI 1.0 voice, 7-bit data (SysEx), MIDI 2.0 voice.
const TYPE_SYSTEM: u32 = 1;
const TYPE_VOICE: u32 = 2;
const TYPE_EXCLUSIVE: u32 = 3;
const TYPE_WIDE_VOICE: u32 = 4;
/// How many words a message of each of the sixteen types takes.
const TYPE_WORDS: [usize; 16] = [1, 1, 1, 2, 2, 4, 1, 1, 2, 2, 2, 3, 3, 4, 4, 4];
/// SysEx bytes carried by one two-word data message.
const EXCLUSIVE_STEP: usize = 6;
/// Where a data message of SysEx stands: alone, first, middle or last.
const EXCLUSIVE_WHOLE: u32 = 0;
const EXCLUSIVE_FIRST: u32 = 1;
const EXCLUSIVE_MIDDLE: u32 = 2;
const EXCLUSIVE_LAST: u32 = 3;
/// The most list bytes one input byte or word can turn into, with a packet header of its own.
const LIST_BYTES_PER_UNIT: usize = 24;

/// Widens a value the way the specification does: smallest, middle and largest stay so.
fn scale_up(value: u32, from_bits: u32, to_bits: u32) -> u32 {
    let shift = to_bits - from_bits;
    let mut scaled = value << shift;
    if value <= 1 << (from_bits - 1) {
        return scaled;
    }
    let repeat_bits = from_bits - 1;
    let mut repeat = value & ((1 << repeat_bits) - 1);
    if shift > repeat_bits {
        repeat <<= shift - repeat_bits;
    } else {
        repeat >>= repeat_bits - shift;
    }
    while repeat != 0 {
        scaled |= repeat;
        repeat >>= repeat_bits;
    }
    scaled
}

/// The one or two words of a channel message for `protocol`.
fn voice_words(status: u8, first: u8, second: u8, protocol: i32) -> Vec<u32> {
    let (status_bits, first_bits) = (u32::from(status), u32::from(first & 0x7F));
    let second_bits = u32::from(second & 0x7F);
    if protocol != PROTOCOL_MIDI_2_0 {
        return vec![(TYPE_VOICE << 28) | (status_bits << 16) | (first_bits << 8) | second_bits];
    }
    let head = (TYPE_WIDE_VOICE << 28) | (status_bits << 16);
    match status & 0xF0 {
        // A note on with no velocity is a note off in the newer protocol.
        0x90 if second_bits == 0 => vec![(head - (0x10 << 16)) | (first_bits << 8), 0],
        0x80 | 0x90 => vec![head | (first_bits << 8), scale_up(second_bits, 7, 16) << 16],
        0xA0 | 0xB0 => vec![head | (first_bits << 8), scale_up(second_bits, 7, 32)],
        0xC0 => vec![head, first_bits << 24],
        0xD0 => vec![head, scale_up(first_bits, 7, 32)],
        _ => vec![head, scale_up(first_bits | (second_bits << 7), 14, 32)],
    }
}

/// How many data bytes follow a status byte that is not SysEx.
fn data_length(status: u8) -> usize {
    match status {
        0xC0..=0xDF | 0xF1 | 0xF3 => 1,
        0x80..=0xBF | 0xE0..=0xEF | 0xF2 => 2,
        _ => 0,
    }
}

/// The two-word data messages of one run of SysEx bytes; `begins` and `ends` say whether F0 and F7 were there.
fn exclusive_messages(payload: &[u8], begins: bool, ends: bool) -> Vec<[u32; 2]> {
    let count = payload.len().div_ceil(EXCLUSIVE_STEP).max(1);
    (0..count)
        .map(|index| {
            let start = index * EXCLUSIVE_STEP;
            let chunk = &payload[start.min(payload.len())..(start + EXCLUSIVE_STEP).min(payload.len())];
            let place = match (begins && index == 0, ends && index + 1 == count) {
                (true, true) => EXCLUSIVE_WHOLE,
                (true, false) => EXCLUSIVE_FIRST,
                (false, false) => EXCLUSIVE_MIDDLE,
                (false, true) => EXCLUSIVE_LAST,
            };
            let mut bytes = [0u8; EXCLUSIVE_STEP];
            bytes[..chunk.len()].copy_from_slice(chunk);
            let head = (TYPE_EXCLUSIVE << 28) | (place << 20) | ((chunk.len() as u32) << 16);
            [
                head | (u32::from(bytes[0]) << 8) | u32::from(bytes[1]),
                u32::from_be_bytes([bytes[2], bytes[3], bytes[4], bytes[5]]),
            ]
        })
        .collect()
}

/// Every message of one packet's bytes, as universal packet words.
fn messages_of(data: &[u8], protocol: i32) -> Vec<Vec<u32>> {
    let mut messages = Vec::new();
    let mut cursor = 0;
    while cursor < data.len() {
        let status = data[cursor];
        // A data byte where a status is due continues SysEx from an earlier packet.
        if status == SYSTEM_EXCLUSIVE || status == END_OF_EXCLUSIVE || status < 0x80 {
            let begins = status == SYSTEM_EXCLUSIVE;
            cursor += usize::from(begins);
            let length = data[cursor..].iter().take_while(|&&byte| byte < 0x80).count();
            let payload = &data[cursor..cursor + length];
            cursor += length;
            let ends = data.get(cursor) == Some(&END_OF_EXCLUSIVE);
            cursor += usize::from(ends);
            messages.extend(
                exclusive_messages(payload, begins, ends)
                    .into_iter()
                    .map(|words| words.to_vec()),
            );
            continue;
        }
        let length = data_length(status);
        if cursor + length >= data.len() {
            break;
        }
        let first = if length > 0 { data[cursor + 1] } else { 0 };
        let second = if length > 1 { data[cursor + 2] } else { 0 };
        if status < SYSTEM_EXCLUSIVE {
            messages.push(voice_words(status, first, second, protocol));
        } else {
            let word = (u32::from(status) << 16) | (u32::from(first) << 8) | u32::from(second);
            messages.push(vec![(TYPE_SYSTEM << 28) | word]);
        }
        cursor += 1 + length;
    }
    messages
}

/// A new event list (4-byte aligned) holding the messages of a packet list.
pub(super) unsafe fn packet_list_to_event_list(packet_list: *const u8, protocol: i32) -> Vec<u32> {
    let count = packet_list.cast::<u32>().read_unaligned();
    let mut packets = Vec::new();
    let mut total = 0;
    let mut packet = packet_list.add(FIRST_PACKET);
    for _ in 0..count {
        let time = packet.cast::<u64>().read_unaligned();
        let length = usize::from(packet.add(LENGTH_OFFSET).cast::<u16>().read_unaligned());
        let data = std::slice::from_raw_parts(packet.add(BYTES_OFFSET), length);
        packets.push((time, data));
        total += length + 1;
        let end = packet as usize + BYTES_OFFSET + length;
        packet = end.next_multiple_of(PACKET_STEP) as *const u8;
    }
    let size = FIRST_EVENT_PACKET + total * LIST_BYTES_PER_UNIT;
    let mut buffer = vec![0u32; size.div_ceil(4)];
    let list = buffer.as_mut_ptr().cast::<u8>();
    let mut current = start_event_list(list, protocol);
    for (time, data) in packets {
        for words in messages_of(data, protocol) {
            let next = add_event_packet(list, size, current, time, words.len(), words.as_ptr());
            if !next.is_null() {
                current = next;
            }
        }
    }
    buffer
}

/// The MIDI 1.0 bytes of one message; empty when it has no such form.
fn bytes_of(message: &[u32]) -> Vec<u8> {
    let word = message[0];
    let status = (word >> 16) as u8;
    let (first, second) = ((word >> 8) as u8, word as u8);
    match word >> 28 {
        TYPE_SYSTEM | TYPE_VOICE => [status, first, second][..1 + data_length(status)].to_vec(),
        TYPE_EXCLUSIVE => {
            let place = (word >> 20) & 0xF;
            let length = (((word >> 16) & 0xF) as usize).min(EXCLUSIVE_STEP);
            let tail = message[1].to_be_bytes();
            let data = [first, second, tail[0], tail[1], tail[2], tail[3]];
            let mut bytes = Vec::with_capacity(EXCLUSIVE_STEP + 2);
            if place == EXCLUSIVE_WHOLE || place == EXCLUSIVE_FIRST {
                bytes.push(SYSTEM_EXCLUSIVE);
            }
            bytes.extend_from_slice(&data[..length]);
            if place == EXCLUSIVE_WHOLE || place == EXCLUSIVE_LAST {
                bytes.push(END_OF_EXCLUSIVE);
            }
            bytes
        }
        TYPE_WIDE_VOICE => narrow_bytes(status, first, message[1]),
        _ => Vec::new(),
    }
}

/// The MIDI 1.0 bytes of a MIDI 2.0 channel message.
fn narrow_bytes(status: u8, index: u8, value: u32) -> Vec<u8> {
    let seven = (value >> 25) as u8;
    match status & 0xF0 {
        0x80 => vec![status, index, seven],
        // A quiet note on must not turn into a note off.
        0x90 => vec![status, index, seven.max(1)],
        0xA0 | 0xB0 => vec![status, index, seven],
        0xC0 => vec![status, (value >> 24) as u8 & 0x7F],
        0xD0 => vec![status, seven],
        0xE0 => {
            let bend = value >> 18;
            vec![status, (bend & 0x7F) as u8, (bend >> 7) as u8]
        }
        _ => Vec::new(),
    }
}

/// Adds the SysEx bytes gathered so far as a packet of their own.
unsafe fn flush_exclusive(list: *mut u8, size: usize, current: &mut *mut u8, time: u64, gathered: &mut Vec<u8>) {
    if gathered.is_empty() {
        return;
    }
    let next = add_packet(list, size, *current, time, gathered.len(), gathered.as_ptr());
    if !next.is_null() {
        *current = next;
    }
    gathered.clear();
}

/// A new packet list (4-byte aligned) holding the MIDI 1.0 bytes of an event list.
pub(super) unsafe fn event_list_to_packet_list(event_list: *const u8) -> Vec<u32> {
    let count = event_list.add(EVENT_LIST_COUNT_OFFSET).cast::<u32>().read_unaligned();
    let mut packets = Vec::new();
    let mut total = 0;
    let mut packet = event_list.add(FIRST_EVENT_PACKET);
    for _ in 0..count {
        let time = packet.cast::<u64>().read_unaligned();
        let length = packet.add(EVENT_WORD_COUNT_OFFSET).cast::<u32>().read_unaligned() as usize;
        let words: Vec<u32> = (0..length)
            .map(|index| {
                packet
                    .add(EVENT_WORDS_OFFSET + index * EVENT_WORD_BYTES)
                    .cast::<u32>()
                    .read_unaligned()
            })
            .collect();
        packets.push((time, words));
        total += length + 1;
        let end = packet as usize + EVENT_WORDS_OFFSET + length * EVENT_WORD_BYTES;
        packet = end.next_multiple_of(PACKET_STEP) as *const u8;
    }
    let size = FIRST_PACKET + total * LIST_BYTES_PER_UNIT;
    let mut buffer = vec![0u32; size.div_ceil(4)];
    let list = buffer.as_mut_ptr().cast::<u8>();
    let mut current = start_packets(list);
    for (time, words) in packets {
        let mut exclusive = Vec::new();
        let mut cursor = 0;
        while cursor < words.len() {
            let kind = words[cursor] >> 28;
            let length = TYPE_WORDS[kind as usize];
            let Some(message) = words.get(cursor..cursor + length) else {
                break;
            };
            cursor += length;
            let bytes = bytes_of(message);
            if kind == TYPE_EXCLUSIVE {
                if bytes.first() == Some(&SYSTEM_EXCLUSIVE) {
                    flush_exclusive(list, size, &mut current, time, &mut exclusive);
                }
                exclusive.extend_from_slice(&bytes);
            } else if !bytes.is_empty() {
                flush_exclusive(list, size, &mut current, time, &mut exclusive);
                let next = add_packet(list, size, current, time, bytes.len(), bytes.as_ptr());
                if !next.is_null() {
                    current = next;
                }
            }
        }
        flush_exclusive(list, size, &mut current, time, &mut exclusive);
    }
    buffer
}
