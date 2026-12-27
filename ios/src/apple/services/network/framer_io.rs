//! Input/output buffer C entry points and single-layer handler invokers for `nw_framer_t`.
//!
//! Used by `super::framer` (to register `nw_framer_parse_*`, `nw_framer_deliver_*`,
//! `nw_framer_write_*`, and `nw_framer_pass_through_*`) and `super::framer_stack` (to invoke
//! start, input, output, wakeup, async, and stop handlers off lock).
//!
//! Uses `super::{framer, support}`, `crate::apple::shared::counted`,
//! `crate::apple_objects::runtime::Id`, and `crate::apple_system::mach::BlockHeader`.
//!
//! Main parts, in order: `nw_framer_*` input/output C entry points, and single-layer runtime
//! invokers for `FramerStack`.

use super::framer::{
    create_message_for_definition, framer_instances, wake_attached_connection, InputChunk, PendingNoCopyInput,
};
use super::support::{bytes_from_dispatch_data, copy_block, release_block};
use crate::apple::shared::counted;
use crate::apple_objects::runtime::Id;
use crate::apple_system::mach::BlockHeader;

const MAX_PUMP_ITERATIONS: usize = 64;

/// `nw_framer_parse_input` C entry point.
pub(super) extern "C" fn framer_parse_input(
    framer: Id,
    minimum_incomplete_length: usize,
    maximum_length: usize,
    temp_buffer: *mut u8,
    parse_block: usize,
) -> bool {
    if parse_block == 0 {
        return false;
    }
    let (mut chunk, reaches_end, satisfied_minimum, empty_complete_chunk) = {
        let table = framer_instances()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let Some(state) = table.get(&framer) else {
            return false;
        };
        match state.input_queue.front() {
            None => {
                if !state.input_eof {
                    return false;
                }
                (Vec::new(), true, minimum_incomplete_length == 0, false)
            }
            Some(front) => {
                let end_of_message = front.is_complete || (state.input_eof && state.input_queue.len() == 1);
                let is_empty_datagram = front.bytes.is_empty() && front.is_complete;
                if front.bytes.len() < minimum_incomplete_length {
                    if !end_of_message {
                        return false;
                    }
                    let take = if maximum_length == 0 {
                        front.bytes.len()
                    } else {
                        front.bytes.len().min(maximum_length)
                    };
                    (front.bytes[..take].to_vec(), true, false, is_empty_datagram)
                } else {
                    let take = if maximum_length == 0 {
                        front.bytes.len()
                    } else {
                        front.bytes.len().min(maximum_length.max(minimum_incomplete_length))
                    };
                    let ends_here = end_of_message && take == front.bytes.len();
                    (front.bytes[..take].to_vec(), ends_here, true, is_empty_datagram)
                }
            }
        }
    };
    let pointer = copy_chunk_pointer(&mut chunk, temp_buffer);
    let invoke: extern "C" fn(usize, *mut u8, usize, bool) -> usize =
        unsafe { std::mem::transmute((*(parse_block as *const BlockHeader)).invoke) };
    let consumed = invoke(parse_block, pointer, chunk.len(), reaches_end).min(chunk.len());
    if consumed > 0 || empty_complete_chunk {
        if let Some(state) = framer_instances()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get_mut(&framer)
        {
            if let Some(front) = state.input_queue.front_mut() {
                if consumed > 0 {
                    let drain = consumed.min(front.bytes.len());
                    front.bytes.drain(..drain);
                }
                if front.bytes.is_empty() && (consumed > 0 || empty_complete_chunk) {
                    state.input_queue.pop_front();
                }
            }
        }
    }
    satisfied_minimum
}

/// `nw_framer_deliver_input` C entry point.
pub(super) extern "C" fn framer_deliver_input(
    framer: Id,
    input_buffer: *const u8,
    input_length: usize,
    message: Id,
    is_complete: bool,
) {
    let bytes = if input_buffer.is_null() || input_length == 0 {
        Vec::new()
    } else {
        unsafe { std::slice::from_raw_parts(input_buffer, input_length) }.to_vec()
    };
    if message != 0 {
        counted::retain(message);
    }
    let connection = {
        let mut table = framer_instances()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(state) = table.get_mut(&framer) {
            state.delivered_messages.push_back((bytes, message, is_complete));
            state.connection.clone()
        } else {
            drop(table);
            if message != 0 {
                counted::release(message);
            }
            None
        }
    };
    wake_attached_connection(connection);
}

/// `nw_framer_deliver_input_no_copy` C entry point.
pub(super) extern "C" fn framer_deliver_input_no_copy(
    framer: Id,
    input_length: usize,
    message: Id,
    is_complete: bool,
) -> bool {
    let (result, connection, stale_message) = {
        let mut table = framer_instances()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let Some(state) = table.get_mut(&framer) else {
            return false;
        };
        if message != 0 {
            counted::retain(message);
        }
        let stale = state.pending_no_copy_input.take().map_or(0, |old| old.message);
        if input_length == 0 {
            if state
                .input_queue
                .front()
                .is_some_and(|front| front.bytes.is_empty() && front.is_complete)
            {
                state.input_queue.pop_front();
            }
            state.delivered_messages.push_back((Vec::new(), message, is_complete));
        } else if let Some(front) = state.input_queue.front_mut() {
            if front.bytes.len() >= input_length {
                let bytes: Vec<u8> = front.bytes.drain(..input_length).collect();
                if front.bytes.is_empty() {
                    state.input_queue.pop_front();
                }
                state.delivered_messages.push_back((bytes, message, is_complete));
            } else if front.is_complete {
                let chunk = state.input_queue.pop_front().unwrap();
                state.delivered_messages.push_back((chunk.bytes, message, false));
            } else {
                let chunk = state.input_queue.pop_front().unwrap();
                let remaining = input_length - chunk.bytes.len();
                state.pending_no_copy_input = Some(PendingNoCopyInput {
                    remaining,
                    accumulated: chunk.bytes,
                    message,
                    is_complete,
                });
            }
        } else {
            state.pending_no_copy_input = Some(PendingNoCopyInput {
                remaining: input_length,
                accumulated: Vec::new(),
                message,
                is_complete,
            });
        }
        (true, state.connection.clone(), stale)
    };
    if stale_message != 0 {
        counted::release(stale_message);
    }
    wake_attached_connection(connection);
    result
}

/// `nw_framer_pass_through_input` C entry point.
pub(super) extern "C" fn framer_pass_through_input(framer: Id) {
    let connection = framer_instances()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_mut(&framer)
        .and_then(|state| {
            state.passthrough_input = true;
            while let Some(chunk) = state.input_queue.pop_front() {
                let complete = chunk.is_complete || (state.input_eof && state.input_queue.is_empty());
                state.delivered_messages.push_back((chunk.bytes, 0, complete));
            }
            state.connection.clone()
        });
    wake_attached_connection(connection);
}

/// `nw_framer_parse_output` C entry point.
pub(super) extern "C" fn framer_parse_output(
    framer: Id,
    minimum_incomplete_length: usize,
    maximum_length: usize,
    temp_buffer: *mut u8,
    parse_block: usize,
) -> bool {
    if parse_block == 0 {
        return false;
    }
    let (mut chunk, is_complete) = {
        let table = framer_instances()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let Some(state) = table.get(&framer) else {
            return false;
        };
        if state.pending_output_message.len() < minimum_incomplete_length {
            return false;
        }
        let take = if maximum_length == 0 {
            state.pending_output_message.len()
        } else {
            state
                .pending_output_message
                .len()
                .min(maximum_length.max(minimum_incomplete_length))
        };
        let ends_here = state.pending_output_is_complete && take == state.pending_output_message.len();
        (state.pending_output_message[..take].to_vec(), ends_here)
    };
    let pointer = copy_chunk_pointer(&mut chunk, temp_buffer);
    let invoke: extern "C" fn(usize, *mut u8, usize, bool) -> usize =
        unsafe { std::mem::transmute((*(parse_block as *const BlockHeader)).invoke) };
    let consumed = invoke(parse_block, pointer, chunk.len(), is_complete).min(chunk.len());
    if consumed > 0 {
        if let Some(state) = framer_instances()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get_mut(&framer)
        {
            let drain = consumed.min(state.pending_output_message.len());
            state.pending_output_message.drain(..drain);
        }
    }
    true
}

/// `nw_framer_write_output` C entry point.
pub(super) extern "C" fn framer_write_output(framer: Id, output_buffer: *const u8, output_length: usize) {
    let bytes = if output_buffer.is_null() || output_length == 0 {
        &[][..]
    } else {
        unsafe { std::slice::from_raw_parts(output_buffer, output_length) }
    };
    let connection = framer_instances()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_mut(&framer)
        .and_then(|state| {
            state.wrote_output_this_call = true;
            state.output_buffer.extend_from_slice(bytes);
            state.connection.clone()
        });
    wake_attached_connection(connection);
}

/// `nw_framer_write_output_data` C entry point.
pub(super) extern "C" fn framer_write_output_data(framer: Id, output_data: Id) {
    let bytes = bytes_from_dispatch_data(output_data);
    let connection = framer_instances()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_mut(&framer)
        .and_then(|state| {
            state.wrote_output_this_call = true;
            state.output_buffer.extend_from_slice(&bytes);
            state.connection.clone()
        });
    wake_attached_connection(connection);
}

/// `nw_framer_write_output_no_copy` C entry point; returns `false` without consuming if short.
pub(super) extern "C" fn framer_write_output_no_copy(framer: Id, output_length: usize) -> bool {
    let (ok, connection) = {
        let mut table = framer_instances()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let Some(state) = table.get_mut(&framer) else {
            return false;
        };
        if output_length > state.pending_output_message.len() {
            return false;
        }
        state.wrote_output_this_call = true;
        let drained: Vec<u8> = state.pending_output_message.drain(..output_length).collect();
        state.output_buffer.extend_from_slice(&drained);
        (true, state.connection.clone())
    };
    wake_attached_connection(connection);
    ok
}

/// `nw_framer_pass_through_output` C entry point.
pub(super) extern "C" fn framer_pass_through_output(framer: Id) {
    let connection = framer_instances()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_mut(&framer)
        .and_then(|state| {
            state.passthrough_output = true;
            state.wrote_output_this_call = true;
            if !state.pending_output_message.is_empty() {
                let remaining = std::mem::take(&mut state.pending_output_message);
                state.output_buffer.extend_from_slice(&remaining);
            }
            state.connection.clone()
        });
    wake_attached_connection(connection);
}

/// Feeds incoming bytes and explicit message/EOF borders into `framer_id`.
pub(super) fn push_layer_input(framer_id: Id, bytes: &[u8], message_complete: bool, is_eof: bool) {
    let dropped_message = {
        let mut table = framer_instances()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let Some(state) = table.get_mut(&framer_id) else {
            return;
        };
        let mut dropped = 0;
        let mut slice = bytes;
        if let Some(mut pending) = state.pending_no_copy_input.take() {
            let take = slice.len().min(pending.remaining);
            pending.accumulated.extend_from_slice(&slice[..take]);
            pending.remaining -= take;
            slice = &slice[take..];
            if pending.remaining == 0 {
                state
                    .delivered_messages
                    .push_back((pending.accumulated, pending.message, pending.is_complete));
            } else if message_complete {
                state
                    .delivered_messages
                    .push_back((pending.accumulated, pending.message, false));
            } else if is_eof {
                state.truncated_eof = true;
                if !pending.accumulated.is_empty() {
                    state
                        .delivered_messages
                        .push_back((pending.accumulated, pending.message, false));
                } else {
                    dropped = pending.message;
                }
            } else {
                state.pending_no_copy_input = Some(pending);
            }
        }
        let has_discrete_empty = message_complete && bytes.is_empty() && !is_eof;
        if state.passthrough_input {
            if !slice.is_empty() || has_discrete_empty {
                state
                    .delivered_messages
                    .push_back((slice.to_vec(), 0, message_complete || is_eof));
            }
        } else if message_complete {
            if let Some(back) = state.input_queue.back_mut().filter(|chunk| !chunk.is_complete) {
                back.bytes.extend_from_slice(slice);
                back.is_complete = true;
            } else if !slice.is_empty() || has_discrete_empty {
                state.input_queue.push_back(InputChunk {
                    bytes: slice.to_vec(),
                    is_complete: true,
                });
            }
        } else if !slice.is_empty() {
            if let Some(back) = state.input_queue.back_mut().filter(|chunk| !chunk.is_complete) {
                back.bytes.extend_from_slice(slice);
            } else {
                state.input_queue.push_back(InputChunk {
                    bytes: slice.to_vec(),
                    is_complete: false,
                });
            }
        }
        if is_eof {
            state.input_eof = true;
        }
        dropped
    };
    if dropped_message != 0 {
        counted::release(dropped_message);
    }
}

/// Runs `framer_id`'s input handler loop until it requests more bytes, drains, or stalls at EOF.
pub(super) fn pump_layer_input(framer_id: Id) {
    for _ in 0..MAX_PUMP_ITERATIONS {
        let (handler, before_state) = {
            let mut table = framer_instances()
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            let Some(state) = table.get_mut(&framer_id) else {
                return;
            };
            if state.failed_error.is_some() || state.pending_no_copy_input.is_some() {
                return;
            }
            if state.passthrough_input {
                while let Some(chunk) = state.input_queue.pop_front() {
                    let complete = chunk.is_complete || (state.input_eof && state.input_queue.is_empty());
                    state.delivered_messages.push_back((chunk.bytes, 0, complete));
                }
                if state.input_eof {
                    state.eof_exhausted = true;
                }
                return;
            }
            if state.input_handler == 0 {
                if state.input_eof {
                    state.eof_exhausted = true;
                    if !state.input_queue.is_empty() {
                        state.truncated_eof = true;
                    }
                }
                return;
            }
            let at_eof_unnotified = state.input_eof && state.input_queue.is_empty() && !state.eof_notified;
            if state.input_queue.is_empty() && !at_eof_unnotified {
                if state.input_eof {
                    state.eof_exhausted = true;
                }
                return;
            }
            if let Some(front) = state.input_queue.front() {
                if !state.input_eof && !front.is_complete && front.bytes.len() < state.min_input_bytes_needed.max(1) {
                    return;
                }
            }
            let snapshot = (
                state.input_queue.len(),
                state.input_queue.front().map_or(0, |chunk| chunk.bytes.len()),
                state.delivered_messages.len(),
                state.output_buffer.len(),
                state.ready,
                state.passthrough_input,
                state.pending_no_copy_input.is_some(),
            );
            (copy_block(state.input_handler), snapshot)
        };
        if handler == 0 {
            return;
        }
        let invoke: extern "C" fn(usize, Id) -> usize =
            unsafe { std::mem::transmute((*(handler as *const BlockHeader)).invoke) };
        let needed = invoke(handler, framer_id);
        release_block(handler);

        let keep_going = {
            let mut table = framer_instances()
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            let Some(state) = table.get_mut(&framer_id) else {
                return;
            };
            state.min_input_bytes_needed = needed;
            if state.input_eof && state.input_queue.is_empty() {
                state.eof_notified = true;
            }
            let after_state = (
                state.input_queue.len(),
                state.input_queue.front().map_or(0, |chunk| chunk.bytes.len()),
                state.delivered_messages.len(),
                state.output_buffer.len(),
                state.ready,
                state.passthrough_input,
                state.pending_no_copy_input.is_some(),
            );
            let progressed = after_state != before_state;
            if !progressed && state.input_eof {
                state.eof_notified = true;
                state.eof_exhausted = true;
                if !state.input_queue.is_empty() || state.pending_no_copy_input.is_some() {
                    state.truncated_eof = true;
                }
                return;
            }
            let has_ready_chunk = state.input_queue.front().is_some_and(|front| {
                front.is_complete || state.input_eof || needed == 0 || front.bytes.len() >= needed
            });
            progressed
                && state.failed_error.is_none()
                && state.pending_no_copy_input.is_none()
                && !state.passthrough_input
                && has_ready_chunk
        };
        if !keep_going {
            return;
        }
    }
}

/// Passes one outgoing message through `framer_id`'s output handler or pass-through mode.
pub(super) fn run_layer_output(
    framer_id: Id,
    definition_id: Id,
    payload: Vec<u8>,
    caller_message: Id,
    is_complete: bool,
) -> Option<Vec<u8>> {
    let payload_len = payload.len();
    let (handler, passthrough_payload) = {
        let mut table = framer_instances()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let Some(state) = table.get_mut(&framer_id) else {
            return Some(payload);
        };
        if state.passthrough_output || state.output_handler == 0 {
            (0, Some(payload))
        } else {
            state.pending_output_message = payload;
            state.pending_output_is_complete = is_complete;
            state.wrote_output_this_call = false;
            (copy_block(state.output_handler), None)
        }
    };
    if let Some(bytes) = passthrough_payload {
        return Some(bytes);
    }
    let (message_id, owns_message) = if caller_message != 0 {
        (caller_message, false)
    } else {
        (create_message_for_definition(definition_id), true)
    };
    let invoke: extern "C" fn(usize, Id, Id, usize, bool) =
        unsafe { std::mem::transmute((*(handler as *const BlockHeader)).invoke) };
    invoke(handler, framer_id, message_id, payload_len, is_complete);
    release_block(handler);
    if owns_message && message_id != 0 {
        counted::release(message_id);
    }
    let mut table = framer_instances()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let state = table.get_mut(&framer_id)?;
    state.pending_output_message.clear();
    state.pending_output_is_complete = false;
    let emitted = state.wrote_output_this_call || !state.output_buffer.is_empty();
    state.wrote_output_this_call = false;
    emitted.then(|| std::mem::take(&mut state.output_buffer))
}

fn copy_chunk_pointer(chunk: &mut [u8], temp_buffer: *mut u8) -> *mut u8 {
    if !temp_buffer.is_null() && !chunk.is_empty() {
        unsafe { std::ptr::copy_nonoverlapping(chunk.as_ptr(), temp_buffer, chunk.len()) };
        temp_buffer
    } else if chunk.is_empty() {
        std::ptr::null_mut()
    } else {
        chunk.as_mut_ptr()
    }
}
