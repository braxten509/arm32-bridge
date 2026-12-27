//! Handing sent and received MIDI to read procedures and blocks, converting between list kinds as needed.
//!
//! Used by `super::register`. Uses the object table of `super` and `super::universal_packets`.
//!
//! Main parts, in order: calling one receiver with a packet list or an event list, then `MIDISend`,
//! `MIDIReceived`, their event list forms, flush and restart.

use super::universal_packets::{event_list_to_packet_list, packet_list_to_event_list};
use super::{
    object_exists, send_notification, state, HeldReceiver, MidiNotification, ObjectKind, ReadBlockInvoke, ReadProc,
    ReceiveBlockInvoke, ReceiveCallback, INVALID_PORT, NOTIFY_SETUP_CHANGED, STATUS_OK, UNKNOWN_ENDPOINT,
    WRONG_ENDPOINT_TYPE,
};
use crate::apple_system::mach::BlockHeader;

unsafe fn deliver_packet_list(callback: ReceiveCallback, packet_list: *const u8, connection_ref_con: usize) {
    match callback {
        ReceiveCallback::None => {}
        ReceiveCallback::ReadProc { proc_pointer, ref_con } if proc_pointer != 0 => {
            let function: ReadProc = std::mem::transmute(proc_pointer);
            function(
                packet_list,
                ref_con as *mut libc::c_void,
                connection_ref_con as *mut libc::c_void,
            );
        }
        ReceiveCallback::ReadBlock(block) if block != 0 => {
            let invoke = (*(block as *const BlockHeader)).invoke;
            if invoke != 0 {
                let function: ReadBlockInvoke = std::mem::transmute(invoke);
                function(block, packet_list, connection_ref_con as *mut libc::c_void);
            }
        }
        ReceiveCallback::ReceiveBlock { block, protocol } if block != 0 => {
            let events = packet_list_to_event_list(packet_list, protocol);
            call_receive_block(block, events.as_ptr().cast(), connection_ref_con);
        }
        _ => {}
    }
}

/// Calls a protocol port's or endpoint's block with an event list.
unsafe fn call_receive_block(block: usize, event_list: *const u8, connection_ref_con: usize) {
    let invoke = (*(block as *const BlockHeader)).invoke;
    if invoke != 0 {
        let function: ReceiveBlockInvoke = std::mem::transmute(invoke);
        function(block, event_list, connection_ref_con as *mut libc::c_void);
    }
}

unsafe fn deliver_event_list(callback: ReceiveCallback, event_list: *const u8, connection_ref_con: usize) {
    match callback {
        ReceiveCallback::None => {}
        ReceiveCallback::ReceiveBlock { block, protocol } if block != 0 => {
            if event_list.cast::<i32>().read_unaligned() == protocol {
                call_receive_block(block, event_list, connection_ref_con);
            } else {
                // The receiver asked for the other protocol: through MIDI 1.0 bytes and back.
                let packets = event_list_to_packet_list(event_list);
                let events = packet_list_to_event_list(packets.as_ptr().cast(), protocol);
                call_receive_block(block, events.as_ptr().cast(), connection_ref_con);
            }
        }
        ReceiveCallback::ReadProc { .. } | ReceiveCallback::ReadBlock(_) => {
            let packets = event_list_to_packet_list(event_list);
            deliver_packet_list(callback, packets.as_ptr().cast(), connection_ref_con);
        }
        _ => {}
    }
}

/// The destination's receiver, held for one send, or the status that refuses the send.
fn send_target(port: u32, destination: u32) -> Result<HeldReceiver, i32> {
    let guard = state().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if !guard
        .objects
        .get(&port)
        .is_some_and(|item| item.kind == ObjectKind::OutputPort)
    {
        return Err(INVALID_PORT);
    }
    match guard.objects.get(&destination) {
        Some(item) if item.kind == ObjectKind::Destination => Ok(HeldReceiver::new(item.receive)),
        Some(_) => Err(WRONG_ENDPOINT_TYPE),
        None => Err(UNKNOWN_ENDPOINT),
    }
}

/// One input port connected to a source: its receiver held, and the value given at connection.
struct Connected {
    port: u32,
    receiver: HeldReceiver,
    ref_con: usize,
}

/// The input ports connected to `source`, or the status that refuses the call.
fn connected_ports(source: u32) -> Result<Vec<Connected>, i32> {
    let guard = state().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    match guard.objects.get(&source) {
        Some(item) if item.kind == ObjectKind::Source => {}
        Some(_) => return Err(WRONG_ENDPOINT_TYPE),
        None => return Err(UNKNOWN_ENDPOINT),
    }
    Ok(guard
        .objects
        .iter()
        .filter(|(_, item)| item.kind == ObjectKind::InputPort)
        .filter_map(|(&port, item)| {
            item.connected_sources.get(&source).map(|&ref_con| Connected {
                port,
                receiver: HeldReceiver::new(item.receive),
                ref_con,
            })
        })
        .collect())
}

pub(super) unsafe extern "C" fn midi_send(port: u32, destination: u32, packet_list: *const u8) -> i32 {
    if packet_list.is_null() {
        return STATUS_OK;
    }
    match send_target(port, destination) {
        Ok(held) => {
            deliver_packet_list(held.0, packet_list, 0);
            STATUS_OK
        }
        Err(status) => status,
    }
}

pub(super) unsafe extern "C" fn midi_send_event_list(port: u32, destination: u32, event_list: *const u8) -> i32 {
    if event_list.is_null() {
        return STATUS_OK;
    }
    match send_target(port, destination) {
        Ok(held) => {
            deliver_event_list(held.0, event_list, 0);
            STATUS_OK
        }
        Err(status) => status,
    }
}

pub(super) unsafe extern "C" fn midi_received(source: u32, packet_list: *const u8) -> i32 {
    if packet_list.is_null() {
        return STATUS_OK;
    }
    match connected_ports(source) {
        Ok(targets) => {
            for target in targets {
                // An earlier callback may have disposed of this port.
                if object_exists(target.port) {
                    deliver_packet_list(target.receiver.0, packet_list, target.ref_con);
                }
            }
            STATUS_OK
        }
        Err(status) => status,
    }
}

pub(super) unsafe extern "C" fn midi_received_event_list(source: u32, event_list: *const u8) -> i32 {
    if event_list.is_null() {
        return STATUS_OK;
    }
    match connected_ports(source) {
        Ok(targets) => {
            for target in targets {
                if object_exists(target.port) {
                    deliver_event_list(target.receiver.0, event_list, target.ref_con);
                }
            }
            STATUS_OK
        }
        Err(status) => status,
    }
}

pub(super) extern "C" fn flush_output(_endpoint: u32) -> i32 {
    STATUS_OK
}

pub(super) unsafe extern "C" fn midi_restart() -> i32 {
    let setup = MidiNotification {
        message_id: NOTIFY_SETUP_CHANGED,
        message_size: std::mem::size_of::<MidiNotification>() as u32,
    };
    send_notification(&setup);
    STATUS_OK
}
