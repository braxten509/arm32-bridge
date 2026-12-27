//! Secure Transport handshake, read, write, and close pump over caller `SSLReadFunc`/`SSLWriteFunc`.
//!
//! Used by `super::secure_transport` to drive `SSLHandshake`, `SSLReHandshake`, `SSLRead`,
//! `SSLWrite`, and `SSLClose` through `SecureChannel` without holding any mutex across guest I/O
//! callbacks.
//!
//! Reads exact TLS records (5-byte header + payload) so blocking `SSLReadFunc` callbacks never
//! over-read, enforces single pump ownership, and distinguishes clean `close_notify`
//! (`errSSLClosedGraceful`) from truncation (`errSSLClosedAbort`).
//!
//! Uses `crate::apple::shared::counted`, `crate::apple_objects::runtime::Id`,
//! `crate::apple_system::secure_channel`, and `super::{secure_transport, trust}`.
//!
//! Main parts, in order: record size limits and `PumpGuard`, `ssl_handshake`/`ssl_re_handshake`/
//! `ssl_read`/`ssl_write`/`ssl_close`, and record-framed I/O helpers.

use std::sync::{Arc, Mutex};

use crate::apple::shared::counted;
use crate::apple_objects::runtime::Id;
use crate::apple_system::secure_channel::{
    ChannelSettings, HandshakeOutcome, ReadOutcome, SecureChannel, ERROR_SEC_PARAM, ERROR_SEC_UNIMPLEMENTED,
    ERROR_SSL_BAD_CONFIGURATION, ERROR_SSL_CLOSED_ABORT, ERROR_SSL_CLOSED_GRACEFUL, ERROR_SSL_INTERNAL,
    ERROR_SSL_RECORD_OVERFLOW, ERROR_SSL_SERVER_AUTH_COMPLETED, ERROR_SSL_WOULD_BLOCK,
};

use super::secure_transport::{
    lookup_context, SslContextState, SslReadFunc, SslWriteFunc, AUTHENTICATE_ALWAYS, AUTHENTICATE_TRY,
    CLIENT_CERT_SENT, SSL_STATE_ABORTED, SSL_STATE_CLOSED, SSL_STATE_CONNECTED, SSL_STATE_HANDSHAKE,
};
use super::trust::create_trust_for_der_chain;
use super::SUCCESS;

const TLS_RECORD_HEADER_BYTES: usize = 5;
const TLS_MAX_RECORD_PAYLOAD: usize = 18432;

struct PumpGuard {
    lock: Arc<Mutex<SslContextState>>,
}

impl PumpGuard {
    fn try_enter(lock: &Arc<Mutex<SslContextState>>) -> Result<Self, i32> {
        let mut state = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if state.in_pump {
            return Err(ERROR_SSL_INTERNAL);
        }
        state.in_pump = true;
        Ok(Self { lock: lock.clone() })
    }
}

impl Drop for PumpGuard {
    fn drop(&mut self) {
        self.lock
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .in_pump = false;
    }
}

/// Drives the Secure Transport TLS handshake (`SSLHandshake`).
pub(super) extern "C" fn ssl_handshake(context_id: Id) -> i32 {
    let Some(lock) = lookup_context(context_id) else {
        return ERROR_SEC_PARAM;
    };
    let _guard = match PumpGuard::try_enter(&lock) {
        Ok(guard) => guard,
        Err(status) => return status,
    };
    let (read_callback, write_callback, connection) = {
        let mut state = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if state.is_datagram {
            return ERROR_SEC_UNIMPLEMENTED;
        }
        if let Some(aborted) = state.aborted_status {
            return aborted;
        }
        if state.session_state == SSL_STATE_CONNECTED {
            return SUCCESS;
        }
        if state.session_state == SSL_STATE_CLOSED || state.session_state == SSL_STATE_ABORTED {
            return ERROR_SSL_CLOSED_ABORT;
        }
        let (Some(read_function), Some(write_function)) = (state.read_callback, state.write_callback) else {
            return ERROR_SSL_BAD_CONFIGURATION;
        };
        if state.awaiting_server_auth {
            state.awaiting_server_auth = false;
            if let Some(channel) = state.channel.as_mut() {
                if let Err(error) = channel.approve_peer(true) {
                    state.session_state = SSL_STATE_ABORTED;
                    return error.to_stream_os_status();
                }
            }
        }
        if state.channel.is_none() {
            let settings = build_channel_settings(&state);
            match SecureChannel::new(settings) {
                Ok(channel) => {
                    state.channel = Some(channel);
                    state.session_state = SSL_STATE_HANDSHAKE;
                }
                Err(error) => {
                    state.session_state = SSL_STATE_ABORTED;
                    return error.to_stream_os_status();
                }
            }
        }
        (read_function, write_function, state.connection)
    };

    loop {
        if let Err(status) = flush_outgoing_encrypted(&lock, write_callback, connection) {
            return status;
        }
        let (outcome, aborted) = {
            let mut state = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            if let Some(code) = state.aborted_status {
                (
                    Err(crate::apple_system::secure_channel::ChannelError::ClosedAbort),
                    Some(code),
                )
            } else if let Some(channel) = state.channel.as_mut() {
                let result = channel.handshake();
                let outgoing = channel.take_encrypted();
                append_outgoing(&mut state, &outgoing);
                (result, None)
            } else {
                return ERROR_SSL_CLOSED_ABORT;
            }
        };
        if let Some(code) = aborted {
            let _ = flush_outgoing_encrypted(&lock, write_callback, connection);
            return code;
        }
        if let Err(status) = flush_outgoing_encrypted(&lock, write_callback, connection) {
            return status;
        }
        match outcome {
            Ok(HandshakeOutcome::Complete) => {
                refresh_peer_trust(&lock);
                lock.lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner())
                    .session_state = SSL_STATE_CONNECTED;
                return SUCCESS;
            }
            Ok(HandshakeOutcome::VerifyPeer) => {
                refresh_peer_trust(&lock);
                lock.lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner())
                    .awaiting_server_auth = true;
                return ERROR_SSL_SERVER_AUTH_COMPLETED;
            }
            Ok(HandshakeOutcome::NeedsOutput) => continue,
            Ok(HandshakeOutcome::NeedsInput) => {
                if let Err(status) = read_record_and_feed(&lock, read_callback, connection, true) {
                    return status;
                }
            }
            Err(error) => {
                refresh_peer_trust(&lock);
                lock.lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner())
                    .session_state = SSL_STATE_ABORTED;
                return error.to_stream_os_status();
            }
        }
    }
}

/// Requests renegotiation (`SSLReHandshake`); returns `errSecUnimplemented`.
pub(super) extern "C" fn ssl_re_handshake(context_id: Id) -> i32 {
    if lookup_context(context_id).is_none() {
        return ERROR_SEC_PARAM;
    }
    ERROR_SEC_UNIMPLEMENTED
}

/// Reads up to `data_length` decrypted bytes (`SSLRead`).
pub(super) extern "C" fn ssl_read(
    context_id: Id,
    data_out: *mut u8,
    data_length: usize,
    processed_out: *mut usize,
) -> i32 {
    if processed_out.is_null() || (data_out.is_null() && data_length > 0) {
        return ERROR_SEC_PARAM;
    }
    unsafe { *processed_out = 0 };
    let Some(lock) = lookup_context(context_id) else {
        return ERROR_SEC_PARAM;
    };
    let _guard = match PumpGuard::try_enter(&lock) {
        Ok(guard) => guard,
        Err(status) => return status,
    };
    if data_length == 0 {
        return SUCCESS;
    }
    let (read_callback, write_callback, connection) = {
        let state = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(aborted) = state.aborted_status {
            return aborted;
        }
        if state.session_state == SSL_STATE_CLOSED {
            return ERROR_SSL_CLOSED_GRACEFUL;
        }
        if state.session_state != SSL_STATE_CONNECTED {
            return ERROR_SSL_CLOSED_ABORT;
        }
        let (Some(read_function), Some(write_function)) = (state.read_callback, state.write_callback) else {
            return ERROR_SSL_BAD_CONFIGURATION;
        };
        (read_function, write_function, state.connection)
    };

    let target = unsafe { std::slice::from_raw_parts_mut(data_out, data_length) };
    let mut total_read = 0usize;
    while total_read < data_length {
        let read_result = {
            let mut state = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            let Some(channel) = state.channel.as_mut() else {
                return ERROR_SSL_CLOSED_ABORT;
            };
            let outcome = channel.read_plain(&mut target[total_read..]);
            let outgoing = channel.take_encrypted();
            append_outgoing(&mut state, &outgoing);
            outcome
        };
        if let Err(status) = flush_outgoing_encrypted(&lock, write_callback, connection) {
            unsafe { *processed_out = total_read };
            return if total_read > 0 { SUCCESS } else { status };
        }
        match read_result {
            Ok(ReadOutcome::Data(count)) => {
                total_read += count;
                if total_read >= data_length {
                    break;
                }
            }
            Ok(ReadOutcome::WouldBlock) => match read_record_and_feed(&lock, read_callback, connection, false) {
                Ok(()) => continue,
                Err(ERROR_SSL_CLOSED_GRACEFUL) => {
                    let mut state = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
                    let clean = state.channel.as_mut().is_some_and(|channel| {
                        channel.note_transport_eof();
                        channel.received_close_notify()
                    });
                    unsafe { *processed_out = total_read };
                    if total_read > 0 {
                        return SUCCESS;
                    }
                    state.session_state = if clean { SSL_STATE_CLOSED } else { SSL_STATE_ABORTED };
                    return if clean {
                        ERROR_SSL_CLOSED_GRACEFUL
                    } else {
                        ERROR_SSL_CLOSED_ABORT
                    };
                }
                Err(status) => {
                    unsafe { *processed_out = total_read };
                    if total_read > 0 && status == ERROR_SSL_WOULD_BLOCK {
                        return ERROR_SSL_WOULD_BLOCK;
                    }
                    if total_read > 0 && status == ERROR_SSL_CLOSED_ABORT {
                        if let Some(channel) = lock
                            .lock()
                            .unwrap_or_else(|poisoned| poisoned.into_inner())
                            .channel
                            .as_mut()
                        {
                            channel.note_transport_eof();
                        }
                        return SUCCESS;
                    }
                    return status;
                }
            },
            Ok(ReadOutcome::EndOfStream) => {
                unsafe { *processed_out = total_read };
                lock.lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner())
                    .session_state = SSL_STATE_CLOSED;
                return if total_read > 0 {
                    SUCCESS
                } else {
                    ERROR_SSL_CLOSED_GRACEFUL
                };
            }
            Err(error) => {
                unsafe { *processed_out = total_read };
                lock.lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner())
                    .session_state = SSL_STATE_ABORTED;
                return if total_read > 0 {
                    SUCCESS
                } else {
                    error.to_stream_os_status()
                };
            }
        }
    }
    unsafe { *processed_out = total_read };
    SUCCESS
}

/// Encrypts and writes `data_length` plaintext bytes (`SSLWrite`).
pub(super) extern "C" fn ssl_write(
    context_id: Id,
    data_in: *const u8,
    data_length: usize,
    processed_out: *mut usize,
) -> i32 {
    if processed_out.is_null() || (data_in.is_null() && data_length > 0) {
        return ERROR_SEC_PARAM;
    }
    unsafe { *processed_out = 0 };
    let Some(lock) = lookup_context(context_id) else {
        return ERROR_SEC_PARAM;
    };
    let _guard = match PumpGuard::try_enter(&lock) {
        Ok(guard) => guard,
        Err(status) => return status,
    };
    let (write_callback, connection) = {
        let state = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(aborted) = state.aborted_status {
            return aborted;
        }
        if state.session_state != SSL_STATE_CONNECTED {
            return ERROR_SSL_CLOSED_ABORT;
        }
        let Some(write_function) = state.write_callback else {
            return ERROR_SSL_BAD_CONFIGURATION;
        };
        (write_function, state.connection)
    };

    if let Err(status) = flush_outgoing_encrypted(&lock, write_callback, connection) {
        return status;
    }
    if data_length == 0 {
        return SUCCESS;
    }

    let source = unsafe { std::slice::from_raw_parts(data_in, data_length) };
    let written = {
        let mut state = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let Some(channel) = state.channel.as_mut() else {
            return ERROR_SSL_CLOSED_ABORT;
        };
        match channel.write_plain(source) {
            Ok(count) => {
                let outgoing = channel.take_encrypted();
                append_outgoing(&mut state, &outgoing);
                count
            }
            Err(error) => {
                state.session_state = SSL_STATE_ABORTED;
                return error.to_stream_os_status();
            }
        }
    };
    unsafe { *processed_out = written };
    match flush_outgoing_encrypted(&lock, write_callback, connection) {
        Ok(()) => SUCCESS,
        Err(status) => status,
    }
}

/// Flushes pending ciphertext, sends TLS `close_notify`, and marks the session closed (`SSLClose`).
pub(super) extern "C" fn ssl_close(context_id: Id) -> i32 {
    let Some(lock) = lookup_context(context_id) else {
        return ERROR_SEC_PARAM;
    };
    let _guard = match PumpGuard::try_enter(&lock) {
        Ok(guard) => guard,
        Err(status) => return status,
    };
    let callback_info = {
        let mut state = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if state.session_state == SSL_STATE_CLOSED {
            return SUCCESS;
        }
        if let Some(channel) = state.channel.as_mut() {
            let _ = channel.close();
            let outgoing = channel.take_encrypted();
            append_outgoing(&mut state, &outgoing);
        }
        state.session_state = SSL_STATE_CLOSED;
        state
            .write_callback
            .map(|write_function| (write_function, state.connection))
    };
    if let Some((write_callback, connection)) = callback_info {
        if let Err(status) = flush_outgoing_encrypted(&lock, write_callback, connection) {
            return status;
        }
    }
    SUCCESS
}

fn build_channel_settings(state: &SslContextState) -> ChannelSettings {
    let server_name = (!state.peer_domain_name.is_empty()).then(|| state.peer_domain_name.clone());
    ChannelSettings {
        is_server: state.is_server,
        server_name,
        min_protocol: Some(state.min_protocol),
        max_protocol: Some(state.max_protocol),
        alpn_protocols: state.alpn_protocols.clone(),
        cipher_suites: state.enabled_ciphers.clone(),
        local_identity: state.local_identity.clone(),
        verify_peer: true,
        verify_hostname: !state.is_server,
        allow_any_root: false,
        defer_peer_verification: state.break_on_server_auth,
        custom_anchors_der: None,
        request_client_certificate: state.is_server && state.client_authenticate == AUTHENTICATE_TRY,
        require_client_certificate: state.is_server && state.client_authenticate == AUTHENTICATE_ALWAYS,
    }
}

fn append_outgoing(state: &mut SslContextState, bytes: &[u8]) {
    if !bytes.is_empty() {
        state.pending_encrypted_out.extend_from_slice(bytes);
    }
}

/// Flushes queued encrypted bytes through the guest's `SSLWriteFunc` with no mutex held.
fn flush_outgoing_encrypted(
    lock: &Arc<Mutex<SslContextState>>,
    write_callback: SslWriteFunc,
    connection: usize,
) -> Result<(), i32> {
    loop {
        let chunk = {
            let mut state = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            if state.pending_encrypted_offset >= state.pending_encrypted_out.len() {
                state.pending_encrypted_out.clear();
                state.pending_encrypted_offset = 0;
                return Ok(());
            }
            state.pending_encrypted_out[state.pending_encrypted_offset..].to_vec()
        };
        let mut requested = chunk.len();
        let status = write_callback(connection, chunk.as_ptr(), &mut requested);
        if requested > 0 {
            let mut state = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            state.pending_encrypted_offset =
                (state.pending_encrypted_offset + requested).min(state.pending_encrypted_out.len());
            if state.pending_encrypted_offset >= state.pending_encrypted_out.len() {
                state.pending_encrypted_out.clear();
                state.pending_encrypted_offset = 0;
            }
        }
        if status == SUCCESS {
            if requested == 0 {
                return Err(ERROR_SSL_WOULD_BLOCK);
            }
            continue;
        }
        return Err(status);
    }
}

/// Reads one TLS record (5-byte header + exact payload length) through `SSLReadFunc` unlocked.
fn read_record_and_feed(
    lock: &Arc<Mutex<SslContextState>>,
    read_callback: SslReadFunc,
    connection: usize,
    is_handshake: bool,
) -> Result<(), i32> {
    let mut header = [0u8; TLS_RECORD_HEADER_BYTES];
    let mut header_length = TLS_RECORD_HEADER_BYTES;
    let status = read_callback(connection, header.as_mut_ptr(), &mut header_length);
    let got_header = header_length.min(TLS_RECORD_HEADER_BYTES);
    if got_header == 0 {
        return Err(if status == SUCCESS {
            ERROR_SSL_CLOSED_GRACEFUL
        } else {
            status
        });
    }
    if got_header < TLS_RECORD_HEADER_BYTES {
        feed_bytes(lock, &header[..got_header])?;
        return if status == SUCCESS {
            Ok(())
        } else if status == ERROR_SSL_WOULD_BLOCK {
            Err(ERROR_SSL_WOULD_BLOCK)
        } else {
            Err(if is_handshake {
                ERROR_SSL_RECORD_OVERFLOW
            } else {
                status
            })
        };
    }

    let content_type = header[0];
    let major_version = header[1];
    let payload_length = usize::from(u16::from_be_bytes([header[3], header[4]]));
    if !(20..=23).contains(&content_type) || major_version != 3 || payload_length > TLS_MAX_RECORD_PAYLOAD {
        let _ = feed_bytes(lock, &header);
        lock.lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .session_state = SSL_STATE_ABORTED;
        return Err(ERROR_SSL_RECORD_OVERFLOW);
    }

    let mut record = Vec::with_capacity(TLS_RECORD_HEADER_BYTES + payload_length);
    record.extend_from_slice(&header);
    if payload_length > 0 {
        let mut body = vec![0u8; payload_length];
        let mut body_length = payload_length;
        let body_status = read_callback(connection, body.as_mut_ptr(), &mut body_length);
        let got_body = body_length.min(payload_length);
        record.extend_from_slice(&body[..got_body]);
        feed_bytes(lock, &record)?;
        if got_body < payload_length && body_status != SUCCESS {
            return Err(body_status);
        }
        return Ok(());
    }
    feed_bytes(lock, &record)
}

fn feed_bytes(lock: &Arc<Mutex<SslContextState>>, bytes: &[u8]) -> Result<(), i32> {
    let mut state = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let Some(channel) = state.channel.as_mut() else {
        return Err(ERROR_SSL_CLOSED_ABORT);
    };
    if let Err(error) = channel.feed_encrypted(bytes) {
        state.session_state = SSL_STATE_ABORTED;
        return Err(error.to_stream_os_status());
    }
    Ok(())
}

fn refresh_peer_trust(lock: &Arc<Mutex<SslContextState>>) {
    let (chain_der, server_name, is_server) = {
        let state = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let Some(channel) = state.channel.as_ref() else {
            return;
        };
        (
            channel.peer_certificates_der(),
            (!state.peer_domain_name.is_empty()).then(|| state.peer_domain_name.clone()),
            state.is_server,
        )
    };
    if chain_der.is_empty() {
        return;
    }
    let next_trust = create_trust_for_der_chain(&chain_der, server_name.as_deref(), !is_server).unwrap_or(0);
    let previous = {
        let mut state = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if state.is_server {
            state.client_certificate_state = CLIENT_CERT_SENT;
        }
        std::mem::replace(&mut state.peer_trust, next_trust)
    };
    if previous != 0 {
        counted::release(previous);
    }
}
