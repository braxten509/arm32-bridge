//! Non-blocking TLS handshake and encrypted socket I/O loops for `nw_connection_t`.
//!
//! Used by `super::connection_worker` and `super::websocket_frames` to upgrade connected TCP
//! sockets to TLS via `crate::apple_system::secure_channel::SecureChannel`, invoke verify and
//! challenge blocks through `super::tls_blocks`, store `sec_protocol_metadata_t`, and pump
//! encrypted reads/writes for plain TLS and `wss` WebSockets.
//!
//! Uses `super::{connection_worker, connections, content_context, endpoints, parameters,
//! protocols, socket_helpers, support, tls_blocks, websocket_frames, websocket_transport}`,
//! `crate::apple::core_data::security`, `crate::apple::shared::counted`, and
//! `crate::apple_system::{io, mach, secure_channel}`.
//!
//! Main parts, in order: timeout constants and `TlsHandshakeOutcome`, entry points
//! (`run_tls_connection`, `perform_tls_handshake`, `run_tls_socket_io_loop`), and poll/pump
//! helpers.

use std::io::{ErrorKind, Read, Write};
use std::os::unix::io::RawFd;
use std::sync::Arc;
use std::time::Duration;

use super::connection_worker::{
    deliver_receive_completion, deliver_send_completion, fail_connection_io, finish_worker_exit, finish_worker_failed,
    mark_ready, wait_after_tls_error,
};
use super::connections::{ConnectionInner, STREAM_MESSAGE_CHUNK_BYTES};
use super::content_context::create_received_context;
use super::endpoints::{apple_bytes_to_socket_address, EndpointKind};
use super::framer_pipeline::{run_framed_connection, FramerTransport};
use super::parameters::ParametersSnapshot;
use super::protocols::{allocate_metadata, IpMetadataState, ProtocolKind, ProtocolMetadataState};
use super::socket_helpers::close_socket;
use super::support::ERROR_DOMAIN_TLS;
use super::tls_blocks::{request_challenge_identity, run_verify_block};
pub(super) use super::tls_blocks::{NonBlockingTlsSocket, TlsHandshakeOutcome};
use super::websocket_frames::TransportStream;
use super::websocket_transport::run_websocket_connection;
use crate::apple::core_data::security::protocol_metadata::create_sec_protocol_metadata;
use crate::apple::core_data::security::protocol_options::SecProtocolOptionsSnapshot;
use crate::apple::core_data::security::protocol_types::wrap_sec_trust;
use crate::apple::core_data::security::trust::create_trust_for_der_chain;
use crate::apple::shared::counted;
use crate::apple_objects::runtime::Id;
use crate::apple_system::io::apple_errno;
use crate::apple_system::mach;
use crate::apple_system::secure_channel::{
    ChannelSettings, HandshakeOutcome, SecureChannel, ERROR_SSL_BAD_CERT, ERROR_SSL_BAD_CONFIGURATION,
};

const POLL_SLICE_MILLISECONDS: i32 = 250;
const DEFAULT_HANDSHAKE_TIMEOUT_SECONDS: u64 = 30;

/// Runs a complete TLS (or TLS + WebSocket) connection lifecycle; returns `true` to restart.
pub(super) fn run_tls_connection(
    inner: &Arc<ConnectionInner>,
    descriptor: RawFd,
    is_server: bool,
    parameters_snapshot: ParametersSnapshot,
    endpoint_kind: Option<&EndpointKind>,
    url_path: Option<String>,
) -> bool {
    let default_server_name = if is_server {
        None
    } else {
        match endpoint_kind {
            Some(EndpointKind::Host { hostname, .. }) => {
                let text = hostname.to_string_lossy().into_owned();
                (!text.is_empty()).then_some(text)
            }
            Some(EndpointKind::Address { apple_sockaddr, .. }) => {
                apple_bytes_to_socket_address(apple_sockaddr).map(|address| address.ip().to_string())
            }
            _ => None,
        }
    };
    let tls_options = parameters_snapshot.stack.tls_options.clone().unwrap_or_default();
    let timeout_seconds = if parameters_snapshot.stack.tcp_options.connection_timeout > 0 {
        u64::from(parameters_snapshot.stack.tcp_options.connection_timeout)
    } else {
        DEFAULT_HANDSHAKE_TIMEOUT_SECONDS
    };
    let tls_socket = match perform_tls_handshake(
        inner,
        descriptor,
        is_server,
        &tls_options,
        default_server_name.as_deref(),
        Duration::from_secs(timeout_seconds),
    ) {
        TlsHandshakeOutcome::Ready(socket) => socket,
        TlsHandshakeOutcome::Cancelled => {
            finish_worker_exit(inner);
            return false;
        }
        TlsHandshakeOutcome::Failed { domain, code } => {
            if !is_server && domain == ERROR_DOMAIN_TLS {
                let closed = {
                    let mut core = inner.core.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
                    std::mem::replace(&mut core.socket_descriptor, -1)
                };
                if closed >= 0 {
                    close_socket(closed);
                }
                return wait_after_tls_error(inner, domain, code);
            }
            finish_worker_failed(inner, domain, code);
            return false;
        }
    };
    if let Some(websocket_options) = parameters_snapshot.stack.websocket_options {
        run_websocket_connection(
            inner,
            TransportStream::Tls(Box::new(tls_socket)),
            is_server,
            websocket_options,
            endpoint_kind,
            url_path,
        );
        return false;
    }
    if !parameters_snapshot.stack.framers.is_empty() {
        run_framed_connection(inner, FramerTransport::Tls(Box::new(tls_socket)));
        return false;
    }
    mark_ready(inner);
    run_tls_socket_io_loop(inner, tls_socket);
    finish_worker_exit(inner);
    false
}

/// Runs the TLS handshake over `descriptor`, honoring verify/challenge blocks and network budget.
pub(super) fn perform_tls_handshake(
    inner: &Arc<ConnectionInner>,
    descriptor: RawFd,
    is_server: bool,
    options: &SecProtocolOptionsSnapshot,
    default_server_name: Option<&str>,
    network_budget: Duration,
) -> TlsHandshakeOutcome {
    let mut local_identity = options.local_identity.clone();
    if is_server && local_identity.is_none() {
        if let Some(challenge_block) = &options.challenge_block {
            local_identity = request_challenge_identity(inner, challenge_block);
        }
    }
    if is_server && local_identity.is_none() {
        return TlsHandshakeOutcome::Failed {
            domain: ERROR_DOMAIN_TLS,
            code: ERROR_SSL_BAD_CONFIGURATION,
        };
    }

    if let Some(explicit_name) = options.server_name.as_deref() {
        if explicit_name.is_empty() {
            return TlsHandshakeOutcome::Failed {
                domain: ERROR_DOMAIN_TLS,
                code: ERROR_SSL_BAD_CONFIGURATION,
            };
        }
    }

    let server_name = if is_server {
        None
    } else {
        options
            .server_name
            .clone()
            .or_else(|| default_server_name.filter(|name| !name.is_empty()).map(String::from))
    };

    let has_verify_block = options.verify_block.is_some();
    let settings = ChannelSettings {
        is_server,
        server_name: server_name.clone(),
        min_protocol: options.min_tls_version,
        max_protocol: options.max_tls_version,
        alpn_protocols: options.application_protocols.clone(),
        cipher_suites: options.ciphersuites.clone(),
        local_identity,
        verify_peer: !is_server
            || options.peer_authentication_required == Some(true)
            || options.peer_authentication_optional
            || has_verify_block,
        verify_hostname: !is_server,
        allow_any_root: false,
        defer_peer_verification: has_verify_block,
        custom_anchors_der: None,
        request_client_certificate: is_server && options.peer_authentication_optional,
        require_client_certificate: is_server && options.peer_authentication_required == Some(true),
    };

    let channel = match SecureChannel::new(settings) {
        Ok(channel) => channel,
        Err(error) => {
            return TlsHandshakeOutcome::Failed {
                domain: ERROR_DOMAIN_TLS,
                code: error.to_network_os_status(),
            };
        }
    };

    let mut tls_socket = NonBlockingTlsSocket::new(descriptor, channel);
    let mut network_elapsed = Duration::ZERO;

    loop {
        if is_cancelled(inner) {
            return TlsHandshakeOutcome::Cancelled;
        }
        let outcome = tls_socket.channel.handshake();
        let encrypted = tls_socket.channel.take_encrypted();
        if !encrypted.is_empty() {
            tls_socket.outgoing.extend_from_slice(&encrypted);
        }
        if let Err(stop) = tls_socket.flush_during_handshake(inner, network_budget, &mut network_elapsed) {
            return stop.into();
        }
        match outcome {
            Ok(HandshakeOutcome::Complete) => {
                store_tls_metadata(inner, create_sec_protocol_metadata(tls_socket.channel.metadata()));
                return TlsHandshakeOutcome::Ready(tls_socket);
            }
            Ok(HandshakeOutcome::VerifyPeer) => {
                let channel_metadata = tls_socket.channel.metadata();
                let metadata_object = create_sec_protocol_metadata(channel_metadata.clone());
                let trusted = match &options.verify_block {
                    Some(verify_block) => {
                        let trust_ref = create_trust_for_der_chain(
                            &channel_metadata.peer_certificates_der,
                            server_name.as_deref(),
                            !is_server,
                        )
                        .unwrap_or(0);
                        let sec_trust = wrap_sec_trust(trust_ref);
                        if trust_ref != 0 {
                            counted::release(trust_ref);
                        }
                        let decision = run_verify_block(inner, verify_block, metadata_object, sec_trust);
                        if sec_trust != 0 {
                            counted::release(sec_trust);
                        }
                        decision
                    }
                    None => false,
                };
                if metadata_object != 0 {
                    counted::release(metadata_object);
                }
                if is_cancelled(inner) {
                    return TlsHandshakeOutcome::Cancelled;
                }
                if tls_socket.channel.approve_peer(trusted).is_err() {
                    let alert = tls_socket.channel.take_encrypted();
                    if !alert.is_empty() {
                        tls_socket.outgoing.extend_from_slice(&alert);
                    }
                    let _ = tls_socket.flush_encrypted();
                    return TlsHandshakeOutcome::Failed {
                        domain: ERROR_DOMAIN_TLS,
                        code: ERROR_SSL_BAD_CERT,
                    };
                }
                continue;
            }
            Ok(HandshakeOutcome::NeedsOutput) => continue,
            Ok(HandshakeOutcome::NeedsInput) => {
                match tls_socket.read_during_handshake(inner, network_budget, &mut network_elapsed) {
                    Ok(()) => continue,
                    Err(stop) => return stop.into(),
                }
            }
            Err(error) => {
                return TlsHandshakeOutcome::Failed {
                    domain: ERROR_DOMAIN_TLS,
                    code: error.to_network_os_status(),
                };
            }
        }
    }
}

fn run_tls_socket_io_loop(inner: &Arc<ConnectionInner>, mut tls_socket: NonBlockingTlsSocket) {
    let Some(pipe) = inner.wake_pipe.as_ref() else {
        return;
    };
    let descriptor = tls_socket.descriptor();
    let mut pending_final_shutdown = false;
    let mut closing_for_cancel = false;

    loop {
        let (want_read, has_queued_sends, cancelled, force_cancelled, eof_reached) = {
            let core = inner.core.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            (
                !core.pending_receives.is_empty() && !core.eof_reached,
                !core.pending_sends.is_empty(),
                core.cancelled,
                core.force_cancelled,
                core.eof_reached,
            )
        };
        if force_cancelled {
            break;
        }
        if cancelled && !has_queued_sends && !closing_for_cancel {
            closing_for_cancel = true;
            let _ = tls_socket.close_tls();
        }
        if closing_for_cancel && !tls_socket.has_pending_encrypted() {
            break;
        }
        if eof_reached {
            drain_eof_receives(inner);
        }
        if has_queued_sends || tls_socket.has_pending_encrypted() || pending_final_shutdown {
            if let Err(code) = pump_tls_sends(inner, &mut tls_socket, &mut pending_final_shutdown) {
                fail_connection_io(inner, code);
                break;
            }
        }
        if want_read {
            if let Err(code) = pump_tls_receives(inner, &mut tls_socket) {
                fail_connection_io(inner, code);
                break;
            }
        }
        let (still_read, still_sends, cancelled, force_cancelled) = {
            let core = inner.core.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            (
                !core.pending_receives.is_empty() && !core.eof_reached,
                !core.pending_sends.is_empty(),
                core.cancelled,
                core.force_cancelled,
            )
        };
        if force_cancelled {
            break;
        }
        if cancelled && !still_sends && !closing_for_cancel {
            closing_for_cancel = true;
            let _ = tls_socket.close_tls();
        }
        let still_write = still_sends || tls_socket.has_pending_encrypted() || pending_final_shutdown;
        if closing_for_cancel && !still_write {
            break;
        }
        if still_read && tls_socket.has_buffered_plain() {
            continue;
        }
        let mut socket_events = 0i16;
        if still_read {
            socket_events |= libc::POLLIN;
        }
        if still_write {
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
        let ready = unsafe { libc::poll(poll_pointer, count as libc::nfds_t, POLL_SLICE_MILLISECONDS) };
        if ready < 0 {
            let host_error = unsafe { *crate::apple_system::host_errno() };
            if host_error == libc::EINTR {
                continue;
            }
            break;
        }
        if entries[1].revents != 0 {
            pipe.drain();
        }
    }
}

fn pump_tls_sends(
    inner: &Arc<ConnectionInner>,
    tls_socket: &mut NonBlockingTlsSocket,
    pending_final_shutdown: &mut bool,
) -> Result<(), i32> {
    if let Err(error) = tls_socket.flush_encrypted() {
        if error.kind() == ErrorKind::WouldBlock {
            return Ok(());
        }
        return Err(apple_errno(error.raw_os_error().unwrap_or(libc::EIO)));
    }
    if *pending_final_shutdown && !tls_socket.has_pending_encrypted() {
        *pending_final_shutdown = false;
        unsafe { libc::shutdown(tls_socket.descriptor(), libc::SHUT_WR) };
    }
    loop {
        let mut core = inner.core.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let Some(front) = core.pending_sends.front_mut() else {
            return Ok(());
        };
        let remaining = &front.bytes[front.offset..];
        let done = if remaining.is_empty() {
            true
        } else {
            match tls_socket.write(remaining) {
                Ok(0) => return Ok(()),
                Ok(written) => {
                    front.offset += written;
                    front.offset >= front.bytes.len()
                }
                Err(error) if error.kind() == ErrorKind::WouldBlock => return Ok(()),
                Err(error) => return Err(apple_errno(error.raw_os_error().unwrap_or(libc::EIO))),
            }
        };
        if done {
            let finished = core.pending_sends.pop_front().unwrap();
            let queue = core.queue;
            drop(core);
            if finished.is_final_close {
                match tls_socket.close_tls() {
                    Ok(()) if !tls_socket.has_pending_encrypted() => {
                        unsafe { libc::shutdown(tls_socket.descriptor(), libc::SHUT_WR) };
                    }
                    Ok(()) => *pending_final_shutdown = true,
                    Err(error) if error.kind() == ErrorKind::WouldBlock => *pending_final_shutdown = true,
                    Err(error) => return Err(apple_errno(error.raw_os_error().unwrap_or(libc::EIO))),
                }
            }
            deliver_send_completion(queue, finished.completion, 0);
        }
    }
}

fn pump_tls_receives(inner: &Arc<ConnectionInner>, tls_socket: &mut NonBlockingTlsSocket) -> Result<(), i32> {
    loop {
        let (queue, calculate_receive_time, service_class, needed, max_read) = {
            let core = inner.core.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            let Some(front) = core.pending_receives.front() else {
                return Ok(());
            };
            let (min_len, max_len) = if front.is_message {
                (1usize, STREAM_MESSAGE_CHUNK_BYTES)
            } else {
                (
                    front.minimum_length,
                    front.maximum_length.saturating_sub(front.accumulated.len()),
                )
            };
            (
                core.queue,
                core.parameters.stack.ip_options.calculate_receive_time,
                core.parameters.service_class,
                min_len,
                max_len,
            )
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
            continue;
        }
        let mut chunk = vec![0u8; max_read.min(STREAM_MESSAGE_CHUNK_BYTES)];
        match tls_socket.read(&mut chunk) {
            Ok(0) => {
                finish_eof_receive(inner, queue, calculate_receive_time, service_class);
                return Ok(());
            }
            Err(error) if error.kind() == ErrorKind::UnexpectedEof => {
                finish_eof_receive(inner, queue, calculate_receive_time, service_class);
                return Ok(());
            }
            Ok(count) => {
                chunk.truncate(count);
                let ready_request = {
                    let mut core = inner.core.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
                    let Some(front) = core.pending_receives.front_mut() else {
                        return Ok(());
                    };
                    front.accumulated.extend_from_slice(&chunk);
                    if !front.is_message
                        && (front.accumulated.len() >= needed || front.accumulated.len() >= front.maximum_length)
                    {
                        core.pending_receives.pop_front()
                    } else {
                        None
                    }
                };
                if let Some(request) = ready_request {
                    let context = build_receive_context(false, calculate_receive_time, service_class);
                    deliver_receive_completion(queue, request.completion, Some(request.accumulated), context, false, 0);
                }
            }
            Err(error) if error.kind() == ErrorKind::WouldBlock => return Ok(()),
            Err(error) => return Err(apple_errno(error.raw_os_error().unwrap_or(libc::EIO))),
        }
    }
}

fn finish_eof_receive(inner: &Arc<ConnectionInner>, queue: usize, calculate_receive_time: bool, service_class: u32) {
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
}

fn store_tls_metadata(inner: &Arc<ConnectionInner>, metadata_object: Id) {
    if metadata_object == 0 {
        return;
    }
    let previous = {
        let mut core = inner.core.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        std::mem::replace(&mut core.tls_metadata, metadata_object)
    };
    if previous != 0 {
        counted::release(previous);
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

fn is_cancelled(inner: &Arc<ConnectionInner>) -> bool {
    inner
        .core
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .cancelled
}
