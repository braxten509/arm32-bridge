//! Turns MIDI from one shape into another: byte packets, and MIDI 1.0 or 2.0 universal packets.
//!
//! Used by `super::{state, routing, packets}` so a receiver gets the shape and protocol it asked
//! for, and by `super::send` for sound sequences that play to a virtual destination.
//!
//! Messages are never dropped for being many: lists grow as large as they have to, and each
//! packet takes as much as its C layout allows.
//!
//! Main parts, in order: layout numbers, `Message`, reading both kinds of list, the two protocol
//! translations, and building both kinds of list.

pub(super) const PROTOCOL_ONE: i32 = 1;
pub(super) const PROTOCOL_TWO: i32 = 2;
/// The words one `MIDIEventPacket` holds.
pub(super) const MOST_EVENT_WORDS: usize = 64;
pub(super) const EVENT_LIST_HEAD: usize = 8;
pub(super) const EVENT_PACKET_HEAD: usize = 12;
pub(super) const PACKET_LIST_HEAD: usize = 4;
pub(super) const PACKET_HEAD: usize = 10;
/// Packets of a byte list start on 4-byte places.
pub(super) const PACKET_STEP: usize = 4;
/// The sizes of the C list structures with one full packet, which a receiver may copy whole.
const EVENT_LIST_BYTES: usize = 276;
const PACKET_LIST_BYTES: usize = 272;
const WORD_BYTES: usize = 4;
const SYSTEM_EXCLUSIVE: u8 = 0xF0;
const END_OF_EXCLUSIVE: u8 = 0xF7;
const FIRST_REAL_TIME: u8 = 0xF8;
/// Data bytes one 64-bit exclusive message carries.
const EXCLUSIVE_CHUNK: usize = 6;

const TYPE_SYSTEM: u32 = 0x1;
const TYPE_VOICE_ONE: u32 = 0x2;
const TYPE_EXCLUSIVE: u32 = 0x3;
const TYPE_VOICE_TWO: u32 = 0x4;

const EXCLUSIVE_COMPLETE: u32 = 0;
const EXCLUSIVE_START: u32 = 1;
const EXCLUSIVE_CONTINUE: u32 = 2;
const EXCLUSIVE_END: u32 = 3;

/// One universal message with its time.
#[derive(Clone, Copy)]
pub(super) struct Message {
    pub(super) time: u64,
    words: [u32; 4],
    length: usize,
}

impl Message {
    fn new(time: u64, words: &[u32]) -> Message {
        let mut held = [0; 4];
        let length = words.len().min(held.len());
        held[..length].copy_from_slice(&words[..length]);
        Message {
            time,
            words: held,
            length,
        }
    }

    pub(super) fn words(&self) -> &[u32] {
        &self.words[..self.length]
    }
}

/// How many words the message that begins with `word` takes.
pub(super) fn message_words(word: u32) -> usize {
    match word >> 28 {
        0x3 | 0x4 | 0x8 | 0x9 | 0xA => 2,
        0xB | 0xC => 3,
        0x5 | 0xD | 0xE | 0xF => 4,
        _ => 1,
    }
}

/// Splits a run of words into messages; a message cut off at the end is dropped.
pub(super) fn messages_of(time: u64, words: &[u32], out: &mut Vec<Message>) {
    let mut index = 0;
    while index < words.len() {
        let length = message_words(words[index]);
        if index + length > words.len() {
            return;
        }
        out.push(Message::new(time, &words[index..index + length]));
        index += length;
    }
}

/// The messages of a C `MIDIEventList`.
pub(super) unsafe fn read_event_list(list: *const u8) -> Vec<Message> {
    let mut out = Vec::new();
    if list.is_null() {
        return out;
    }
    let count = list.add(WORD_BYTES).cast::<u32>().read_unaligned();
    let mut packet = list.add(EVENT_LIST_HEAD);
    for _ in 0..count {
        let time = packet.cast::<u64>().read_unaligned();
        let held = packet.add(8).cast::<u32>().read_unaligned() as usize;
        let held = held.min(65_536);
        let words: Vec<u32> = (0..held)
            .map(|index| {
                packet
                    .add(EVENT_PACKET_HEAD + index * WORD_BYTES)
                    .cast::<u32>()
                    .read_unaligned()
            })
            .collect();
        messages_of(time, &words, &mut out);
        packet = packet.add(EVENT_PACKET_HEAD + held * WORD_BYTES);
    }
    out
}

/// The packets of a C `MIDIPacketList`: each with its time and bytes.
pub(super) unsafe fn read_packet_list(list: *const u8) -> Vec<(u64, Vec<u8>)> {
    let mut out = Vec::new();
    if list.is_null() {
        return out;
    }
    let count = list.cast::<u32>().read_unaligned();
    let mut packet = list.add(PACKET_LIST_HEAD);
    for _ in 0..count {
        let time = packet.cast::<u64>().read_unaligned();
        let length = packet.add(8).cast::<u16>().read_unaligned() as usize;
        out.push((
            time,
            std::slice::from_raw_parts(packet.add(PACKET_HEAD), length).to_vec(),
        ));
        packet = (packet as usize + PACKET_HEAD + length).next_multiple_of(PACKET_STEP) as *const u8;
    }
    out
}

/// Stretches a number to more bits so that lowest, middle and highest stay so.
fn stretch(value: u32, from_bits: u32, to_bits: u32) -> u32 {
    let shift = to_bits - from_bits;
    let mut wide = u64::from(value) << shift;
    if value > 1 << (from_bits - 1) {
        let repeat_bits = from_bits - 1;
        let mut repeat = u64::from(value) & ((1 << repeat_bits) - 1);
        repeat = if shift > repeat_bits {
            repeat << (shift - repeat_bits)
        } else {
            repeat >> (repeat_bits - shift)
        };
        while repeat != 0 {
            wide |= repeat;
            repeat >>= repeat_bits;
        }
    }
    wide as u32
}

/// A channel voice message as universal words of `protocol`.
fn voice_words(status: u8, first: u8, second: u8, group: u32, protocol: i32) -> ([u32; 2], usize) {
    let head = group << 24 | u32::from(status) << 16;
    if protocol != PROTOCOL_TWO {
        let word = TYPE_VOICE_ONE << 28 | head | u32::from(first) << 8 | u32::from(second);
        return ([word, 0], 1);
    }
    let kind = status >> 4;
    // A silent note-on means note-off.
    let kind = if kind == 0x9 && second == 0 { 0x8 } else { kind };
    let channel = status & 0x0F;
    let head = TYPE_VOICE_TWO << 28 | group << 24 | u32::from(kind) << 20 | u32::from(channel) << 16;
    let number = u32::from(first) << 8;
    let (word, value) = match kind {
        0x8 | 0x9 => (head | number, stretch(u32::from(second), 7, 16) << 16),
        0xA | 0xB => (head | number, stretch(u32::from(second), 7, 32)),
        0xC => (head, u32::from(first) << 24),
        0xD => (head, stretch(u32::from(first), 7, 32)),
        _ => (head, stretch(u32::from(second) << 7 | u32::from(first), 14, 32)),
    };
    ([word, value], 2)
}

/// The byte messages a MIDI 2.0 channel voice message stands for in MIDI 1.0.
fn voice_two_bytes(words: &[u32]) -> Vec<Vec<u8>> {
    let (head, value) = (words[0], words[1]);
    let kind = ((head >> 20) & 0x0F) as u8;
    let channel = ((head >> 16) & 0x0F) as u8;
    let first = ((head >> 8) & 0x7F) as u8;
    let second = (head & 0x7F) as u8;
    let status = kind << 4 | channel;
    let control = |number: u8, amount: u32| vec![0xB0 | channel, number, (amount & 0x7F) as u8];
    let top = (value >> 25) as u8;
    match kind {
        // A soft note-on must not turn into a note-off.
        0x9 => vec![vec![status, first, ((value >> 25) as u8).max(1)]],
        0x8 | 0xA | 0xB => vec![vec![status, first, top]],
        0xC => {
            let mut out = Vec::new();
            if head & 1 != 0 {
                out.push(control(0, value >> 8));
                out.push(control(32, value));
            }
            out.push(vec![status, (value >> 24) as u8 & 0x7F]);
            out
        }
        0xD => vec![vec![status, top]],
        0xE => {
            let bend = value >> 18;
            vec![vec![status, (bend & 0x7F) as u8, (bend >> 7) as u8]]
        }
        // Registered and assignable controllers become their parameter-number sequences.
        0x2 | 0x3 => {
            let (high, low) = if kind == 0x2 { (101, 100) } else { (99, 98) };
            vec![
                control(high, u32::from(first)),
                control(low, u32::from(second)),
                control(6, value >> 25),
                control(38, value >> 18),
            ]
        }
        _ => Vec::new(),
    }
}

/// The same messages in the other protocol, for a receiver that speaks `protocol`.
pub(super) fn translate(messages: &[Message], protocol: i32) -> Vec<Message> {
    let mut out = Vec::with_capacity(messages.len());
    for message in messages {
        let head = message.words[0];
        let group = (head >> 24) & 0x0F;
        match head >> 28 {
            TYPE_VOICE_ONE if protocol == PROTOCOL_TWO => {
                let status = (head >> 16) as u8;
                let (words, length) = voice_words(status, (head >> 8) as u8 & 0x7F, head as u8 & 0x7F, group, protocol);
                out.push(Message::new(message.time, &words[..length]));
            }
            TYPE_VOICE_TWO if protocol != PROTOCOL_TWO => {
                for bytes in voice_two_bytes(message.words()) {
                    let second = bytes.get(2).copied().unwrap_or(0);
                    let (words, length) = voice_words(bytes[0], bytes[1], second, group, protocol);
                    out.push(Message::new(message.time, &words[..length]));
                }
            }
            _ => out.push(*message),
        }
    }
    out
}

/// Exclusive data as 64-bit messages; `begins` and `ends` say whether it has its F0 and F7.
fn exclusive_messages(time: u64, data: &[u8], begins: bool, ends: bool, out: &mut Vec<Message>) {
    let chunks = data.len().div_ceil(EXCLUSIVE_CHUNK).max(1);
    for index in 0..chunks {
        let start = index * EXCLUSIVE_CHUNK;
        let chunk = &data[start.min(data.len())..(start + EXCLUSIVE_CHUNK).min(data.len())];
        let first = begins && index == 0;
        let last = ends && index + 1 == chunks;
        let status = match (first, last) {
            (true, true) => EXCLUSIVE_COMPLETE,
            (true, false) => EXCLUSIVE_START,
            (false, true) => EXCLUSIVE_END,
            (false, false) => EXCLUSIVE_CONTINUE,
        };
        let mut bytes = [0u8; EXCLUSIVE_CHUNK];
        bytes[..chunk.len()].copy_from_slice(chunk);
        let head = TYPE_EXCLUSIVE << 28
            | status << 20
            | (chunk.len() as u32) << 16
            | u32::from(bytes[0]) << 8
            | u32::from(bytes[1]);
        let tail = u32::from_be_bytes([bytes[2], bytes[3], bytes[4], bytes[5]]);
        out.push(Message::new(time, &[head, tail]));
    }
}

/// The messages in one packet's bytes, as universal words of `protocol`.
///
/// Data bytes at the start continue an exclusive message begun in an earlier packet.
pub(super) fn messages_from_bytes(time: u64, bytes: &[u8], protocol: i32, out: &mut Vec<Message>) {
    let system = |status: u8, first: u8, second: u8| {
        let word = TYPE_SYSTEM << 28 | u32::from(status) << 16 | u32::from(first) << 8 | u32::from(second);
        Message::new(time, &[word])
    };
    let mut index = 0;
    while index < bytes.len() {
        let status = bytes[index];
        if status == SYSTEM_EXCLUSIVE || status < 0x80 || status == END_OF_EXCLUSIVE {
            let begins = status == SYSTEM_EXCLUSIVE;
            index += usize::from(begins);
            let mut data = Vec::new();
            let mut ends = false;
            while index < bytes.len() {
                let byte = bytes[index];
                if byte >= FIRST_REAL_TIME {
                    out.push(system(byte, 0, 0));
                } else if byte == END_OF_EXCLUSIVE {
                    ends = true;
                    index += 1;
                    break;
                } else if byte >= 0x80 {
                    break;
                } else {
                    data.push(byte);
                }
                index += 1;
            }
            if begins || ends || !data.is_empty() {
                exclusive_messages(time, &data, begins, ends, out);
            }
            continue;
        }
        let wanted = match status {
            0xC0..=0xDF | 0xF1 | 0xF3 => 1,
            0x80..=0xEF | 0xF2 => 2,
            _ => 0,
        };
        if index + wanted >= bytes.len() {
            return;
        }
        let first = if wanted > 0 { bytes[index + 1] & 0x7F } else { 0 };
        let second = if wanted > 1 { bytes[index + 2] & 0x7F } else { 0 };
        if status >= 0xF0 {
            out.push(system(status, first, second));
        } else {
            let (words, length) = voice_words(status, first, second, 0, protocol);
            out.push(Message::new(time, &words[..length]));
        }
        index += 1 + wanted;
    }
}

/// The data bytes of one 64-bit exclusive message, without F0 and F7.
pub(super) fn exclusive_data(words: &[u32]) -> Vec<u8> {
    let head = words[0];
    let count = ((head >> 16) & 0x0F) as usize;
    let mut bytes = vec![(head >> 8) as u8, head as u8];
    bytes.extend(words.get(1).copied().unwrap_or(0).to_be_bytes());
    bytes.truncate(count.min(EXCLUSIVE_CHUNK));
    bytes
}

/// Byte packets for a receiver of the old kind: one for each time, exclusive data apart.
pub(super) fn packets_from_messages(messages: &[Message]) -> Vec<(u64, Vec<u8>)> {
    let mut packets: Vec<(u64, Vec<u8>)> = Vec::new();
    let mut last_was_exclusive = false;
    for message in messages {
        let head = message.words[0];
        let mut bytes = Vec::new();
        let mut exclusive = false;
        let mut continues = false;
        match head >> 28 {
            TYPE_SYSTEM => {
                let status = (head >> 16) as u8;
                bytes.push(status);
                match status {
                    0xF1 | 0xF3 => bytes.push((head >> 8) as u8),
                    0xF2 => bytes.extend([(head >> 8) as u8, head as u8]),
                    _ => {}
                }
            }
            TYPE_VOICE_ONE => {
                let status = (head >> 16) as u8;
                bytes.extend([status, (head >> 8) as u8]);
                if !(0xC0..=0xDF).contains(&status) {
                    bytes.push(head as u8);
                }
            }
            TYPE_VOICE_TWO => bytes = voice_two_bytes(message.words()).concat(),
            TYPE_EXCLUSIVE => {
                exclusive = true;
                let status = (head >> 20) & 0x0F;
                continues = matches!(status, EXCLUSIVE_CONTINUE | EXCLUSIVE_END);
                if matches!(status, EXCLUSIVE_COMPLETE | EXCLUSIVE_START) {
                    bytes.push(SYSTEM_EXCLUSIVE);
                }
                bytes.extend(exclusive_data(message.words()));
                if matches!(status, EXCLUSIVE_COMPLETE | EXCLUSIVE_END) {
                    bytes.push(END_OF_EXCLUSIVE);
                }
            }
            _ => {}
        }
        if bytes.is_empty() {
            continue;
        }
        let joins = |(time, held): &(u64, Vec<u8>)| {
            let same_kind = if exclusive {
                last_was_exclusive && continues
            } else {
                !last_was_exclusive
            };
            *time == message.time && same_kind && held.len() + bytes.len() <= usize::from(u16::MAX)
        };
        match packets.last_mut() {
            Some(packet) if joins(packet) => packet.1.extend(bytes),
            _ => packets.push((message.time, bytes)),
        }
        last_was_exclusive = exclusive;
    }
    packets
}

/// The bytes of a C `MIDIEventList` holding `messages`.
pub(super) fn event_list(protocol: i32, messages: &[Message]) -> Vec<u8> {
    let mut list = protocol.to_ne_bytes().to_vec();
    list.extend(0u32.to_ne_bytes());
    let mut count = 0u32;
    let mut packet: Option<(u64, usize, usize)> = None;
    for message in messages {
        let length = message.words().len();
        let fits = packet.is_some_and(|(time, held, _)| time == message.time && held + length <= MOST_EVENT_WORDS);
        if !fits {
            count += 1;
            packet = Some((message.time, 0, list.len() + 8));
            list.extend(message.time.to_ne_bytes());
            list.extend(0u32.to_ne_bytes());
        }
        if let Some((_, held, count_place)) = &mut packet {
            *held += length;
            list[*count_place..*count_place + WORD_BYTES].copy_from_slice(&(*held as u32).to_ne_bytes());
        }
        list.extend(message.words().iter().flat_map(|word| word.to_ne_bytes()));
    }
    list[WORD_BYTES..EVENT_LIST_HEAD].copy_from_slice(&count.to_ne_bytes());
    list.resize(list.len().max(EVENT_LIST_BYTES), 0);
    list
}

/// The bytes of a C `MIDIPacketList` holding `packets`.
pub(super) fn packet_list(packets: &[(u64, Vec<u8>)]) -> Vec<u8> {
    let mut list = 0u32.to_ne_bytes().to_vec();
    let mut count = 0u32;
    for (time, bytes) in packets {
        // A packet's length has 16 bits, so longer data goes into several.
        for part in bytes.chunks(usize::from(u16::MAX)) {
            list.resize(list.len().next_multiple_of(PACKET_STEP), 0);
            list.extend(time.to_ne_bytes());
            list.extend((part.len() as u16).to_ne_bytes());
            list.extend_from_slice(part);
            count += 1;
        }
    }
    list[..PACKET_LIST_HEAD].copy_from_slice(&count.to_ne_bytes());
    list.resize(list.len().max(PACKET_LIST_BYTES), 0);
    list
}
