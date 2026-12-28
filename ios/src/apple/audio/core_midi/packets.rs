//! The C functions that fill and read `MIDIPacketList` and `MIDIEventList` in a game's memory.
//!
//! Used by `super::register`. Uses `super::conversion` for the layouts and message widths,
//! `crate::apple::core_data::data` for exclusive bytes, and `crate::loader::symbols::Registry`.
//!
//! Main parts, in order: `UniversalMessage` as Apple's visitor receives it, `register`, adding to
//! both kinds of list, visiting every message, and collecting exclusive bytes.

use super::conversion::{
    exclusive_data, message_words, EVENT_LIST_HEAD, EVENT_PACKET_HEAD, PACKET_HEAD, PACKET_LIST_HEAD, PACKET_STEP,
};
use crate::apple::core_data::data;
use crate::apple::core_data::system_version::newer_rules;
use crate::apple_objects::runtime::Id;
use crate::loader::symbols::Registry;

const SYSTEM_EXCLUSIVE: u8 = 0xF0;
const PARAMETER_ERROR: i32 = -50;
const WORD_BYTES: usize = 4;
const MOST_READ_WORDS: usize = 65_536;
/// Where a packet's length stands, after its time.
const LENGTH_OFFSET: usize = 8;

/// C's `MIDIUniversalMessage`: the kind, the group, and the 20-byte decoded union (28 bytes total).
#[repr(C)]
#[derive(Clone, Copy)]
struct UniversalMessage {
    message_type: u32,
    group: u8,
    reserved: [u8; 3],
    /// The union of the per-kind structures, laid out byte by byte.
    body: [u32; 5],
}

/// Fills a union body at the byte offsets the C structures have.
#[derive(Default)]
struct Body([u8; 20]);

impl Body {
    fn byte(&mut self, place: usize, value: u32) {
        self.0[place] = value as u8;
    }

    fn short(&mut self, place: usize, value: u32) {
        self.0[place..place + 2].copy_from_slice(&(value as u16).to_le_bytes());
    }

    fn word(&mut self, place: usize, value: u32) {
        self.0[place..place + WORD_BYTES].copy_from_slice(&value.to_le_bytes());
    }

    fn words(&self) -> [u32; 5] {
        std::array::from_fn(|index| {
            let place = index * WORD_BYTES;
            u32::from_le_bytes([self.0[place], self.0[place + 1], self.0[place + 2], self.0[place + 3]])
        })
    }
}

/// The message as the C union holds it: a status, then the fields of its kind.
fn decoded(words: &[u32]) -> UniversalMessage {
    let head = words[0];
    let data = words.get(1).copied().unwrap_or(0);
    let message_type = head >> 28;
    let status = (head >> 20) & 0x0F;
    let channel = (head >> 16) & 0x0F;
    let (first, second) = ((head >> 8) & 0xFF, head & 0xFF);
    let mut body = Body::default();
    match message_type {
        // Utility: status, then a 16-bit time or clock value.
        0x0 => {
            body.word(0, status);
            body.short(4, head & 0xFFFF);
        }
        // System: real-time (>= 0xF8) is reported by Apple as invalid (255) with the raw UMP word.
        0x1 => {
            let status = (head >> 16) & 0xFF;
            if status >= 0xF8 {
                body.word(0, head);
                return UniversalMessage {
                    message_type: 0xFF,
                    group: ((head >> 24) & 0x0F) as u8,
                    reserved: [0; 3],
                    body: body.words(),
                };
            }
            body.word(0, status);
            match status {
                0xF2 => body.short(4, (second & 0x7F) << 7 | (first & 0x7F)),
                _ => body.byte(4, first),
            }
        }
        // MIDI 1.0 channel voice: status, channel, then two bytes or a 14-bit bend.
        0x2 => {
            body.word(0, status);
            body.byte(4, channel);
            if status == 0xE {
                body.short(8, (second & 0x7F) << 7 | (first & 0x7F));
            } else {
                body.byte(8, first);
                body.byte(9, second);
            }
        }
        // 7-bit exclusive: status, byte count, then up to six bytes.
        0x3 => {
            body.word(0, status);
            body.byte(4, channel);
            for (place, byte) in exclusive_data(words).into_iter().enumerate() {
                body.byte(5 + place, u32::from(byte));
            }
        }
        // MIDI 2.0 channel voice: status, channel, then the fields of the status.
        0x4 => {
            body.word(0, status);
            body.byte(4, channel);
            match status {
                0x8 | 0x9 => {
                    body.byte(8, first);
                    body.byte(9, second);
                    body.short(10, data >> 16);
                    body.short(12, data & 0xFFFF);
                }
                // Program change: options, program, then the bank as one 14-bit number.
                0xC => {
                    body.byte(8, second);
                    body.byte(9, data >> 24);
                    body.short(12, ((data >> 8) & 0x7F) << 7 | (data & 0x7F));
                }
                0xD | 0xE => body.word(8, data),
                // Controllers that have a bank and an index before their value.
                0x0..=0x5 => {
                    body.byte(8, first);
                    body.byte(9, second);
                    body.word(12, data);
                }
                _ => {
                    body.byte(8, first);
                    body.byte(9, second);
                    body.word(12, data);
                }
            }
        }
        // Longer data messages: their words as they are.
        _ => {
            for (place, &word) in words.iter().take(4).enumerate() {
                body.word(place * WORD_BYTES, word);
            }
        }
    }
    UniversalMessage {
        message_type,
        group: ((head >> 24) & 0x0F) as u8,
        reserved: [0; 3],
        body: body.words(),
    }
}

/// Registers CoreMIDI packet-list and event-list C functions.
pub(super) fn register(registry: &mut Registry) {
    registry.function("MIDIPacketListInit", start_packets as usize);
    registry.function("MIDIPacketListAdd", add_packet as usize);
    registry.function("MIDIEventListInit", start_event_list as usize);
    registry.function("MIDIEventListAdd", add_event_packet as usize);
    registry.function("MIDIEventListForEachEvent", event_list_for_each as usize);
    registry.function("MIDIEventPacketSysexBytesForGroup", event_packet_sysex_bytes as usize);
}

unsafe extern "C" fn start_packets(list: *mut u8) -> *mut u8 {
    if list.is_null() {
        return std::ptr::null_mut();
    }
    list.cast::<u32>().write_unaligned(0);
    list.add(PACKET_LIST_HEAD)
}

/// Adds bytes to the list, in the current packet when they share its time.
///
/// Nothing is read or written outside `list_size`; a list without room answers null.
unsafe extern "C" fn add_packet(
    list: *mut u8,
    list_size: usize,
    current: *mut u8,
    time: u64,
    count: usize,
    bytes: *const u8,
) -> *mut u8 {
    let full = std::ptr::null_mut();
    // Apple narrows `ByteCount` to `UInt16`, so 65536 stores length 0 without touching `bytes`.
    let count = usize::from(count as u16);
    if list.is_null() || current.is_null() || (bytes.is_null() && count > 0) {
        return full;
    }
    let Some(list_end) = (list as usize).checked_add(list_size) else {
        return full;
    };
    let inside = |start: usize, length: usize| start.checked_add(length).is_some_and(|end| end <= list_end);
    let place = current as usize;
    if list_size < PACKET_LIST_HEAD || place < list as usize + PACKET_LIST_HEAD || !inside(place, PACKET_HEAD) {
        return full;
    }
    // iOS 26 and later add nothing for no bytes: the list and the packet stay as they were.
    if count == 0 && newer_rules() {
        return current;
    }
    let packets = list.cast::<u32>().read_unaligned();
    // The first packet holds nothing yet: what lies there is not a length.
    let length = match packets {
        0 => 0,
        _ => usize::from(current.add(LENGTH_OFFSET).cast::<u16>().read_unaligned()),
    };
    if !inside(place + PACKET_HEAD, length) {
        return full;
    }
    let exclusive = |data: *const u8, size: usize| size > 0 && *data == SYSTEM_EXCLUSIVE;
    let shares = packets > 0
        && current.cast::<u64>().read_unaligned() == time
        && !exclusive(bytes, count)
        && !exclusive(current.add(PACKET_HEAD), length)
        && length + count <= usize::from(u16::MAX);
    let (packet, start) = if shares {
        (place, length)
    } else if packets == 0 {
        (place, 0)
    } else {
        ((place + PACKET_HEAD + length).next_multiple_of(PACKET_STEP), 0)
    };
    if !inside(packet, PACKET_HEAD + start + count) {
        return full;
    }
    let packet = packet as *mut u8;
    if !shares {
        packet.cast::<u64>().write_unaligned(time);
        list.cast::<u32>().write_unaligned(packets + 1);
    }
    if count > 0 {
        std::ptr::copy(bytes, packet.add(PACKET_HEAD + start), count);
    }
    packet
        .add(LENGTH_OFFSET)
        .cast::<u16>()
        .write_unaligned((start + count) as u16);
    packet
}

unsafe extern "C" fn start_event_list(list: *mut u8, protocol: i32) -> *mut u8 {
    if list.is_null() {
        return std::ptr::null_mut();
    }
    list.cast::<i32>().write_unaligned(protocol);
    list.add(WORD_BYTES).cast::<u32>().write_unaligned(0);
    list.add(EVENT_LIST_HEAD)
}

unsafe extern "C" fn add_event_packet(
    list: *mut u8,
    list_size: usize,
    current: *mut u8,
    time: u64,
    word_count: usize,
    words: *const u32,
) -> *mut u8 {
    let full = std::ptr::null_mut();
    if list.is_null() || current.is_null() || (words.is_null() && word_count > 0) {
        return full;
    }
    let Some(list_end) = (list as usize).checked_add(list_size) else {
        return full;
    };
    let inside = |start: usize, length: usize| start.checked_add(length).is_some_and(|end| end <= list_end);
    let place = current as usize;
    if list_size < EVENT_LIST_HEAD || place < list as usize + EVENT_LIST_HEAD || !inside(place, EVENT_PACKET_HEAD) {
        return full;
    }
    let packets = list.add(WORD_BYTES).cast::<u32>().read_unaligned();
    let held = match packets {
        0 => 0,
        _ => current.add(LENGTH_OFFSET).cast::<u32>().read_unaligned() as usize,
    };
    let Some(held_bytes) = held.checked_mul(WORD_BYTES) else {
        return full;
    };
    if !inside(place + EVENT_PACKET_HEAD, held_bytes) {
        return full;
    }
    let shares = packets > 0 && current.cast::<u64>().read_unaligned() == time;
    let (packet, start) = if shares {
        (place, held)
    } else if packets == 0 {
        (place, 0)
    } else {
        (place + EVENT_PACKET_HEAD + held_bytes, 0)
    };
    let Some(total_words) = start.checked_add(word_count) else {
        return full;
    };
    let Some(total_bytes) = total_words.checked_mul(WORD_BYTES) else {
        return full;
    };
    if !inside(packet, EVENT_PACKET_HEAD + total_bytes) {
        return full;
    }
    let packet = packet as *mut u8;
    if !shares {
        packet.cast::<u64>().write_unaligned(time);
        list.add(WORD_BYTES).cast::<u32>().write_unaligned(packets + 1);
    }
    if word_count > 0 {
        let target = packet.add(EVENT_PACKET_HEAD + start * WORD_BYTES);
        std::ptr::copy(words.cast::<u8>(), target, word_count * WORD_BYTES);
    }
    packet
        .add(LENGTH_OFFSET)
        .cast::<u32>()
        .write_unaligned(total_words as u32);
    packet
}

/// The words of one `MIDIEventPacket`.
unsafe fn packet_words(packet: *const u8) -> Vec<u32> {
    let held = packet.add(LENGTH_OFFSET).cast::<u32>().read_unaligned() as usize;
    (0..held.min(MOST_READ_WORDS))
        .map(|index| {
            packet
                .add(EVENT_PACKET_HEAD + index * WORD_BYTES)
                .cast::<u32>()
                .read_unaligned()
        })
        .collect()
}

unsafe extern "C" fn event_list_for_each(
    event_list: *const u8,
    visitor: Option<extern "C" fn(usize, u64, UniversalMessage)>,
    context: usize,
) {
    let Some(visitor) = visitor else { return };
    if event_list.is_null() {
        return;
    }
    let count = event_list.add(WORD_BYTES).cast::<u32>().read_unaligned();
    let mut packet = event_list.add(EVENT_LIST_HEAD);
    for _ in 0..count {
        let time = packet.cast::<u64>().read_unaligned();
        let words = packet_words(packet);
        let mut index = 0;
        while index < words.len() {
            let span = message_words(words[index]);
            if index + span > words.len() {
                break;
            }
            visitor(context, time, decoded(&words[index..index + span]));
            index += span;
        }
        packet = packet.add(EVENT_PACKET_HEAD + words.len() * WORD_BYTES);
    }
}

/// Gives the 7-bit exclusive bytes of one group as a new `CFData` the caller releases.
unsafe extern "C" fn event_packet_sysex_bytes(packet: *const u8, group: u8, out_data: *mut Id) -> i32 {
    if packet.is_null() || out_data.is_null() {
        return PARAMETER_ERROR;
    }
    out_data.write(0);
    let words = packet_words(packet);
    if words.is_empty() || words[0] >> 28 != 0x3 {
        return PARAMETER_ERROR;
    }
    let mut bytes = Vec::new();
    let mut index = 0;
    while index < words.len() {
        let head = words[index];
        let span = message_words(head);
        if index + span > words.len() {
            break;
        }
        if head >> 28 == 0x3 && (head >> 24) & 0x0F == u32::from(group) {
            bytes.extend(exclusive_data(&words[index..index + span]));
        }
        index += span;
    }
    out_data.write(data::make(&bytes));
    0
}
