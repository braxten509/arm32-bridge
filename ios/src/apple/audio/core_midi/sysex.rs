//! `MIDISysexSendRequest`: sends a whole system exclusive message, then reports the request done.
//!
//! Used by `super::register`. Uses `super::routing` to deliver, `super::conversion` to make the
//! lists and `super::state`.
//!
//! Main parts, in order: `register`, the byte request, the universal packet request.

use super::conversion;
use super::routing::{midi_send, midi_send_event_list};
use super::state::{with_engine, SysexSendRequest, SysexSendRequestUmp, PARAMETER_ERROR};
use crate::loader::symbols::Registry;

/// Registers the system exclusive sending functions.
pub(super) fn register(registry: &mut Registry) {
    for (name, function) in [
        ("MIDISendSysex", midi_send_sysex as usize),
        ("MIDISendUMPSysex", midi_send_ump_sysex as usize),
        ("MIDISendUMPSysex8", midi_send_ump_sysex as usize),
    ] {
        registry.function(name, function);
    }
}

/// Sends a whole system exclusive request now, then marks it complete and reports it.
unsafe extern "C" fn midi_send_sysex(request: *mut SysexSendRequest) -> i32 {
    if request.is_null() {
        return PARAMETER_ERROR;
    }
    let send_request = &mut *request;
    let length = send_request.bytes_to_send as usize;
    if !send_request.data.is_null() && length > 0 {
        let bytes = std::slice::from_raw_parts(send_request.data, length).to_vec();
        let list = conversion::packet_list(&[(0, bytes)]);
        let status = midi_send(0, send_request.destination, list.as_ptr());
        if status != 0 {
            return status;
        }
        send_request.data = send_request.data.add(length);
    }
    send_request.bytes_to_send = 0;
    send_request.complete = 1;
    if send_request.completion_proc != 0 {
        let callback: extern "C" fn(*mut SysexSendRequest) = std::mem::transmute(send_request.completion_proc);
        callback(request);
    }
    0
}

/// The same for a request made of universal packet words.
unsafe extern "C" fn midi_send_ump_sysex(request: *mut SysexSendRequestUmp) -> i32 {
    if request.is_null() {
        return PARAMETER_ERROR;
    }
    let send_request = &mut *request;
    let length = send_request.words_to_send as usize;
    if !send_request.words.is_null() && length > 0 {
        let words = std::slice::from_raw_parts(send_request.words, length).to_vec();
        let mut messages = Vec::new();
        conversion::messages_of(0, &words, &mut messages);
        let protocol = with_engine(|state| {
            let properties = state.properties.get(&send_request.destination)?;
            properties.integers.get("protocol").copied()
        });
        let list = conversion::event_list(protocol.unwrap_or(conversion::PROTOCOL_ONE), &messages);
        let status = midi_send_event_list(0, send_request.destination, list.as_ptr());
        if status != 0 {
            return status;
        }
        send_request.words = send_request.words.add(length);
    }
    send_request.words_to_send = 0;
    send_request.complete = 1;
    if send_request.completion_proc != 0 {
        let callback: extern "C" fn(*mut SysexSendRequestUmp) = std::mem::transmute(send_request.completion_proc);
        callback(request);
    }
    0
}
