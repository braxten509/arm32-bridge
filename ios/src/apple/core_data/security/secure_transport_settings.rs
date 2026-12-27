//! Secure Transport ALPN, cipher suite, certificate, peer trust, and DTLS error C entry points.
//!
//! Used by `super::secure_transport::register` to expose ALPN negotiation, cipher suite queries
//! and selection, local identity and client authentication settings, peer ID, distinguished names,
//! OCSP, buffered read size, `SSLCopyPeerTrust`, and documented `errSecUnimplemented` DTLS calls.
//!
//! Uses `crate::apple::core_data::{collections, data, string}`, `crate::apple::shared::counted`,
//! `crate::apple_objects::runtime::Id`, `crate::apple_system::secure_channel`,
//! `crate::loader::symbols`, and `super::{key_management, secure_transport}`.
//!
//! Main parts, in order: `register`, ALPN/cipher functions, certificate/auth/peer-ID functions,
//! peer trust and buffered-read queries, and DTLS error functions.

use crate::apple::core_data::{collections, data, string};
use crate::apple::shared::counted;
use crate::apple_objects::runtime::Id;
use crate::apple_system::secure_channel::{cipher_suites, SecureChannel, ERROR_SEC_PARAM, ERROR_SEC_UNIMPLEMENTED};
use crate::loader::symbols::Registry;

use super::key_management::local_identity_from_cf_array;
use super::secure_transport::{
    lookup_context, ssl_set_session_option, AUTHENTICATE_ALWAYS, AUTHENTICATE_NEVER, AUTHENTICATE_TRY,
    OPTION_ENABLE_SESSION_TICKETS, SSL_STATE_ABORTED,
};
use super::SUCCESS;

/// Registers ALPN, cipher, certificate, peer trust, and DTLS Secure Transport functions.
pub(super) fn register(registry: &mut Registry) {
    for (name, function) in [
        ("SSLSetALPNProtocols", ssl_set_alpn_protocols as usize),
        ("SSLCopyALPNProtocols", ssl_copy_alpn_protocols as usize),
        (
            "SSLGetNumberSupportedCiphers",
            ssl_get_number_supported_ciphers as usize,
        ),
        ("SSLGetSupportedCiphers", ssl_get_supported_ciphers as usize),
        ("SSLGetNumberEnabledCiphers", ssl_get_number_enabled_ciphers as usize),
        ("SSLGetEnabledCiphers", ssl_get_enabled_ciphers as usize),
        ("SSLSetEnabledCiphers", ssl_set_enabled_ciphers as usize),
        ("SSLGetNegotiatedCipher", ssl_get_negotiated_cipher as usize),
        ("SSLSetCertificate", ssl_set_certificate as usize),
        ("SSLSetEncryptionCertificate", ssl_set_certificate as usize),
        (
            "SSLSetClientSideAuthenticate",
            ssl_set_client_side_authenticate as usize,
        ),
        (
            "SSLGetClientCertificateState",
            ssl_get_client_certificate_state as usize,
        ),
        ("SSLSetPeerID", ssl_set_peer_id as usize),
        ("SSLGetPeerID", ssl_get_peer_id as usize),
        ("SSLSetSessionTicketsEnabled", ssl_set_session_tickets_enabled as usize),
        ("SSLSetSessionConfig", ssl_set_session_config as usize),
        ("SSLSetError", ssl_set_error as usize),
        ("SSLSetOCSPResponse", ssl_set_ocsp_response as usize),
        ("SSLAddDistinguishedName", ssl_add_distinguished_name as usize),
        ("SSLCopyDistinguishedNames", ssl_copy_distinguished_names as usize),
        ("SSLGetBufferedReadSize", ssl_get_buffered_read_size as usize),
        ("SSLCopyPeerTrust", ssl_copy_peer_trust as usize),
        ("SSLGetDatagramWriteSize", ssl_datagram_unsupported_size as usize),
        ("SSLGetMaxDatagramRecordSize", ssl_datagram_unsupported_size as usize),
        ("SSLSetMaxDatagramRecordSize", ssl_datagram_unsupported_set as usize),
        ("SSLSetDatagramHelloCookie", ssl_datagram_unsupported_cookie as usize),
    ] {
        registry.function(name, function);
    }
}

extern "C" fn ssl_set_alpn_protocols(context_id: Id, protocols: Id) -> i32 {
    let Some(lock) = lookup_context(context_id) else {
        return ERROR_SEC_PARAM;
    };
    let list = if protocols == 0 {
        Vec::new()
    } else if collections::is_array(protocols) {
        collections::array_items(protocols)
            .into_iter()
            .filter(|&item| item != 0 && string::is_string(item))
            .map(string::get)
            .filter(|text| !text.is_empty())
            .collect()
    } else {
        return ERROR_SEC_PARAM;
    };
    lock.lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .alpn_protocols = list;
    SUCCESS
}

extern "C" fn ssl_copy_alpn_protocols(context_id: Id, protocols_out: *mut Id) -> i32 {
    if protocols_out.is_null() {
        return ERROR_SEC_PARAM;
    }
    let Some(lock) = lookup_context(context_id) else {
        return ERROR_SEC_PARAM;
    };
    let negotiated = {
        let state = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        state
            .channel
            .as_ref()
            .and_then(|channel| channel.metadata().negotiated_alpn)
    };
    let Some(protocol) = negotiated else {
        return ERROR_SEC_PARAM;
    };
    let item = string::make(&protocol);
    let array = collections::array_from(&[item]);
    counted::release(item);
    unsafe { *protocols_out = array };
    SUCCESS
}

extern "C" fn ssl_get_number_supported_ciphers(context_id: Id, count_out: *mut usize) -> i32 {
    if count_out.is_null() || lookup_context(context_id).is_none() {
        return ERROR_SEC_PARAM;
    }
    unsafe { *count_out = cipher_suites::supported_codes().len() };
    SUCCESS
}

extern "C" fn ssl_get_supported_ciphers(context_id: Id, ciphers_out: *mut u16, count_inout: *mut usize) -> i32 {
    if ciphers_out.is_null() || count_inout.is_null() || lookup_context(context_id).is_none() {
        return ERROR_SEC_PARAM;
    }
    let supported = cipher_suites::supported_codes();
    let capacity = unsafe { *count_inout };
    let copy_count = supported.len().min(capacity);
    unsafe {
        std::ptr::copy_nonoverlapping(supported.as_ptr(), ciphers_out, copy_count);
        *count_inout = copy_count;
    }
    SUCCESS
}

extern "C" fn ssl_get_number_enabled_ciphers(context_id: Id, count_out: *mut usize) -> i32 {
    if count_out.is_null() {
        return ERROR_SEC_PARAM;
    }
    let Some(lock) = lookup_context(context_id) else {
        return ERROR_SEC_PARAM;
    };
    let count = lock
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .enabled_ciphers
        .len();
    unsafe { *count_out = count };
    SUCCESS
}

extern "C" fn ssl_get_enabled_ciphers(context_id: Id, ciphers_out: *mut u16, count_inout: *mut usize) -> i32 {
    if ciphers_out.is_null() || count_inout.is_null() {
        return ERROR_SEC_PARAM;
    }
    let Some(lock) = lookup_context(context_id) else {
        return ERROR_SEC_PARAM;
    };
    let enabled = lock
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .enabled_ciphers
        .clone();
    let capacity = unsafe { *count_inout };
    let copy_count = enabled.len().min(capacity);
    unsafe {
        if copy_count > 0 {
            std::ptr::copy_nonoverlapping(enabled.as_ptr(), ciphers_out, copy_count);
        }
        *count_inout = copy_count;
    }
    SUCCESS
}

extern "C" fn ssl_set_enabled_ciphers(context_id: Id, ciphers: *const u16, count: usize) -> i32 {
    if ciphers.is_null() || count == 0 {
        return ERROR_SEC_PARAM;
    }
    let Some(lock) = lookup_context(context_id) else {
        return ERROR_SEC_PARAM;
    };
    let requested = unsafe { std::slice::from_raw_parts(ciphers, count) };
    lock.lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .enabled_ciphers = requested.to_vec();
    SUCCESS
}

extern "C" fn ssl_get_negotiated_cipher(context_id: Id, cipher_out: *mut u16) -> i32 {
    if cipher_out.is_null() {
        return ERROR_SEC_PARAM;
    }
    let Some(lock) = lookup_context(context_id) else {
        return ERROR_SEC_PARAM;
    };
    let suite = lock
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .channel
        .as_ref()
        .map_or(0, |channel| channel.metadata().cipher_suite);
    unsafe { *cipher_out = suite };
    SUCCESS
}

extern "C" fn ssl_set_certificate(context_id: Id, certificate_refs: Id) -> i32 {
    let Some(lock) = lookup_context(context_id) else {
        return ERROR_SEC_PARAM;
    };
    let identity = if certificate_refs == 0 {
        None
    } else {
        match local_identity_from_cf_array(certificate_refs) {
            Some(parsed) => Some(parsed),
            None => return ERROR_SEC_PARAM,
        }
    };
    lock.lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .local_identity = identity;
    SUCCESS
}

extern "C" fn ssl_set_client_side_authenticate(context_id: Id, authenticate: i32) -> i32 {
    let Some(lock) = lookup_context(context_id) else {
        return ERROR_SEC_PARAM;
    };
    if authenticate != AUTHENTICATE_NEVER && authenticate != AUTHENTICATE_ALWAYS && authenticate != AUTHENTICATE_TRY {
        return ERROR_SEC_PARAM;
    }
    lock.lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .client_authenticate = authenticate;
    SUCCESS
}

extern "C" fn ssl_get_client_certificate_state(context_id: Id, state_out: *mut i32) -> i32 {
    if state_out.is_null() {
        return ERROR_SEC_PARAM;
    }
    let Some(lock) = lookup_context(context_id) else {
        return ERROR_SEC_PARAM;
    };
    let cert_state = lock
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .client_certificate_state;
    unsafe { *state_out = cert_state };
    SUCCESS
}

extern "C" fn ssl_set_peer_id(context_id: Id, peer_id: *const u8, peer_id_length: usize) -> i32 {
    let Some(lock) = lookup_context(context_id) else {
        return ERROR_SEC_PARAM;
    };
    let bytes = if peer_id.is_null() || peer_id_length == 0 {
        Vec::new()
    } else {
        unsafe { std::slice::from_raw_parts(peer_id, peer_id_length) }.to_vec()
    };
    lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).peer_id = bytes;
    SUCCESS
}

extern "C" fn ssl_get_peer_id(context_id: Id, peer_id_out: *mut *const u8, peer_id_length_out: *mut usize) -> i32 {
    if peer_id_out.is_null() || peer_id_length_out.is_null() {
        return ERROR_SEC_PARAM;
    }
    let Some(lock) = lookup_context(context_id) else {
        return ERROR_SEC_PARAM;
    };
    let state = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    unsafe {
        if state.peer_id.is_empty() {
            *peer_id_out = std::ptr::null();
            *peer_id_length_out = 0;
        } else {
            *peer_id_out = state.peer_id.as_ptr();
            *peer_id_length_out = state.peer_id.len();
        }
    }
    SUCCESS
}

extern "C" fn ssl_set_session_tickets_enabled(context_id: Id, enabled: u8) -> i32 {
    ssl_set_session_option(context_id, OPTION_ENABLE_SESSION_TICKETS, enabled)
}

extern "C" fn ssl_set_session_config(context_id: Id, _config: Id) -> i32 {
    if lookup_context(context_id).is_none() {
        return ERROR_SEC_PARAM;
    }
    SUCCESS
}

extern "C" fn ssl_set_error(context_id: Id, status: i32) -> i32 {
    let Some(lock) = lookup_context(context_id) else {
        return ERROR_SEC_PARAM;
    };
    let mut state = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if status != SUCCESS {
        state.aborted_status = Some(status);
        state.awaiting_server_auth = false;
        if let Some(channel) = state.channel.as_mut() {
            let _ = channel.approve_peer(false);
            let _ = channel.close();
            let outgoing = channel.take_encrypted();
            if !outgoing.is_empty() {
                state.pending_encrypted_out.extend_from_slice(&outgoing);
            }
        }
        state.session_state = SSL_STATE_ABORTED;
    }
    SUCCESS
}

extern "C" fn ssl_set_ocsp_response(context_id: Id, response: Id) -> i32 {
    let Some(lock) = lookup_context(context_id) else {
        return ERROR_SEC_PARAM;
    };
    let bytes = if response != 0 && data::is_data(response) {
        data::bytes(response)
    } else {
        Vec::new()
    };
    lock.lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .ocsp_response = bytes;
    SUCCESS
}

extern "C" fn ssl_add_distinguished_name(context_id: Id, der_dn: *const u8, length: usize) -> i32 {
    if der_dn.is_null() || length == 0 {
        return ERROR_SEC_PARAM;
    }
    let Some(lock) = lookup_context(context_id) else {
        return ERROR_SEC_PARAM;
    };
    let bytes = unsafe { std::slice::from_raw_parts(der_dn, length) }.to_vec();
    lock.lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .distinguished_names
        .push(bytes);
    SUCCESS
}

extern "C" fn ssl_copy_distinguished_names(context_id: Id, names_out: *mut Id) -> i32 {
    if names_out.is_null() {
        return ERROR_SEC_PARAM;
    }
    let Some(lock) = lookup_context(context_id) else {
        return ERROR_SEC_PARAM;
    };
    let entries = lock
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .distinguished_names
        .clone();
    let objects: Vec<Id> = entries.iter().map(|bytes| data::make(bytes)).collect();
    let array = collections::array_from(&objects);
    for object in objects {
        counted::release(object);
    }
    unsafe { *names_out = array };
    SUCCESS
}

extern "C" fn ssl_get_buffered_read_size(context_id: Id, size_out: *mut usize) -> i32 {
    if size_out.is_null() {
        return ERROR_SEC_PARAM;
    }
    let Some(lock) = lookup_context(context_id) else {
        return ERROR_SEC_PARAM;
    };
    let size = lock
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .channel
        .as_ref()
        .map_or(0, SecureChannel::buffered_plain_bytes);
    unsafe { *size_out = size };
    SUCCESS
}

extern "C" fn ssl_copy_peer_trust(context_id: Id, trust_out: *mut Id) -> i32 {
    if trust_out.is_null() {
        return ERROR_SEC_PARAM;
    }
    let Some(lock) = lookup_context(context_id) else {
        return ERROR_SEC_PARAM;
    };
    let trust = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).peer_trust;
    if trust != 0 {
        counted::retain(trust);
    }
    unsafe { *trust_out = trust };
    SUCCESS
}

extern "C" fn ssl_datagram_unsupported_size(_context_id: Id, _size_out: *mut usize) -> i32 {
    ERROR_SEC_UNIMPLEMENTED
}

extern "C" fn ssl_datagram_unsupported_set(_context_id: Id, _size: usize) -> i32 {
    ERROR_SEC_UNIMPLEMENTED
}

extern "C" fn ssl_datagram_unsupported_cookie(_context_id: Id, _cookie: *const u8, _length: usize) -> i32 {
    ERROR_SEC_UNIMPLEMENTED
}
