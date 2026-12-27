//! Connection lifecycle worker, state transitions, and callback delivery for `nw_connection_t`.
//!
//! Used by `super::connections` and `super::connection_pumps` to drive connection setup,
//! waiting/restart retries, failure and cancellation cleanup, and safe off-lock dispatch of
//! state, viability, path, send, and receive completion blocks.
//!
//! Uses `super::{connection_io, connection_pumps, connections, endpoints, path_monitor,
//! protocols, socket_helpers, support, websocket_transport}`, `crate::apple::shared::counted`,
//! `crate::apple_objects::runtime`, and `crate::apple_system::mach::BlockHeader`.
//!
//! Main parts, in order: timeout constant, worker entry point (`run_connection_worker`),
//! state/viability/cancel helpers, and send/receive completion dispatchers.

use std::collections::VecDeque;
use std::net::SocketAddr;
use std::os::unix::io::RawFd;
use std::sync::{Arc, Mutex};

use super::connection_io::{
    connect_ip_socket, connect_synthetic_offline, connect_unix_socket, resolve_target, ConnectTarget,
};
use super::connection_pumps::{run_inbound_udp_loop, run_socket_io_loop};
use super::connections::{
    ConnectionInner, ConnectionTransport, CONNECTION_STATE_CANCELLED, CONNECTION_STATE_FAILED,
    CONNECTION_STATE_PREPARING, CONNECTION_STATE_READY, CONNECTION_STATE_WAITING,
};
use super::endpoints;
use super::path_monitor::{create_connection_path, PATH_STATUS_SATISFIED};
use super::protocols::ProtocolKind;
use super::socket_helpers::{
    close_socket, set_abortive_linger, socket_local_address, socket_peer_address, DARWIN_ECANCELED, DARWIN_EINVAL,
};
use super::support::{
    copy_block, create_error, create_posix_error, dispatch_closure, dispatch_data_from_bytes, release_block,
    ERROR_DOMAIN_POSIX, ERROR_DOMAIN_TLS, TLS_ERROR_PROTOCOL,
};
use super::websocket_transport::run_websocket_connection;
use crate::apple::shared::counted;
use crate::apple_objects::runtime::Id;
use crate::apple_system::mach::BlockHeader;

const POLL_WAIT_MILLISECONDS: i32 = 250;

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

/// Releases every socket, queue, endpoint, channel, and block held by a finalized connection.
pub(super) fn clean_up_connection_inner(inner: &Arc<ConnectionInner>) {
    let (endpoint, queue, server_response, blocks, sends, receives, descriptor, udp_channel) = {
        let mut core = inner.core.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        core.cancelled = true;
        core.force_cancelled = true;
        let endpoint = std::mem::replace(&mut core.endpoint, 0);
        let queue = std::mem::replace(&mut core.queue, 0);
        let server_response = std::mem::replace(&mut core.websocket_server_response, 0);
        let blocks = [
            std::mem::replace(&mut core.state_handler, 0),
            std::mem::replace(&mut core.viability_handler, 0),
            std::mem::replace(&mut core.better_path_handler, 0),
            std::mem::replace(&mut core.path_handler, 0),
        ];
        let sends = std::mem::take(&mut core.pending_sends);
        let receives = std::mem::take(&mut core.pending_receives);
        let descriptor = std::mem::replace(&mut core.socket_descriptor, -1);
        let mut udp_channel = None;
        match &mut core.transport {
            ConnectionTransport::AcceptedTcp {
                descriptor: accepted, ..
            } => {
                let taken = std::mem::replace(accepted, -1);
                if taken >= 0 {
                    close_socket(taken);
                }
            }
            ConnectionTransport::AcceptedUdp { channel, .. } => {
                udp_channel = Some(channel.clone());
            }
            ConnectionTransport::Outbound => {}
        }
        (
            endpoint,
            queue,
            server_response,
            blocks,
            sends,
            receives,
            descriptor,
            udp_channel,
        )
    };
    if let Some(channel) = udp_channel {
        let mut guard = channel.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        guard.closed = true;
        guard.incoming.clear();
    }
    inner.wake();
    if descriptor >= 0 {
        close_socket(descriptor);
    }
    if endpoint != 0 {
        counted::release(endpoint);
    }
    if queue != 0 {
        counted::release(queue);
    }
    if server_response != 0 {
        counted::release(server_response);
    }
    for block in blocks {
        release_block(block);
    }
    for send in sends {
        release_block(send.completion);
    }
    for receive in receives {
        release_block(receive.completion);
    }
}

enum AcceptedReady {
    Tcp,
    Udp(Arc<Mutex<InboundUdpChannel>>),
}

/// Runs the background lifecycle and I/O loop for a started `nw_connection_t`.
pub(super) fn run_connection_worker(inner: Arc<ConnectionInner>) {
    loop {
        if check_cancelled(&inner) {
            finalize_cancelled(&inner);
            return;
        }
        transition_state(&inner, CONNECTION_STATE_PREPARING, 0);

        let (has_tls, is_quic, is_udp, parameters_snapshot, endpoint_id) = {
            let core = inner.core.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            (
                core.parameters.stack.has_tls,
                core.parameters.stack.transport_kind == Some(ProtocolKind::Quic),
                core.parameters.stack.transport_kind == Some(ProtocolKind::Udp),
                core.parameters.clone(),
                core.endpoint,
            )
        };
        let (url_scheme, url_path) = endpoints::endpoint_url_details(endpoint_id);
        let wants_secure_url = url_scheme
            .as_deref()
            .is_some_and(|scheme| scheme == "wss" || scheme == "https");
        if has_tls || wants_secure_url {
            finish_worker_failed(&inner, ERROR_DOMAIN_TLS, TLS_ERROR_PROTOCOL);
            return;
        }
        if is_quic {
            finish_worker_failed(&inner, ERROR_DOMAIN_POSIX, super::socket_helpers::DARWIN_ENOTSUP);
            return;
        }

        if let Some(accepted) = take_accepted_transport(&inner) {
            match accepted {
                AcceptedReady::Tcp => {
                    if let Some(websocket_options) = parameters_snapshot.stack.websocket_options {
                        let descriptor = inner
                            .core
                            .lock()
                            .unwrap_or_else(|poisoned| poisoned.into_inner())
                            .socket_descriptor;
                        run_websocket_connection(&inner, descriptor, true, websocket_options, None, None);
                        return;
                    }
                    mark_ready(&inner);
                    run_socket_io_loop(&inner, is_udp);
                }
                AcceptedReady::Udp(channel) => {
                    mark_ready(&inner);
                    run_inbound_udp_loop(&inner, channel);
                }
            }
            finish_worker_exit(&inner);
            return;
        }

        let Some(endpoint_kind) = endpoints::endpoint_kind(endpoint_id) else {
            finish_worker_failed(&inner, ERROR_DOMAIN_POSIX, DARWIN_EINVAL);
            return;
        };
        let Some(pipe) = inner.wake_pipe.as_ref() else {
            finish_worker_failed(&inner, ERROR_DOMAIN_POSIX, DARWIN_EINVAL);
            return;
        };

        let outcome = match resolve_target(&endpoint_kind, &parameters_snapshot) {
            ConnectTarget::Waiting(code) => {
                let error = create_posix_error(code);
                transition_state(&inner, CONNECTION_STATE_WAITING, error);
                counted::release(error);
                if wait_for_restart_or_cancel(&inner) {
                    continue;
                }
                finalize_cancelled(&inner);
                return;
            }
            ConnectTarget::Failed { domain, code } => {
                finish_worker_failed(&inner, domain, code);
                return;
            }
            ConnectTarget::UnixPath(path) => connect_unix_socket(&path, is_udp).map(|descriptor| (descriptor, true)),
            ConnectTarget::SyntheticOffline { ipv4, port } => {
                connect_synthetic_offline(ipv4, port).map(|descriptor| (descriptor, false))
            }
            ConnectTarget::SocketAddresses { addresses, is_loopback } => {
                let mut last_error = DARWIN_EINVAL;
                let mut connected = None;
                for address in addresses {
                    {
                        let mut core = inner.core.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
                        core.cancel_current_attempt = false;
                    }
                    let stop_check = || {
                        let core = inner.core.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
                        core.cancelled || core.cancel_current_attempt
                    };
                    match connect_ip_socket(address, is_udp, &parameters_snapshot, pipe, &stop_check) {
                        Ok(descriptor) => {
                            connected = Some((descriptor, is_loopback));
                            break;
                        }
                        Err(code) => {
                            last_error = code;
                            if check_cancelled(&inner) {
                                break;
                            }
                        }
                    }
                }
                connected.ok_or(last_error)
            }
        };

        match outcome {
            Ok((descriptor, is_loopback)) => {
                let local_address = socket_local_address(descriptor);
                let remote_address = socket_peer_address(descriptor);
                {
                    let mut core = inner.core.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
                    if core.cancelled {
                        drop(core);
                        close_socket(descriptor);
                        finalize_cancelled(&inner);
                        return;
                    }
                    core.socket_descriptor = descriptor;
                    core.local_address = local_address;
                    core.remote_address = remote_address;
                    core.is_loopback = is_loopback;
                }
                if !is_udp {
                    if let Some(websocket_options) = parameters_snapshot.stack.websocket_options {
                        run_websocket_connection(
                            &inner,
                            descriptor,
                            false,
                            websocket_options,
                            Some(&endpoint_kind),
                            url_path,
                        );
                        return;
                    }
                }
                mark_ready(&inner);
                run_socket_io_loop(&inner, is_udp);
                finish_worker_exit(&inner);
                return;
            }
            Err(code) => {
                if check_cancelled(&inner) {
                    finalize_cancelled(&inner);
                } else {
                    finish_worker_failed(&inner, ERROR_DOMAIN_POSIX, code);
                }
                return;
            }
        }
    }
}

/// Fails all pending I/O operations and moves the connection to `nw_connection_state_failed`.
pub(super) fn fail_connection_io(inner: &Arc<ConnectionInner>, darwin_code: i32) {
    let error = create_posix_error(darwin_code);
    inner
        .core
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .failure_code = darwin_code;
    fail_all_pending(inner, ERROR_DOMAIN_POSIX, darwin_code);
    emit_not_viable(inner);
    transition_state(inner, CONNECTION_STATE_FAILED, error);
    counted::release(error);
}

/// Transitions the connection to `nw_connection_state_cancelled`, closing sockets and handlers.
pub(super) fn finalize_cancelled(inner: &Arc<ConnectionInner>) {
    emit_not_viable(inner);
    fail_all_pending(inner, ERROR_DOMAIN_POSIX, DARWIN_ECANCELED);
    let (descriptor, force_cancelled, is_udp, udp_channel) = {
        let mut core = inner.core.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        core.worker_exited = true;
        let udp_channel = match &core.transport {
            ConnectionTransport::AcceptedUdp { channel, .. } => Some(channel.clone()),
            _ => None,
        };
        (
            std::mem::replace(&mut core.socket_descriptor, -1),
            core.force_cancelled,
            core.parameters.stack.transport_kind == Some(ProtocolKind::Udp),
            udp_channel,
        )
    };
    if let Some(channel) = udp_channel {
        let mut guard = channel.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        guard.closed = true;
        guard.incoming.clear();
    }
    if descriptor >= 0 {
        if force_cancelled && !is_udp {
            set_abortive_linger(descriptor);
        }
        close_socket(descriptor);
    }
    transition_state(inner, CONNECTION_STATE_CANCELLED, 0);
    let (handlers, self_retain) = {
        let mut core = inner.core.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        (
            [
                std::mem::replace(&mut core.state_handler, 0),
                std::mem::replace(&mut core.viability_handler, 0),
                std::mem::replace(&mut core.better_path_handler, 0),
                std::mem::replace(&mut core.path_handler, 0),
            ],
            std::mem::replace(&mut core.self_retain, 0),
        )
    };
    for block in handlers {
        release_block(block);
    }
    if self_retain != 0 {
        counted::release(self_retain);
    }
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

fn take_accepted_transport(inner: &Arc<ConnectionInner>) -> Option<AcceptedReady> {
    let mut core = inner.core.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let taken_tcp = match &mut core.transport {
        ConnectionTransport::AcceptedTcp {
            descriptor,
            local_address,
            remote_address,
        } => {
            let taken = std::mem::replace(descriptor, -1);
            (taken >= 0).then_some((taken, *local_address, *remote_address))
        }
        _ => None,
    };
    if let Some((descriptor, local_address, remote_address)) = taken_tcp {
        core.socket_descriptor = descriptor;
        core.local_address = local_address;
        core.remote_address = remote_address;
        core.is_loopback = true;
        return Some(AcceptedReady::Tcp);
    }
    let taken_udp = match &core.transport {
        ConnectionTransport::AcceptedUdp {
            channel,
            local_address,
            remote_address,
        } => Some((channel.clone(), *local_address, *remote_address)),
        _ => None,
    };
    if let Some((channel, local_address, remote_address)) = taken_udp {
        core.local_address = local_address;
        core.remote_address = Some(remote_address);
        core.is_loopback = true;
        return Some(AcceptedReady::Udp(channel));
    }
    None
}

pub(super) fn mark_ready(inner: &Arc<ConnectionInner>) {
    let (queue, viability_handler, path_handler, local_address, remote_address, is_loopback) = {
        let mut core = inner.core.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        core.viable = true;
        (
            core.queue,
            copy_block(core.viability_handler),
            copy_block(core.path_handler),
            core.local_address,
            core.remote_address,
            core.is_loopback,
        )
    };
    if path_handler != 0 {
        let path = create_connection_path(PATH_STATUS_SATISFIED, local_address, remote_address, is_loopback);
        dispatch_closure(queue, move || {
            let invoke: extern "C" fn(usize, Id) =
                unsafe { std::mem::transmute((*(path_handler as *const BlockHeader)).invoke) };
            invoke(path_handler, path);
            counted::release(path);
            release_block(path_handler);
        });
    }
    if viability_handler != 0 {
        dispatch_closure(queue, move || {
            let invoke: extern "C" fn(usize, bool) =
                unsafe { std::mem::transmute((*(viability_handler as *const BlockHeader)).invoke) };
            invoke(viability_handler, true);
            release_block(viability_handler);
        });
    }
    transition_state(inner, CONNECTION_STATE_READY, 0);
}

pub(super) fn finish_worker_failed(inner: &Arc<ConnectionInner>, domain: i32, code: i32) {
    let error = create_error(domain, code);
    fail_all_pending(inner, domain, code);
    transition_state(inner, CONNECTION_STATE_FAILED, error);
    counted::release(error);
    finish_worker_exit(inner);
}

pub(super) fn finish_worker_exit(inner: &Arc<ConnectionInner>) {
    let should_finalize_cancel = {
        let mut core = inner.core.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        core.worker_exited = true;
        core.cancelled
    };
    if should_finalize_cancel {
        finalize_cancelled(inner);
    }
}

fn transition_state(inner: &Arc<ConnectionInner>, next_state: i32, error: Id) {
    let (queue, handler) = {
        let mut core = inner.core.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if core.state == CONNECTION_STATE_CANCELLED || core.state == next_state {
            return;
        }
        core.state = next_state;
        (core.queue, copy_block(core.state_handler))
    };
    if handler == 0 {
        return;
    }
    if error != 0 {
        counted::retain(error);
    }
    dispatch_closure(queue, move || {
        let invoke: extern "C" fn(usize, i32, Id) =
            unsafe { std::mem::transmute((*(handler as *const BlockHeader)).invoke) };
        invoke(handler, next_state, error);
        if error != 0 {
            counted::release(error);
        }
        release_block(handler);
    });
}

fn emit_not_viable(inner: &Arc<ConnectionInner>) {
    let (queue, handler) = {
        let mut core = inner.core.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if !core.viable {
            return;
        }
        core.viable = false;
        (core.queue, copy_block(core.viability_handler))
    };
    if handler != 0 {
        dispatch_closure(queue, move || {
            let invoke: extern "C" fn(usize, bool) =
                unsafe { std::mem::transmute((*(handler as *const BlockHeader)).invoke) };
            invoke(handler, false);
            release_block(handler);
        });
    }
}

fn fail_all_pending(inner: &Arc<ConnectionInner>, domain: i32, code: i32) {
    let (queue, sends, receives) = {
        let mut core = inner.core.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        core.failing = true;
        (
            core.queue,
            std::mem::take(&mut core.pending_sends),
            std::mem::take(&mut core.pending_receives),
        )
    };
    for send in sends {
        if send.completion != 0 {
            let error = create_error(domain, code);
            deliver_send_completion(queue, send.completion, error);
        }
        if let Some(callback) = send.websocket.and_then(|metadata| metadata.pong_callback) {
            callback.deliver(create_error(domain, code));
        }
    }
    for receive in receives {
        if receive.completion != 0 {
            let error = create_error(domain, code);
            deliver_receive_completion(queue, receive.completion, None, 0, true, error);
        }
    }
}

fn check_cancelled(inner: &Arc<ConnectionInner>) -> bool {
    inner
        .core
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .cancelled
}

fn wait_for_restart_or_cancel(inner: &Arc<ConnectionInner>) -> bool {
    let Some(pipe) = inner.wake_pipe.as_ref() else {
        return false;
    };
    loop {
        {
            let mut core = inner.core.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            if core.cancelled {
                return false;
            }
            if core.restart_requested {
                core.restart_requested = false;
                return true;
            }
        }
        let mut entry = libc::pollfd {
            fd: pipe.read_descriptor(),
            events: libc::POLLIN,
            revents: 0,
        };
        let _ = unsafe { libc::poll(&mut entry, 1, POLL_WAIT_MILLISECONDS) };
        if entry.revents != 0 {
            pipe.drain();
        }
    }
}
