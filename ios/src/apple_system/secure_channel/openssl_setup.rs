//! OpenSSL 3 context/session setup, certificate verification gate, and ALPN helpers.
//!
//! Used by `super::openssl` to validate `ChannelSettings`, configure `SSL_CTX` and `SSL`
//! handles, enforce security level 2 and hostname/IP SAN checks, pause verification via
//! `SSL_set_retry_verify`, and encode/decode X.509 DER and ALPN wire buffers.
//!
//! Uses `super::{cipher_suites, openssl_api, ChannelError, ChannelSettings, LocalIdentity,
//! TLS_VERSION_1_0, TLS_VERSION_1_2, TLS_VERSION_1_3}`.
//!
//! Main parts, in order: trust bundle paths and gate/ALPN structs, context and session setup,
//! peer verification gate callback, trust/identity installers, and DER/ALPN helpers.

use std::ffi::{c_int, c_long, c_uchar, c_uint, c_void, CStr, CString};
use std::net::IpAddr;

use super::cipher_suites;
use super::openssl_api::{
    OpenSslApi, OPENSSL_NPN_NEGOTIATED, SSL_CTRL_EXTRA_CHAIN_CERT, SSL_CTRL_SET_MAX_PROTO_VERSION,
    SSL_CTRL_SET_MIN_PROTO_VERSION, SSL_CTRL_SET_RETRY_VERIFY, SSL_CTRL_SET_TLSEXT_HOSTNAME, SSL_TLSEXT_ALERT_NOACK,
    SSL_TLSEXT_ALERT_OK, SSL_VERIFY_FAIL_IF_NO_PEER_CERT, SSL_VERIFY_NONE, SSL_VERIFY_PEER, TLSEXT_NAMETYPE_HOST_NAME,
    X509_VERIFY_ERROR_APPLICATION, X509_VERIFY_ERROR_EE_KEY_TOO_SMALL, X509_VERIFY_ERROR_ISSUER_CERT,
    X509_VERIFY_ERROR_LEAF_SIGNATURE, X509_VERIFY_ERROR_LOCAL_ISSUER, X509_VERIFY_ERROR_SELF_SIGNED_CHAIN,
    X509_VERIFY_ERROR_SELF_SIGNED_LEAF, X509_VERIFY_OK,
};
use super::{ChannelError, ChannelSettings, LocalIdentity, TLS_VERSION_1_0, TLS_VERSION_1_2, TLS_VERSION_1_3};

const SYSTEM_CA_BUNDLES: &[&CStr] = &[
    c"/etc/ssl/certs/ca-certificates.crt",
    c"/etc/ssl/cert.pem",
    c"/etc/pki/tls/certs/ca-bundle.crt",
];
const SYSTEM_CA_DIRECTORY: &CStr = c"/etc/ssl/certs";
const AUTH_LEVEL_STANDARD: c_int = 2;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum VerifyDecision {
    Pending,
    WaitingForCaller,
    Approved,
    Rejected,
}

pub(super) struct VerifyGate {
    pub(super) api: &'static OpenSslApi,
    pub(super) ssl_ex_data_index: c_int,
    pub(super) defer_peer_verification: bool,
    pub(super) verify_peer: bool,
    pub(super) allow_any_root: bool,
    pub(super) decision: VerifyDecision,
    pub(super) captured_chain_der: Vec<Vec<u8>>,
}

pub(super) struct ServerAlpnContext {
    api: &'static OpenSslApi,
    wire_protocols: Vec<u8>,
}

/// Validates TLS protocol version bounds and required client hostname before creating a session.
pub(super) fn validate_settings(settings: &ChannelSettings) -> Result<(), ChannelError> {
    if let Some(min_version) = settings.min_protocol {
        if !(TLS_VERSION_1_0..=TLS_VERSION_1_3).contains(&min_version) {
            return Err(ChannelError::BadConfiguration);
        }
    }
    if let Some(max_version) = settings.max_protocol {
        if !(TLS_VERSION_1_0..=TLS_VERSION_1_3).contains(&max_version) {
            return Err(ChannelError::BadConfiguration);
        }
    }
    if let (Some(min_version), Some(max_version)) = (settings.min_protocol, settings.max_protocol) {
        if min_version > max_version {
            return Err(ChannelError::BadConfiguration);
        }
    }
    if !settings.is_server
        && settings.verify_peer
        && !settings.defer_peer_verification
        && settings.verify_hostname
        && settings.server_name.as_deref().is_none_or(str::is_empty)
    {
        return Err(ChannelError::HostNameMismatch);
    }
    Ok(())
}

/// Configures protocol bounds, cipher suites, trust roots, verify gate, identity, and server ALPN.
pub(super) fn configure_context(
    api: &'static OpenSslApi,
    ssl_context: *mut c_void,
    settings: &ChannelSettings,
    verify_gate: &mut VerifyGate,
    alpn_context_out: &mut Option<Box<ServerAlpnContext>>,
) -> Result<(), ChannelError> {
    let mut min_version = settings.min_protocol;
    let mut max_version = settings.max_protocol;

    if !settings.cipher_suites.is_empty() {
        let (tls13_list, tls12_list) = cipher_suites::openssl_cipher_lists(&settings.cipher_suites);
        if tls13_list.is_empty() && tls12_list.is_empty() {
            return Err(ChannelError::BadConfiguration);
        }
        if !tls13_list.is_empty() {
            let text = CString::new(tls13_list).map_err(|_| ChannelError::BadConfiguration)?;
            if unsafe { (api.ssl_ctx_set_ciphersuites)(ssl_context, text.as_ptr()) } != 1 {
                return Err(ChannelError::BadConfiguration);
            }
        } else {
            let empty = CString::new("").map_err(|_| ChannelError::BadConfiguration)?;
            let _ = unsafe { (api.ssl_ctx_set_ciphersuites)(ssl_context, empty.as_ptr()) };
            max_version = Some(max_version.unwrap_or(TLS_VERSION_1_2).min(TLS_VERSION_1_2));
        }
        if !tls12_list.is_empty() {
            let text = CString::new(tls12_list).map_err(|_| ChannelError::BadConfiguration)?;
            if unsafe { (api.ssl_ctx_set_cipher_list)(ssl_context, text.as_ptr()) } != 1 {
                return Err(ChannelError::BadConfiguration);
            }
        } else {
            min_version = Some(min_version.unwrap_or(TLS_VERSION_1_3).max(TLS_VERSION_1_3));
        }
        if let (Some(low), Some(high)) = (min_version, max_version) {
            if low > high {
                return Err(ChannelError::BadConfiguration);
            }
        }
    }

    if let Some(low) = min_version {
        if unsafe {
            (api.ssl_ctx_ctrl)(
                ssl_context,
                SSL_CTRL_SET_MIN_PROTO_VERSION,
                c_long::from(low),
                std::ptr::null_mut(),
            )
        } == 0
        {
            return Err(ChannelError::BadConfiguration);
        }
    }
    if let Some(high) = max_version {
        if unsafe {
            (api.ssl_ctx_ctrl)(
                ssl_context,
                SSL_CTRL_SET_MAX_PROTO_VERSION,
                c_long::from(high),
                std::ptr::null_mut(),
            )
        } == 0
        {
            return Err(ChannelError::BadConfiguration);
        }
    }

    let security_level = if !settings.verify_peer || settings.defer_peer_verification {
        0
    } else {
        AUTH_LEVEL_STANDARD
    };
    unsafe { (api.ssl_ctx_set_security_level)(ssl_context, security_level) };

    if let Some(anchors) = &settings.custom_anchors_der {
        install_custom_anchors(api, ssl_context, anchors)?;
    } else {
        install_system_trust_roots(api, ssl_context);
    }

    let verify_flags = if settings.is_server {
        if settings.require_client_certificate {
            SSL_VERIFY_PEER | SSL_VERIFY_FAIL_IF_NO_PEER_CERT
        } else if settings.request_client_certificate {
            SSL_VERIFY_PEER
        } else {
            SSL_VERIFY_NONE
        }
    } else {
        SSL_VERIFY_PEER
    };
    unsafe { (api.ssl_ctx_set_verify)(ssl_context, verify_flags, None) };
    if verify_flags != SSL_VERIFY_NONE {
        let gate_pointer = verify_gate as *mut VerifyGate as *mut c_void;
        unsafe { (api.ssl_ctx_set_cert_verify_callback)(ssl_context, cert_verify_gate_callback, gate_pointer) };
    }

    if let Some(identity) = &settings.local_identity {
        install_local_identity(api, ssl_context, identity)?;
    }

    if settings.is_server && !settings.alpn_protocols.is_empty() {
        let wire = encode_alpn_wire(&settings.alpn_protocols);
        let mut boxed = Box::new(ServerAlpnContext {
            api,
            wire_protocols: wire,
        });
        let raw_argument = (&mut *boxed) as *mut ServerAlpnContext as *mut c_void;
        unsafe { (api.ssl_ctx_set_alpn_select_cb)(ssl_context, select_server_alpn, raw_argument) };
        *alpn_context_out = Some(boxed);
    }
    Ok(())
}

/// Configures SNI, hostname or IP SAN verification, and client ALPN on one `SSL` session.
pub(super) fn configure_session(
    api: &'static OpenSslApi,
    ssl_handle: *mut c_void,
    settings: &ChannelSettings,
) -> Result<(), ChannelError> {
    if settings.is_server {
        return Ok(());
    }
    if let Some(name) = &settings.server_name {
        if !name.is_empty() {
            let name_cstr = CString::new(name.as_str()).map_err(|_| ChannelError::BadConfiguration)?;
            let parsed_ip = name.parse::<IpAddr>().ok();
            if parsed_ip.is_none() {
                let _ = unsafe {
                    (api.ssl_ctrl)(
                        ssl_handle,
                        SSL_CTRL_SET_TLSEXT_HOSTNAME,
                        TLSEXT_NAMETYPE_HOST_NAME,
                        name_cstr.as_ptr() as *mut c_void,
                    )
                };
            }
            if settings.verify_peer && settings.verify_hostname && !settings.defer_peer_verification {
                if parsed_ip.is_some() {
                    let verify_param = unsafe { (api.ssl_get0_param)(ssl_handle) };
                    if verify_param.is_null()
                        || unsafe { (api.x509_verify_param_set1_ip_asc)(verify_param, name_cstr.as_ptr()) } != 1
                    {
                        return Err(ChannelError::BadConfiguration);
                    }
                } else if unsafe { (api.ssl_set1_host)(ssl_handle, name_cstr.as_ptr()) } != 1 {
                    return Err(ChannelError::BadConfiguration);
                }
            }
        }
    }

    if !settings.alpn_protocols.is_empty() {
        let wire = encode_alpn_wire(&settings.alpn_protocols);
        if !wire.is_empty() {
            let result = unsafe { (api.ssl_set_alpn_protos)(ssl_handle, wire.as_ptr(), wire.len() as c_uint) };
            if result != 0 {
                return Err(ChannelError::BadConfiguration);
            }
        }
    }
    Ok(())
}

/// Serializes an OpenSSL `X509*` certificate into DER bytes.
pub(super) fn encode_x509_der(api: &'static OpenSslApi, certificate: *mut c_void) -> Option<Vec<u8>> {
    let length = unsafe { (api.i2d_x509)(certificate, std::ptr::null_mut()) };
    if length <= 0 {
        return None;
    }
    let mut bytes = vec![0u8; length as usize];
    let mut output_pointer = bytes.as_mut_ptr();
    let written = unsafe { (api.i2d_x509)(certificate, &mut output_pointer) };
    if written <= 0 {
        return None;
    }
    bytes.truncate(written as usize);
    Some(bytes)
}

extern "C" fn cert_verify_gate_callback(store_context: *mut c_void, argument: *mut c_void) -> c_int {
    if store_context.is_null() || argument.is_null() {
        return 0;
    }
    let gate = unsafe { &mut *(argument as *mut VerifyGate) };
    let api = gate.api;
    if gate.captured_chain_der.is_empty() {
        gate.captured_chain_der = capture_store_context_chain(api, store_context);
    }

    if gate.defer_peer_verification {
        match gate.decision {
            VerifyDecision::Pending => {
                gate.decision = VerifyDecision::WaitingForCaller;
                let ssl = unsafe { (api.x509_store_ctx_get_ex_data)(store_context, gate.ssl_ex_data_index) };
                if !ssl.is_null()
                    && unsafe { (api.ssl_ctrl)(ssl, SSL_CTRL_SET_RETRY_VERIFY, 0, std::ptr::null_mut()) } > 0
                {
                    // As OpenSSL's manual asks: 1 with a retry wished for pauses the handshake, it approves nothing.
                    return 1;
                }
                unsafe { (api.x509_store_ctx_set_error)(store_context, X509_VERIFY_ERROR_APPLICATION as c_int) };
                return 0;
            }
            VerifyDecision::WaitingForCaller => {
                let ssl = unsafe { (api.x509_store_ctx_get_ex_data)(store_context, gate.ssl_ex_data_index) };
                if !ssl.is_null()
                    && unsafe { (api.ssl_ctrl)(ssl, SSL_CTRL_SET_RETRY_VERIFY, 0, std::ptr::null_mut()) } > 0
                {
                    // As OpenSSL's manual asks: 1 with a retry wished for pauses the handshake, it approves nothing.
                    return 1;
                }
                return 0;
            }
            VerifyDecision::Approved => {
                unsafe { (api.x509_store_ctx_set_error)(store_context, X509_VERIFY_OK as c_int) };
                return 1;
            }
            VerifyDecision::Rejected => {
                unsafe { (api.x509_store_ctx_set_error)(store_context, X509_VERIFY_ERROR_APPLICATION as c_int) };
                return 0;
            }
        }
    }

    if !gate.verify_peer {
        return 1;
    }

    let verified = unsafe { (api.x509_verify_cert)(store_context) };
    if verified == 1 {
        return 1;
    }
    if gate.allow_any_root {
        let error = c_long::from(unsafe { (api.x509_store_ctx_get_error)(store_context) });
        if matches!(
            error,
            X509_VERIFY_ERROR_SELF_SIGNED_LEAF
                | X509_VERIFY_ERROR_SELF_SIGNED_CHAIN
                | X509_VERIFY_ERROR_LOCAL_ISSUER
                | X509_VERIFY_ERROR_ISSUER_CERT
                | X509_VERIFY_ERROR_LEAF_SIGNATURE
        ) && verify_with_peer_top_as_anchor(api, store_context)
        {
            unsafe { (api.x509_store_ctx_set_error)(store_context, X509_VERIFY_OK as c_int) };
            return 1;
        }
    } else if leaf_key_too_weak(api, store_context) {
        unsafe { (api.x509_store_ctx_set_error)(store_context, X509_VERIFY_ERROR_EE_KEY_TOO_SMALL as c_int) };
    }
    0
}

fn leaf_key_too_weak(api: &'static OpenSslApi, store_context: *mut c_void) -> bool {
    let leaf = unsafe { (api.x509_store_ctx_get0_cert)(store_context) };
    if leaf.is_null() {
        return false;
    }
    let key = unsafe { (api.x509_get0_pubkey)(leaf) };
    if key.is_null() {
        return false;
    }
    unsafe { (api.evp_pkey_get_security_bits)(key) < 112 }
}

fn verify_with_peer_top_as_anchor(api: &'static OpenSslApi, original_context: *mut c_void) -> bool {
    let leaf = unsafe { (api.x509_store_ctx_get0_cert)(original_context) };
    let untrusted = unsafe { (api.x509_store_ctx_get0_untrusted)(original_context) };
    if leaf.is_null() {
        return false;
    }
    let anchor = if !untrusted.is_null() && unsafe { (api.openssl_sk_num)(untrusted) } > 0 {
        let count = unsafe { (api.openssl_sk_num)(untrusted) };
        unsafe { (api.openssl_sk_value)(untrusted, count - 1) }
    } else {
        leaf
    };
    if anchor.is_null() {
        return false;
    }
    let store = unsafe { (api.x509_store_new)() };
    if store.is_null() {
        return false;
    }
    let _ = unsafe { (api.x509_store_add_cert)(store, anchor) };
    let check_context = unsafe { (api.x509_store_ctx_new)() };
    if check_context.is_null() {
        unsafe { (api.x509_store_free)(store) };
        return false;
    }
    let ok = if unsafe { (api.x509_store_ctx_init)(check_context, store, leaf, untrusted) } == 1 {
        let original_param = unsafe { (api.x509_store_ctx_get0_param)(original_context) };
        let check_param = unsafe { (api.x509_store_ctx_get0_param)(check_context) };
        let copied = !original_param.is_null()
            && !check_param.is_null()
            && unsafe { (api.x509_verify_param_set1)(check_param, original_param) == 1 };
        if !copied {
            false
        } else {
            unsafe { (api.x509_verify_param_set_auth_level)(check_param, AUTH_LEVEL_STANDARD) };
            let result = unsafe { (api.x509_verify_cert)(check_context) };
            if result != 1 {
                let reason = unsafe { (api.x509_store_ctx_get_error)(check_context) };
                unsafe { (api.x509_store_ctx_set_error)(original_context, reason) };
            }
            result == 1
        }
    } else {
        false
    };
    unsafe {
        (api.x509_store_ctx_free)(check_context);
        (api.x509_store_free)(store);
    }
    ok
}

fn capture_store_context_chain(api: &'static OpenSslApi, store_context: *mut c_void) -> Vec<Vec<u8>> {
    let mut certificates = Vec::new();
    let leaf = unsafe { (api.x509_store_ctx_get0_cert)(store_context) };
    let leaf_der = if !leaf.is_null() {
        encode_x509_der(api, leaf)
    } else {
        None
    };
    if let Some(der) = leaf_der.clone() {
        certificates.push(der);
    }
    let untrusted = unsafe { (api.x509_store_ctx_get0_untrusted)(store_context) };
    if !untrusted.is_null() {
        let count = unsafe { (api.openssl_sk_num)(untrusted) };
        for index in 0..count {
            let item = unsafe { (api.openssl_sk_value)(untrusted, index) };
            if item.is_null() {
                continue;
            }
            if let Some(der) = encode_x509_der(api, item) {
                if index == 0 && leaf_der.as_deref() == Some(der.as_slice()) {
                    continue;
                }
                certificates.push(der);
            }
        }
    }
    certificates
}

fn install_system_trust_roots(api: &'static OpenSslApi, ssl_context: *mut c_void) {
    let _ = unsafe { (api.ssl_ctx_set_default_verify_paths)(ssl_context) };
    for bundle in SYSTEM_CA_BUNDLES {
        if let Ok(path) = bundle.to_str() {
            if std::path::Path::new(path).exists() {
                let _ = unsafe {
                    (api.ssl_ctx_load_verify_locations)(ssl_context, bundle.as_ptr(), SYSTEM_CA_DIRECTORY.as_ptr())
                };
                return;
            }
        }
    }
    let _ = unsafe { (api.ssl_ctx_load_verify_locations)(ssl_context, std::ptr::null(), SYSTEM_CA_DIRECTORY.as_ptr()) };
}

fn install_custom_anchors(
    api: &'static OpenSslApi,
    ssl_context: *mut c_void,
    anchors: &[Vec<u8>],
) -> Result<(), ChannelError> {
    let store = unsafe { (api.x509_store_new)() };
    if store.is_null() {
        return Err(ChannelError::Internal);
    }
    for der in anchors {
        if let Some(certificate) = decode_x509_der(api, der) {
            unsafe {
                let _ = (api.x509_store_add_cert)(store, certificate);
                (api.x509_free)(certificate);
            }
        }
    }
    unsafe { (api.ssl_ctx_set_cert_store)(ssl_context, store) };
    Ok(())
}

fn install_local_identity(
    api: &'static OpenSslApi,
    ssl_context: *mut c_void,
    identity: &LocalIdentity,
) -> Result<(), ChannelError> {
    let Some((leaf_der, extra_chain)) = identity.certificate_chain_der.split_first() else {
        return Err(ChannelError::BadConfiguration);
    };
    let leaf = decode_x509_der(api, leaf_der).ok_or(ChannelError::BadCertificate)?;
    let used_cert = unsafe { (api.ssl_ctx_use_certificate)(ssl_context, leaf) };
    unsafe { (api.x509_free)(leaf) };
    if used_cert != 1 {
        return Err(ChannelError::BadCertificate);
    }
    for intermediate_der in extra_chain {
        if let Some(intermediate) = decode_x509_der(api, intermediate_der) {
            let added = unsafe { (api.ssl_ctx_ctrl)(ssl_context, SSL_CTRL_EXTRA_CHAIN_CERT, 0, intermediate) };
            if added != 1 {
                unsafe { (api.x509_free)(intermediate) };
            }
        }
    }
    let mut key_pointer = identity.private_key_der.as_ptr();
    let private_key = unsafe {
        (api.d2i_auto_private_key)(
            std::ptr::null_mut(),
            &mut key_pointer,
            identity.private_key_der.len() as c_long,
        )
    };
    if private_key.is_null() {
        return Err(ChannelError::BadConfiguration);
    }
    let used_key = unsafe { (api.ssl_ctx_use_private_key)(ssl_context, private_key) };
    unsafe { (api.evp_pkey_free)(private_key) };
    if used_key != 1 || unsafe { (api.ssl_ctx_check_private_key)(ssl_context) } != 1 {
        return Err(ChannelError::BadConfiguration);
    }
    Ok(())
}

fn decode_x509_der(api: &'static OpenSslApi, der: &[u8]) -> Option<*mut c_void> {
    if der.is_empty() {
        return None;
    }
    let mut pointer = der.as_ptr();
    let certificate = unsafe { (api.d2i_x509)(std::ptr::null_mut(), &mut pointer, der.len() as c_long) };
    (!certificate.is_null()).then_some(certificate)
}

fn encode_alpn_wire(protocols: &[String]) -> Vec<u8> {
    let mut wire = Vec::new();
    for protocol in protocols {
        let bytes = protocol.as_bytes();
        if !bytes.is_empty() && bytes.len() <= u8::MAX as usize {
            wire.push(bytes.len() as u8);
            wire.extend_from_slice(bytes);
        }
    }
    wire
}

extern "C" fn select_server_alpn(
    _ssl: *mut c_void,
    selected_out: *mut *const c_uchar,
    selected_length_out: *mut c_uchar,
    client_wire: *const c_uchar,
    client_wire_length: c_uint,
    argument: *mut c_void,
) -> c_int {
    if argument.is_null() {
        return SSL_TLSEXT_ALERT_NOACK;
    }
    let context = unsafe { &*(argument as *const ServerAlpnContext) };
    let mut chosen: *mut c_uchar = std::ptr::null_mut();
    let mut chosen_length: c_uchar = 0;
    let status = unsafe {
        (context.api.ssl_select_next_proto)(
            &mut chosen,
            &mut chosen_length,
            context.wire_protocols.as_ptr(),
            context.wire_protocols.len() as c_uint,
            client_wire,
            client_wire_length,
        )
    };
    if status == OPENSSL_NPN_NEGOTIATED && !chosen.is_null() {
        unsafe {
            *selected_out = chosen;
            *selected_length_out = chosen_length;
        }
        SSL_TLSEXT_ALERT_OK
    } else {
        SSL_TLSEXT_ALERT_NOACK
    }
}
