//! TLS handshake and encrypted read/write drivers for `CFStream` and `NSStream` socket pairs.
//!
//! Used by `super::socket_pair_tls` to upgrade connected TCP stream pairs to TLS through
//! `SecureChannel`, populate `kCFStreamPropertySSLPeerTrust` and peer certificates even on
//! verification failure, and read/write decrypted or encrypted bytes against a single deadline.
//!
//! Uses `super::{socket_pair_connect, socket_pair_tls}`, `crate::apple::shared::counted`, and
//! `crate::apple_system::secure_channel`.
//!
//! Main parts, in order: `ensure_tls_secured`, `store_peer_trust`, `read_tls_bytes`, and
//! `write_tls_bytes`.

use std::time::{Duration, Instant};

use super::socket_pair_connect::{
    build_peer_trust_objects, io_deadline, peer_ip_of_descriptor, read_wire_chunk_until, write_all_until,
    SecurityLevel, HANDSHAKE_TIMEOUT_SECONDS,
};
use super::socket_pair_tls::{ensure_tcp_connected, mark_failed, SocketPairTarget, SocketStreamPair};
use crate::apple::shared::counted;
use crate::apple_system::secure_channel::{
    ChannelError, ChannelSettings, HandshakeOutcome, ReadOutcome, SecureChannel, ERROR_SSL_PROTOCOL,
    ERROR_SSL_RECORD_OVERFLOW, TLS_VERSION_1_0, TLS_VERSION_1_2, TLS_VERSION_1_3,
};

/// Runs the TLS handshake on `state` once TCP is connected, storing peer trust on completion or error.
pub(super) fn ensure_tls_secured(state: &mut SocketStreamPair) -> Result<(), (&'static str, isize)> {
    ensure_tcp_connected(state)?;
    if state.ssl.security_level == SecurityLevel::None || state.tls_ready {
        return Ok(());
    }
    if state.ssl.security_level == SecurityLevel::UnsupportedLegacy {
        mark_failed(state, "NSOSStatusErrorDomain", ERROR_SSL_PROTOCOL as isize);
        return Err((state.failed_domain, state.failed_code));
    }

    let default_host = match &state.target {
        SocketPairTarget::Host { host, .. } if !host.is_empty() => Some(host.clone()),
        SocketPairTarget::NativeDescriptor(_) => peer_ip_of_descriptor(state.descriptor),
        _ => None,
    };
    let server_name = if state.ssl.is_server || state.ssl.disable_peer_name_check {
        None
    } else {
        state.ssl.ssl_peer_name.clone().or(default_host)
    };
    let min_protocol = match state.ssl.security_level {
        SecurityLevel::Tls10 => Some(TLS_VERSION_1_0),
        _ => Some(TLS_VERSION_1_2),
    };
    let settings = ChannelSettings {
        is_server: state.ssl.is_server,
        server_name: server_name.clone(),
        min_protocol,
        max_protocol: Some(TLS_VERSION_1_3),
        alpn_protocols: Vec::new(),
        cipher_suites: Vec::new(),
        local_identity: state.ssl.local_identity.clone(),
        verify_peer: !state.ssl.is_server && state.ssl.validates_certificate_chain,
        verify_hostname: !state.ssl.is_server && !state.ssl.disable_peer_name_check,
        allow_any_root: !state.ssl.is_server && state.ssl.allows_any_root,
        defer_peer_verification: false,
        custom_anchors_der: None,
        request_client_certificate: false,
        require_client_certificate: false,
    };

    let mut channel = match SecureChannel::new(settings) {
        Ok(channel) => channel,
        Err(error) => {
            mark_failed(state, "NSOSStatusErrorDomain", error.to_stream_os_status() as isize);
            return Err((state.failed_domain, state.failed_code));
        }
    };

    let descriptor = state.descriptor;
    let deadline = Instant::now() + Duration::from_secs(HANDSHAKE_TIMEOUT_SECONDS);
    loop {
        let outcome = channel.handshake();
        let encrypted = channel.take_encrypted();
        if !encrypted.is_empty() {
            if let Err(code) = write_all_until(descriptor, &encrypted, deadline) {
                store_peer_trust(state, &channel.peer_certificates_der(), server_name.as_deref());
                mark_failed(state, "NSPOSIXErrorDomain", code);
                return Err((state.failed_domain, state.failed_code));
            }
        }
        match outcome {
            Ok(HandshakeOutcome::Complete) => break,
            Ok(HandshakeOutcome::NeedsOutput) => continue,
            Ok(HandshakeOutcome::NeedsInput) => match read_wire_chunk_until(descriptor, deadline) {
                Ok(bytes) if !bytes.is_empty() => {
                    if let Err(error) = channel.feed_encrypted(&bytes) {
                        store_peer_trust(state, &channel.peer_certificates_der(), server_name.as_deref());
                        mark_failed(state, "NSOSStatusErrorDomain", error.to_stream_os_status() as isize);
                        return Err((state.failed_domain, state.failed_code));
                    }
                }
                Ok(_) => {
                    channel.note_transport_eof();
                    store_peer_trust(state, &channel.peer_certificates_der(), server_name.as_deref());
                    mark_failed(state, "NSOSStatusErrorDomain", ERROR_SSL_RECORD_OVERFLOW as isize);
                    return Err((state.failed_domain, state.failed_code));
                }
                Err(code) => {
                    store_peer_trust(state, &channel.peer_certificates_der(), server_name.as_deref());
                    mark_failed(state, "NSPOSIXErrorDomain", code);
                    return Err((state.failed_domain, state.failed_code));
                }
            },
            Ok(HandshakeOutcome::VerifyPeer) => {
                store_peer_trust(state, &channel.peer_certificates_der(), server_name.as_deref());
                mark_failed(state, "NSOSStatusErrorDomain", ERROR_SSL_PROTOCOL as isize);
                return Err((state.failed_domain, state.failed_code));
            }
            Err(error) => {
                store_peer_trust(state, &channel.peer_certificates_der(), server_name.as_deref());
                mark_failed(state, "NSOSStatusErrorDomain", error.to_stream_os_status() as isize);
                return Err((state.failed_domain, state.failed_code));
            }
        }
    }

    store_peer_trust(state, &channel.peer_certificates_der(), server_name.as_deref());
    state.channel = Some(channel);
    state.tls_ready = true;
    Ok(())
}

/// Reads decrypted application bytes from `state`'s TLS channel, detecting clean EOF or truncation.
pub(super) fn read_tls_bytes(state: &mut SocketStreamPair, output: &mut [u8]) -> isize {
    let descriptor = state.descriptor;
    let deadline = io_deadline();
    loop {
        let outcome = {
            let Some(channel) = state.channel.as_mut() else {
                return -1;
            };
            let result = channel.read_plain(output);
            let outgoing = channel.take_encrypted();
            if !outgoing.is_empty() {
                let _ = write_all_until(descriptor, &outgoing, deadline);
            }
            result
        };
        match outcome {
            Ok(ReadOutcome::Data(count)) => {
                if state
                    .channel
                    .as_ref()
                    .is_some_and(|channel| channel.buffered_plain_bytes() == 0)
                {
                    let mut byte = 0u8;
                    let peeked = unsafe {
                        libc::recv(
                            descriptor,
                            (&mut byte as *mut u8).cast(),
                            1,
                            libc::MSG_PEEK | libc::MSG_DONTWAIT,
                        )
                    };
                    if peeked == 0 {
                        state.read_eof = true;
                        if let Some(channel) = state.channel.as_mut() {
                            channel.note_transport_eof();
                        }
                    }
                }
                return count as isize;
            }
            Ok(ReadOutcome::EndOfStream) => {
                state.read_eof = true;
                return 0;
            }
            Ok(ReadOutcome::WouldBlock) => match read_wire_chunk_until(descriptor, deadline) {
                Ok(bytes) if !bytes.is_empty() => {
                    if let Some(channel) = state.channel.as_mut() {
                        if let Err(error) = channel.feed_encrypted(&bytes) {
                            mark_failed(state, "NSOSStatusErrorDomain", error.to_stream_os_status() as isize);
                            return -1;
                        }
                    }
                }
                Ok(_) => {
                    if let Some(channel) = state.channel.as_mut() {
                        channel.note_transport_eof();
                    }
                    state.read_eof = true;
                    return 0;
                }
                Err(code) => {
                    mark_failed(state, "NSPOSIXErrorDomain", code);
                    return -1;
                }
            },
            Err(ChannelError::ClosedAbort) => {
                state.read_eof = true;
                return 0;
            }
            Err(error) => {
                mark_failed(state, "NSOSStatusErrorDomain", error.to_stream_os_status() as isize);
                return -1;
            }
        }
    }
}

/// Encrypts `input` through `state`'s TLS channel and writes all produced wire bytes.
pub(super) fn write_tls_bytes(state: &mut SocketStreamPair, input: &[u8]) -> isize {
    let descriptor = state.descriptor;
    let (written, encrypted) = {
        let Some(channel) = state.channel.as_mut() else {
            return -1;
        };
        match channel.write_plain(input) {
            Ok(count) => (count, channel.take_encrypted()),
            Err(error) => {
                mark_failed(state, "NSOSStatusErrorDomain", error.to_stream_os_status() as isize);
                return -1;
            }
        }
    };
    if !encrypted.is_empty() {
        if let Err(code) = write_all_until(descriptor, &encrypted, io_deadline()) {
            mark_failed(state, "NSPOSIXErrorDomain", code);
            return -1;
        }
    }
    written as isize
}

fn store_peer_trust(state: &mut SocketStreamPair, chain_der: &[Vec<u8>], server_name: Option<&str>) {
    let (trust, certs_array) = build_peer_trust_objects(chain_der, server_name, state.ssl.is_server);
    if trust == 0 && certs_array == 0 {
        return;
    }
    if state.peer_trust != 0 {
        counted::release(state.peer_trust);
    }
    state.peer_trust = trust;
    if state.peer_certificates != 0 {
        counted::release(state.peer_certificates);
    }
    state.peer_certificates = certs_array;
}
