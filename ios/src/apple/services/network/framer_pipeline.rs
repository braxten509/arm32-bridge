//! Connection-level `nw_framer` event loop connecting `FramerStack` to `FramerTransport`.
//!
//! Used by `super::{connection_worker, tls_transport}` whenever a connection's protocol stack
//! includes one or more `NWProtocolFramer` layers. Drives startup before `mark_ready`, sends,
//! receives honoring `minimum_incomplete_length` and `nw_content_context_t` metadata, wakeups,
//! async blocks, failures, and graceful shutdown.
//!
//! Uses `super::{connection_worker, connections, content_context, endpoints, framer_stack,
//! framer_transport, protocols, socket_helpers, support}`, `crate::apple::shared::counted`,
//! `crate::apple_objects::runtime::Id`, and `crate::apple_system::{io, mach}`.
//!
//! Main parts, in order: re-exported `FramerTransport`, `run_framed_connection`, send/receive
//! delivery helpers, and failure/timeout helpers.

use std::collections::VecDeque;
use std::sync::Arc;
use std::time::Instant;

use super::connection_worker::{
    deliver_receive_completion, deliver_send_completion, fail_connection_io, finish_worker_exit, finish_worker_failed,
    mark_ready,
};
use super::connections::{ConnectionInner, PendingReceive};
use super::content_context::create_received_context;
use super::endpoints::create_endpoint_from_socket_address;
use super::framer_stack::{FramerStack, ReadyFramedMessage};
pub(super) use super::framer_transport::FramerTransport;
use super::framer_transport::{
    enqueue_app_send_wire, enqueue_wire_chunks, fail_all_outgoing_completions, flush_transport,
    has_pending_transport_write, is_datagram_transport, poll_transport_or_wake, pump_transport_read,
    transport_has_buffered_read, OutgoingDatagram, OutgoingStream,
};
use super::protocols::{allocate_metadata, IpMetadataState, ProtocolKind, ProtocolMetadataState, RetainedFramerOption};
use super::socket_helpers::DARWIN_ECANCELED;
use super::support::{create_posix_error, ERROR_DOMAIN_POSIX};
use crate::apple::shared::counted;
use crate::apple_objects::runtime::Id;
use crate::apple_system::io::apple_errno;
use crate::apple_system::mach;

const POLL_IDLE_MILLISECONDS: i32 = 250;

/// Runs the complete `nw_framer` startup, I/O, wakeup, stop, and cleanup loop for `inner`.
pub(super) fn run_framed_connection(inner: &Arc<ConnectionInner>, mut transport: FramerTransport) {
    let Some(pipe) = inner.wake_pipe.as_ref() else {
        finish_worker_exit(inner);
        return;
    };
    let (specs, parameters_id, local_endpoint, remote_endpoint, queue) = build_stack_inputs(inner);
    let mut stack = FramerStack::new(
        inner.clone(),
        &specs,
        parameters_id,
        local_endpoint,
        remote_endpoint,
        queue,
    );
    release_stack_inputs(parameters_id, local_endpoint, remote_endpoint, queue);

    let mut outgoing_stream = OutgoingStream::new();
    let mut outgoing_datagrams: VecDeque<OutgoingDatagram> = VecDeque::new();
    let mut connection_marked_ready = false;
    let mut transport_eof = false;
    let mut stopped_for_cancel = false;

    loop {
        let mut produced_wire = Vec::new();
        stack.advance_startup(&mut produced_wire);
        stack.run_async_and_wakeups(&mut produced_wire);
        stack.advance_startup(&mut produced_wire);
        enqueue_wire_chunks(&transport, produced_wire, &mut outgoing_stream, &mut outgoing_datagrams);

        if let Some(error_code) = stack.first_failure() {
            let darwin_code = normalize_framer_error(error_code);
            fail_all_outgoing_completions(&mut outgoing_stream, &mut outgoing_datagrams, darwin_code);
            finish_framed_failure(inner, &mut stack, connection_marked_ready, darwin_code);
            return;
        }

        if !connection_marked_ready && stack.is_all_ready() {
            connection_marked_ready = true;
            mark_ready(inner);
        }

        let (has_pending_sends, cancelled, force_cancelled) = {
            let core = inner.core.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            (!core.pending_sends.is_empty(), core.cancelled, core.force_cancelled)
        };
        if force_cancelled {
            fail_all_outgoing_completions(&mut outgoing_stream, &mut outgoing_datagrams, DARWIN_ECANCELED);
            break;
        }
        if cancelled && (!connection_marked_ready || !has_pending_sends) && !stopped_for_cancel {
            if !connection_marked_ready {
                fail_queued_sends(inner, DARWIN_ECANCELED);
            }
            stopped_for_cancel = true;
            let mut stop_wire = Vec::new();
            stack.stop_all(&mut stop_wire);
            enqueue_wire_chunks(&transport, stop_wire, &mut outgoing_stream, &mut outgoing_datagrams);
            if !is_datagram_transport(&transport) {
                outgoing_stream.pending_final_shutdown = true;
            }
            let _ = flush_transport(&mut transport, &mut outgoing_stream, &mut outgoing_datagrams);
        }
        if stopped_for_cancel && !has_pending_transport_write(&transport, &outgoing_stream, &outgoing_datagrams) {
            break;
        }

        if connection_marked_ready && has_pending_sends {
            pump_app_sends(
                inner,
                &transport,
                &mut stack,
                &mut outgoing_stream,
                &mut outgoing_datagrams,
            );
        }

        if let Err(code) = flush_transport(&mut transport, &mut outgoing_stream, &mut outgoing_datagrams) {
            fail_all_outgoing_completions(&mut outgoing_stream, &mut outgoing_datagrams, code);
            finish_framed_failure(inner, &mut stack, connection_marked_ready, code);
            return;
        }

        let allow_read = !transport_eof && (is_datagram_transport(&transport) || !stack.is_inbound_at_cap());
        if allow_read {
            let mut input_wire = Vec::new();
            match pump_transport_read(&mut transport, &mut stack, &mut transport_eof, &mut input_wire) {
                Ok(()) => {
                    enqueue_wire_chunks(&transport, input_wire, &mut outgoing_stream, &mut outgoing_datagrams);
                    if let Err(code) = flush_transport(&mut transport, &mut outgoing_stream, &mut outgoing_datagrams) {
                        fail_all_outgoing_completions(&mut outgoing_stream, &mut outgoing_datagrams, code);
                        finish_framed_failure(inner, &mut stack, connection_marked_ready, code);
                        return;
                    }
                }
                Err(code) => {
                    fail_all_outgoing_completions(&mut outgoing_stream, &mut outgoing_datagrams, code);
                    finish_framed_failure(inner, &mut stack, connection_marked_ready, code);
                    return;
                }
            }
        }

        if connection_marked_ready {
            deliver_ready_messages(inner, &mut stack);
            if stack.eof_propagated && stack.ready_messages.is_empty() {
                drain_eof_receives(inner, stack.truncated_eof);
            }
        }

        if let Some(error_code) = stack.first_failure() {
            let darwin_code = normalize_framer_error(error_code);
            fail_all_outgoing_completions(&mut outgoing_stream, &mut outgoing_datagrams, darwin_code);
            finish_framed_failure(inner, &mut stack, connection_marked_ready, darwin_code);
            return;
        }

        let (has_pending_sends, cancelled, force_cancelled) = {
            let core = inner.core.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            (!core.pending_sends.is_empty(), core.cancelled, core.force_cancelled)
        };
        if force_cancelled {
            fail_all_outgoing_completions(&mut outgoing_stream, &mut outgoing_datagrams, DARWIN_ECANCELED);
            break;
        }
        let want_read = !transport_eof && (is_datagram_transport(&transport) || !stack.is_inbound_at_cap());
        if (!connection_marked_ready && stack.is_all_ready())
            || (connection_marked_ready && has_pending_sends)
            || (want_read && transport_has_buffered_read(&transport))
            || (cancelled && (!connection_marked_ready || !has_pending_sends) && !stopped_for_cancel)
        {
            continue;
        }
        if stopped_for_cancel && !has_pending_transport_write(&transport, &outgoing_stream, &outgoing_datagrams) {
            break;
        }

        let want_write = has_pending_transport_write(&transport, &outgoing_stream, &outgoing_datagrams);
        let timeout_millis = compute_poll_timeout_millis(stack.next_wakeup_deadline());
        poll_transport_or_wake(
            &transport,
            pipe.read_descriptor(),
            want_read,
            want_write,
            timeout_millis,
        );
        pipe.drain();
    }

    fail_all_outgoing_completions(&mut outgoing_stream, &mut outgoing_datagrams, DARWIN_ECANCELED);
    stack.cleanup_all();
    finish_worker_exit(inner);
}

fn normalize_framer_error(error_code: i32) -> i32 {
    if error_code != 0 {
        error_code
    } else {
        apple_errno(libc::ECONNABORTED)
    }
}

fn finish_framed_failure(
    inner: &Arc<ConnectionInner>,
    stack: &mut FramerStack,
    connection_marked_ready: bool,
    darwin_code: i32,
) {
    stack.cleanup_all();
    if connection_marked_ready {
        fail_connection_io(inner, darwin_code);
        finish_worker_exit(inner);
    } else {
        finish_worker_failed(inner, ERROR_DOMAIN_POSIX, darwin_code);
    }
}

fn build_stack_inputs(inner: &Arc<ConnectionInner>) -> (Vec<Arc<RetainedFramerOption>>, Id, Id, Id, usize) {
    let core = inner.core.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let specs = core.parameters.stack.framers.clone();
    let parameters_id = core.parameters.handle.as_ref().map_or(0, |handle| {
        if handle.0 != 0 {
            counted::retain(handle.0);
        }
        handle.0
    });
    let local_endpoint = core.local_address.map_or(0, create_endpoint_from_socket_address);
    let remote_endpoint = if let Some(address) = core.remote_address {
        create_endpoint_from_socket_address(address)
    } else if core.endpoint != 0 {
        counted::retain(core.endpoint);
        core.endpoint
    } else {
        0
    };
    let queue = core.queue;
    if queue != 0 {
        counted::retain(queue);
    }
    (specs, parameters_id, local_endpoint, remote_endpoint, queue)
}

fn release_stack_inputs(parameters_id: Id, local_endpoint: Id, remote_endpoint: Id, queue: usize) {
    for object in [parameters_id, local_endpoint, remote_endpoint, queue] {
        if object != 0 {
            counted::release(object);
        }
    }
}

fn fail_queued_sends(inner: &Arc<ConnectionInner>, darwin_code: i32) {
    let (queue, pending) = {
        let mut core = inner.core.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        (core.queue, std::mem::take(&mut core.pending_sends))
    };
    for send in pending {
        deliver_send_completion(queue, send.completion, create_posix_error(darwin_code));
    }
}

fn pump_app_sends(
    inner: &Arc<ConnectionInner>,
    transport: &FramerTransport,
    stack: &mut FramerStack,
    outgoing_stream: &mut OutgoingStream,
    outgoing_datagrams: &mut VecDeque<OutgoingDatagram>,
) {
    loop {
        let (send, queue) = {
            let mut core = inner.core.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            let Some(next) = core.pending_sends.pop_front() else {
                return;
            };
            (next, core.queue)
        };
        let mut extra_wire = Vec::new();
        let send_wire = stack.frame_application_send(
            send.bytes.clone(),
            send.is_complete,
            &send.framer_messages.0,
            &mut extra_wire,
        );
        enqueue_wire_chunks(transport, extra_wire, outgoing_stream, outgoing_datagrams);
        if let Some(code) = stack.first_failure() {
            deliver_send_completion(queue, send.completion, create_posix_error(normalize_framer_error(code)));
            return;
        }
        enqueue_app_send_wire(
            transport,
            send_wire,
            queue,
            send.completion,
            send.is_final_close,
            outgoing_stream,
            outgoing_datagrams,
        );
    }
}

fn deliver_ready_messages(inner: &Arc<ConnectionInner>, stack: &mut FramerStack) {
    loop {
        if stack.ready_messages.is_empty() {
            return;
        }
        let front_spec = {
            let core = inner.core.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            core.pending_receives
                .front()
                .map(|front| (front.is_message, front.minimum_length))
        };
        let Some((is_message, minimum_length)) = front_spec else {
            return;
        };
        if !can_satisfy_receive(&stack.ready_messages, is_message, minimum_length, stack.eof_propagated) {
            return;
        }
        let (request, queue, calculate_receive_time, service_class) = {
            let mut core = inner.core.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            let Some(request) = core.pending_receives.pop_front() else {
                return;
            };
            (
                request,
                core.queue,
                core.parameters.stack.ip_options.calculate_receive_time,
                core.parameters.service_class,
            )
        };
        let (payload, mut metadata, mut is_complete) = take_message_for_request(&mut stack.ready_messages, &request);
        let truncated_end = stack.eof_propagated && stack.ready_messages.is_empty() && !is_complete;
        if truncated_end {
            is_complete = true;
        }
        if calculate_receive_time {
            let ip_metadata = allocate_metadata(ProtocolMetadataState::Ip(IpMetadataState {
                ecn_flag: 0,
                service_class,
                receive_time: mach::now_nanos(),
            }));
            if ip_metadata != 0 {
                metadata.push((ProtocolKind::Ip, ip_metadata));
            }
        }
        let context = create_received_context(truncated_end, metadata);
        let error = if truncated_end && stack.truncated_eof {
            create_posix_error(apple_errno(libc::ECONNRESET))
        } else {
            0
        };
        deliver_receive_completion(queue, request.completion, Some(payload), context, is_complete, error);
    }
}

fn can_satisfy_receive(
    messages: &VecDeque<ReadyFramedMessage>,
    is_message: bool,
    minimum_length: usize,
    eof_propagated: bool,
) -> bool {
    if eof_propagated {
        return true;
    }
    if is_message {
        return messages.iter().any(|message| message.is_complete);
    }
    let mut available = 0usize;
    for chunk in messages {
        available = available.saturating_add(chunk.bytes.len().saturating_sub(chunk.offset));
        if available >= minimum_length || chunk.is_complete {
            return true;
        }
    }
    false
}

fn take_message_for_request(
    messages: &mut VecDeque<ReadyFramedMessage>,
    request: &PendingReceive,
) -> (Vec<u8>, Vec<(ProtocolKind, Id)>, bool) {
    let max_bytes = if request.is_message || request.maximum_length == 0 {
        usize::MAX
    } else {
        request.maximum_length
    };
    let mut combined_bytes = Vec::new();
    let mut combined_metadata = Vec::new();
    let mut is_complete = false;
    while let Some(front) = messages.front_mut() {
        let available = front.bytes.len().saturating_sub(front.offset);
        let remaining_room = max_bytes.saturating_sub(combined_bytes.len());
        let take = available.min(remaining_room);
        combined_bytes.extend_from_slice(&front.bytes[front.offset..front.offset + take]);
        front.offset += take;
        let finished_chunk = front.offset >= front.bytes.len();
        if finished_chunk {
            let mut removed = messages.pop_front().unwrap();
            if combined_metadata.is_empty() {
                combined_metadata = std::mem::take(&mut removed.metadata);
            }
            if removed.is_complete {
                is_complete = true;
                break;
            }
        } else {
            if combined_metadata.is_empty() {
                combined_metadata = front
                    .metadata
                    .iter()
                    .map(|&(kind, metadata_id)| {
                        if metadata_id != 0 {
                            counted::retain(metadata_id);
                        }
                        (kind, metadata_id)
                    })
                    .collect();
            }
            break;
        }
        if combined_bytes.len() >= max_bytes {
            break;
        }
    }
    (combined_bytes, combined_metadata, is_complete)
}

fn compute_poll_timeout_millis(wakeup_deadline: Option<Instant>) -> i32 {
    let Some(deadline) = wakeup_deadline else {
        return POLL_IDLE_MILLISECONDS;
    };
    let remaining = deadline.saturating_duration_since(Instant::now()).as_millis();
    remaining.min(POLL_IDLE_MILLISECONDS as u128) as i32
}

fn drain_eof_receives(inner: &Arc<ConnectionInner>, truncated_eof: bool) {
    let (queue, pending) = {
        let mut core = inner.core.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        core.eof_reached = true;
        (core.queue, std::mem::take(&mut core.pending_receives))
    };
    for request in pending {
        let context = create_received_context(true, Vec::new());
        let error = if truncated_eof {
            create_posix_error(apple_errno(libc::ECONNRESET))
        } else {
            0
        };
        deliver_receive_completion(queue, request.completion, None, context, true, error);
    }
}
