//! Full CoreMIDI framework: virtual MIDI routing, C API, packet/UMP lists, and Objective-C classes.
//!
//! Used by `crate::apple::audio::midi::register` so apps creating MIDI clients, ports, virtual
//! sources, virtual destinations, devices, thru connections, Network MIDI sessions, MIDI-CI
//! objects, and MIDI 2.0 UMP endpoints work inside the program.
//!
//! Uses `conversion`, `devices`, `midi_capability`, `network_midi`, `packets`, `properties`, `routing`, `state`,
//! `ump_endpoints`, and `crate::loader::symbols`.
//!
//! Main parts, in order: submodules, `register`, and what the sequencer and samplers use.

mod conversion;
mod devices;
mod midi_capability;
mod network_midi;
mod packets;
mod properties;
mod routing;
mod state;
mod sysex;
mod ump_endpoints;

use crate::loader::symbols::Registry;

/// Registers every CoreMIDI C function, property constant, and Objective-C class.
pub fn register(registry: &mut Registry) {
    routing::register(registry);
    sysex::register(registry);
    devices::register(registry);
    properties::register(registry);
    packets::register(registry);
    network_midi::register();
    midi_capability::register();
    ump_endpoints::register();
}

/// Sends the bytes of one or more MIDI messages to a destination, on the caller's thread.
pub(crate) fn send_to_destination(destination: u32, bytes: Vec<u8>) {
    let list = conversion::packet_list(&[(0, bytes)]);
    // SAFETY: the list was just made.
    unsafe { routing::midi_send(0, destination, list.as_ptr()) };
}

/// The channel messages of a `MIDIEventList` as MIDI 1.0 bytes: status and two data bytes.
pub(crate) unsafe fn channel_messages(event_list: *const u8) -> Vec<(u8, u8, u8)> {
    let messages = conversion::read_event_list(event_list);
    let mut found = Vec::new();
    for message in conversion::translate(&messages, conversion::PROTOCOL_ONE) {
        let word = message.words()[0];
        // Type 2 is a MIDI 1.0 channel voice message.
        if word >> 28 == 0x2 {
            found.push(((word >> 16) as u8, (word >> 8) as u8 & 0x7F, word as u8 & 0x7F));
        }
    }
    found
}
