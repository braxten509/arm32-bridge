//! Shared WebSocket snapshot types, non-blocking socket adapter, and RFC 6455 frame helpers.
//!
//! Used by `super::{connections, protocols, websocket, websocket_handshake, websocket_transport}`
//! to hold owned option snapshots and Pong callbacks, adapt non-blocking socket descriptors for
//! `tungstenite::protocol::frame::FrameSocket`, and build/validate WebSocket wire frames.
//!
//! Uses `super::{connections, content_context, protocols, socket_helpers, support, websocket}`,
//! `crate::apple::shared::counted`, `crate::apple_objects::runtime::Id`,
//! `crate::apple_system::{host_errno, io, mach}`, and `tungstenite`.
//!
//! Main parts, in order: `ClientRequestHandler`/`WebSocketOptionsSnapshot`/`PongCallback`,
//! `NonBlockingSocket`, connection/context metadata helpers, outgoing/incoming frame helpers,
//! and masking/error helpers.

use std::io::{self, Read, Write};
use std::os::unix::io::RawFd;
use std::sync::Arc;

use tungstenite::protocol::frame::coding::{CloseCode, Control, Data, OpCode};
use tungstenite::protocol::frame::{Frame, FrameHeader};
use tungstenite::Error as TungsteniteError;

use super::connections::{PendingReceive, PendingSend};
use super::content_context::{copy_context_metadata, create_received_context};
use super::protocols::{allocate_metadata, IpMetadataState, ProtocolKind, ProtocolMetadataState};
use super::socket_helpers::DARWIN_EINVAL;
use super::support::{dispatch_closure, release_block};
use super::tls_transport::NonBlockingTlsSocket;
use super::websocket::{
    create_ws_metadata, extract_ws_send_metadata, CLOSE_CODE_INVALID_PAYLOAD, CLOSE_CODE_NORMAL,
    CLOSE_CODE_NO_STATUS_RECEIVED, CLOSE_CODE_PROTOCOL_ERROR, DEFAULT_MAXIMUM_MESSAGE_SIZE, OPCODE_BINARY,
    OPCODE_CLOSE, OPCODE_CONTINUATION, OPCODE_INVALID, OPCODE_PING, OPCODE_PONG, OPCODE_TEXT,
};
use crate::apple::shared::counted;
use crate::apple_objects::runtime::Id;
use crate::apple_system::io::apple_errno;
use crate::apple_system::mach::{self, BlockHeader};

pub(super) const MAX_CONTROL_PAYLOAD_BYTES: usize = 125;

/// Owned server-side handshake decision block and dispatch queue shared across accepted connections.
pub(super) struct ClientRequestHandler {
    pub(super) queue: usize,
    pub(super) handler: usize,
}

impl Drop for ClientRequestHandler {
    fn drop(&mut self) {
        if self.queue != 0 {
            counted::release(self.queue);
        }
        release_block(self.handler);
    }
}

/// Snapshot of configured `nw_ws_create_options` carried into connection and listener workers.
#[derive(Clone)]
pub(super) struct WebSocketOptionsSnapshot {
    pub(super) auto_reply_ping: bool,
    pub(super) skip_handshake: bool,
    pub(super) maximum_message_size: usize,
    pub(super) additional_headers: Vec<(String, String)>,
    pub(super) subprotocols: Vec<String>,
    pub(super) client_request_handler: Option<Arc<ClientRequestHandler>>,
}

impl WebSocketOptionsSnapshot {
    /// Returns the configured message limit, or Apple's 1 MiB default when zero.
    pub(super) fn effective_maximum_message_size(&self) -> usize {
        if self.maximum_message_size > 0 {
            self.maximum_message_size
        } else {
            DEFAULT_MAXIMUM_MESSAGE_SIZE
        }
    }
}

/// Owned Pong completion handler attached to an outgoing Ping message's WebSocket metadata.
pub(super) struct PongCallback {
    pub(super) queue: usize,
    pub(super) handler: usize,
}

impl PongCallback {
    /// Dispatches the Pong handler block on its target queue and releases owned handles.
    pub(super) fn deliver(mut self, error: Id) {
        let queue = std::mem::replace(&mut self.queue, 0);
        let handler = std::mem::replace(&mut self.handler, 0);
        if handler == 0 {
            if queue != 0 {
                counted::release(queue);
            }
            if error != 0 {
                counted::release(error);
            }
            return;
        }
        dispatch_closure(queue, move || {
            let invoke: extern "C" fn(usize, Id) =
                unsafe { std::mem::transmute((*(handler as *const BlockHeader)).invoke) };
            invoke(handler, error);
            if error != 0 {
                counted::release(error);
            }
            release_block(handler);
        });
        if queue != 0 {
            counted::release(queue);
        }
    }
}

impl Drop for PongCallback {
    fn drop(&mut self) {
        if self.queue != 0 {
            counted::release(self.queue);
        }
        release_block(self.handler);
    }
}

/// Extracted WebSocket send metadata attached to a queued `nw_connection_send` entry.
pub(super) struct WebSocketSendMetadata {
    pub(super) opcode: i32,
    pub(super) close_code: u16,
    pub(super) pong_callback: Option<PongCallback>,
}

/// Unified non-blocking stream over plain TCP or TLS for WebSocket handshakes and framing.
pub(super) enum TransportStream {
    Plain(NonBlockingSocket),
    Tls(Box<NonBlockingTlsSocket>),
}

impl TransportStream {
    pub(super) fn descriptor(&self) -> RawFd {
        match self {
            TransportStream::Plain(socket) => socket.descriptor,
            TransportStream::Tls(socket) => socket.descriptor(),
        }
    }

    pub(super) fn has_pending_write(&self) -> bool {
        match self {
            TransportStream::Plain(_) => false,
            TransportStream::Tls(socket) => socket.has_pending_encrypted(),
        }
    }

    pub(super) fn has_buffered_read(&self) -> bool {
        match self {
            TransportStream::Plain(_) => false,
            TransportStream::Tls(socket) => socket.has_buffered_plain(),
        }
    }

    pub(super) fn close_transport(&mut self) {
        if let TransportStream::Tls(socket) = self {
            let _ = socket.close_tls();
        }
    }
}

impl Read for TransportStream {
    fn read(&mut self, output: &mut [u8]) -> io::Result<usize> {
        match self {
            TransportStream::Plain(socket) => socket.read(output),
            TransportStream::Tls(socket) => socket.read(output),
        }
    }
}

impl Write for TransportStream {
    fn write(&mut self, input: &[u8]) -> io::Result<usize> {
        match self {
            TransportStream::Plain(socket) => socket.write(input),
            TransportStream::Tls(socket) => socket.write(input),
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        match self {
            TransportStream::Plain(socket) => socket.flush(),
            TransportStream::Tls(socket) => socket.flush(),
        }
    }
}

/// Thin `Read`/`Write` adapter over a non-blocking TCP socket descriptor for `FrameSocket`.
pub(super) struct NonBlockingSocket {
    descriptor: RawFd,
}

impl NonBlockingSocket {
    /// Wraps an already-connected non-blocking TCP socket descriptor.
    pub(super) fn new(descriptor: RawFd) -> Self {
        Self { descriptor }
    }
}

impl Read for NonBlockingSocket {
    fn read(&mut self, output: &mut [u8]) -> io::Result<usize> {
        let count = unsafe {
            libc::recv(
                self.descriptor,
                output.as_mut_ptr() as *mut libc::c_void,
                output.len(),
                libc::MSG_DONTWAIT,
            )
        };
        if count < 0 {
            let host_error = unsafe { *crate::apple_system::host_errno() };
            return Err(io::Error::from_raw_os_error(host_error));
        }
        Ok(count as usize)
    }
}

impl Write for NonBlockingSocket {
    fn write(&mut self, input: &[u8]) -> io::Result<usize> {
        let count = unsafe {
            libc::send(
                self.descriptor,
                input.as_ptr() as *const libc::c_void,
                input.len(),
                libc::MSG_DONTWAIT | libc::MSG_NOSIGNAL,
            )
        };
        if count < 0 {
            let host_error = unsafe { *crate::apple_system::host_errno() };
            return Err(io::Error::from_raw_os_error(host_error));
        }
        Ok(count as usize)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// Prepared wire frame and ownership handles produced from one queued `PendingSend`.
pub(super) struct PreparedOutgoingFrame {
    pub(super) wire_frame: Frame,
    pub(super) completion: usize,
    pub(super) is_final_close: bool,
    pub(super) is_close_frame: bool,
    pub(super) pong_callback: Option<PongCallback>,
}

/// Fatal WebSocket framing error carrying an optional Close status code and Darwin POSIX errno.
pub(super) enum FrameFailure {
    Protocol { close_code: Option<u16>, darwin_code: i32 },
}

/// Complete reassembled WebSocket message queued for delivery to `nw_connection_receive*`.
pub(super) struct ReceivedWebSocketMessage {
    pub(super) opcode: i32,
    pub(super) close_code: u16,
    pub(super) payload: Vec<u8>,
    pub(super) offset: usize,
    pub(super) is_final_context: bool,
}

/// One receive slice popped from `ready_messages` to satisfy a queued `PendingReceive`.
pub(super) struct DeliveredSlice {
    pub(super) opcode: i32,
    pub(super) close_code: u16,
    pub(super) data: Option<Vec<u8>>,
    pub(super) is_complete: bool,
    pub(super) is_final_context: bool,
}

/// Pops or slices the front `ReceivedWebSocketMessage` to satisfy `request`, updating `ready_bytes`.
pub(super) fn take_received_slice(
    ready_messages: &mut std::collections::VecDeque<ReceivedWebSocketMessage>,
    ready_bytes: &mut usize,
    request: &PendingReceive,
) -> DeliveredSlice {
    if request.is_message {
        let message = ready_messages.pop_front().unwrap();
        *ready_bytes = ready_bytes.saturating_sub(message.payload.len());
        let slice = if message.offset == 0 {
            message.payload
        } else {
            message.payload[message.offset..].to_vec()
        };
        let data = if message.opcode == OPCODE_CLOSE && slice.is_empty() {
            None
        } else {
            Some(slice)
        };
        return DeliveredSlice {
            opcode: message.opcode,
            close_code: message.close_code,
            data,
            is_complete: true,
            is_final_context: message.is_final_context,
        };
    }
    let front = ready_messages.front_mut().unwrap();
    let available = front.payload.len().saturating_sub(front.offset);
    let take = if request.maximum_length > 0 {
        available.min(request.maximum_length)
    } else {
        available
    };
    let slice = front.payload[front.offset..front.offset + take].to_vec();
    front.offset += take;
    let finished = front.offset >= front.payload.len();
    let opcode = front.opcode;
    let close_code = front.close_code;
    let is_final_context = finished && front.is_final_context;
    if finished {
        let removed = ready_messages.pop_front().unwrap();
        *ready_bytes = ready_bytes.saturating_sub(removed.payload.len());
    }
    let data = if opcode == OPCODE_CLOSE && slice.is_empty() {
        None
    } else {
        Some(slice)
    };
    DeliveredSlice {
        opcode,
        close_code,
        data,
        is_complete: finished,
        is_final_context,
    }
}

/// Builds a Close control frame with `payload`, applying a random client mask when `!is_server`.
pub(super) fn make_close_frame(payload: Vec<u8>, is_server: bool) -> Frame {
    let mut frame = Frame::from_payload(
        FrameHeader {
            is_final: true,
            opcode: OpCode::Control(Control::Close),
            ..FrameHeader::default()
        },
        payload.into(),
    );
    if !is_server {
        frame.header_mut().mask = Some(random_mask_key());
    }
    frame
}

/// Builds a Pong control frame echoing `payload`, applying a random client mask when `!is_server`.
pub(super) fn make_pong_frame(payload: Vec<u8>, is_server: bool) -> Frame {
    let mut frame = Frame::pong(payload);
    if !is_server {
        frame.header_mut().mask = Some(random_mask_key());
    }
    frame
}

/// Extracts optional WebSocket send metadata from an `nw_content_context_t`.
pub(super) fn extract_context_websocket_metadata(context: Id) -> Option<WebSocketSendMetadata> {
    let metadata_id = copy_context_metadata(context, ProtocolKind::WebSocket);
    if metadata_id == 0 {
        return None;
    }
    let extracted = extract_ws_send_metadata(metadata_id);
    counted::release(metadata_id);
    extracted
}

/// Allocates connection-level WebSocket metadata carrying `server_response` and releases the caller's retain.
pub(super) fn create_connection_websocket_metadata(server_response: Id) -> Id {
    let metadata = create_ws_metadata(OPCODE_INVALID, CLOSE_CODE_NORMAL, server_response);
    if server_response != 0 {
        counted::release(server_response);
    }
    metadata
}

/// Builds a wire `Frame` for a queued `PendingSend`, updating `sending_fragmented` and masking client frames.
pub(super) fn build_outgoing_frame(
    send: PendingSend,
    is_server: bool,
    sending_fragmented: &mut bool,
) -> Result<PreparedOutgoingFrame, (usize, Option<PongCallback>, i32)> {
    let PendingSend {
        bytes,
        offset: _,
        is_complete,
        is_final_close,
        websocket,
        framer_messages: _,
        completion,
    } = send;

    let (opcode, close_code, pong_callback) = match websocket {
        Some(metadata) => (metadata.opcode, metadata.close_code, metadata.pong_callback),
        None if is_final_close && bytes.is_empty() => (OPCODE_CLOSE, CLOSE_CODE_NORMAL, None),
        None => (OPCODE_BINARY, CLOSE_CODE_NORMAL, None),
    };

    let mut is_close_frame = false;
    let mut wire_frame = match opcode {
        OPCODE_TEXT | OPCODE_BINARY => {
            let wire_opcode = if *sending_fragmented {
                OpCode::Data(Data::Continue)
            } else if opcode == OPCODE_TEXT {
                OpCode::Data(Data::Text)
            } else {
                OpCode::Data(Data::Binary)
            };
            *sending_fragmented = !is_complete;
            Frame::message(bytes, wire_opcode, is_complete)
        }
        OPCODE_CONTINUATION => {
            *sending_fragmented = !is_complete;
            Frame::message(bytes, OpCode::Data(Data::Continue), is_complete)
        }
        OPCODE_PING => {
            if bytes.len() > MAX_CONTROL_PAYLOAD_BYTES {
                return Err((completion, pong_callback, apple_errno(libc::EMSGSIZE)));
            }
            Frame::ping(bytes)
        }
        OPCODE_PONG => {
            if bytes.len() > MAX_CONTROL_PAYLOAD_BYTES {
                return Err((completion, pong_callback, apple_errno(libc::EMSGSIZE)));
            }
            Frame::pong(bytes)
        }
        OPCODE_CLOSE => {
            is_close_frame = true;
            let payload = build_close_payload(close_code, &bytes);
            if payload.len() > MAX_CONTROL_PAYLOAD_BYTES {
                return Err((completion, pong_callback, apple_errno(libc::EMSGSIZE)));
            }
            Frame::from_payload(
                FrameHeader {
                    is_final: true,
                    opcode: OpCode::Control(Control::Close),
                    ..FrameHeader::default()
                },
                payload.into(),
            )
        }
        _ => return Err((completion, pong_callback, DARWIN_EINVAL)),
    };

    if !is_server {
        wire_frame.header_mut().mask = Some(random_mask_key());
    }

    let delivered_pong = if opcode == OPCODE_PING { pong_callback } else { None };
    Ok(PreparedOutgoingFrame {
        wire_frame,
        completion,
        is_final_close,
        is_close_frame,
        pong_callback: delivered_pong,
    })
}

/// Validates and parses an incoming Close frame's optional status code and UTF-8 reason bytes.
pub(super) fn parse_close_payload(payload: &[u8]) -> Result<(u16, Vec<u8>), FrameFailure> {
    match payload.len() {
        0 => Ok((CLOSE_CODE_NO_STATUS_RECEIVED, Vec::new())),
        1 => Err(protocol_failure(CLOSE_CODE_PROTOCOL_ERROR, libc::EPROTO)),
        _ => {
            let code = u16::from_be_bytes([payload[0], payload[1]]);
            if !CloseCode::from(code).is_allowed() {
                return Err(protocol_failure(CLOSE_CODE_PROTOCOL_ERROR, libc::EPROTO));
            }
            if std::str::from_utf8(&payload[2..]).is_err() {
                return Err(protocol_failure(CLOSE_CODE_INVALID_PAYLOAD, libc::EPROTO));
            }
            Ok((code, payload[2..].to_vec()))
        }
    }
}

/// Builds a `+1` retained receive `nw_content_context_t` carrying WebSocket (and optional IP) metadata.
pub(super) fn build_websocket_receive_context(
    opcode: i32,
    close_code: u16,
    is_final_context: bool,
    calculate_receive_time: bool,
    service_class: u32,
) -> Id {
    let mut entries = Vec::with_capacity(if calculate_receive_time { 2 } else { 1 });
    let websocket_metadata = create_ws_metadata(opcode, close_code, 0);
    if websocket_metadata != 0 {
        entries.push((ProtocolKind::WebSocket, websocket_metadata));
    }
    if calculate_receive_time {
        let ip_metadata = allocate_metadata(ProtocolMetadataState::Ip(IpMetadataState {
            ecn_flag: 0,
            service_class,
            receive_time: mach::now_nanos(),
        }));
        if ip_metadata != 0 {
            entries.push((ProtocolKind::Ip, ip_metadata));
        }
    }
    create_received_context(is_final_context, entries)
}

/// Unmasks an incoming client WebSocket payload in place using its 4-byte RFC 6455 masking key.
pub(super) fn apply_xor_mask(payload: &mut [u8], mask: [u8; 4]) {
    for (index, byte) in payload.iter_mut().enumerate() {
        *byte ^= mask[index & 3];
    }
}

/// Generates a random 4-byte RFC 6455 masking key from `getrandom`.
pub(super) fn random_mask_key() -> [u8; 4] {
    let mut key = [0u8; 4];
    let mut filled = 0usize;
    while filled < key.len() {
        let result = unsafe { libc::getrandom(key[filled..].as_mut_ptr().cast(), key.len() - filled, 0) };
        if result > 0 {
            filled += result as usize;
        } else {
            let host_error = unsafe { *crate::apple_system::host_errno() };
            if host_error != libc::EINTR {
                break;
            }
        }
    }
    key
}

/// Builds a `FrameFailure` pairing a WebSocket Close status code with a Darwin POSIX errno.
pub(super) fn protocol_failure(close_code: u16, linux_errno: i32) -> FrameFailure {
    FrameFailure::Protocol {
        close_code: Some(close_code),
        darwin_code: apple_errno(linux_errno),
    }
}

/// Translates a `tungstenite::Error` into a Darwin POSIX errno code.
pub(super) fn tungstenite_error_to_darwin(error: &TungsteniteError) -> i32 {
    match error {
        TungsteniteError::Io(io_error) => apple_errno(io_error.raw_os_error().unwrap_or(libc::EIO)),
        TungsteniteError::Capacity(_) => apple_errno(libc::EMSGSIZE),
        _ => apple_errno(libc::EPROTO),
    }
}

fn build_close_payload(close_code: u16, reason: &[u8]) -> Vec<u8> {
    if (close_code == 0 || close_code == CLOSE_CODE_NO_STATUS_RECEIVED) && reason.is_empty() {
        return Vec::new();
    }
    let wire_code = if close_code == 0 || close_code == CLOSE_CODE_NO_STATUS_RECEIVED {
        CLOSE_CODE_NORMAL
    } else {
        close_code
    };
    let mut payload = Vec::with_capacity(2 + reason.len());
    payload.extend_from_slice(&wire_code.to_be_bytes());
    payload.extend_from_slice(reason);
    payload
}
