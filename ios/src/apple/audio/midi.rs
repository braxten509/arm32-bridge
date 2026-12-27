//! CoreMIDI on a phone with no musical instruments connected: everything can be made, nothing is there.
//!
//! Used by `crate::apple::register`. Uses `crate::loader::symbols`. A game that offers MIDI makes a
//! client and ports at start-up and may stop if that fails, so those calls work as on an iPhone.
//!
//! Main parts, in order: Apple's numbers, `register`, making things, counting them, and packet lists.

use std::sync::atomic::{AtomicU32, Ordering};

use crate::loader::symbols::Registry;

const UNKNOWN_PROPERTY: i32 = -10835;
const OBJECT_NOT_FOUND: i32 = -10842;
/// Where in a packet its length and bytes are; the time comes first, and packets start on 4-byte places.
const LENGTH_OFFSET: usize = 8;
const BYTES_OFFSET: usize = 10;
const PACKET_STEP: usize = 4;
/// A `MIDIPacketList` starts with its packet count; a `MIDIEventList` starts with protocol and count.
const FIRST_PACKET: usize = 4;
const EVENT_LIST_COUNT_OFFSET: usize = 4;
const FIRST_EVENT_PACKET: usize = 8;
const EVENT_WORD_COUNT_OFFSET: usize = 8;
const EVENT_WORDS_OFFSET: usize = 12;
const MAXIMUM_EVENT_WORDS: usize = 64;
const EVENT_WORD_BYTES: usize = 4;
/// Starts a message of any length, which no other message may share a packet with.
const SYSTEM_EXCLUSIVE: u8 = 0xF0;

/// Numbers for clients, ports and endpoints; nothing asks what is behind one.
static NEXT_NUMBER: AtomicU32 = AtomicU32::new(1);

pub fn register(registry: &mut Registry) {
    macro_rules! functions {
        ($($name:literal: $function:expr),* $(,)?) => { $(registry.function($name, $function as usize);)* };
    }
    functions!(
        "MIDIClientCreate": made_fourth, "MIDIClientCreateWithBlock": made_second,
        "MIDIInputPortCreate": made_fifth, "MIDIInputPortCreateWithBlock": made_third,
        "MIDIInputPortCreateWithProtocol": made_fourth, "MIDIOutputPortCreate": made_third,
        "MIDIDestinationCreate": made_fifth, "MIDIDestinationCreateWithBlock": made_third,
        "MIDIDestinationCreateWithProtocol": made_fourth, "MIDISourceCreate": made_third,
        "MIDISourceCreateWithProtocol": made_fourth,
        "MIDIClientDispose": done, "MIDIPortDispose": done, "MIDIEndpointDispose": done,
        "MIDIPortConnectSource": done, "MIDIPortDisconnectSource": done, "MIDISend": done, "MIDIReceived": done,
        "MIDISendEventList": done, "MIDIReceivedEventList": done, "MIDIFlushOutput": done, "MIDIRestart": done,
        "MIDIObjectSetStringProperty": done, "MIDIObjectSetIntegerProperty": done,
        "MIDIGetNumberOfDestinations": none, "MIDIGetNumberOfSources": none, "MIDIGetNumberOfDevices": none,
        "MIDIGetNumberOfExternalDevices": none, "MIDIGetDestination": none, "MIDIGetSource": none,
        "MIDIGetDevice": none, "MIDIObjectGetStringProperty": no_property,
        "MIDIObjectGetIntegerProperty": no_property, "MIDIObjectGetDataProperty": no_property,
        "MIDIObjectGetDictionaryProperty": no_property, "MIDIObjectGetProperties": no_property,
        "MIDIObjectFindByUniqueID": not_found,
        "MIDIPacketListInit": start_packets, "MIDIPacketListAdd": add_packet,
        "MIDIEventListInit": start_event_list, "MIDIEventListAdd": add_event_packet,
    );
}

extern "C" fn done() -> i32 {
    0
}

extern "C" fn none() -> usize {
    0
}

extern "C" fn no_property() -> i32 {
    UNKNOWN_PROPERTY
}

extern "C" fn not_found() -> i32 {
    OBJECT_NOT_FOUND
}

// ----- Making clients, ports and endpoints: the new number goes where one of the arguments points -----

unsafe fn make(out: *mut u32) -> i32 {
    if !out.is_null() {
        *out = NEXT_NUMBER.fetch_add(1, Ordering::Relaxed);
    }
    0
}

unsafe extern "C" fn made_second(_: usize, out: *mut u32) -> i32 {
    make(out)
}

unsafe extern "C" fn made_third(_: usize, _: usize, out: *mut u32) -> i32 {
    make(out)
}

unsafe extern "C" fn made_fourth(_: usize, _: usize, _: usize, out: *mut u32) -> i32 {
    make(out)
}

unsafe extern "C" fn made_fifth(_: usize, _: usize, _: usize, _: usize, out: *mut u32) -> i32 {
    make(out)
}

// ----- Packet lists, which a game fills in itself -----

unsafe extern "C" fn start_packets(list: *mut u8) -> *mut u8 {
    list.cast::<u32>().write_unaligned(0);
    list.add(FIRST_PACKET)
}

/// Adds a message after `current` (or to it, at the same time) and answers the packet it went into;
/// nothing when the list has no room for it.
unsafe extern "C" fn add_packet(
    list: *mut u8,
    list_size: usize,
    current: *mut u8,
    time: u64,
    count: usize,
    bytes: *const u8,
) -> *mut u8 {
    if current.is_null() {
        return current;
    }
    let packets = list.cast::<u32>().read_unaligned();
    let room_to = |end: *mut u8| end as usize <= list as usize + list_size;
    let length = current.add(LENGTH_OFFSET).cast::<u16>().read_unaligned() as usize;
    let exclusive = |bytes: *const u8, count: usize| count > 0 && *bytes == SYSTEM_EXCLUSIVE;
    let shares = packets > 0
        && current.cast::<u64>().read_unaligned() == time
        && !exclusive(bytes, count)
        && !exclusive(current.add(BYTES_OFFSET), length)
        && length + count <= u16::MAX as usize;
    let (packet, start) = if shares {
        (current, length)
    } else if packets == 0 {
        (current, 0)
    } else {
        let end = current as usize + BYTES_OFFSET + length;
        (end.next_multiple_of(PACKET_STEP) as *mut u8, 0)
    };
    let place = packet.add(BYTES_OFFSET + start);
    if count > u16::MAX as usize || !room_to(place.add(count)) {
        return std::ptr::null_mut();
    }
    if !shares {
        packet.cast::<u64>().write_unaligned(time);
        list.cast::<u32>().write_unaligned(packets + 1);
    }
    std::ptr::copy_nonoverlapping(bytes, place, count);
    packet
        .add(LENGTH_OFFSET)
        .cast::<u16>()
        .write_unaligned((start + count) as u16);
    packet
}

// ----- MIDI 1.0/2.0 Universal MIDI Packet event lists -----

/// Stores the MIDI protocol, resets `numPackets` to zero, and returns the first packet slot.
unsafe extern "C" fn start_event_list(list: *mut u8, protocol: i32) -> *mut u8 {
    if list.is_null() {
        return std::ptr::null_mut();
    }
    list.cast::<i32>().write_unaligned(protocol);
    list.add(EVENT_LIST_COUNT_OFFSET).cast::<u32>().write_unaligned(0);
    list.add(FIRST_EVENT_PACKET)
}

/// Appends `word_count` 32-bit UMP words to `list`, preserving `list` and returning null on overflow.
unsafe extern "C" fn add_event_packet(
    list: *mut u8,
    list_size: usize,
    current: *mut u8,
    time: u64,
    word_count: usize,
    words: *const u32,
) -> *mut u8 {
    if list.is_null() || current.is_null() || word_count > MAXIMUM_EVENT_WORDS {
        return std::ptr::null_mut();
    }
    if word_count > 0 && words.is_null() {
        return std::ptr::null_mut();
    }
    let list_start = list as usize;
    let Some(list_end) = list_start.checked_add(list_size) else {
        return std::ptr::null_mut();
    };
    let current_address = current as usize;
    if current_address < list_start + FIRST_EVENT_PACKET || current_address > list_end {
        return std::ptr::null_mut();
    }
    let packets = list.add(EVENT_LIST_COUNT_OFFSET).cast::<u32>().read_unaligned();
    let existing_words = if packets == 0 {
        0usize
    } else {
        if current_address
            .checked_add(EVENT_WORDS_OFFSET)
            .is_none_or(|end| end > list_end)
        {
            return std::ptr::null_mut();
        }
        current.add(EVENT_WORD_COUNT_OFFSET).cast::<u32>().read_unaligned() as usize
    };
    let shares = packets > 0
        && current.cast::<u64>().read_unaligned() == time
        && existing_words.saturating_add(word_count) <= MAXIMUM_EVENT_WORDS;
    let (packet, start_words) = if shares {
        (current, existing_words)
    } else if packets == 0 {
        (current, 0)
    } else {
        let Some(packet_bytes) = existing_words
            .checked_mul(EVENT_WORD_BYTES)
            .and_then(|bytes| bytes.checked_add(EVENT_WORDS_OFFSET))
        else {
            return std::ptr::null_mut();
        };
        let Some(next_start) = current_address.checked_add(packet_bytes) else {
            return std::ptr::null_mut();
        };
        (next_start.next_multiple_of(PACKET_STEP) as *mut u8, 0)
    };
    let Some(total_words) = start_words.checked_add(word_count) else {
        return std::ptr::null_mut();
    };
    let Some(needed_end) = (packet as usize)
        .checked_add(EVENT_WORDS_OFFSET)
        .and_then(|base| base.checked_add(total_words.checked_mul(EVENT_WORD_BYTES)?))
    else {
        return std::ptr::null_mut();
    };
    if needed_end > list_end {
        return std::ptr::null_mut();
    }
    if !shares {
        packet.cast::<u64>().write_unaligned(time);
        list.add(EVENT_LIST_COUNT_OFFSET)
            .cast::<u32>()
            .write_unaligned(packets + 1);
    }
    if word_count > 0 {
        let destination = packet.add(EVENT_WORDS_OFFSET + start_words * EVENT_WORD_BYTES);
        std::ptr::copy_nonoverlapping(words.cast::<u8>(), destination, word_count * EVENT_WORD_BYTES);
    }
    packet
        .add(EVENT_WORD_COUNT_OFFSET)
        .cast::<u32>()
        .write_unaligned(total_words as u32);
    packet
}
