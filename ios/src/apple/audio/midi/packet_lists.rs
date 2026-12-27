//! Building CoreMIDI packet lists (MIDI bytes) and event lists (universal MIDI packet words).
//!
//! Used by `super::register`, `super::delivery` and `super::universal_packets`.
//!
//! Main parts, in order: starting and adding to a packet list, then to an event list.

use super::{
    BYTES_OFFSET, EVENT_LIST_COUNT_OFFSET, EVENT_WORDS_OFFSET, EVENT_WORD_BYTES, EVENT_WORD_COUNT_OFFSET,
    FIRST_EVENT_PACKET, FIRST_PACKET, LENGTH_OFFSET, MAXIMUM_EVENT_WORDS, PACKET_STEP, PROTOCOL_MIDI_1_0,
    SYSTEM_EXCLUSIVE,
};

pub(super) unsafe extern "C" fn start_packets(list: *mut u8) -> *mut u8 {
    list.cast::<u32>().write_unaligned(0);
    list.add(FIRST_PACKET)
}

pub(super) unsafe extern "C" fn add_packet(
    list: *mut u8,
    list_size: usize,
    current: *mut u8,
    time: u64,
    count: usize,
    bytes: *const u8,
) -> *mut u8 {
    let refused = std::ptr::null_mut();
    if list.is_null() || current.is_null() || (count > 0 && bytes.is_null()) || count > u16::MAX as usize {
        return refused;
    }
    // Places are whole-number offsets from the start of the list; a pointer is made only once its
    // offset is known to fit.
    let list_start = list as usize;
    let Some(current_offset) = (current as usize).checked_sub(list_start) else {
        return refused;
    };
    let fits = |offset: usize, length: usize| offset.checked_add(length).is_some_and(|end| end <= list_size);
    if current_offset < FIRST_PACKET || !fits(current_offset, 0) {
        return refused;
    }
    let packets = list.cast::<u32>().read_unaligned();
    // Nothing of the first packet has been written while the list is empty.
    let length = if packets == 0 {
        0
    } else if fits(current_offset, BYTES_OFFSET) {
        current.add(LENGTH_OFFSET).cast::<u16>().read_unaligned() as usize
    } else {
        return refused;
    };
    if packets > 0 && !fits(current_offset, BYTES_OFFSET + length) {
        return refused;
    }
    let exclusive = |bytes: *const u8, count: usize| count > 0 && *bytes == SYSTEM_EXCLUSIVE;
    let shares = packets > 0
        && current.cast::<u64>().read_unaligned() == time
        && !exclusive(bytes, count)
        && !exclusive(current.add(BYTES_OFFSET), length)
        && length + count <= u16::MAX as usize;
    let (packet_offset, start) = if shares {
        (current_offset, length)
    } else if packets == 0 {
        (current_offset, 0)
    } else {
        // Packets start at addresses that are multiples of four, as `MIDIPacketNext` finds them.
        let end = list_start + current_offset + BYTES_OFFSET + length;
        (end.next_multiple_of(PACKET_STEP) - list_start, 0)
    };
    if !fits(packet_offset, BYTES_OFFSET + start + count) {
        return refused;
    }
    let packet = list.add(packet_offset);
    if !shares {
        packet.cast::<u64>().write_unaligned(time);
        list.cast::<u32>().write_unaligned(packets.saturating_add(1));
    }
    if count > 0 {
        std::ptr::copy_nonoverlapping(bytes, packet.add(BYTES_OFFSET + start), count);
    }
    packet
        .add(LENGTH_OFFSET)
        .cast::<u16>()
        .write_unaligned((start + count) as u16);
    packet
}

pub(super) unsafe extern "C" fn start_event_list(list: *mut u8, protocol: i32) -> *mut u8 {
    if list.is_null() {
        return std::ptr::null_mut();
    }
    let protocol_code = if protocol == 0 { PROTOCOL_MIDI_1_0 } else { protocol };
    list.cast::<i32>().write_unaligned(protocol_code);
    list.add(EVENT_LIST_COUNT_OFFSET).cast::<u32>().write_unaligned(0);
    list.add(FIRST_EVENT_PACKET)
}

pub(super) unsafe extern "C" fn add_event_packet(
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
