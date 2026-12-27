//! Shared TCP and TLS state for `CFStream` and `NSStream` socket stream pairs.
//!
//! Used by `super::{socket_stream, cfnetwork}` to connect `CFStreamCreatePairWithSocketTo*` and
//! `CFStreamCreatePairWithSocket` streams under Game Bridge's offline policy, delegate TLS
//! handshakes and encrypted I/O to `super::socket_pair_io`, and expose SSL properties.
//!
//! Uses `super::{cfnetwork, socket_pair_connect, socket_pair_io}`, `crate::apple::core_data::{
//! collections, core_foundation::stream_clients, data, string}`, `crate::apple::shared::counted`,
//! `crate::apple_objects::runtime::Id`, and `crate::apple_system::{io, secure_channel}`.
//!
//! Main parts, in order: `SocketPairTarget` and `SocketStreamPair`, global registry, lifecycle
//! and property hooks, stream read/write/close/status hooks, and shared failure helpers.

use std::collections::HashMap;
use std::os::unix::io::RawFd;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use super::cfnetwork::{STREAM_STATUS_CLOSED, STREAM_STATUS_ERROR, STREAM_STATUS_NOT_OPEN, STREAM_STATUS_OPEN};
use super::socket_pair_connect::{
    apply_ssl_settings, connect_host_tcp, io_deadline, parse_security_level, read_wire_chunk_until,
    security_level_name, write_all_until, SecurityLevel, SslStreamOptions,
};
use super::socket_pair_io::{ensure_tls_secured, read_tls_bytes, write_tls_bytes};
use crate::apple::core_data::core_foundation::stream_clients::{
    self, EVENT_CAN_ACCEPT, EVENT_END_ENCOUNTERED, EVENT_HAS_BYTES, EVENT_OPEN_COMPLETED,
};
use crate::apple::core_data::{collections, data, string};
use crate::apple::shared::counted;
use crate::apple_objects::runtime::Id;
use crate::apple_system::io::apple_errno;
use crate::apple_system::secure_channel::SecureChannel;

const STREAM_STATUS_AT_END: isize = 5;

#[derive(Clone)]
pub(super) enum SocketPairTarget {
    Host { host: String, port: u16 },
    NativeDescriptor(RawFd),
}

pub(super) struct SocketStreamPair {
    pub(super) target: SocketPairTarget,
    read_stream_id: Id,
    write_stream_id: Id,
    has_read_half: bool,
    has_write_half: bool,
    pub(super) descriptor: RawFd,
    owns_descriptor: bool,
    descriptor_closed: bool,
    pub(super) ssl: SslStreamOptions,
    pub(super) channel: Option<SecureChannel>,
    pub(super) peer_trust: Id,
    pub(super) peer_certificates: Id,
    connected: bool,
    pub(super) tls_ready: bool,
    read_opened: bool,
    write_opened: bool,
    read_closed: bool,
    write_closed: bool,
    pub(super) read_eof: bool,
    pub(super) failed: bool,
    pub(super) failed_domain: &'static str,
    pub(super) failed_code: isize,
}

impl Drop for SocketStreamPair {
    fn drop(&mut self) {
        if let Some(channel) = self.channel.as_mut() {
            let _ = channel.close();
        }
        if self.owns_descriptor && self.descriptor >= 0 {
            unsafe { libc::close(self.descriptor) };
            self.descriptor = -1;
            self.descriptor_closed = true;
        }
        if self.peer_trust != 0 {
            counted::release(self.peer_trust);
            self.peer_trust = 0;
        }
        if self.peer_certificates != 0 {
            counted::release(self.peer_certificates);
            self.peer_certificates = 0;
        }
    }
}

fn pair_table() -> &'static Mutex<HashMap<Id, Arc<Mutex<SocketStreamPair>>>> {
    static TABLE: OnceLock<Mutex<HashMap<Id, Arc<Mutex<SocketStreamPair>>>>> = OnceLock::new();
    TABLE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Attaches a shared `SocketStreamPair` to the read and/or write stream IDs.
pub(super) fn attach_pair(read_stream: Id, write_stream: Id, target: SocketPairTarget) {
    let (descriptor, owns_descriptor) = match &target {
        SocketPairTarget::Host { .. } => (-1, true),
        SocketPairTarget::NativeDescriptor(descriptor) => (*descriptor, false),
    };
    let pair = Arc::new(Mutex::new(SocketStreamPair {
        target,
        read_stream_id: read_stream,
        write_stream_id: write_stream,
        has_read_half: read_stream != 0,
        has_write_half: write_stream != 0,
        descriptor,
        owns_descriptor,
        descriptor_closed: false,
        ssl: SslStreamOptions::default(),
        channel: None,
        peer_trust: 0,
        peer_certificates: 0,
        connected: false,
        tls_ready: false,
        read_opened: false,
        write_opened: false,
        read_closed: false,
        write_closed: false,
        read_eof: false,
        failed: false,
        failed_domain: "NSPOSIXErrorDomain",
        failed_code: 0,
    }));
    let mut table = pair_table().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if read_stream != 0 {
        table.insert(read_stream, pair.clone());
    }
    if write_stream != 0 {
        table.insert(write_stream, pair);
    }
}

/// Removes `stream` from the socket-pair registry when the stream object is deallocated.
pub(super) fn forget_stream(stream: Id) {
    let removed = pair_table()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .remove(&stream);
    if let Some(pair) = removed {
        let mut state = pair.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if state.read_stream_id == stream {
            state.read_stream_id = 0;
            state.has_read_half = false;
        }
        if state.write_stream_id == stream {
            state.write_stream_id = 0;
            state.has_write_half = false;
        }
    }
}

/// Updates shared security or socket properties on a socket stream pair; rejects bad types.
pub(super) fn set_property(stream: Id, name: &str, value: Id) -> Option<bool> {
    let pair = lookup_pair(stream)?;
    let mut state = pair.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    match name {
        "kCFStreamPropertySocketSecurityLevel" => {
            if value == 0 || !string::is_string(value) {
                return Some(false);
            }
            let Some(level) = parse_security_level(&string::get(value)) else {
                return Some(false);
            };
            state.ssl.security_level = level;
            Some(true)
        }
        "kCFStreamPropertySSLSettings" => {
            if value == 0 || !collections::is_dictionary(value) {
                return Some(false);
            }
            Some(apply_ssl_settings(&mut state.ssl, value))
        }
        "kCFStreamPropertyShouldCloseNativeSocket" => {
            if value == 0 || !collections::is_number(value) {
                return Some(false);
            }
            state.owns_descriptor = collections::number_as_i64(value) != 0;
            Some(true)
        }
        _ => None,
    }
}

/// Reads shared TLS or socket properties from a socket stream pair if `stream` belongs to one.
pub(super) fn copy_property(stream: Id, name: &str) -> Option<Id> {
    let pair = lookup_pair(stream)?;
    let state = pair.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    match name {
        "kCFStreamPropertySSLPeerTrust" => {
            if state.peer_trust != 0 {
                counted::retain(state.peer_trust);
            }
            Some(state.peer_trust)
        }
        "kCFStreamPropertySSLPeerCertificates" => {
            if state.peer_certificates != 0 {
                counted::retain(state.peer_certificates);
            }
            Some(state.peer_certificates)
        }
        "kCFStreamPropertySocketNativeHandle" => {
            if state.descriptor >= 0 {
                Some(data::make(&state.descriptor.to_ne_bytes()))
            } else {
                Some(0)
            }
        }
        "kCFStreamPropertySocketSecurityLevel" => Some(string::make(security_level_name(state.ssl.security_level))),
        _ => None,
    }
}

/// Opens a socket read or write stream; TCP connects here, TLS handshakes on first I/O.
pub(super) fn open_stream(stream: Id, is_write: bool) -> Option<bool> {
    let pair = lookup_pair(stream)?;
    let (result, read_id, write_id) = {
        let mut state = pair.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let already_closed = state.descriptor_closed
            || if is_write {
                state.write_closed
            } else {
                state.read_closed
            };
        if already_closed {
            mark_failed(&mut state, "NSPOSIXErrorDomain", apple_errno(libc::EBADF) as isize);
            return Some(false);
        }
        if is_write {
            state.write_opened = true;
        } else {
            state.read_opened = true;
        }
        let outcome = if state.failed {
            Err((state.failed_domain, state.failed_code))
        } else {
            ensure_tcp_connected(&mut state)
        };
        (outcome, state.read_stream_id, state.write_stream_id)
    };
    match result {
        Ok(()) => {
            if is_write {
                stream_clients::tell(stream, EVENT_OPEN_COMPLETED | EVENT_CAN_ACCEPT);
            } else {
                stream_clients::tell(stream, EVENT_OPEN_COMPLETED);
                schedule_next_read_event(stream);
            }
            Some(true)
        }
        Err((domain, code)) => {
            fail_pair_clients(read_id, write_id, stream, domain, code);
            Some(stream_clients::is_heard(stream))
        }
    }
}

/// Reads bytes from a socket read stream, running TLS handshake/decryption when configured.
pub(super) fn read_stream(stream: Id, buffer: *mut u8, max_length: isize) -> Option<isize> {
    let pair = lookup_pair(stream)?;
    if buffer.is_null() || max_length <= 0 {
        return Some(0);
    }
    let output = unsafe { std::slice::from_raw_parts_mut(buffer, max_length as usize) };
    let mut state = pair.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let (read_id, write_id) = (state.read_stream_id, state.write_stream_id);
    if !state.read_opened || state.read_closed || state.failed || state.descriptor_closed {
        return Some(-1);
    }
    if state.read_eof {
        return Some(0);
    }
    if state.ssl.security_level != SecurityLevel::None && !state.tls_ready {
        if let Err((domain, code)) = ensure_tls_secured(&mut state) {
            drop(state);
            fail_pair_clients(read_id, write_id, stream, domain, code);
            return Some(-1);
        }
    }
    if state.channel.is_some() {
        let outcome = read_tls_bytes(&mut state, output);
        let failure = state.failed.then_some((state.failed_domain, state.failed_code));
        let eof = state.read_eof;
        drop(state);
        if let Some((domain, code)) = failure {
            fail_pair_clients(read_id, write_id, stream, domain, code);
        } else if eof {
            stream_clients::tell(stream, EVENT_END_ENCOUNTERED);
        } else {
            schedule_next_read_event(stream);
        }
        return Some(outcome);
    }
    let descriptor = state.descriptor;
    if descriptor < 0 {
        return Some(-1);
    }
    match read_wire_chunk_until(descriptor, io_deadline()) {
        Ok(bytes) if bytes.is_empty() => {
            state.read_eof = true;
            drop(state);
            stream_clients::tell(stream, EVENT_END_ENCOUNTERED);
            Some(0)
        }
        Ok(bytes) => {
            let count = bytes.len().min(output.len());
            output[..count].copy_from_slice(&bytes[..count]);
            drop(state);
            schedule_next_read_event(stream);
            Some(count as isize)
        }
        Err(code) => {
            mark_failed(&mut state, "NSPOSIXErrorDomain", code);
            drop(state);
            fail_pair_clients(read_id, write_id, stream, "NSPOSIXErrorDomain", code);
            Some(-1)
        }
    }
}

/// Writes bytes to a socket write stream, running TLS handshake/encryption when configured.
pub(super) fn write_stream(stream: Id, buffer: *const u8, length: isize) -> Option<isize> {
    let pair = lookup_pair(stream)?;
    if buffer.is_null() || length < 0 {
        return Some(-1);
    }
    let input = unsafe { std::slice::from_raw_parts(buffer, length as usize) };
    let mut state = pair.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let (read_id, write_id) = (state.read_stream_id, state.write_stream_id);
    if !state.write_opened || state.write_closed || state.failed || state.descriptor_closed {
        return Some(-1);
    }
    if state.ssl.security_level != SecurityLevel::None && !state.tls_ready {
        if let Err((domain, code)) = ensure_tls_secured(&mut state) {
            drop(state);
            fail_pair_clients(read_id, write_id, stream, domain, code);
            return Some(-1);
        }
    }
    if state.channel.is_some() {
        let result = write_tls_bytes(&mut state, input);
        let failure = state.failed.then_some((state.failed_domain, state.failed_code));
        drop(state);
        if let Some((domain, code)) = failure {
            fail_pair_clients(read_id, write_id, stream, domain, code);
        } else if result >= 0 {
            stream_clients::tell(stream, EVENT_CAN_ACCEPT);
        }
        return Some(result);
    }
    let descriptor = state.descriptor;
    if descriptor < 0 {
        return Some(-1);
    }
    if let Err(code) = write_all_until(descriptor, input, io_deadline()) {
        mark_failed(&mut state, "NSPOSIXErrorDomain", code);
        drop(state);
        fail_pair_clients(read_id, write_id, stream, "NSPOSIXErrorDomain", code);
        return Some(-1);
    }
    drop(state);
    stream_clients::tell(stream, EVENT_CAN_ACCEPT);
    Some(input.len() as isize)
}

/// Closes one side of a socket stream pair and shuts down TLS/socket once all existing halves close.
pub(super) fn close_stream(stream: Id, is_write: bool) -> bool {
    let Some(pair) = lookup_pair(stream) else {
        return false;
    };
    let mut state = pair.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if is_write {
        state.write_closed = true;
    } else {
        state.read_closed = true;
    }
    let read_done = !state.has_read_half || state.read_closed;
    let write_done = !state.has_write_half || state.write_closed;
    if read_done && write_done {
        let descriptor = state.descriptor;
        if let Some(channel) = state.channel.as_mut() {
            let _ = channel.close();
            let encrypted = channel.take_encrypted();
            if !encrypted.is_empty() && descriptor >= 0 {
                let _ = write_all_until(descriptor, &encrypted, Instant::now() + Duration::from_secs(2));
            }
        }
        if state.owns_descriptor && descriptor >= 0 {
            unsafe { libc::close(descriptor) };
            state.descriptor = -1;
            state.descriptor_closed = true;
        }
    }
    true
}

/// Reports whether a socket read stream has readable bytes or buffered TLS plaintext.
pub(super) fn has_bytes(stream: Id) -> Option<bool> {
    let pair = lookup_pair(stream)?;
    let mut state = pair.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if !state.read_opened || state.read_closed || state.failed || state.read_eof || state.descriptor_closed {
        return Some(false);
    }
    if let Some(channel) = &state.channel {
        if channel.buffered_plain_bytes() > 0 {
            return Some(true);
        }
    }
    if state.descriptor < 0 {
        return Some(false);
    }
    let mut entry = libc::pollfd {
        fd: state.descriptor,
        events: libc::POLLIN,
        revents: 0,
    };
    let ready = unsafe { libc::poll(&mut entry, 1, 0) };
    if ready <= 0 || (entry.revents & (libc::POLLIN | libc::POLLHUP)) == 0 {
        return Some(false);
    }
    if state.channel.is_some() {
        let mut byte = 0u8;
        let peeked = unsafe {
            libc::recv(
                state.descriptor,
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
            return Some(false);
        }
    }
    Some(true)
}

/// Reports whether a socket write stream is open and ready to accept bytes.
pub(super) fn can_accept(stream: Id) -> Option<bool> {
    let pair = lookup_pair(stream)?;
    let state = pair.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    Some(
        state.write_opened && !state.write_closed && !state.failed && !state.descriptor_closed && state.descriptor >= 0,
    )
}

/// Returns the `CFStreamStatus` for one side of a socket stream pair.
pub(super) fn stream_status(stream: Id, is_write: bool) -> Option<isize> {
    let pair = lookup_pair(stream)?;
    let state = pair.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let (opened, closed) = if is_write {
        (state.write_opened, state.write_closed)
    } else {
        (state.read_opened, state.read_closed)
    };
    Some(if closed {
        STREAM_STATUS_CLOSED
    } else if state.failed {
        STREAM_STATUS_ERROR
    } else if !opened {
        STREAM_STATUS_NOT_OPEN
    } else if !is_write && state.read_eof {
        STREAM_STATUS_AT_END
    } else {
        STREAM_STATUS_OPEN
    })
}

/// Opens the underlying TCP connection for `state` if not yet connected.
pub(super) fn ensure_tcp_connected(state: &mut SocketStreamPair) -> Result<(), (&'static str, isize)> {
    if state.connected {
        return Ok(());
    }
    match state.target.clone() {
        SocketPairTarget::NativeDescriptor(descriptor) => {
            if descriptor < 0 {
                mark_failed(state, "NSPOSIXErrorDomain", apple_errno(libc::EBADF) as isize);
                return Err((state.failed_domain, state.failed_code));
            }
            state.descriptor = descriptor;
            state.connected = true;
            Ok(())
        }
        SocketPairTarget::Host { host, port } => match connect_host_tcp(&host, port) {
            Ok(descriptor) => {
                state.descriptor = descriptor;
                state.connected = true;
                Ok(())
            }
            Err(code) => {
                mark_failed(state, "NSPOSIXErrorDomain", code);
                Err((state.failed_domain, state.failed_code))
            }
        },
    }
}

/// Records a terminal domain and error code on `state`.
pub(super) fn mark_failed(state: &mut SocketStreamPair, domain: &'static str, code: isize) {
    state.failed = true;
    state.failed_domain = domain;
    state.failed_code = code;
}

fn lookup_pair(stream: Id) -> Option<Arc<Mutex<SocketStreamPair>>> {
    pair_table()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&stream)
        .cloned()
}

fn is_read_open(stream: Id) -> bool {
    stream_status(stream, false) == Some(STREAM_STATUS_OPEN)
}

fn schedule_next_read_event(stream: Id) {
    let Some(pair) = lookup_pair(stream) else {
        return;
    };
    let (has_buffered, descriptor, is_open) = {
        let state = pair.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let buffered = state
            .channel
            .as_ref()
            .is_some_and(|channel| channel.buffered_plain_bytes() > 0);
        let open = state.read_opened && !state.read_closed && !state.failed && !state.read_eof;
        (buffered, state.descriptor, open)
    };
    if !is_open {
        return;
    }
    if has_buffered {
        stream_clients::tell(stream, EVENT_HAS_BYTES);
    } else if descriptor >= 0 {
        stream_clients::tell_when_ready(stream, descriptor, EVENT_HAS_BYTES, is_read_open);
    }
}

fn fail_pair_clients(read_id: Id, write_id: Id, stream: Id, domain: &'static str, code: isize) {
    if read_id != 0 {
        stream_clients::fail(read_id, domain, code);
    }
    if write_id != 0 && write_id != read_id {
        stream_clients::fail(write_id, domain, code);
    }
    if stream != read_id && stream != write_id {
        stream_clients::fail(stream, domain, code);
    }
}
