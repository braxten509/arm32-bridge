//! Background socket accept and UDP packet dispatch worker for `nw_listener_t`.
//!
//! Used by `super::listeners` to bind a local TCP or UDP listening socket, enforce TLS and
//! offline loopback rules, accept inbound TCP connections, demultiplex UDP peers onto inbound
//! `nw_connection_t` objects, and exit cleanly on failure or cancellation.
//!
//! Uses `super::{connections, endpoints, listeners, parameters, protocols, socket_helpers,
//! support}`, `crate::apple::shared::counted`, and `gamebridge_offline`.
//!
//! Main parts, in order: listener poll/backlog constants, `run_listener_worker`, bind-address
//! selection, TCP accept loop, and UDP receive-dispatch loop.

use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::os::unix::io::RawFd;
use std::sync::{Arc, Mutex};

use super::connection_worker::{ConnectionInnerHandle, InboundUdpChannel};
use super::connections::{create_inbound_tcp_connection, create_inbound_udp_connection};
use super::endpoints::{apple_bytes_to_socket_address, EndpointKind};
use super::listeners::{
    deliver_new_connection, finalize_listener_cancelled, publish_bonjour_if_configured, transition_listener_state,
    ListenerInner, LISTENER_STATE_FAILED, LISTENER_STATE_READY,
};
use super::parameters::ParametersSnapshot;
use super::protocols::{ProtocolKind, IP_VERSION_6};
use super::socket_helpers::{
    bind_socket_address, close_socket, current_darwin_errno, host_to_socket_address, is_loopback_ip, set_close_on_exec,
    set_nonblocking, socket_local_address,
};
use super::support::{create_error, create_posix_error, ERROR_DOMAIN_TLS, TLS_ERROR_PROTOCOL};
use crate::apple::shared::counted;

const LISTEN_BACKLOG: i32 = 128;
const POLL_SLICE_MILLISECONDS: i32 = 250;
const MAX_UDP_PACKET_BYTES: usize = 65536;

/// Binds and drives the listening socket for `inner` until failure or cancellation.
pub(super) fn run_listener_worker(inner: Arc<ListenerInner>) {
    let (parameters_snapshot, requested_port) = {
        let core = inner.core.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if core.cancelled {
            drop(core);
            finalize_listener_cancelled(&inner);
            return;
        }
        (core.parameters.clone(), core.requested_port)
    };
    if parameters_snapshot.stack.has_tls {
        let error = create_error(ERROR_DOMAIN_TLS, TLS_ERROR_PROTOCOL);
        finish_listener_failed(&inner, error);
        return;
    }
    if parameters_snapshot.stack.transport_kind == Some(ProtocolKind::Quic) {
        let error = create_posix_error(super::socket_helpers::DARWIN_ENOTSUP);
        finish_listener_failed(&inner, error);
        return;
    }

    let is_udp = parameters_snapshot.stack.transport_kind == Some(ProtocolKind::Udp);
    let bind_address = choose_bind_address(requested_port, &parameters_snapshot);
    let domain = match bind_address {
        SocketAddr::V4(_) => libc::AF_INET,
        SocketAddr::V6(_) => libc::AF_INET6,
    };
    let socket_type = if is_udp { libc::SOCK_DGRAM } else { libc::SOCK_STREAM };
    let descriptor = unsafe { libc::socket(domain, socket_type, 0) };
    if descriptor < 0 {
        let error = create_posix_error(current_darwin_errno());
        finish_listener_failed(&inner, error);
        return;
    }
    set_close_on_exec(descriptor);
    set_nonblocking(descriptor, true);
    if let Err(code) = bind_socket_address(descriptor, bind_address, parameters_snapshot.reuse_local_address) {
        close_socket(descriptor);
        let error = create_posix_error(code);
        finish_listener_failed(&inner, error);
        return;
    }
    if !is_udp && unsafe { libc::listen(descriptor, LISTEN_BACKLOG) } != 0 {
        let code = current_darwin_errno();
        close_socket(descriptor);
        let error = create_posix_error(code);
        finish_listener_failed(&inner, error);
        return;
    }
    let actual_address = socket_local_address(descriptor).unwrap_or(bind_address);
    {
        let mut core = inner.core.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        core.bound_port = actual_address.port();
        core.bound_address = Some(actual_address);
    }
    publish_bonjour_if_configured(&inner, actual_address);
    transition_listener_state(&inner, LISTENER_STATE_READY, 0);

    if is_udp {
        run_udp_listener_loop(&inner, descriptor, actual_address, &parameters_snapshot);
    } else {
        run_tcp_listener_loop(&inner, descriptor, actual_address, &parameters_snapshot);
    }
    close_socket(descriptor);
    finalize_listener_cancelled(&inner);
}

fn finish_listener_failed(inner: &Arc<ListenerInner>, error: usize) {
    transition_listener_state(inner, LISTENER_STATE_FAILED, error);
    counted::release(error);
    let should_finalize_cancel = {
        let mut core = inner.core.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        core.worker_exited = true;
        core.cancelled
    };
    if should_finalize_cancel {
        finalize_listener_cancelled(inner);
    }
}

fn choose_bind_address(requested_port: u16, parameters: &ParametersSnapshot) -> SocketAddr {
    if let Some(EndpointKind::Address { apple_sockaddr, .. }) = &parameters.local_endpoint {
        if let Some(local_address) = apple_bytes_to_socket_address(apple_sockaddr) {
            let port = if requested_port != 0 {
                requested_port
            } else {
                local_address.port()
            };
            return SocketAddr::new(local_address.ip(), port);
        }
    }
    if parameters.stack.ip_options.version == IP_VERSION_6 {
        SocketAddr::new(IpAddr::V6(Ipv6Addr::LOCALHOST), requested_port)
    } else {
        SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), requested_port)
    }
}

fn run_tcp_listener_loop(
    inner: &Arc<ListenerInner>,
    descriptor: RawFd,
    local_address: SocketAddr,
    parameters: &ParametersSnapshot,
) {
    let Some(pipe) = inner.wake_pipe.as_ref() else {
        return;
    };
    loop {
        if is_listener_cancelled(inner) {
            break;
        }
        let mut entries = [
            libc::pollfd {
                fd: descriptor,
                events: libc::POLLIN,
                revents: 0,
            },
            libc::pollfd {
                fd: pipe.read_descriptor(),
                events: libc::POLLIN,
                revents: 0,
            },
        ];
        let ready = unsafe {
            libc::poll(
                entries.as_mut_ptr(),
                entries.len() as libc::nfds_t,
                POLL_SLICE_MILLISECONDS,
            )
        };
        if ready < 0 {
            let error = unsafe { *crate::apple_system::host_errno() };
            if error == libc::EINTR {
                continue;
            }
            break;
        }
        if entries[1].revents != 0 {
            pipe.drain();
            if is_listener_cancelled(inner) {
                break;
            }
        }
        if entries[0].revents & libc::POLLIN != 0 {
            loop {
                let mut storage: libc::sockaddr_storage = unsafe { std::mem::zeroed() };
                let mut length = std::mem::size_of::<libc::sockaddr_storage>() as libc::socklen_t;
                let accepted =
                    unsafe { libc::accept(descriptor, &mut storage as *mut _ as *mut libc::sockaddr, &mut length) };
                if accepted < 0 {
                    break;
                }
                let peer_address = host_to_socket_address(&storage);
                if let Some(peer) = peer_address {
                    if !is_loopback_ip(peer.ip())
                        && gamebridge_offline::global_mode() != gamebridge_offline::OfflineMode::Record
                    {
                        close_socket(accepted);
                        continue;
                    }
                }
                set_close_on_exec(accepted);
                let connection =
                    create_inbound_tcp_connection(accepted, Some(local_address), peer_address, parameters.clone());
                deliver_new_connection(inner, connection);
            }
        }
    }
}

fn run_udp_listener_loop(
    inner: &Arc<ListenerInner>,
    descriptor: RawFd,
    local_address: SocketAddr,
    parameters: &ParametersSnapshot,
) {
    let Some(pipe) = inner.wake_pipe.as_ref() else {
        return;
    };
    let mut peers: HashMap<SocketAddr, (Arc<Mutex<InboundUdpChannel>>, Arc<ConnectionInnerHandle>)> = HashMap::new();
    let mut buffer = vec![0u8; MAX_UDP_PACKET_BYTES];
    loop {
        if is_listener_cancelled(inner) {
            break;
        }
        let mut entries = [
            libc::pollfd {
                fd: descriptor,
                events: libc::POLLIN,
                revents: 0,
            },
            libc::pollfd {
                fd: pipe.read_descriptor(),
                events: libc::POLLIN,
                revents: 0,
            },
        ];
        let ready = unsafe {
            libc::poll(
                entries.as_mut_ptr(),
                entries.len() as libc::nfds_t,
                POLL_SLICE_MILLISECONDS,
            )
        };
        if ready < 0 {
            let error = unsafe { *crate::apple_system::host_errno() };
            if error == libc::EINTR {
                continue;
            }
            break;
        }
        if entries[1].revents != 0 {
            pipe.drain();
            if is_listener_cancelled(inner) {
                break;
            }
        }
        if entries[0].revents & libc::POLLIN != 0 {
            loop {
                let mut storage: libc::sockaddr_storage = unsafe { std::mem::zeroed() };
                let mut length = std::mem::size_of::<libc::sockaddr_storage>() as libc::socklen_t;
                let count = unsafe {
                    libc::recvfrom(
                        descriptor,
                        buffer.as_mut_ptr() as *mut libc::c_void,
                        buffer.len(),
                        libc::MSG_DONTWAIT,
                        &mut storage as *mut _ as *mut libc::sockaddr,
                        &mut length,
                    )
                };
                if count < 0 {
                    break;
                }
                let Some(peer_address) = host_to_socket_address(&storage) else {
                    continue;
                };
                let mut pending = Some(buffer[..count as usize].to_vec());
                if let Some((channel, handle)) = peers.get(&peer_address) {
                    let bytes = pending.take().unwrap();
                    if let Err(returned) = ConnectionInnerHandle::try_push_datagram(channel, handle, bytes) {
                        pending = Some(returned);
                        peers.remove(&peer_address);
                    }
                }
                if let Some(payload) = pending {
                    let duplicated = unsafe { libc::dup(descriptor) };
                    if duplicated < 0 {
                        continue;
                    }
                    set_close_on_exec(duplicated);
                    let (connection, channel, handle) = create_inbound_udp_connection(
                        duplicated,
                        Some(local_address),
                        peer_address,
                        parameters.clone(),
                    );
                    let _ = ConnectionInnerHandle::try_push_datagram(&channel, &handle, payload);
                    peers.insert(peer_address, (channel, handle));
                    deliver_new_connection(inner, connection);
                }
            }
        }
    }
    for (_, (channel, handle)) in peers {
        ConnectionInnerHandle::close_channel(&channel, &handle);
    }
}

fn is_listener_cancelled(inner: &Arc<ListenerInner>) -> bool {
    inner
        .core
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .cancelled
}
