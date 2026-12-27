//! Poll-driven RFC 6455 WebSocket framing and message loop for `nw_connection_t`.
//!
//! Used by `super::connection_worker` for outbound and accepted plain-TCP connections whose
//! protocol stack includes `NWProtocolWebSocket`. Runs client or server handshakes unless
//! `skip_handshake` is set, frames outgoing sends with masking/opcode/close metadata, unframes
//! incoming messages with fragment reassembly, Ping/Pong, Close, and Apple metadata delivery.
//!
//! Uses `super::{connection_worker, connections, content_context, endpoints, socket_helpers,
//! support, websocket, websocket_frames, websocket_handshake}`,
//! `crate::apple_system::{host_errno, io}`, and `tungstenite`.
//!
//! Main parts, in order: limits and session state types, `run_websocket_connection`, write and
//! read frame pumps, incoming frame validation/handling, receive delivery, and shutdown helpers.

use std::collections::VecDeque;
use std::io::ErrorKind;
use std::os::unix::io::RawFd;
use std::sync::Arc;

use tungstenite::protocol::frame::coding::{Control, Data, OpCode};
use tungstenite::protocol::frame::{Frame, FrameSocket};
use tungstenite::Error as TungsteniteError;

use super::connection_worker::{
    deliver_receive_completion, deliver_send_completion, fail_connection_io, finish_worker_exit, finish_worker_failed,
    mark_ready,
};
use super::connections::ConnectionInner;
use super::content_context::create_received_context;
use super::endpoints::EndpointKind;
use super::socket_helpers::{DARWIN_ECANCELED, DARWIN_ENOTCONN};
use super::support::{create_posix_error, ERROR_DOMAIN_POSIX};
use super::websocket::{
    CLOSE_CODE_INVALID_PAYLOAD, CLOSE_CODE_MESSAGE_TOO_BIG, CLOSE_CODE_NORMAL, CLOSE_CODE_PROTOCOL_ERROR,
    OPCODE_BINARY, OPCODE_CLOSE, OPCODE_PING, OPCODE_PONG, OPCODE_TEXT,
};
use super::websocket_frames::{
    apply_xor_mask, build_outgoing_frame, build_websocket_receive_context, make_close_frame, make_pong_frame,
    parse_close_payload, protocol_failure, take_received_slice, tungstenite_error_to_darwin, FrameFailure,
    PongCallback, ReceivedWebSocketMessage, TransportStream, WebSocketOptionsSnapshot, MAX_CONTROL_PAYLOAD_BYTES,
};
use super::websocket_handshake::{perform_client_handshake, perform_server_handshake, HandshakeOutcome};
use crate::apple_system::io::apple_errno;

const POLL_IDLE_MILLISECONDS: i32 = 250;
const MAX_BUFFERED_MESSAGES: usize = 64;
const MAX_BUFFERED_BYTES: usize = 4 * 1024 * 1024;

struct QueuedControlFrame {
    frame: Frame,
    shutdown_after_write: bool,
}

struct InflightSend {
    completion: usize,
    is_final_close: bool,
    is_close_frame: bool,
}

struct WebSocketSession {
    frame_socket: FrameSocket<TransportStream>,
    is_server: bool,
    auto_reply_ping: bool,
    maximum_message_size: usize,
    has_buffered_write: bool,
    inflight_send: Option<InflightSend>,
    inflight_shutdown: bool,
    control_writes: VecDeque<QueuedControlFrame>,
    pending_pongs: VecDeque<PongCallback>,
    ready_messages: VecDeque<ReceivedWebSocketMessage>,
    ready_bytes: usize,
    incoming_fragment_opcode: Option<i32>,
    incoming_fragment_payload: Vec<u8>,
    sending_fragmented: bool,
    close_sent: bool,
    close_received: bool,
    eof_reached: bool,
}

/// Drives the WebSocket handshake (unless skipped), readiness transition, and frame I/O loop.
pub(super) fn run_websocket_connection(
    inner: &Arc<ConnectionInner>,
    stream: TransportStream,
    is_server: bool,
    options: WebSocketOptionsSnapshot,
    endpoint_kind: Option<&EndpointKind>,
    url_path: Option<String>,
) {
    let frame_socket = if options.skip_handshake {
        FrameSocket::new(stream)
    } else {
        let outcome = if is_server {
            perform_server_handshake(inner, stream, &options)
        } else {
            perform_client_handshake(inner, stream, &options, endpoint_kind, url_path.as_deref())
        };
        match outcome {
            HandshakeOutcome::Ready(socket) => socket,
            HandshakeOutcome::Cancelled => {
                finish_worker_exit(inner);
                return;
            }
            HandshakeOutcome::Failed(code) => {
                finish_worker_failed(inner, ERROR_DOMAIN_POSIX, code);
                return;
            }
        }
    };

    if is_cancelled(inner) {
        finish_worker_exit(inner);
        return;
    }

    mark_ready(inner);

    let mut session = WebSocketSession {
        frame_socket,
        is_server,
        auto_reply_ping: options.auto_reply_ping,
        maximum_message_size: options.effective_maximum_message_size(),
        has_buffered_write: false,
        inflight_send: None,
        inflight_shutdown: false,
        control_writes: VecDeque::new(),
        pending_pongs: VecDeque::new(),
        ready_messages: VecDeque::new(),
        ready_bytes: 0,
        incoming_fragment_opcode: None,
        incoming_fragment_payload: Vec::new(),
        sending_fragmented: false,
        close_sent: false,
        close_received: false,
        eof_reached: false,
    };

    session.run_loop(inner);
    session.cancel_remaining(inner);
    finish_worker_exit(inner);
}

impl WebSocketSession {
    fn run_loop(&mut self, inner: &Arc<ConnectionInner>) {
        let Some(pipe) = inner.wake_pipe.as_ref() else {
            return;
        };
        let mut try_immediate_read = true;
        let mut try_immediate_write = true;

        loop {
            self.deliver_ready_messages(inner);
            if self.eof_reached && self.ready_messages.is_empty() {
                drain_eof_receives(inner);
            }

            let (descriptor, has_pending_sends, has_pending_receives, cancelled, force_cancelled) = {
                let core = inner.core.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
                (
                    core.socket_descriptor,
                    !core.pending_sends.is_empty(),
                    !core.pending_receives.is_empty(),
                    core.cancelled,
                    core.force_cancelled,
                )
            };

            let want_write = self.has_buffered_write
                || !self.control_writes.is_empty()
                || has_pending_sends
                || self.frame_socket.get_ref().has_pending_write();
            if force_cancelled || (cancelled && !want_write) || descriptor < 0 {
                if !force_cancelled {
                    self.frame_socket.get_mut().close_transport();
                }
                break;
            }
            if self.is_over() {
                self.frame_socket.get_mut().close_transport();
                unsafe { libc::shutdown(descriptor, libc::SHUT_WR) };
                self.fail(inner, None, DARWIN_ENOTCONN);
                break;
            }

            if try_immediate_write && want_write {
                try_immediate_write = false;
                if let Err(code) = self.pump_writes(inner, descriptor) {
                    self.fail(inner, None, code);
                    break;
                }
            }

            let want_read = self.wants_socket_read(has_pending_receives);
            if try_immediate_read && want_read {
                try_immediate_read = false;
                if let Err(FrameFailure::Protocol {
                    close_code,
                    darwin_code,
                }) = self.pump_reads(inner)
                {
                    self.fail(inner, close_code, darwin_code);
                    break;
                }
                self.deliver_ready_messages(inner);
                if self.eof_reached && self.ready_messages.is_empty() {
                    drain_eof_receives(inner);
                }
                if !self.control_writes.is_empty() || self.has_buffered_write {
                    if let Err(code) = self.pump_writes(inner, descriptor) {
                        self.fail(inner, None, code);
                        break;
                    }
                }
            }

            let (has_pending_sends, has_pending_receives, cancelled, force_cancelled) = {
                let core = inner.core.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
                (
                    !core.pending_sends.is_empty(),
                    !core.pending_receives.is_empty(),
                    core.cancelled,
                    core.force_cancelled,
                )
            };
            let want_write = self.has_buffered_write
                || !self.control_writes.is_empty()
                || has_pending_sends
                || self.frame_socket.get_ref().has_pending_write();
            if force_cancelled || (cancelled && !want_write) {
                if !force_cancelled {
                    self.frame_socket.get_mut().close_transport();
                }
                break;
            }
            if self.is_over() {
                continue;
            }
            let want_read = self.wants_socket_read(has_pending_receives);
            if want_read && self.frame_socket.get_ref().has_buffered_read() {
                try_immediate_read = true;
                continue;
            }

            let mut socket_events = 0i16;
            if want_read {
                socket_events |= libc::POLLIN;
            }
            if want_write {
                socket_events |= libc::POLLOUT;
            }

            let mut entries = [
                libc::pollfd {
                    fd: descriptor,
                    events: socket_events,
                    revents: 0,
                },
                libc::pollfd {
                    fd: pipe.read_descriptor(),
                    events: libc::POLLIN,
                    revents: 0,
                },
            ];
            let count = if socket_events != 0 { 2 } else { 1 };
            let poll_pointer = if socket_events != 0 {
                entries.as_mut_ptr()
            } else {
                &mut entries[1] as *mut libc::pollfd
            };
            let ready = unsafe { libc::poll(poll_pointer, count as libc::nfds_t, POLL_IDLE_MILLISECONDS) };
            if ready < 0 {
                let host_error = unsafe { *crate::apple_system::host_errno() };
                if host_error == libc::EINTR {
                    continue;
                }
                break;
            }
            if entries[1].revents != 0 {
                pipe.drain();
                try_immediate_read = true;
                try_immediate_write = true;
            }
            if socket_events != 0 && (entries[0].revents & libc::POLLOUT != 0) {
                try_immediate_write = true;
            }
            if socket_events != 0 && (entries[0].revents & (libc::POLLIN | libc::POLLHUP | libc::POLLERR) != 0) {
                try_immediate_read = true;
            }
        }
    }

    /// Whether both ends said goodbye and the app heard everything: from then on nothing is connected.
    fn is_over(&self) -> bool {
        self.close_sent
            && self.close_received
            && self.ready_messages.is_empty()
            && self.control_writes.is_empty()
            && !self.has_buffered_write
            && !self.frame_socket.get_ref().has_pending_write()
    }

    fn wants_socket_read(&self, has_pending_receives: bool) -> bool {
        if self.eof_reached || self.close_received {
            return false;
        }
        has_pending_receives
            || (self.ready_messages.len() < MAX_BUFFERED_MESSAGES && self.ready_bytes < MAX_BUFFERED_BYTES)
    }

    fn pump_writes(&mut self, inner: &Arc<ConnectionInner>, descriptor: RawFd) -> Result<(), i32> {
        loop {
            if self.has_buffered_write || self.frame_socket.get_ref().has_pending_write() {
                match self.frame_socket.flush() {
                    Ok(()) => {
                        self.has_buffered_write = false;
                        if let Some(inflight) = self.inflight_send.take() {
                            if inflight.is_final_close || (inflight.is_close_frame && self.close_received) {
                                self.frame_socket.get_mut().close_transport();
                                unsafe { libc::shutdown(descriptor, libc::SHUT_WR) };
                            }
                            deliver_send_completion(current_queue(inner), inflight.completion, 0);
                        } else if self.inflight_shutdown {
                            self.inflight_shutdown = false;
                            self.frame_socket.get_mut().close_transport();
                            unsafe { libc::shutdown(descriptor, libc::SHUT_WR) };
                        }
                    }
                    Err(TungsteniteError::Io(io_error)) if io_error.kind() == ErrorKind::WouldBlock => return Ok(()),
                    Err(TungsteniteError::Io(io_error)) if io_error.kind() == ErrorKind::Interrupted => continue,
                    Err(error) => return Err(tungstenite_error_to_darwin(&error)),
                }
            }

            if let Some(control) = self.control_writes.pop_front() {
                match self.frame_socket.write(control.frame) {
                    Ok(()) => {
                        if control.shutdown_after_write {
                            unsafe { libc::shutdown(descriptor, libc::SHUT_WR) };
                        }
                        continue;
                    }
                    Err(TungsteniteError::Io(io_error)) if io_error.kind() == ErrorKind::WouldBlock => {
                        self.has_buffered_write = true;
                        self.inflight_shutdown = control.shutdown_after_write;
                        return Ok(());
                    }
                    Err(error) => return Err(tungstenite_error_to_darwin(&error)),
                }
            }

            let (next_send, queue) = {
                let mut core = inner.core.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
                let Some(send) = core.pending_sends.pop_front() else {
                    return Ok(());
                };
                (send, core.queue)
            };

            if self.close_sent {
                let code = apple_errno(libc::EPIPE);
                deliver_send_completion(queue, next_send.completion, create_posix_error(code));
                if let Some(callback) = next_send.websocket.and_then(|metadata| metadata.pong_callback) {
                    callback.deliver(create_posix_error(code));
                }
                continue;
            }

            let prepared = match build_outgoing_frame(next_send, self.is_server, &mut self.sending_fragmented) {
                Ok(built) => built,
                Err((completion, pong_callback, darwin_code)) => {
                    deliver_send_completion(queue, completion, create_posix_error(darwin_code));
                    if let Some(callback) = pong_callback {
                        callback.deliver(create_posix_error(darwin_code));
                    }
                    continue;
                }
            };

            if let Some(callback) = prepared.pong_callback {
                self.pending_pongs.push_back(callback);
            }
            if prepared.is_close_frame {
                self.close_sent = true;
            }

            match self.frame_socket.write(prepared.wire_frame) {
                Ok(()) => {
                    if prepared.is_final_close || (prepared.is_close_frame && self.close_received) {
                        unsafe { libc::shutdown(descriptor, libc::SHUT_WR) };
                    }
                    deliver_send_completion(queue, prepared.completion, 0);
                }
                Err(TungsteniteError::Io(io_error)) if io_error.kind() == ErrorKind::WouldBlock => {
                    self.has_buffered_write = true;
                    self.inflight_send = Some(InflightSend {
                        completion: prepared.completion,
                        is_final_close: prepared.is_final_close,
                        is_close_frame: prepared.is_close_frame,
                    });
                    return Ok(());
                }
                Err(error) => {
                    self.inflight_send = Some(InflightSend {
                        completion: prepared.completion,
                        is_final_close: prepared.is_final_close,
                        is_close_frame: prepared.is_close_frame,
                    });
                    return Err(tungstenite_error_to_darwin(&error));
                }
            }
        }
    }

    fn pump_reads(&mut self, inner: &Arc<ConnectionInner>) -> Result<(), FrameFailure> {
        loop {
            let has_pending_receives = !inner
                .core
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .pending_receives
                .is_empty();
            if !self.wants_socket_read(has_pending_receives) {
                return Ok(());
            }
            match self.frame_socket.read(Some(self.maximum_message_size)) {
                Ok(Some(frame)) => {
                    self.handle_incoming_frame(frame)?;
                    self.deliver_ready_messages(inner);
                }
                Ok(None) => {
                    self.eof_reached = true;
                    if self.incoming_fragment_opcode.is_some() {
                        return Err(FrameFailure::Protocol {
                            close_code: None,
                            darwin_code: apple_errno(libc::ECONNRESET),
                        });
                    }
                    return Ok(());
                }
                Err(TungsteniteError::Io(io_error)) if io_error.kind() == ErrorKind::WouldBlock => return Ok(()),
                Err(TungsteniteError::Io(io_error)) if io_error.kind() == ErrorKind::Interrupted => continue,
                Err(TungsteniteError::Io(io_error)) => {
                    let host_code = io_error.raw_os_error().unwrap_or(libc::EIO);
                    return Err(FrameFailure::Protocol {
                        close_code: None,
                        darwin_code: apple_errno(host_code),
                    });
                }
                Err(TungsteniteError::Capacity(_)) => {
                    return Err(protocol_failure(CLOSE_CODE_MESSAGE_TOO_BIG, libc::EMSGSIZE));
                }
                Err(_) => return Err(protocol_failure(CLOSE_CODE_PROTOCOL_ERROR, libc::EPROTO)),
            }
        }
    }

    fn handle_incoming_frame(&mut self, frame: Frame) -> Result<(), FrameFailure> {
        let header = frame.header().clone();
        if header.rsv1 || header.rsv2 || header.rsv3 {
            return Err(protocol_failure(CLOSE_CODE_PROTOCOL_ERROR, libc::EPROTO));
        }

        let mut payload = frame.into_payload().to_vec();
        if self.is_server {
            let Some(mask) = header.mask else {
                return Err(protocol_failure(CLOSE_CODE_PROTOCOL_ERROR, libc::EPROTO));
            };
            apply_xor_mask(&mut payload, mask);
        } else if header.mask.is_some() {
            return Err(protocol_failure(CLOSE_CODE_PROTOCOL_ERROR, libc::EPROTO));
        }

        if matches!(header.opcode, OpCode::Control(_))
            && (!header.is_final || payload.len() > MAX_CONTROL_PAYLOAD_BYTES)
        {
            return Err(protocol_failure(CLOSE_CODE_PROTOCOL_ERROR, libc::EPROTO));
        }

        match header.opcode {
            OpCode::Data(Data::Text) | OpCode::Data(Data::Binary) => {
                if self.incoming_fragment_opcode.is_some() {
                    return Err(protocol_failure(CLOSE_CODE_PROTOCOL_ERROR, libc::EPROTO));
                }
                if payload.len() > self.maximum_message_size {
                    return Err(protocol_failure(CLOSE_CODE_MESSAGE_TOO_BIG, libc::EMSGSIZE));
                }
                let opcode = if matches!(header.opcode, OpCode::Data(Data::Text)) {
                    OPCODE_TEXT
                } else {
                    OPCODE_BINARY
                };
                if header.is_final {
                    if opcode == OPCODE_TEXT && std::str::from_utf8(&payload).is_err() {
                        return Err(protocol_failure(CLOSE_CODE_INVALID_PAYLOAD, libc::EPROTO));
                    }
                    self.push_ready_message(opcode, CLOSE_CODE_NORMAL, payload, false);
                } else {
                    self.incoming_fragment_opcode = Some(opcode);
                    self.incoming_fragment_payload = payload;
                }
            }
            OpCode::Data(Data::Continue) => {
                if self.incoming_fragment_opcode.is_none() {
                    return Err(protocol_failure(CLOSE_CODE_PROTOCOL_ERROR, libc::EPROTO));
                }
                if self.incoming_fragment_payload.len().saturating_add(payload.len()) > self.maximum_message_size {
                    return Err(protocol_failure(CLOSE_CODE_MESSAGE_TOO_BIG, libc::EMSGSIZE));
                }
                self.incoming_fragment_payload.extend_from_slice(&payload);
                if header.is_final {
                    let opcode = self.incoming_fragment_opcode.take().unwrap();
                    let joined = std::mem::take(&mut self.incoming_fragment_payload);
                    if opcode == OPCODE_TEXT && std::str::from_utf8(&joined).is_err() {
                        return Err(protocol_failure(CLOSE_CODE_INVALID_PAYLOAD, libc::EPROTO));
                    }
                    self.push_ready_message(opcode, CLOSE_CODE_NORMAL, joined, false);
                }
            }
            OpCode::Control(Control::Ping) => {
                if self.auto_reply_ping && !self.close_sent {
                    self.control_writes.push_back(QueuedControlFrame {
                        frame: make_pong_frame(payload.clone(), self.is_server),
                        shutdown_after_write: false,
                    });
                }
                // The app hears of it either way, as on an iPhone.
                self.push_ready_message(OPCODE_PING, CLOSE_CODE_NORMAL, payload, false);
            }
            OpCode::Control(Control::Pong) => {
                if let Some(callback) = self.pending_pongs.pop_front() {
                    callback.deliver(0);
                }
                self.push_ready_message(OPCODE_PONG, CLOSE_CODE_NORMAL, payload, false);
            }
            OpCode::Control(Control::Close) => {
                let (close_code, reason) = parse_close_payload(&payload)?;
                self.close_received = true;
                if !self.close_sent {
                    self.close_sent = true;
                    self.control_writes.push_back(QueuedControlFrame {
                        frame: make_close_frame(payload, self.is_server),
                        shutdown_after_write: true,
                    });
                }
                self.push_ready_message(OPCODE_CLOSE, close_code, reason, true);
            }
            OpCode::Data(Data::Reserved(_)) | OpCode::Control(Control::Reserved(_)) => {
                return Err(protocol_failure(CLOSE_CODE_PROTOCOL_ERROR, libc::EPROTO));
            }
        }
        Ok(())
    }

    fn push_ready_message(&mut self, opcode: i32, close_code: u16, payload: Vec<u8>, is_final_context: bool) {
        self.ready_bytes = self.ready_bytes.saturating_add(payload.len());
        self.ready_messages.push_back(ReceivedWebSocketMessage {
            opcode,
            close_code,
            payload,
            offset: 0,
            is_final_context,
        });
    }

    fn deliver_ready_messages(&mut self, inner: &Arc<ConnectionInner>) {
        loop {
            if self.ready_messages.is_empty() {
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

            let delivered = take_received_slice(&mut self.ready_messages, &mut self.ready_bytes, &request);
            let context = build_websocket_receive_context(
                delivered.opcode,
                delivered.close_code,
                delivered.is_final_context,
                calculate_receive_time,
                service_class,
            );
            deliver_receive_completion(
                queue,
                request.completion,
                delivered.data,
                context,
                delivered.is_complete,
                0,
            );
        }
    }

    fn fail(&mut self, inner: &Arc<ConnectionInner>, close_code: Option<u16>, darwin_code: i32) {
        if let Some(code) = close_code {
            if !self.close_sent && !self.has_buffered_write {
                self.close_sent = true;
                let _ = self
                    .frame_socket
                    .write(make_close_frame(code.to_be_bytes().to_vec(), self.is_server));
            }
        }
        let queue = current_queue(inner);
        if let Some(inflight) = self.inflight_send.take() {
            deliver_send_completion(queue, inflight.completion, create_posix_error(darwin_code));
        }
        while let Some(callback) = self.pending_pongs.pop_front() {
            callback.deliver(create_posix_error(darwin_code));
        }
        fail_connection_io(inner, darwin_code);
    }

    fn cancel_remaining(&mut self, inner: &Arc<ConnectionInner>) {
        let queue = current_queue(inner);
        if let Some(inflight) = self.inflight_send.take() {
            deliver_send_completion(queue, inflight.completion, create_posix_error(DARWIN_ECANCELED));
        }
        while let Some(callback) = self.pending_pongs.pop_front() {
            callback.deliver(create_posix_error(DARWIN_ECANCELED));
        }
    }
}

fn drain_eof_receives(inner: &Arc<ConnectionInner>) {
    let (queue, pending) = {
        let mut core = inner.core.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        core.eof_reached = true;
        (core.queue, std::mem::take(&mut core.pending_receives))
    };
    for request in pending {
        let context = create_received_context(true, Vec::new());
        deliver_receive_completion(queue, request.completion, None, context, true, 0);
    }
}

fn current_queue(inner: &Arc<ConnectionInner>) -> usize {
    inner.core.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).queue
}

fn is_cancelled(inner: &Arc<ConnectionInner>) -> bool {
    inner
        .core
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .cancelled
}
