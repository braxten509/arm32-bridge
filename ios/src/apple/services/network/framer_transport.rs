//! Unified non-blocking TCP, TLS, and UDP transport I/O adapter beneath `FramerStack`.
//!
//! Used by `super::framer_pipeline` to flush framed wire bytes while tying send completions
//! to actual transport acceptance or failure, read bounded batches of stream chunks or UDP
//! datagrams into a `FramerStack`, and poll descriptors alongside the connection wake pipe.
//!
//! Uses `super::{connection_worker, framer_stack, socket_helpers, support, tls_blocks}` and
//! `crate::apple_system::io`.
//!
//! Main parts, in order: `FramerTransport`, `OutgoingStream`, and `OutgoingDatagram`, write
//! queuing and flushing, bounded transport read pumping, and descriptor polling.

use std::collections::VecDeque;
use std::io::{ErrorKind, Read, Write};
use std::os::unix::io::RawFd;
use std::sync::{Arc, Mutex};

use super::connection_worker::{deliver_send_completion, InboundUdpChannel};
use super::framer_stack::FramerStack;
use super::socket_helpers::{current_darwin_errno, socket_address_to_host};
use super::support::create_posix_error;
use super::tls_blocks::NonBlockingTlsSocket;
use crate::apple_system::io::apple_errno;

const STREAM_READ_BUFFER_BYTES: usize = 65536;
const MAX_UDP_DATAGRAM_BYTES: usize = 65536;
const MAX_READS_PER_TURN: usize = 16;

/// Underlying connected transport beneath a connection's `nw_framer` stack.
pub(super) enum FramerTransport {
    Tcp(RawFd),
    Tls(Box<NonBlockingTlsSocket>),
    UdpSocket(RawFd),
    InboundUdp(Arc<Mutex<InboundUdpChannel>>),
}

pub(super) struct PendingStreamCompletion {
    pub(super) end_byte_position: u64,
    pub(super) queue: usize,
    pub(super) completion: usize,
    pub(super) is_final_close: bool,
}

pub(super) struct OutgoingStream {
    pub(super) bytes: Vec<u8>,
    pub(super) offset: usize,
    pub(super) total_enqueued_bytes: u64,
    pub(super) encrypted_up_to: u64,
    pub(super) total_flushed_bytes: u64,
    pub(super) pending_completions: VecDeque<PendingStreamCompletion>,
    pub(super) pending_final_shutdown: bool,
    pub(super) tls_close_sent: bool,
}

impl OutgoingStream {
    pub(super) fn new() -> Self {
        Self {
            bytes: Vec::new(),
            offset: 0,
            total_enqueued_bytes: 0,
            encrypted_up_to: 0,
            total_flushed_bytes: 0,
            pending_completions: VecDeque::new(),
            pending_final_shutdown: false,
            tls_close_sent: false,
        }
    }
}

pub(super) struct OutgoingDatagram {
    pub(super) bytes: Vec<u8>,
    pub(super) completion: Option<(usize, usize)>,
}

/// Reports whether `transport` is datagram-oriented (UDP).
pub(super) fn is_datagram_transport(transport: &FramerTransport) -> bool {
    matches!(
        transport,
        FramerTransport::UdpSocket(_) | FramerTransport::InboundUdp(_)
    )
}

/// Appends framer-internal wire chunks (with no app send completion) to the outgoing queue.
pub(super) fn enqueue_wire_chunks(
    transport: &FramerTransport,
    chunks: Vec<Vec<u8>>,
    outgoing_stream: &mut OutgoingStream,
    outgoing_datagrams: &mut VecDeque<OutgoingDatagram>,
) {
    if is_datagram_transport(transport) {
        for chunk in chunks {
            outgoing_datagrams.push_back(OutgoingDatagram {
                bytes: chunk,
                completion: None,
            });
        }
    } else {
        for chunk in chunks {
            outgoing_stream.total_enqueued_bytes =
                outgoing_stream.total_enqueued_bytes.saturating_add(chunk.len() as u64);
            outgoing_stream.bytes.extend_from_slice(&chunk);
        }
    }
}

/// Appends framed wire chunks for one application send and ties its completion to transport flush.
pub(super) fn enqueue_app_send_wire(
    transport: &FramerTransport,
    chunks: Vec<Vec<u8>>,
    queue: usize,
    completion: usize,
    is_final_close: bool,
    outgoing_stream: &mut OutgoingStream,
    outgoing_datagrams: &mut VecDeque<OutgoingDatagram>,
) {
    if is_datagram_transport(transport) {
        if chunks.is_empty() {
            deliver_send_completion(queue, completion, 0);
            return;
        }
        let last_index = chunks.len() - 1;
        for (index, chunk) in chunks.into_iter().enumerate() {
            let item_completion = (index == last_index).then_some((queue, completion));
            outgoing_datagrams.push_back(OutgoingDatagram {
                bytes: chunk,
                completion: item_completion,
            });
        }
    } else {
        for chunk in chunks {
            outgoing_stream.total_enqueued_bytes =
                outgoing_stream.total_enqueued_bytes.saturating_add(chunk.len() as u64);
            outgoing_stream.bytes.extend_from_slice(&chunk);
        }
        outgoing_stream.pending_completions.push_back(PendingStreamCompletion {
            end_byte_position: outgoing_stream.total_enqueued_bytes,
            queue,
            completion,
            is_final_close,
        });
        complete_flushed_stream_sends(outgoing_stream);
    }
}

/// Fails every queued outgoing stream or datagram completion with `darwin_code`.
pub(super) fn fail_all_outgoing_completions(
    outgoing_stream: &mut OutgoingStream,
    outgoing_datagrams: &mut VecDeque<OutgoingDatagram>,
    darwin_code: i32,
) {
    while let Some(item) = outgoing_stream.pending_completions.pop_front() {
        deliver_send_completion(item.queue, item.completion, create_posix_error(darwin_code));
    }
    while let Some(item) = outgoing_datagrams.pop_front() {
        if let Some((queue, completion)) = item.completion {
            deliver_send_completion(queue, completion, create_posix_error(darwin_code));
        }
    }
}

/// Reports whether the transport still has outbound bytes, datagrams, or a pending final shutdown.
pub(super) fn has_pending_transport_write(
    transport: &FramerTransport,
    outgoing_stream: &OutgoingStream,
    outgoing_datagrams: &VecDeque<OutgoingDatagram>,
) -> bool {
    match transport {
        FramerTransport::Tcp(_) => {
            outgoing_stream.offset < outgoing_stream.bytes.len() || outgoing_stream.pending_final_shutdown
        }
        FramerTransport::Tls(socket) => {
            outgoing_stream.offset < outgoing_stream.bytes.len()
                || socket.has_pending_encrypted()
                || outgoing_stream.pending_final_shutdown
        }
        FramerTransport::UdpSocket(_) | FramerTransport::InboundUdp(_) => !outgoing_datagrams.is_empty(),
    }
}

/// Reports whether TLS plaintext or inbound UDP datagrams are already buffered without polling.
pub(super) fn transport_has_buffered_read(transport: &FramerTransport) -> bool {
    match transport {
        FramerTransport::Tls(socket) => socket.has_buffered_plain(),
        FramerTransport::InboundUdp(channel) => {
            let guard = channel.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            !guard.incoming.is_empty() || guard.closed
        }
        FramerTransport::Tcp(_) | FramerTransport::UdpSocket(_) => false,
    }
}

/// Non-blockingly flushes queued stream bytes or UDP datagrams to `transport`.
pub(super) fn flush_transport(
    transport: &mut FramerTransport,
    outgoing_stream: &mut OutgoingStream,
    outgoing_datagrams: &mut VecDeque<OutgoingDatagram>,
) -> Result<(), i32> {
    match transport {
        FramerTransport::Tcp(descriptor) => flush_tcp(*descriptor, outgoing_stream),
        FramerTransport::Tls(socket) => flush_tls(socket, outgoing_stream),
        FramerTransport::UdpSocket(descriptor) => flush_udp_socket(*descriptor, outgoing_datagrams),
        FramerTransport::InboundUdp(channel) => flush_inbound_udp(channel, outgoing_datagrams),
    }
}

/// Non-blockingly reads bounded batches of stream bytes or UDP datagrams into `stack`.
pub(super) fn pump_transport_read(
    transport: &mut FramerTransport,
    stack: &mut FramerStack,
    transport_eof: &mut bool,
    wire_out: &mut Vec<Vec<u8>>,
) -> Result<(), i32> {
    match transport {
        FramerTransport::Tcp(descriptor) => read_tcp(*descriptor, stack, transport_eof, wire_out),
        FramerTransport::Tls(socket) => read_tls(socket, stack, transport_eof, wire_out),
        FramerTransport::UdpSocket(descriptor) => read_udp_socket(*descriptor, stack, wire_out),
        FramerTransport::InboundUdp(channel) => read_inbound_udp(channel, stack, transport_eof, wire_out),
    }
}

/// Polls the underlying socket (if any) and the connection wake pipe until readable, writable, or due.
pub(super) fn poll_transport_or_wake(
    transport: &FramerTransport,
    wake_descriptor: RawFd,
    want_read: bool,
    want_write: bool,
    timeout_millis: i32,
) {
    let socket_descriptor = match transport {
        FramerTransport::Tcp(descriptor) | FramerTransport::UdpSocket(descriptor) => Some(*descriptor),
        FramerTransport::Tls(socket) => Some(socket.descriptor()),
        FramerTransport::InboundUdp(_) => None,
    };
    let mut socket_events = 0i16;
    if want_read {
        socket_events |= libc::POLLIN;
    }
    if want_write {
        socket_events |= libc::POLLOUT;
    }
    if let Some(descriptor) = socket_descriptor.filter(|&raw| raw >= 0 && socket_events != 0) {
        let mut entries = [
            libc::pollfd {
                fd: descriptor,
                events: socket_events,
                revents: 0,
            },
            libc::pollfd {
                fd: wake_descriptor,
                events: libc::POLLIN,
                revents: 0,
            },
        ];
        let _ = unsafe { libc::poll(entries.as_mut_ptr(), 2, timeout_millis) };
    } else {
        let mut entry = libc::pollfd {
            fd: wake_descriptor,
            events: libc::POLLIN,
            revents: 0,
        };
        let _ = unsafe { libc::poll(&mut entry, 1, timeout_millis) };
    }
}

fn complete_flushed_stream_sends(outgoing_stream: &mut OutgoingStream) {
    while let Some(front) = outgoing_stream.pending_completions.front() {
        if front.end_byte_position > outgoing_stream.total_flushed_bytes {
            break;
        }
        let item = outgoing_stream.pending_completions.pop_front().unwrap();
        if item.is_final_close {
            outgoing_stream.pending_final_shutdown = true;
        }
        deliver_send_completion(item.queue, item.completion, 0);
    }
}

fn flush_tcp(descriptor: RawFd, outgoing_stream: &mut OutgoingStream) -> Result<(), i32> {
    while outgoing_stream.offset < outgoing_stream.bytes.len() {
        let remaining = &outgoing_stream.bytes[outgoing_stream.offset..];
        let sent = unsafe {
            libc::send(
                descriptor,
                remaining.as_ptr().cast(),
                remaining.len(),
                libc::MSG_DONTWAIT | libc::MSG_NOSIGNAL,
            )
        };
        if sent > 0 {
            outgoing_stream.offset += sent as usize;
            outgoing_stream.total_flushed_bytes = outgoing_stream.total_flushed_bytes.saturating_add(sent as u64);
            complete_flushed_stream_sends(outgoing_stream);
            continue;
        }
        if sent == 0 {
            return Err(apple_errno(libc::ECONNRESET));
        }
        let host_error = unsafe { *crate::apple_system::host_errno() };
        if host_error == libc::EINTR {
            continue;
        }
        if host_error == libc::EAGAIN || host_error == libc::EWOULDBLOCK {
            return Ok(());
        }
        return Err(apple_errno(host_error));
    }
    outgoing_stream.bytes.clear();
    outgoing_stream.offset = 0;
    complete_flushed_stream_sends(outgoing_stream);
    if outgoing_stream.pending_final_shutdown {
        outgoing_stream.pending_final_shutdown = false;
        unsafe { libc::shutdown(descriptor, libc::SHUT_WR) };
    }
    Ok(())
}

fn flush_tls(socket: &mut NonBlockingTlsSocket, outgoing_stream: &mut OutgoingStream) -> Result<(), i32> {
    if let Err(error) = socket.flush_encrypted() {
        if error.kind() == ErrorKind::WouldBlock {
            return Ok(());
        }
        return Err(apple_errno(error.raw_os_error().unwrap_or(libc::EIO)));
    }
    if !socket.has_pending_encrypted() {
        outgoing_stream.total_flushed_bytes = outgoing_stream.encrypted_up_to;
        complete_flushed_stream_sends(outgoing_stream);
    }
    while outgoing_stream.offset < outgoing_stream.bytes.len() {
        let remaining = &outgoing_stream.bytes[outgoing_stream.offset..];
        match socket.write(remaining) {
            Ok(0) => return Ok(()),
            Ok(written) => {
                outgoing_stream.offset += written;
                outgoing_stream.encrypted_up_to = outgoing_stream.encrypted_up_to.saturating_add(written as u64);
                if !socket.has_pending_encrypted() {
                    outgoing_stream.total_flushed_bytes = outgoing_stream.encrypted_up_to;
                    complete_flushed_stream_sends(outgoing_stream);
                }
            }
            Err(error) if error.kind() == ErrorKind::WouldBlock => return Ok(()),
            Err(error) => return Err(apple_errno(error.raw_os_error().unwrap_or(libc::EIO))),
        }
    }
    outgoing_stream.bytes.clear();
    outgoing_stream.offset = 0;
    if let Err(error) = socket.flush_encrypted() {
        if error.kind() == ErrorKind::WouldBlock {
            return Ok(());
        }
        return Err(apple_errno(error.raw_os_error().unwrap_or(libc::EIO)));
    }
    if socket.has_pending_encrypted() {
        return Ok(());
    }
    outgoing_stream.total_flushed_bytes = outgoing_stream.encrypted_up_to;
    complete_flushed_stream_sends(outgoing_stream);
    if outgoing_stream.pending_final_shutdown {
        if !outgoing_stream.tls_close_sent {
            outgoing_stream.tls_close_sent = true;
            match socket.close_tls() {
                Ok(()) => {}
                Err(error) if error.kind() == ErrorKind::WouldBlock => return Ok(()),
                Err(error) => return Err(apple_errno(error.raw_os_error().unwrap_or(libc::EIO))),
            }
        }
        if !socket.has_pending_encrypted() {
            outgoing_stream.pending_final_shutdown = false;
            unsafe { libc::shutdown(socket.descriptor(), libc::SHUT_WR) };
        }
    }
    Ok(())
}

fn flush_udp_socket(descriptor: RawFd, outgoing_datagrams: &mut VecDeque<OutgoingDatagram>) -> Result<(), i32> {
    while let Some(datagram) = outgoing_datagrams.front() {
        let pointer = if datagram.bytes.is_empty() {
            std::ptr::null()
        } else {
            datagram.bytes.as_ptr().cast()
        };
        let sent = unsafe {
            libc::send(
                descriptor,
                pointer,
                datagram.bytes.len(),
                libc::MSG_DONTWAIT | libc::MSG_NOSIGNAL,
            )
        };
        if sent < 0 {
            let host_error = unsafe { *crate::apple_system::host_errno() };
            if host_error == libc::EINTR {
                continue;
            }
            if host_error == libc::EAGAIN || host_error == libc::EWOULDBLOCK {
                return Ok(());
            }
            let failed = outgoing_datagrams.pop_front().unwrap();
            if let Some((queue, completion)) = failed.completion {
                deliver_send_completion(queue, completion, create_posix_error(apple_errno(host_error)));
            }
            continue;
        }
        let sent_item = outgoing_datagrams.pop_front().unwrap();
        if let Some((queue, completion)) = sent_item.completion {
            deliver_send_completion(queue, completion, 0);
        }
    }
    Ok(())
}

fn flush_inbound_udp(
    channel: &Arc<Mutex<InboundUdpChannel>>,
    outgoing_datagrams: &mut VecDeque<OutgoingDatagram>,
) -> Result<(), i32> {
    while let Some(datagram) = outgoing_datagrams.pop_front() {
        let (descriptor, peer_address) = {
            let guard = channel.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            (guard.send_descriptor, guard.peer_address)
        };
        let (storage, length) = socket_address_to_host(peer_address);
        let pointer = if datagram.bytes.is_empty() {
            std::ptr::null()
        } else {
            datagram.bytes.as_ptr().cast()
        };
        let sent = unsafe {
            libc::sendto(
                descriptor,
                pointer,
                datagram.bytes.len(),
                libc::MSG_NOSIGNAL,
                &storage as *const _ as *const libc::sockaddr,
                length,
            )
        };
        if let Some((queue, completion)) = datagram.completion {
            let error = if sent < 0 {
                create_posix_error(current_darwin_errno())
            } else {
                0
            };
            deliver_send_completion(queue, completion, error);
        }
    }
    Ok(())
}

fn read_tcp(
    descriptor: RawFd,
    stack: &mut FramerStack,
    transport_eof: &mut bool,
    wire_out: &mut Vec<Vec<u8>>,
) -> Result<(), i32> {
    let mut buffer = vec![0u8; STREAM_READ_BUFFER_BYTES];
    for _ in 0..MAX_READS_PER_TURN {
        if stack.is_inbound_at_cap() {
            return Ok(());
        }
        let count = unsafe { libc::recv(descriptor, buffer.as_mut_ptr().cast(), buffer.len(), libc::MSG_DONTWAIT) };
        if count > 0 {
            stack.feed_from_transport(&buffer[..count as usize], false, false, wire_out);
            if stack.first_failure().is_some() {
                return Ok(());
            }
            continue;
        }
        if count == 0 {
            *transport_eof = true;
            stack.feed_from_transport(&[], false, true, wire_out);
            return Ok(());
        }
        let host_error = unsafe { *crate::apple_system::host_errno() };
        if host_error == libc::EINTR {
            continue;
        }
        if host_error == libc::EAGAIN || host_error == libc::EWOULDBLOCK {
            return Ok(());
        }
        return Err(apple_errno(host_error));
    }
    Ok(())
}

fn read_tls(
    socket: &mut NonBlockingTlsSocket,
    stack: &mut FramerStack,
    transport_eof: &mut bool,
    wire_out: &mut Vec<Vec<u8>>,
) -> Result<(), i32> {
    let mut buffer = vec![0u8; STREAM_READ_BUFFER_BYTES];
    for _ in 0..MAX_READS_PER_TURN {
        if stack.is_inbound_at_cap() {
            return Ok(());
        }
        match socket.read(&mut buffer) {
            Ok(0) => {
                *transport_eof = true;
                stack.feed_from_transport(&[], false, true, wire_out);
                return Ok(());
            }
            Ok(count) => {
                stack.feed_from_transport(&buffer[..count], false, false, wire_out);
                if stack.first_failure().is_some() {
                    return Ok(());
                }
            }
            Err(error) if error.kind() == ErrorKind::UnexpectedEof => {
                *transport_eof = true;
                stack.feed_from_transport(&[], false, true, wire_out);
                return Ok(());
            }
            Err(error) if error.kind() == ErrorKind::WouldBlock => return Ok(()),
            Err(error) if error.kind() == ErrorKind::Interrupted => continue,
            Err(error) => return Err(apple_errno(error.raw_os_error().unwrap_or(libc::EIO))),
        }
    }
    Ok(())
}

fn read_udp_socket(descriptor: RawFd, stack: &mut FramerStack, wire_out: &mut Vec<Vec<u8>>) -> Result<(), i32> {
    let mut buffer = vec![0u8; MAX_UDP_DATAGRAM_BYTES];
    for _ in 0..MAX_READS_PER_TURN {
        let count = unsafe { libc::recv(descriptor, buffer.as_mut_ptr().cast(), buffer.len(), libc::MSG_DONTWAIT) };
        if count >= 0 {
            if stack.is_inbound_at_cap() {
                continue;
            }
            stack.feed_from_transport(&buffer[..count as usize], true, false, wire_out);
            if stack.first_failure().is_some() {
                return Ok(());
            }
            continue;
        }
        let host_error = unsafe { *crate::apple_system::host_errno() };
        if host_error == libc::EINTR {
            continue;
        }
        if host_error == libc::EAGAIN || host_error == libc::EWOULDBLOCK {
            return Ok(());
        }
        return Err(apple_errno(host_error));
    }
    Ok(())
}

fn read_inbound_udp(
    channel: &Arc<Mutex<InboundUdpChannel>>,
    stack: &mut FramerStack,
    transport_eof: &mut bool,
    wire_out: &mut Vec<Vec<u8>>,
) -> Result<(), i32> {
    for _ in 0..MAX_READS_PER_TURN {
        let (datagram, closed) = {
            let mut guard = channel.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            (guard.incoming.pop_front(), guard.closed)
        };
        if let Some(bytes) = datagram {
            if stack.is_inbound_at_cap() {
                continue;
            }
            stack.feed_from_transport(&bytes, true, false, wire_out);
            if stack.first_failure().is_some() {
                return Ok(());
            }
            continue;
        }
        if closed {
            *transport_eof = true;
            stack.feed_from_transport(&[], false, true, wire_out);
        }
        return Ok(());
    }
    Ok(())
}
