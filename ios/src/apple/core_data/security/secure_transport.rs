//! Apple Secure Transport (`SSLContextRef`) context lifecycle, protocol bounds, and peer name APIs.
//!
//! Used by `super::register`, `super::secure_transport_io`, and `super::secure_transport_settings`
//! to allocate `SSLContext` objects, manage session state/options/IO callbacks, and configure
//! TLS protocol bounds and SNI domain names.
//!
//! Uses `crate::apple::shared::{counted, object, type_ids}`, `crate::apple_objects::runtime`,
//! `crate::apple_system::secure_channel`, `crate::loader::symbols`, and sibling Secure Transport
//! modules (`protocol_options`, `secure_transport_io`, `secure_transport_settings`).
//!
//! Main parts, in order: Secure Transport constants, `SslContextState` and lifecycle table,
//! `register`, and context/option/protocol/peer-name C entry points.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};

use crate::apple::shared::{counted, object, type_ids};
use crate::apple_objects::runtime::{self, Class, Id};
use crate::apple_system::secure_channel::{
    cipher_suites, LocalIdentity, SecureChannel, ERROR_SEC_PARAM, ERROR_SSL_BAD_CONFIGURATION, ERROR_SSL_ILLEGAL_PARAM,
    TLS_VERSION_1_2, TLS_VERSION_1_3,
};
use crate::loader::symbols::Registry;

use super::protocol_options::{legacy_ssl_protocol_to_wire, wire_to_legacy_ssl_protocol};
use super::secure_transport_io::{ssl_close, ssl_handshake, ssl_re_handshake, ssl_read, ssl_write};
use super::secure_transport_settings;
use super::SUCCESS;

/// `SSLProtocolSide` values.
const SSL_SERVER_SIDE: i32 = 0;
const SSL_CLIENT_SIDE: i32 = 1;

/// `SSLConnectionType` values.
const SSL_STREAM_TYPE: i32 = 0;
const SSL_DATAGRAM_TYPE: i32 = 1;

/// `SSLSessionState` values.
pub(super) const SSL_STATE_IDLE: i32 = 0;
pub(super) const SSL_STATE_HANDSHAKE: i32 = 1;
pub(super) const SSL_STATE_CONNECTED: i32 = 2;
pub(super) const SSL_STATE_CLOSED: i32 = 3;
pub(super) const SSL_STATE_ABORTED: i32 = 4;

/// `SSLSessionOption` values.
pub(super) const OPTION_BREAK_ON_SERVER_AUTH: i32 = 0;
pub(super) const OPTION_BREAK_ON_CERT_REQUESTED: i32 = 1;
pub(super) const OPTION_BREAK_ON_CLIENT_AUTH: i32 = 2;
pub(super) const OPTION_FALSE_START: i32 = 3;
pub(super) const OPTION_SEND_ONE_BYTE_RECORD: i32 = 4;
pub(super) const OPTION_ALLOW_SERVER_IDENTITY_CHANGE: i32 = 5;
pub(super) const OPTION_FALLBACK: i32 = 6;
pub(super) const OPTION_BREAK_ON_CLIENT_HELLO: i32 = 7;
pub(super) const OPTION_ALLOW_RENEGOTIATION: i32 = 8;
pub(super) const OPTION_ENABLE_SESSION_TICKETS: i32 = 9;

/// `SSLAuthenticate` values.
pub(super) const AUTHENTICATE_NEVER: i32 = 0;
pub(super) const AUTHENTICATE_ALWAYS: i32 = 1;
pub(super) const AUTHENTICATE_TRY: i32 = 2;

/// `SSLClientCertificateState` values.
pub(super) const CLIENT_CERT_NONE: i32 = 0;
pub(super) const CLIENT_CERT_SENT: i32 = 2;

const CONTEXT_INSTANCE_SIZE: usize = 8;

/// C signature of `SSLReadFunc` and `SSLWriteFunc`.
pub(super) type SslReadFunc = extern "C" fn(usize, *mut u8, *mut usize) -> i32;
pub(super) type SslWriteFunc = extern "C" fn(usize, *const u8, *mut usize) -> i32;

pub(super) struct SslContextState {
    pub(super) is_server: bool,
    pub(super) is_datagram: bool,
    pub(super) session_state: i32,
    pub(super) read_callback: Option<SslReadFunc>,
    pub(super) write_callback: Option<SslWriteFunc>,
    pub(super) connection: usize,
    pub(super) peer_domain_name: String,
    pub(super) peer_id: Vec<u8>,
    pub(super) min_protocol: u16,
    pub(super) max_protocol: u16,
    pub(super) enabled_ciphers: Vec<u16>,
    pub(super) alpn_protocols: Vec<String>,
    pub(super) local_identity: Option<LocalIdentity>,
    pub(super) client_authenticate: i32,
    pub(super) client_certificate_state: i32,
    pub(super) break_on_server_auth: bool,
    pub(super) break_on_cert_requested: bool,
    pub(super) break_on_client_auth: bool,
    pub(super) false_start: bool,
    pub(super) send_one_byte_record: bool,
    pub(super) allow_server_identity_change: bool,
    pub(super) fallback: bool,
    pub(super) break_on_client_hello: bool,
    pub(super) allow_renegotiation: bool,
    pub(super) session_tickets_enabled: bool,
    pub(super) distinguished_names: Vec<Vec<u8>>,
    pub(super) ocsp_response: Vec<u8>,
    pub(super) channel: Option<SecureChannel>,
    pub(super) pending_encrypted_out: Vec<u8>,
    pub(super) pending_encrypted_offset: usize,
    pub(super) awaiting_server_auth: bool,
    pub(super) aborted_status: Option<i32>,
    pub(super) in_pump: bool,
    pub(super) peer_trust: Id,
}

static SSL_CONTEXT_CLASS: OnceLock<Class> = OnceLock::new();
static SSL_CONTEXT_TYPE_ID: OnceLock<usize> = OnceLock::new();

fn contexts() -> &'static Mutex<HashMap<Id, Arc<Mutex<SslContextState>>>> {
    static TABLE: OnceLock<Mutex<HashMap<Id, Arc<Mutex<SslContextState>>>>> = OnceLock::new();
    TABLE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Registers `SSLContext` and all Secure Transport `SSL*` C functions.
pub(super) fn register(registry: &mut Registry) {
    let class = object::define_class("SSLContext", "NSObject", CONTEXT_INSTANCE_SIZE);
    let type_id = type_ids::bind_counted_class(class);
    let _ = SSL_CONTEXT_CLASS.set(class);
    let _ = SSL_CONTEXT_TYPE_ID.set(type_id);

    for (name, function) in [
        ("SSLContextGetTypeID", ssl_context_get_type_id as usize),
        ("SSLCreateContext", ssl_create_context as usize),
        ("SSLGetSessionState", ssl_get_session_state as usize),
        ("SSLSetIOFuncs", ssl_set_io_funcs as usize),
        ("SSLSetConnection", ssl_set_connection as usize),
        ("SSLGetConnection", ssl_get_connection as usize),
        ("SSLSetSessionOption", ssl_set_session_option as usize),
        ("SSLGetSessionOption", ssl_get_session_option as usize),
        ("SSLSetProtocolVersionMin", ssl_set_protocol_version_min as usize),
        ("SSLGetProtocolVersionMin", ssl_get_protocol_version_min as usize),
        ("SSLSetProtocolVersionMax", ssl_set_protocol_version_max as usize),
        ("SSLGetProtocolVersionMax", ssl_get_protocol_version_max as usize),
        (
            "SSLGetNegotiatedProtocolVersion",
            ssl_get_negotiated_protocol_version as usize,
        ),
        ("SSLSetPeerDomainName", ssl_set_peer_domain_name as usize),
        ("SSLGetPeerDomainName", ssl_get_peer_domain_name as usize),
        ("SSLGetPeerDomainNameLength", ssl_get_peer_domain_name_length as usize),
        ("SSLCopyRequestedPeerName", ssl_copy_requested_peer_name as usize),
        (
            "SSLCopyRequestedPeerNameLength",
            ssl_copy_requested_peer_name_length as usize,
        ),
        ("SSLHandshake", ssl_handshake as usize),
        ("SSLReHandshake", ssl_re_handshake as usize),
        ("SSLRead", ssl_read as usize),
        ("SSLWrite", ssl_write as usize),
        ("SSLClose", ssl_close as usize),
    ] {
        registry.function(name, function);
    }
    secure_transport_settings::register(registry);
}

pub(super) fn lookup_context(context_id: Id) -> Option<Arc<Mutex<SslContextState>>> {
    contexts()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&context_id)
        .cloned()
}

fn clean_up_ssl_context(object_id: Id) {
    let removed = contexts()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .remove(&object_id);
    if let Some(lock) = removed {
        let mut state = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let trust = std::mem::replace(&mut state.peer_trust, 0);
        state.channel = None;
        drop(state);
        if trust != 0 {
            counted::release(trust);
        }
    }
    runtime::object_finished(object_id);
}

extern "C" fn ssl_context_get_type_id() -> usize {
    SSL_CONTEXT_TYPE_ID.get().copied().unwrap_or(0)
}

extern "C" fn ssl_create_context(_allocator: usize, protocol_side: i32, connection_type: i32) -> Id {
    if (protocol_side != SSL_SERVER_SIDE && protocol_side != SSL_CLIENT_SIDE)
        || (connection_type != SSL_STREAM_TYPE && connection_type != SSL_DATAGRAM_TYPE)
    {
        return 0;
    }
    let Some(&class) = SSL_CONTEXT_CLASS.get() else {
        return 0;
    };
    let object_id = runtime::alloc_instance(class);
    if object_id == 0 {
        return 0;
    }
    let state = SslContextState {
        is_server: protocol_side == SSL_SERVER_SIDE,
        is_datagram: connection_type == SSL_DATAGRAM_TYPE,
        session_state: SSL_STATE_IDLE,
        read_callback: None,
        write_callback: None,
        connection: 0,
        peer_domain_name: String::new(),
        peer_id: Vec::new(),
        min_protocol: TLS_VERSION_1_2,
        max_protocol: TLS_VERSION_1_2,
        enabled_ciphers: cipher_suites::supported_codes(),
        alpn_protocols: Vec::new(),
        local_identity: None,
        client_authenticate: AUTHENTICATE_NEVER,
        client_certificate_state: CLIENT_CERT_NONE,
        break_on_server_auth: false,
        break_on_cert_requested: false,
        break_on_client_auth: false,
        false_start: false,
        send_one_byte_record: false,
        allow_server_identity_change: false,
        fallback: false,
        break_on_client_hello: false,
        allow_renegotiation: false,
        session_tickets_enabled: true,
        distinguished_names: Vec::new(),
        ocsp_response: Vec::new(),
        channel: None,
        pending_encrypted_out: Vec::new(),
        pending_encrypted_offset: 0,
        awaiting_server_auth: false,
        aborted_status: None,
        in_pump: false,
        peer_trust: 0,
    };
    contexts()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(object_id, Arc::new(Mutex::new(state)));
    counted::track(object_id, clean_up_ssl_context);
    object_id
}

extern "C" fn ssl_get_session_state(context_id: Id, state_out: *mut i32) -> i32 {
    if state_out.is_null() {
        return ERROR_SEC_PARAM;
    }
    let Some(lock) = lookup_context(context_id) else {
        return ERROR_SEC_PARAM;
    };
    let state = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    unsafe { *state_out = state.session_state };
    SUCCESS
}

extern "C" fn ssl_set_io_funcs(
    context_id: Id,
    read_function: Option<SslReadFunc>,
    write_function: Option<SslWriteFunc>,
) -> i32 {
    let Some(lock) = lookup_context(context_id) else {
        return ERROR_SEC_PARAM;
    };
    let mut state = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    state.read_callback = read_function;
    state.write_callback = write_function;
    SUCCESS
}

extern "C" fn ssl_set_connection(context_id: Id, connection: usize) -> i32 {
    let Some(lock) = lookup_context(context_id) else {
        return ERROR_SEC_PARAM;
    };
    lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).connection = connection;
    SUCCESS
}

extern "C" fn ssl_get_connection(context_id: Id, connection_out: *mut usize) -> i32 {
    if connection_out.is_null() {
        return ERROR_SEC_PARAM;
    }
    let Some(lock) = lookup_context(context_id) else {
        return ERROR_SEC_PARAM;
    };
    let connection = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).connection;
    unsafe { *connection_out = connection };
    SUCCESS
}

pub(super) extern "C" fn ssl_set_session_option(context_id: Id, option: i32, value: u8) -> i32 {
    let Some(lock) = lookup_context(context_id) else {
        return ERROR_SEC_PARAM;
    };
    let flag = value != 0;
    let mut state = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    match option {
        OPTION_BREAK_ON_SERVER_AUTH => state.break_on_server_auth = flag,
        OPTION_BREAK_ON_CERT_REQUESTED => state.break_on_cert_requested = flag,
        OPTION_BREAK_ON_CLIENT_AUTH => state.break_on_client_auth = flag,
        OPTION_FALSE_START => state.false_start = flag,
        OPTION_SEND_ONE_BYTE_RECORD => state.send_one_byte_record = flag,
        OPTION_ALLOW_SERVER_IDENTITY_CHANGE => state.allow_server_identity_change = flag,
        OPTION_FALLBACK => state.fallback = flag,
        OPTION_BREAK_ON_CLIENT_HELLO => state.break_on_client_hello = flag,
        OPTION_ALLOW_RENEGOTIATION => state.allow_renegotiation = flag,
        OPTION_ENABLE_SESSION_TICKETS => state.session_tickets_enabled = flag,
        _ => return ERROR_SEC_PARAM,
    }
    SUCCESS
}

extern "C" fn ssl_get_session_option(context_id: Id, option: i32, value_out: *mut u8) -> i32 {
    if value_out.is_null() {
        return ERROR_SEC_PARAM;
    }
    let Some(lock) = lookup_context(context_id) else {
        return ERROR_SEC_PARAM;
    };
    let state = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let flag = match option {
        OPTION_BREAK_ON_SERVER_AUTH => state.break_on_server_auth,
        OPTION_BREAK_ON_CERT_REQUESTED => state.break_on_cert_requested,
        OPTION_BREAK_ON_CLIENT_AUTH => state.break_on_client_auth,
        OPTION_FALSE_START => state.false_start,
        OPTION_SEND_ONE_BYTE_RECORD => state.send_one_byte_record,
        OPTION_ALLOW_SERVER_IDENTITY_CHANGE => state.allow_server_identity_change,
        OPTION_FALLBACK => state.fallback,
        OPTION_BREAK_ON_CLIENT_HELLO => state.break_on_client_hello,
        OPTION_ALLOW_RENEGOTIATION => state.allow_renegotiation,
        OPTION_ENABLE_SESSION_TICKETS => state.session_tickets_enabled,
        _ => return ERROR_SEC_PARAM,
    };
    unsafe { *value_out = u8::from(flag) };
    SUCCESS
}

extern "C" fn ssl_set_protocol_version_min(context_id: Id, version: i32) -> i32 {
    let Some(lock) = lookup_context(context_id) else {
        return ERROR_SEC_PARAM;
    };
    let Some(wire) = legacy_ssl_protocol_to_wire(version) else {
        return ERROR_SSL_BAD_CONFIGURATION;
    };
    if wire >= TLS_VERSION_1_3 {
        return ERROR_SSL_ILLEGAL_PARAM;
    }
    lock.lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .min_protocol = wire;
    SUCCESS
}

extern "C" fn ssl_get_protocol_version_min(context_id: Id, version_out: *mut i32) -> i32 {
    if version_out.is_null() {
        return ERROR_SEC_PARAM;
    }
    let Some(lock) = lookup_context(context_id) else {
        return ERROR_SEC_PARAM;
    };
    let wire = lock
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .min_protocol;
    unsafe { *version_out = wire_to_legacy_ssl_protocol(wire) };
    SUCCESS
}

extern "C" fn ssl_set_protocol_version_max(context_id: Id, version: i32) -> i32 {
    let Some(lock) = lookup_context(context_id) else {
        return ERROR_SEC_PARAM;
    };
    let Some(wire) = legacy_ssl_protocol_to_wire(version) else {
        return ERROR_SSL_BAD_CONFIGURATION;
    };
    if wire >= TLS_VERSION_1_3 {
        return ERROR_SSL_ILLEGAL_PARAM;
    }
    lock.lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .max_protocol = wire;
    SUCCESS
}

extern "C" fn ssl_get_protocol_version_max(context_id: Id, version_out: *mut i32) -> i32 {
    if version_out.is_null() {
        return ERROR_SEC_PARAM;
    }
    let Some(lock) = lookup_context(context_id) else {
        return ERROR_SEC_PARAM;
    };
    let wire = lock
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .max_protocol;
    unsafe { *version_out = wire_to_legacy_ssl_protocol(wire) };
    SUCCESS
}

extern "C" fn ssl_get_negotiated_protocol_version(context_id: Id, version_out: *mut i32) -> i32 {
    if version_out.is_null() {
        return ERROR_SEC_PARAM;
    }
    let Some(lock) = lookup_context(context_id) else {
        return ERROR_SEC_PARAM;
    };
    let state = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let wire = state
        .channel
        .as_ref()
        .map_or(0, |channel| channel.metadata().protocol_version);
    unsafe { *version_out = wire_to_legacy_ssl_protocol(wire) };
    SUCCESS
}

extern "C" fn ssl_set_peer_domain_name(context_id: Id, peer_name: *const u8, peer_name_length: usize) -> i32 {
    let Some(lock) = lookup_context(context_id) else {
        return ERROR_SEC_PARAM;
    };
    if peer_name.is_null() {
        if peer_name_length > 0 {
            return ERROR_SEC_PARAM;
        }
        lock.lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .peer_domain_name
            .clear();
        return SUCCESS;
    }
    let bytes = unsafe { std::slice::from_raw_parts(peer_name, peer_name_length) };
    let text = String::from_utf8_lossy(bytes).trim_end_matches('\0').to_string();
    if text.is_empty() {
        return ERROR_SEC_PARAM;
    }
    lock.lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .peer_domain_name = text;
    SUCCESS
}

extern "C" fn ssl_get_peer_domain_name(context_id: Id, peer_name: *mut u8, peer_name_length: *mut usize) -> i32 {
    if peer_name.is_null() || peer_name_length.is_null() {
        return ERROR_SEC_PARAM;
    }
    let Some(lock) = lookup_context(context_id) else {
        return ERROR_SEC_PARAM;
    };
    let name = lock
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .peer_domain_name
        .clone();
    write_name_bytes(name.as_bytes(), peer_name, peer_name_length)
}

extern "C" fn ssl_get_peer_domain_name_length(context_id: Id, peer_name_length: *mut usize) -> i32 {
    if peer_name_length.is_null() {
        return ERROR_SEC_PARAM;
    }
    let Some(lock) = lookup_context(context_id) else {
        return ERROR_SEC_PARAM;
    };
    let length = lock
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .peer_domain_name
        .len();
    unsafe { *peer_name_length = length };
    SUCCESS
}

extern "C" fn ssl_copy_requested_peer_name(context_id: Id, peer_name: *mut u8, peer_name_length: *mut usize) -> i32 {
    if peer_name.is_null() || peer_name_length.is_null() {
        return ERROR_SEC_PARAM;
    }
    let Some(lock) = lookup_context(context_id) else {
        return ERROR_SEC_PARAM;
    };
    let name = {
        let state = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        state
            .channel
            .as_ref()
            .and_then(|channel| channel.metadata().server_name)
            .unwrap_or_else(|| state.peer_domain_name.clone())
    };
    write_name_bytes(name.as_bytes(), peer_name, peer_name_length)
}

extern "C" fn ssl_copy_requested_peer_name_length(context_id: Id, peer_name_length: *mut usize) -> i32 {
    if peer_name_length.is_null() {
        return ERROR_SEC_PARAM;
    }
    let Some(lock) = lookup_context(context_id) else {
        return ERROR_SEC_PARAM;
    };
    let length = {
        let state = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        state
            .channel
            .as_ref()
            .and_then(|channel| channel.metadata().server_name)
            .map_or(state.peer_domain_name.len(), |name| name.len())
    };
    unsafe { *peer_name_length = length };
    SUCCESS
}

fn write_name_bytes(bytes: &[u8], peer_name: *mut u8, peer_name_length: *mut usize) -> i32 {
    let capacity = unsafe { *peer_name_length };
    if capacity < bytes.len() {
        return ERROR_SEC_PARAM;
    }
    unsafe {
        if !bytes.is_empty() {
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), peer_name, bytes.len());
        }
        *peer_name_length = bytes.len();
    }
    SUCCESS
}
