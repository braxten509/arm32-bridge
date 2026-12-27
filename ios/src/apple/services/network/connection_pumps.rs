//! Poll-driven send and receive loops for connected `nw_connection_t` sockets and UDP channels.
//!
//! Used by `super::connection_worker` to pump queued TCP/UDP/Unix sends and receives without
//! holding locks across callbacks, respecting `minimum_incomplete_length`, `maximum_length`,
//! EOF completion, write-side shutdown on final contexts, and optional IP receive timestamps.
//!
//! Uses `super::{connection_worker, connections, content_context, protocols, socket_helpers,
//! support}`, `crate::apple_objects::runtime::Id`, and `crate::apple_system::{io, mach}`.
//!
//! Main parts, in order: buffer/poll constants, `run_socket_io_loop`, `run_inbound_udp_loop`,
//! send/receive pump functions, and receive-context helpers.

use std::collections::VecDeque;
use std::net::SocketAddr;
use std::os::unix::io::RawFd;
use std::sync::{Arc, Mutex};

use super::connection_worker::fail_connection_io;
use super::connections::{ConnectionInner, STREAM_MESSAGE_CHUNK_BYTES};
use super::content_context::create_received_context;
use super::protocols::{allocate_metadata, IpMetadataState, ProtocolKind, ProtocolMetadataState};
use super::socket_helpers::{close_socket, current_darwin_errno, socket_address_to_host, DARWIN_ECANCELED};
use super::support::{create_posix_error, dispatch_closure, dispatch_data_from_bytes, release_block};
use crate::apple::shared::counted;
use crate::apple_objects::runtime::Id;
use crate::apple_system::mach::{self, BlockHeader};

const MAX_UDP_DATAGRAM_BYTES: usize = 65536;
const POLL_IDLE_MILLISECONDS: i32 = 250;

pub(super) struct InboundUdpChannel {
    pub(super) send_descriptor: RawFd,
    pub(super) peer_address: SocketAddr,
    pub(super) incoming: VecDeque<Vec<u8>>,
    pub(super) closed: bool,
}

impl Drop for InboundUdpChannel {
    fn drop(&mut self) {
        if self.send_descriptor >= 0 {
            close_socket(self.send_descriptor);
            self.send_descriptor = -1;
        }
    }
}

/// Wake handle given to `listener_worker` so inbound UDP datagrams wake the connection's worker.
pub(super) struct ConnectionInnerHandle {
    inner: Option<Arc<ConnectionInner>>,
}

impl ConnectionInnerHandle {
    pub(super) fn new(inner: Option<Arc<ConnectionInner>>) -> Self {
        Self { inner }
    }

    pub(super) fn try_push_datagram(
        channel: &Arc<Mutex<InboundUdpChannel>>,
        handle: &Self,
        bytes: Vec<u8>,
    ) -> Result<(), Vec<u8>> {
        {
            let mut guard = channel.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            if guard.closed {
                return Err(bytes);
            }
            guard.incoming.push_back(bytes);
        }
        if let Some(inner) = &handle.inner {
            inner.wake();
        }
        Ok(())
    }

    pub(super) fn close_channel(channel: &Arc<Mutex<InboundUdpChannel>>, handle: &Self) {
        channel.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).closed = true;
        if let Some(inner) = &handle.inner {
            inner.wake();
        }
    }
}

/// Drives non-blocking `poll` reads and writes for an outbound or accepted TCP/UDP/Unix socket.
pub(super) fn run_socket_io_loop(inner: &Arc<ConnectionInner>, is_udp: bool) {
    let Some(pipe) = inner.wake_pipe.as_ref() else {
        return;
    };
    loop {
        let (descriptor, want_read, want_write, cancelled, force_cancelled, eof_reached) = {
            let core = inner.core.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            (
                core.socket_descriptor,
                !core.pending_receives.is_empty() && !core.eof_reached,
                !core.pending_sends.is_empty(),
                core.cancelled,
                core.force_cancelled,
                core.eof_reached,
            )
        };
        if force_cancelled || (cancelled && !want_write) || descriptor < 0 {
            break;
        }
        if eof_reached {
            drain_eof_receives(inner);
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
            let error = unsafe { *crate::apple_system::host_errno() };
            if error == libc::EINTR {
                continue;
            }
            break;
        }
        if entries[1].revents != 0 {
            pipe.drain();
        }
        if socket_events != 0 && (entries[0].revents & libc::POLLOUT != 0) {
            if let Err(code) = pump_sends(inner, descriptor, is_udp) {
                fail_connection_io(inner, code);
                break;
            }
        }
        if socket_events != 0 && (entries[0].revents & (libc::POLLIN | libc::POLLHUP | libc::POLLERR) != 0) {
            if let Err(code) = pump_receives(inner, descriptor, is_udp) {
                fail_connection_io(inner, code);
                break;
            }
        }
    }
}

/// Drives queued sends and listener-delivered datagrams for an accepted UDP connection.
pub(super) fn run_inbound_udp_loop(inner: &Arc<ConnectionInner>, channel: Arc<Mutex<InboundUdpChannel>>) {
    let Some(pipe) = inner.wake_pipe.as_ref() else {
        return;
    };
    loop {
        let (cancelled, force_cancelled) = {
            let core = inner.core.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            (core.cancelled, core.force_cancelled)
        };
        if force_cancelled || cancelled {
            break;
        }
        pump_inbound_udp_sends(inner, &channel);
        pump_inbound_udp_receives(inner, &channel);
        let closed = channel.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).closed;
        if closed {
            let already_cancelled = inner
                .core
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .cancelled;
            if !already_cancelled {
                fail_connection_io(inner, DARWIN_ECANCELED);
            }
            break;
        }
        let mut entry = libc::pollfd {
            fd: pipe.read_descriptor(),
            events: libc::POLLIN,
            revents: 0,
        };
        let _ = unsafe { libc::poll(&mut entry, 1, POLL_IDLE_MILLISECONDS) };
        if entry.revents != 0 {
            pipe.drain();
        }
    }
}

fn pump_sends(inner: &Arc<ConnectionInner>, descriptor: RawFd, is_udp: bool) -> Result<(), i32> {
    loop {
        let mut core = inner.core.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let Some(front) = core.pending_sends.front_mut() else {
            return Ok(());
        };
        let remaining = &front.bytes[front.offset..];
        let done = if remaining.is_empty() {
            if is_udp {
                let sent = unsafe { libc::send(descriptor, std::ptr::null(), 0, libc::MSG_NOSIGNAL) };
                if sent < 0 {
                    let host_error = unsafe { *crate::apple_system::host_errno() };
                    if host_error == libc::EAGAIN || host_error == libc::EWOULDBLOCK {
                        return Ok(());
                    }
                    let finished = core.pending_sends.pop_front().unwrap();
                    let queue = core.queue;
                    drop(core);
                    let error = create_posix_error(crate::apple_system::io::apple_errno(host_error));
                    deliver_send_completion(queue, finished.completion, error);
                    continue;
                }
            }
            true
        } else {
            let sent = unsafe {
                libc::send(
                    descriptor,
                    remaining.as_ptr() as *const libc::c_void,
                    remaining.len(),
                    libc::MSG_NOSIGNAL,
                )
            };
            if sent < 0 {
                let host_error = unsafe { *crate::apple_system::host_errno() };
                if host_error == libc::EAGAIN || host_error == libc::EWOULDBLOCK {
                    return Ok(());
                }
                let darwin_error = crate::apple_system::io::apple_errno(host_error);
                if is_udp {
                    let finished = core.pending_sends.pop_front().unwrap();
                    let queue = core.queue;
                    drop(core);
                    let error = create_posix_error(darwin_error);
                    deliver_send_completion(queue, finished.completion, error);
                    continue;
                }
                return Err(darwin_error);
            }
            front.offset += sent as usize;
            is_udp || front.offset >= front.bytes.len()
        };
        if done {
            let finished = core.pending_sends.pop_front().unwrap();
            let queue = core.queue;
            if finished.is_final_close && !is_udp {
                unsafe { libc::shutdown(descriptor, libc::SHUT_WR) };
            }
            drop(core);
            deliver_send_completion(queue, finished.completion, 0);
        }
    }
}

fn pump_receives(inner: &Arc<ConnectionInner>, descriptor: RawFd, is_udp: bool) -> Result<(), i32> {
    loop {
        let (queue, calculate_receive_time, service_class) = {
            let core = inner.core.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            if core.pending_receives.is_empty() {
                return Ok(());
            }
            (
                core.queue,
                core.parameters.stack.ip_options.calculate_receive_time,
                core.parameters.service_class,
            )
        };
        if is_udp {
            if !pump_one_udp_receive(inner, descriptor, queue, calculate_receive_time, service_class)? {
                return Ok(());
            }
            continue;
        }
        if !pump_one_stream_receive(inner, descriptor, queue, calculate_receive_time, service_class)? {
            return Ok(());
        }
    }
}

fn pump_one_udp_receive(
    inner: &Arc<ConnectionInner>,
    descriptor: RawFd,
    queue: usize,
    calculate_receive_time: bool,
    service_class: u32,
) -> Result<bool, i32> {
    let mut buffer = vec![0u8; MAX_UDP_DATAGRAM_BYTES];
    let received = unsafe {
        libc::recv(
            descriptor,
            buffer.as_mut_ptr() as *mut libc::c_void,
            buffer.len(),
            libc::MSG_DONTWAIT,
        )
    };
    if received < 0 {
        let host_error = unsafe { *crate::apple_system::host_errno() };
        if host_error == libc::EAGAIN || host_error == libc::EWOULDBLOCK {
            return Ok(false);
        }
        return Err(crate::apple_system::io::apple_errno(host_error));
    }
    buffer.truncate(received as usize);
    let pending = {
        let mut core = inner.core.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        core.pending_receives.pop_front()
    };
    let Some(request) = pending else {
        return Ok(false);
    };
    if request.maximum_length > 0 && buffer.len() > request.maximum_length {
        buffer.truncate(request.maximum_length);
    }
    let context = build_receive_context(false, calculate_receive_time, service_class);
    deliver_receive_completion(queue, request.completion, Some(buffer), context, true, 0);
    Ok(true)
}

fn pump_one_stream_receive(
    inner: &Arc<ConnectionInner>,
    descriptor: RawFd,
    queue: usize,
    calculate_receive_time: bool,
    service_class: u32,
) -> Result<bool, i32> {
    let (needed, max_read) = {
        let core = inner.core.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let Some(front) = core.pending_receives.front() else {
            return Ok(false);
        };
        if front.is_message {
            (1usize, STREAM_MESSAGE_CHUNK_BYTES)
        } else {
            let remaining = front.maximum_length.saturating_sub(front.accumulated.len());
            (front.minimum_length, remaining)
        }
    };
    if max_read == 0 {
        let finished = {
            let mut core = inner.core.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            core.pending_receives.pop_front().unwrap()
        };
        let context = build_receive_context(false, calculate_receive_time, service_class);
        deliver_receive_completion(
            queue,
            finished.completion,
            Some(finished.accumulated),
            context,
            false,
            0,
        );
        return Ok(true);
    }
    let mut chunk = vec![0u8; max_read.min(STREAM_MESSAGE_CHUNK_BYTES)];
    let received = unsafe {
        libc::recv(
            descriptor,
            chunk.as_mut_ptr() as *mut libc::c_void,
            chunk.len(),
            libc::MSG_DONTWAIT,
        )
    };
    if received < 0 {
        let host_error = unsafe { *crate::apple_system::host_errno() };
        if host_error == libc::EAGAIN || host_error == libc::EWOULDBLOCK {
            return Ok(false);
        }
        return Err(crate::apple_system::io::apple_errno(host_error));
    }
    if received == 0 {
        let finished = {
            let mut core = inner.core.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            core.eof_reached = true;
            core.pending_receives.pop_front()
        };
        if let Some(request) = finished {
            let data_option = (!request.accumulated.is_empty()).then_some(request.accumulated);
            let context = build_receive_context(true, calculate_receive_time, service_class);
            deliver_receive_completion(queue, request.completion, data_option, context, true, 0);
        }
        drain_eof_receives(inner);
        return Ok(false);
    }
    chunk.truncate(received as usize);
    let ready_request = {
        let mut core = inner.core.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let Some(front) = core.pending_receives.front_mut() else {
            return Ok(false);
        };
        front.accumulated.extend_from_slice(&chunk);
        if !front.is_message && (front.accumulated.len() >= needed || front.accumulated.len() >= front.maximum_length) {
            core.pending_receives.pop_front()
        } else {
            None
        }
    };
    if let Some(request) = ready_request {
        let context = build_receive_context(false, calculate_receive_time, service_class);
        deliver_receive_completion(queue, request.completion, Some(request.accumulated), context, false, 0);
    }
    Ok(true)
}

fn pump_inbound_udp_sends(inner: &Arc<ConnectionInner>, channel: &Arc<Mutex<InboundUdpChannel>>) {
    loop {
        let (send, queue) = {
            let mut core = inner.core.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            let Some(next) = core.pending_sends.pop_front() else {
                return;
            };
            (next, core.queue)
        };
        let (descriptor, peer_address) = {
            let guard = channel.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            (guard.send_descriptor, guard.peer_address)
        };
        let (storage, length) = socket_address_to_host(peer_address);
        let pointer = if send.bytes.is_empty() {
            std::ptr::null()
        } else {
            send.bytes.as_ptr() as *const libc::c_void
        };
        let sent = unsafe {
            libc::sendto(
                descriptor,
                pointer,
                send.bytes.len(),
                libc::MSG_NOSIGNAL,
                &storage as *const _ as *const libc::sockaddr,
                length,
            )
        };
        let error = if sent < 0 {
            create_posix_error(current_darwin_errno())
        } else {
            0
        };
        deliver_send_completion(queue, send.completion, error);
    }
}

fn pump_inbound_udp_receives(inner: &Arc<ConnectionInner>, channel: &Arc<Mutex<InboundUdpChannel>>) {
    loop {
        let has_waiter = !inner
            .core
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .pending_receives
            .is_empty();
        if !has_waiter {
            return;
        }
        let datagram = channel
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .incoming
            .pop_front();
        let Some(mut bytes) = datagram else {
            return;
        };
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
        if request.maximum_length > 0 && bytes.len() > request.maximum_length {
            bytes.truncate(request.maximum_length);
        }
        let context = build_receive_context(false, calculate_receive_time, service_class);
        deliver_receive_completion(queue, request.completion, Some(bytes), context, true, 0);
    }
}

fn build_receive_context(is_final: bool, calculate_receive_time: bool, service_class: u32) -> Id {
    if !calculate_receive_time {
        return create_received_context(is_final, Vec::new());
    }
    let ip_metadata = allocate_metadata(ProtocolMetadataState::Ip(IpMetadataState {
        ecn_flag: 0,
        service_class,
        receive_time: mach::now_nanos(),
    }));
    create_received_context(is_final, vec![(ProtocolKind::Ip, ip_metadata)])
}

/// Dispatches a send completion block on `queue` and releases owned error/block handles.
pub(super) fn deliver_send_completion(queue: usize, completion: usize, error: Id) {
    if completion == 0 {
        if error != 0 {
            counted::release(error);
        }
        return;
    }
    dispatch_closure(queue, move || {
        let invoke: extern "C" fn(usize, Id) =
            unsafe { std::mem::transmute((*(completion as *const BlockHeader)).invoke) };
        invoke(completion, error);
        if error != 0 {
            counted::release(error);
        }
        release_block(completion);
    });
}

/// Dispatches a receive completion block on `queue` and releases owned data/context/error/block.
pub(super) fn deliver_receive_completion(
    queue: usize,
    completion: usize,
    bytes: Option<Vec<u8>>,
    context: Id,
    is_complete: bool,
    error: Id,
) {
    if completion == 0 {
        if context != 0 {
            counted::release(context);
        }
        if error != 0 {
            counted::release(error);
        }
        return;
    }
    dispatch_closure(queue, move || {
        let content = bytes.map_or(0, |payload| dispatch_data_from_bytes(&payload));
        let invoke: extern "C" fn(usize, Id, Id, bool, Id) =
            unsafe { std::mem::transmute((*(completion as *const BlockHeader)).invoke) };
        invoke(completion, content, context, is_complete, error);
        if content != 0 {
            counted::release(content);
        }
        if context != 0 {
            counted::release(context);
        }
        if error != 0 {
            counted::release(error);
        }
        release_block(completion);
    });
}

fn drain_eof_receives(inner: &Arc<ConnectionInner>) {
    let (queue, pending) = {
        let mut core = inner.core.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        (core.queue, std::mem::take(&mut core.pending_receives))
    };
    for request in pending {
        let context = create_received_context(true, Vec::new());
        deliver_receive_completion(queue, request.completion, None, context, true, 0);
    }
}
