//! Dynamic OpenSSL 3 symbol loader (`dlopen("libssl.so.3")`) and ABI constants for PC builds.
//!
//! Used by `super::openssl`, `super::openssl_verify`, and `super::generate_rsa_private_key_der`
//! when `not(target_os = "android")`. Resolves every required `libssl.so.3` and `libcrypto.so.3`
//! function pointer once at runtime with no compile-time or link-time OpenSSL dependency.
//!
//! Uses `super::ChannelError` and `libc`.
//!
//! Main parts, in order: OpenSSL control/verify/error constants, `OpenSslApi` function table,
//! `load_openssl`, error code mappers, and `generate_rsa_private_key_der`.

use std::ffi::{c_char, c_int, c_long, c_uchar, c_uint, c_ulong, c_void, CStr};
use std::sync::OnceLock;

use super::ChannelError;

pub(super) const SSL_VERIFY_NONE: c_int = 0x00;
pub(super) const SSL_VERIFY_PEER: c_int = 0x01;
pub(super) const SSL_VERIFY_FAIL_IF_NO_PEER_CERT: c_int = 0x02;

pub(super) const SSL_ERROR_NONE: c_int = 0;
pub(super) const SSL_ERROR_WANT_READ: c_int = 2;
pub(super) const SSL_ERROR_WANT_WRITE: c_int = 3;
pub(super) const SSL_ERROR_ZERO_RETURN: c_int = 6;
pub(super) const SSL_ERROR_WANT_RETRY_VERIFY: c_int = 12;

pub(super) const SSL_CTRL_EXTRA_CHAIN_CERT: c_int = 14;
pub(super) const SSL_CTRL_SET_TLSEXT_HOSTNAME: c_int = 55;
pub(super) const SSL_CTRL_SET_MIN_PROTO_VERSION: c_int = 123;
pub(super) const SSL_CTRL_SET_MAX_PROTO_VERSION: c_int = 124;
pub(super) const SSL_CTRL_SET_RETRY_VERIFY: c_int = 136;
pub(super) const TLSEXT_NAMETYPE_HOST_NAME: c_long = 0;
pub(super) const BIO_CTRL_PENDING: c_int = 10;

pub(super) const SSL_TLSEXT_ALERT_OK: c_int = 0;
pub(super) const SSL_TLSEXT_ALERT_NOACK: c_int = 3;
pub(super) const OPENSSL_NPN_NEGOTIATED: c_int = 1;

pub(super) const X509_PURPOSE_SSL_CLIENT: c_int = 1;
pub(super) const X509_PURPOSE_SSL_SERVER: c_int = 2;

pub(super) const X509_VERIFY_OK: c_long = 0;
pub(super) const X509_VERIFY_ERROR_ISSUER_CERT: c_long = 2;
pub(super) const X509_VERIFY_ERROR_NOT_YET_VALID: c_long = 9;
pub(super) const X509_VERIFY_ERROR_EXPIRED: c_long = 10;
pub(super) const X509_VERIFY_ERROR_SELF_SIGNED_LEAF: c_long = 18;
pub(super) const X509_VERIFY_ERROR_SELF_SIGNED_CHAIN: c_long = 19;
pub(super) const X509_VERIFY_ERROR_LOCAL_ISSUER: c_long = 20;
pub(super) const X509_VERIFY_ERROR_LEAF_SIGNATURE: c_long = 21;
pub(super) const X509_VERIFY_ERROR_REVOKED: c_long = 23;
pub(super) const X509_VERIFY_ERROR_INVALID_PURPOSE: c_long = 26;
pub(super) const X509_VERIFY_ERROR_UNTRUSTED: c_long = 27;
pub(super) const X509_VERIFY_ERROR_REJECTED: c_long = 28;
pub(super) const X509_VERIFY_ERROR_UNHANDLED_CRITICAL: c_long = 34;
pub(super) const X509_VERIFY_ERROR_APPLICATION: c_long = 50;
pub(super) const X509_VERIFY_ERROR_HOSTNAME_MISMATCH: c_long = 62;
pub(super) const X509_VERIFY_ERROR_IP_MISMATCH: c_long = 64;
pub(super) const X509_VERIFY_ERROR_EE_KEY_TOO_SMALL: c_long = 66;
pub(super) const X509_VERIFY_ERROR_CA_KEY_TOO_SMALL: c_long = 67;
pub(super) const X509_VERIFY_ERROR_CA_MD_TOO_WEAK: c_long = 68;

pub(super) const OCSP_RESPONSE_STATUS_SUCCESSFUL: c_int = 0;
pub(super) const OCSP_CERTSTATUS_GOOD: c_int = 0;
pub(super) const OCSP_CERTSTATUS_REVOKED: c_int = 1;

const ERROR_LIB_SSL: c_ulong = 20;
const ERROR_SYSTEM_FLAG: c_ulong = 0x8000_0000;
const ERROR_LIB_OFFSET: u32 = 23;
const ERROR_LIB_MASK: c_ulong = 0xFF;
const ERROR_REASON_MASK: c_ulong = 0x007F_FFFF;

const SSL_REASON_CERTIFICATE_VERIFY_FAILED: c_ulong = 134;
const SSL_REASON_HTTP_REQUEST: c_ulong = 156;
const SSL_REASON_PACKET_LENGTH_TOO_LONG: c_ulong = 198;
const SSL_REASON_RECORD_LENGTH_MISMATCH: c_ulong = 213;
const SSL_REASON_UNKNOWN_PROTOCOL: c_ulong = 252;
const SSL_REASON_WRONG_VERSION_NUMBER: c_ulong = 267;
const SSL_REASON_UNEXPECTED_EOF: c_ulong = 294;
const SSL_REASON_CA_KEY_TOO_SMALL: c_ulong = 397;
const SSL_REASON_CA_MD_TOO_WEAK: c_ulong = 398;
const SSL_REASON_EE_KEY_TOO_SMALL: c_ulong = 399;
const SSL_REASON_BAD_RECORD_TYPE: c_ulong = 443;

pub(super) type VerifyCallback = extern "C" fn(c_int, *mut c_void) -> c_int;
pub(super) type CertVerifyCallback = extern "C" fn(*mut c_void, *mut c_void) -> c_int;
pub(super) type AlpnSelectCallback =
    extern "C" fn(*mut c_void, *mut *const c_uchar, *mut c_uchar, *const c_uchar, c_uint, *mut c_void) -> c_int;
pub(super) type StackFreeFunc = unsafe extern "C" fn(*mut c_void);

pub(super) struct OpenSslApi {
    pub(super) tls_client_method: unsafe extern "C" fn() -> *const c_void,
    pub(super) tls_server_method: unsafe extern "C" fn() -> *const c_void,
    pub(super) ssl_ctx_new: unsafe extern "C" fn(*const c_void) -> *mut c_void,
    pub(super) ssl_ctx_free: unsafe extern "C" fn(*mut c_void),
    pub(super) ssl_new: unsafe extern "C" fn(*mut c_void) -> *mut c_void,
    pub(super) ssl_free: unsafe extern "C" fn(*mut c_void),
    pub(super) ssl_set_bio: unsafe extern "C" fn(*mut c_void, *mut c_void, *mut c_void),
    pub(super) ssl_set_connect_state: unsafe extern "C" fn(*mut c_void),
    pub(super) ssl_set_accept_state: unsafe extern "C" fn(*mut c_void),
    pub(super) ssl_do_handshake: unsafe extern "C" fn(*mut c_void) -> c_int,
    pub(super) ssl_read: unsafe extern "C" fn(*mut c_void, *mut c_void, c_int) -> c_int,
    pub(super) ssl_write: unsafe extern "C" fn(*mut c_void, *const c_void, c_int) -> c_int,
    pub(super) ssl_shutdown: unsafe extern "C" fn(*mut c_void) -> c_int,
    pub(super) ssl_get_error: unsafe extern "C" fn(*const c_void, c_int) -> c_int,
    pub(super) ssl_ctx_set_verify: unsafe extern "C" fn(*mut c_void, c_int, Option<VerifyCallback>),
    pub(super) ssl_ctx_set_cert_verify_callback: unsafe extern "C" fn(*mut c_void, CertVerifyCallback, *mut c_void),
    pub(super) ssl_ctx_set_security_level: unsafe extern "C" fn(*mut c_void, c_int),
    pub(super) ssl_get_ex_data_x509_store_ctx_idx: unsafe extern "C" fn() -> c_int,
    pub(super) ssl_ctx_set_default_verify_paths: unsafe extern "C" fn(*mut c_void) -> c_int,
    pub(super) ssl_ctx_load_verify_locations: unsafe extern "C" fn(*mut c_void, *const c_char, *const c_char) -> c_int,
    pub(super) ssl_ctx_set_cert_store: unsafe extern "C" fn(*mut c_void, *mut c_void),
    pub(super) ssl_ctx_ctrl: unsafe extern "C" fn(*mut c_void, c_int, c_long, *mut c_void) -> c_long,
    pub(super) ssl_ctrl: unsafe extern "C" fn(*mut c_void, c_int, c_long, *mut c_void) -> c_long,
    pub(super) ssl_set1_host: unsafe extern "C" fn(*mut c_void, *const c_char) -> c_int,
    pub(super) ssl_get0_param: unsafe extern "C" fn(*mut c_void) -> *mut c_void,
    pub(super) ssl_get_verify_result: unsafe extern "C" fn(*const c_void) -> c_long,
    pub(super) ssl_set_alpn_protos: unsafe extern "C" fn(*mut c_void, *const c_uchar, c_uint) -> c_int,
    pub(super) ssl_ctx_set_alpn_select_cb: unsafe extern "C" fn(*mut c_void, AlpnSelectCallback, *mut c_void),
    pub(super) ssl_select_next_proto:
        unsafe extern "C" fn(*mut *mut c_uchar, *mut c_uchar, *const c_uchar, c_uint, *const c_uchar, c_uint) -> c_int,
    pub(super) ssl_get0_alpn_selected: unsafe extern "C" fn(*const c_void, *mut *const c_uchar, *mut c_uint),
    pub(super) ssl_version: unsafe extern "C" fn(*const c_void) -> c_int,
    pub(super) ssl_get_current_cipher: unsafe extern "C" fn(*const c_void) -> *const c_void,
    pub(super) ssl_cipher_get_protocol_id: unsafe extern "C" fn(*const c_void) -> u16,
    pub(super) ssl_get_peer_cert_chain: unsafe extern "C" fn(*const c_void) -> *const c_void,
    pub(super) ssl_get1_peer_certificate: unsafe extern "C" fn(*const c_void) -> *mut c_void,
    pub(super) ssl_ctx_use_certificate: unsafe extern "C" fn(*mut c_void, *mut c_void) -> c_int,
    pub(super) ssl_ctx_use_private_key: unsafe extern "C" fn(*mut c_void, *mut c_void) -> c_int,
    pub(super) ssl_ctx_check_private_key: unsafe extern "C" fn(*const c_void) -> c_int,
    pub(super) ssl_ctx_set_cipher_list: unsafe extern "C" fn(*mut c_void, *const c_char) -> c_int,
    pub(super) ssl_ctx_set_ciphersuites: unsafe extern "C" fn(*mut c_void, *const c_char) -> c_int,
    pub(super) ssl_pending: unsafe extern "C" fn(*const c_void) -> c_int,
    pub(super) ssl_session_reused: unsafe extern "C" fn(*const c_void) -> c_int,
    pub(super) ssl_get_servername: unsafe extern "C" fn(*const c_void, c_int) -> *const c_char,
    pub(super) bio_s_mem: unsafe extern "C" fn() -> *const c_void,
    pub(super) bio_new: unsafe extern "C" fn(*const c_void) -> *mut c_void,
    pub(super) bio_free: unsafe extern "C" fn(*mut c_void) -> c_int,
    pub(super) bio_write: unsafe extern "C" fn(*mut c_void, *const c_void, c_int) -> c_int,
    pub(super) bio_read: unsafe extern "C" fn(*mut c_void, *mut c_void, c_int) -> c_int,
    pub(super) bio_ctrl: unsafe extern "C" fn(*mut c_void, c_int, c_long, *mut c_void) -> c_long,
    pub(super) d2i_x509: unsafe extern "C" fn(*mut *mut c_void, *mut *const c_uchar, c_long) -> *mut c_void,
    pub(super) i2d_x509: unsafe extern "C" fn(*mut c_void, *mut *mut c_uchar) -> c_int,
    pub(super) x509_free: unsafe extern "C" fn(*mut c_void),
    pub(super) d2i_auto_private_key: unsafe extern "C" fn(*mut *mut c_void, *mut *const c_uchar, c_long) -> *mut c_void,
    pub(super) i2d_private_key: unsafe extern "C" fn(*const c_void, *mut *mut c_uchar) -> c_int,
    pub(super) evp_pkey_q_keygen: unsafe extern "C" fn(*mut c_void, *const c_char, *const c_char, ...) -> *mut c_void,
    pub(super) evp_pkey_get_security_bits: unsafe extern "C" fn(*const c_void) -> c_int,
    pub(super) evp_pkey_free: unsafe extern "C" fn(*mut c_void),
    pub(super) x509_get0_pubkey: unsafe extern "C" fn(*const c_void) -> *mut c_void,
    pub(super) x509_store_new: unsafe extern "C" fn() -> *mut c_void,
    pub(super) x509_store_free: unsafe extern "C" fn(*mut c_void),
    pub(super) x509_store_add_cert: unsafe extern "C" fn(*mut c_void, *mut c_void) -> c_int,
    pub(super) x509_store_set_default_paths: unsafe extern "C" fn(*mut c_void) -> c_int,
    pub(super) x509_store_load_locations: unsafe extern "C" fn(*mut c_void, *const c_char, *const c_char) -> c_int,
    pub(super) x509_store_ctx_new: unsafe extern "C" fn() -> *mut c_void,
    pub(super) x509_store_ctx_free: unsafe extern "C" fn(*mut c_void),
    pub(super) x509_store_ctx_init: unsafe extern "C" fn(*mut c_void, *mut c_void, *const c_void, *mut c_void) -> c_int,
    pub(super) x509_verify_cert: unsafe extern "C" fn(*mut c_void) -> c_int,
    pub(super) x509_store_ctx_get_error: unsafe extern "C" fn(*const c_void) -> c_int,
    pub(super) x509_store_ctx_set_error: unsafe extern "C" fn(*mut c_void, c_int),
    pub(super) x509_store_ctx_get0_param: unsafe extern "C" fn(*const c_void) -> *mut c_void,
    pub(super) x509_store_ctx_get1_chain: unsafe extern "C" fn(*const c_void) -> *mut c_void,
    pub(super) x509_store_ctx_get0_cert: unsafe extern "C" fn(*const c_void) -> *mut c_void,
    pub(super) x509_store_ctx_get0_untrusted: unsafe extern "C" fn(*const c_void) -> *mut c_void,
    pub(super) x509_store_ctx_get_ex_data: unsafe extern "C" fn(*const c_void, c_int) -> *mut c_void,
    pub(super) x509_verify_param_set1: unsafe extern "C" fn(*mut c_void, *const c_void) -> c_int,
    pub(super) x509_verify_param_set_time: unsafe extern "C" fn(*mut c_void, libc::time_t),
    pub(super) x509_verify_param_set_purpose: unsafe extern "C" fn(*mut c_void, c_int) -> c_int,
    pub(super) x509_verify_param_set_auth_level: unsafe extern "C" fn(*mut c_void, c_int),
    pub(super) x509_verify_param_set1_host: unsafe extern "C" fn(*mut c_void, *const c_char, usize) -> c_int,
    pub(super) x509_verify_param_set1_ip_asc: unsafe extern "C" fn(*mut c_void, *const c_char) -> c_int,
    pub(super) openssl_sk_new_null: unsafe extern "C" fn() -> *mut c_void,
    pub(super) openssl_sk_push: unsafe extern "C" fn(*mut c_void, *const c_void) -> c_int,
    pub(super) openssl_sk_num: unsafe extern "C" fn(*const c_void) -> c_int,
    pub(super) openssl_sk_value: unsafe extern "C" fn(*const c_void, c_int) -> *mut c_void,
    pub(super) openssl_sk_pop_free: unsafe extern "C" fn(*mut c_void, StackFreeFunc),
    pub(super) d2i_ocsp_response: unsafe extern "C" fn(*mut *mut c_void, *mut *const c_uchar, c_long) -> *mut c_void,
    pub(super) ocsp_response_free: unsafe extern "C" fn(*mut c_void),
    pub(super) ocsp_response_status: unsafe extern "C" fn(*mut c_void) -> c_int,
    pub(super) ocsp_response_get1_basic: unsafe extern "C" fn(*mut c_void) -> *mut c_void,
    pub(super) ocsp_basicresp_free: unsafe extern "C" fn(*mut c_void),
    pub(super) ocsp_basic_verify: unsafe extern "C" fn(*mut c_void, *const c_void, *mut c_void, c_ulong) -> c_int,
    pub(super) ocsp_cert_to_id: unsafe extern "C" fn(*const c_void, *const c_void, *const c_void) -> *mut c_void,
    pub(super) ocsp_certid_free: unsafe extern "C" fn(*mut c_void),
    pub(super) ocsp_resp_find_status: unsafe extern "C" fn(
        *mut c_void,
        *mut c_void,
        *mut c_int,
        *mut c_int,
        *mut *mut c_void,
        *mut *mut c_void,
        *mut *mut c_void,
    ) -> c_int,
    pub(super) ocsp_check_validity: unsafe extern "C" fn(*mut c_void, *mut c_void, c_long, c_long) -> c_int,
    pub(super) err_clear_error: unsafe extern "C" fn(),
    pub(super) err_peek_last_error: unsafe extern "C" fn() -> c_ulong,
}

// SAFETY: OpenSSL 3 API function pointers are immutable process-global addresses.
unsafe impl Send for OpenSslApi {}
unsafe impl Sync for OpenSslApi {}

/// Returns the lazily loaded OpenSSL 3 symbol table, or `None` if `libssl.so.3` is absent.
pub(super) fn load_openssl() -> Option<&'static OpenSslApi> {
    static API: OnceLock<Option<OpenSslApi>> = OnceLock::new();
    API.get_or_init(resolve_openssl_api).as_ref()
}

/// Maps an OpenSSL X.509 `X509_V_ERR_*` code to a structured `ChannelError`.
pub(super) fn map_verify_error(code: c_long) -> ChannelError {
    match code {
        X509_VERIFY_ERROR_EXPIRED => ChannelError::CertificateExpired,
        X509_VERIFY_ERROR_NOT_YET_VALID => ChannelError::CertificateNotYetValid,
        X509_VERIFY_ERROR_HOSTNAME_MISMATCH | X509_VERIFY_ERROR_IP_MISMATCH => ChannelError::HostNameMismatch,
        X509_VERIFY_ERROR_SELF_SIGNED_LEAF => ChannelError::SelfSigned,
        X509_VERIFY_ERROR_SELF_SIGNED_CHAIN
        | X509_VERIFY_ERROR_ISSUER_CERT
        | X509_VERIFY_ERROR_LOCAL_ISSUER
        | X509_VERIFY_ERROR_LEAF_SIGNATURE => ChannelError::UntrustedRoot,
        X509_VERIFY_ERROR_EE_KEY_TOO_SMALL | X509_VERIFY_ERROR_CA_KEY_TOO_SMALL | X509_VERIFY_ERROR_CA_MD_TOO_WEAK => {
            ChannelError::WeakKey
        }
        X509_VERIFY_ERROR_INVALID_PURPOSE => ChannelError::InvalidPurpose,
        X509_VERIFY_ERROR_REVOKED => ChannelError::PeerCertificateRevoked,
        X509_VERIFY_ERROR_APPLICATION => ChannelError::BadCertificate,
        X509_VERIFY_ERROR_UNTRUSTED | X509_VERIFY_ERROR_REJECTED => ChannelError::CertificateChainInvalid,
        _ => ChannelError::CertificateChainInvalid,
    }
}

/// Maps an OpenSSL packed error queue code (`ERR_peek_last_error`) to a `ChannelError`, if recognized.
pub(super) fn map_ssl_queue_error(packed: c_ulong) -> Option<ChannelError> {
    if packed == 0 || (packed & ERROR_SYSTEM_FLAG) != 0 {
        return None;
    }
    let library = (packed >> ERROR_LIB_OFFSET) & ERROR_LIB_MASK;
    if library != ERROR_LIB_SSL {
        return None;
    }
    let reason = packed & ERROR_REASON_MASK;
    match reason {
        SSL_REASON_WRONG_VERSION_NUMBER
        | SSL_REASON_HTTP_REQUEST
        | SSL_REASON_BAD_RECORD_TYPE
        | SSL_REASON_PACKET_LENGTH_TOO_LONG
        | SSL_REASON_RECORD_LENGTH_MISMATCH
        | SSL_REASON_UNKNOWN_PROTOCOL => Some(ChannelError::RecordOverflow),
        SSL_REASON_UNEXPECTED_EOF => Some(ChannelError::ClosedAbort),
        SSL_REASON_EE_KEY_TOO_SMALL | SSL_REASON_CA_KEY_TOO_SMALL | SSL_REASON_CA_MD_TOO_WEAK => {
            Some(ChannelError::WeakKey)
        }
        SSL_REASON_CERTIFICATE_VERIFY_FAILED => Some(ChannelError::CertificateChainInvalid),
        _ => None,
    }
}

/// Generates an RSA private key via OpenSSL 3 and returns its DER encoding.
pub(super) fn generate_rsa_private_key_der(bits: usize) -> Option<Vec<u8>> {
    let api = load_openssl()?;
    let key = unsafe { (api.evp_pkey_q_keygen)(std::ptr::null_mut(), std::ptr::null(), c"RSA".as_ptr(), bits) };
    if key.is_null() {
        return None;
    }
    let length = unsafe { (api.i2d_private_key)(key, std::ptr::null_mut()) };
    if length <= 0 {
        unsafe { (api.evp_pkey_free)(key) };
        return None;
    }
    let mut bytes = vec![0u8; length as usize];
    let mut output_pointer = bytes.as_mut_ptr();
    let written = unsafe { (api.i2d_private_key)(key, &mut output_pointer) };
    unsafe { (api.evp_pkey_free)(key) };
    if written <= 0 {
        return None;
    }
    bytes.truncate(written as usize);
    Some(bytes)
}

fn resolve_openssl_api() -> Option<OpenSslApi> {
    let ssl_handle = unsafe { libc::dlopen(c"libssl.so.3".as_ptr(), libc::RTLD_NOW | libc::RTLD_LOCAL) };
    if ssl_handle.is_null() {
        return None;
    }
    let crypto_handle = unsafe { libc::dlopen(c"libcrypto.so.3".as_ptr(), libc::RTLD_NOW | libc::RTLD_LOCAL) };
    let crypto_lookup = if crypto_handle.is_null() {
        ssl_handle
    } else {
        crypto_handle
    };

    unsafe {
        Some(OpenSslApi {
            tls_client_method: load_symbol(ssl_handle, c"TLS_client_method")?,
            tls_server_method: load_symbol(ssl_handle, c"TLS_server_method")?,
            ssl_ctx_new: load_symbol(ssl_handle, c"SSL_CTX_new")?,
            ssl_ctx_free: load_symbol(ssl_handle, c"SSL_CTX_free")?,
            ssl_new: load_symbol(ssl_handle, c"SSL_new")?,
            ssl_free: load_symbol(ssl_handle, c"SSL_free")?,
            ssl_set_bio: load_symbol(ssl_handle, c"SSL_set_bio")?,
            ssl_set_connect_state: load_symbol(ssl_handle, c"SSL_set_connect_state")?,
            ssl_set_accept_state: load_symbol(ssl_handle, c"SSL_set_accept_state")?,
            ssl_do_handshake: load_symbol(ssl_handle, c"SSL_do_handshake")?,
            ssl_read: load_symbol(ssl_handle, c"SSL_read")?,
            ssl_write: load_symbol(ssl_handle, c"SSL_write")?,
            ssl_shutdown: load_symbol(ssl_handle, c"SSL_shutdown")?,
            ssl_get_error: load_symbol(ssl_handle, c"SSL_get_error")?,
            ssl_ctx_set_verify: load_symbol(ssl_handle, c"SSL_CTX_set_verify")?,
            ssl_ctx_set_cert_verify_callback: load_symbol(ssl_handle, c"SSL_CTX_set_cert_verify_callback")?,
            ssl_ctx_set_security_level: load_symbol(ssl_handle, c"SSL_CTX_set_security_level")?,
            ssl_get_ex_data_x509_store_ctx_idx: load_symbol(ssl_handle, c"SSL_get_ex_data_X509_STORE_CTX_idx")?,
            ssl_ctx_set_default_verify_paths: load_symbol(ssl_handle, c"SSL_CTX_set_default_verify_paths")?,
            ssl_ctx_load_verify_locations: load_symbol(ssl_handle, c"SSL_CTX_load_verify_locations")?,
            ssl_ctx_set_cert_store: load_symbol(ssl_handle, c"SSL_CTX_set_cert_store")?,
            ssl_ctx_ctrl: load_symbol(ssl_handle, c"SSL_CTX_ctrl")?,
            ssl_ctrl: load_symbol(ssl_handle, c"SSL_ctrl")?,
            ssl_set1_host: load_symbol(ssl_handle, c"SSL_set1_host")?,
            ssl_get0_param: load_symbol(ssl_handle, c"SSL_get0_param")?,
            ssl_get_verify_result: load_symbol(ssl_handle, c"SSL_get_verify_result")?,
            ssl_set_alpn_protos: load_symbol(ssl_handle, c"SSL_set_alpn_protos")?,
            ssl_ctx_set_alpn_select_cb: load_symbol(ssl_handle, c"SSL_CTX_set_alpn_select_cb")?,
            ssl_select_next_proto: load_symbol(ssl_handle, c"SSL_select_next_proto")?,
            ssl_get0_alpn_selected: load_symbol(ssl_handle, c"SSL_get0_alpn_selected")?,
            ssl_version: load_symbol(ssl_handle, c"SSL_version")?,
            ssl_get_current_cipher: load_symbol(ssl_handle, c"SSL_get_current_cipher")?,
            ssl_cipher_get_protocol_id: load_symbol(ssl_handle, c"SSL_CIPHER_get_protocol_id")?,
            ssl_get_peer_cert_chain: load_symbol(ssl_handle, c"SSL_get_peer_cert_chain")?,
            ssl_get1_peer_certificate: load_symbol(ssl_handle, c"SSL_get1_peer_certificate")?,
            ssl_ctx_use_certificate: load_symbol(ssl_handle, c"SSL_CTX_use_certificate")?,
            ssl_ctx_use_private_key: load_symbol(ssl_handle, c"SSL_CTX_use_PrivateKey")?,
            ssl_ctx_check_private_key: load_symbol(ssl_handle, c"SSL_CTX_check_private_key")?,
            ssl_ctx_set_cipher_list: load_symbol(ssl_handle, c"SSL_CTX_set_cipher_list")?,
            ssl_ctx_set_ciphersuites: load_symbol(ssl_handle, c"SSL_CTX_set_ciphersuites")?,
            ssl_pending: load_symbol(ssl_handle, c"SSL_pending")?,
            ssl_session_reused: load_symbol(ssl_handle, c"SSL_session_reused")?,
            ssl_get_servername: load_symbol(ssl_handle, c"SSL_get_servername")?,
            bio_s_mem: load_symbol(crypto_lookup, c"BIO_s_mem")?,
            bio_new: load_symbol(crypto_lookup, c"BIO_new")?,
            bio_free: load_symbol(crypto_lookup, c"BIO_free")?,
            bio_write: load_symbol(crypto_lookup, c"BIO_write")?,
            bio_read: load_symbol(crypto_lookup, c"BIO_read")?,
            bio_ctrl: load_symbol(crypto_lookup, c"BIO_ctrl")?,
            d2i_x509: load_symbol(crypto_lookup, c"d2i_X509")?,
            i2d_x509: load_symbol(crypto_lookup, c"i2d_X509")?,
            x509_free: load_symbol(crypto_lookup, c"X509_free")?,
            d2i_auto_private_key: load_symbol(crypto_lookup, c"d2i_AutoPrivateKey")?,
            i2d_private_key: load_symbol(crypto_lookup, c"i2d_PrivateKey")?,
            evp_pkey_q_keygen: load_symbol(crypto_lookup, c"EVP_PKEY_Q_keygen")?,
            evp_pkey_get_security_bits: load_symbol(crypto_lookup, c"EVP_PKEY_get_security_bits")?,
            evp_pkey_free: load_symbol(crypto_lookup, c"EVP_PKEY_free")?,
            x509_get0_pubkey: load_symbol(crypto_lookup, c"X509_get0_pubkey")?,
            x509_store_new: load_symbol(crypto_lookup, c"X509_STORE_new")?,
            x509_store_free: load_symbol(crypto_lookup, c"X509_STORE_free")?,
            x509_store_add_cert: load_symbol(crypto_lookup, c"X509_STORE_add_cert")?,
            x509_store_set_default_paths: load_symbol(crypto_lookup, c"X509_STORE_set_default_paths")?,
            x509_store_load_locations: load_symbol(crypto_lookup, c"X509_STORE_load_locations")?,
            x509_store_ctx_new: load_symbol(crypto_lookup, c"X509_STORE_CTX_new")?,
            x509_store_ctx_free: load_symbol(crypto_lookup, c"X509_STORE_CTX_free")?,
            x509_store_ctx_init: load_symbol(crypto_lookup, c"X509_STORE_CTX_init")?,
            x509_verify_cert: load_symbol(crypto_lookup, c"X509_verify_cert")?,
            x509_store_ctx_get_error: load_symbol(crypto_lookup, c"X509_STORE_CTX_get_error")?,
            x509_store_ctx_set_error: load_symbol(crypto_lookup, c"X509_STORE_CTX_set_error")?,
            x509_store_ctx_get0_param: load_symbol(crypto_lookup, c"X509_STORE_CTX_get0_param")?,
            x509_store_ctx_get1_chain: load_symbol(crypto_lookup, c"X509_STORE_CTX_get1_chain")?,
            x509_store_ctx_get0_cert: load_symbol(crypto_lookup, c"X509_STORE_CTX_get0_cert")?,
            x509_store_ctx_get0_untrusted: load_symbol(crypto_lookup, c"X509_STORE_CTX_get0_untrusted")?,
            x509_store_ctx_get_ex_data: load_symbol(crypto_lookup, c"X509_STORE_CTX_get_ex_data")?,
            x509_verify_param_set1: load_symbol(crypto_lookup, c"X509_VERIFY_PARAM_set1")?,
            x509_verify_param_set_time: load_symbol(crypto_lookup, c"X509_VERIFY_PARAM_set_time")?,
            x509_verify_param_set_purpose: load_symbol(crypto_lookup, c"X509_VERIFY_PARAM_set_purpose")?,
            x509_verify_param_set_auth_level: load_symbol(crypto_lookup, c"X509_VERIFY_PARAM_set_auth_level")?,
            x509_verify_param_set1_host: load_symbol(crypto_lookup, c"X509_VERIFY_PARAM_set1_host")?,
            x509_verify_param_set1_ip_asc: load_symbol(crypto_lookup, c"X509_VERIFY_PARAM_set1_ip_asc")?,
            openssl_sk_new_null: load_symbol(crypto_lookup, c"OPENSSL_sk_new_null")?,
            openssl_sk_push: load_symbol(crypto_lookup, c"OPENSSL_sk_push")?,
            openssl_sk_num: load_symbol(crypto_lookup, c"OPENSSL_sk_num")?,
            openssl_sk_value: load_symbol(crypto_lookup, c"OPENSSL_sk_value")?,
            openssl_sk_pop_free: load_symbol(crypto_lookup, c"OPENSSL_sk_pop_free")?,
            d2i_ocsp_response: load_symbol(crypto_lookup, c"d2i_OCSP_RESPONSE")?,
            ocsp_response_free: load_symbol(crypto_lookup, c"OCSP_RESPONSE_free")?,
            ocsp_response_status: load_symbol(crypto_lookup, c"OCSP_response_status")?,
            ocsp_response_get1_basic: load_symbol(crypto_lookup, c"OCSP_response_get1_basic")?,
            ocsp_basicresp_free: load_symbol(crypto_lookup, c"OCSP_BASICRESP_free")?,
            ocsp_basic_verify: load_symbol(crypto_lookup, c"OCSP_basic_verify")?,
            ocsp_cert_to_id: load_symbol(crypto_lookup, c"OCSP_cert_to_id")?,
            ocsp_certid_free: load_symbol(crypto_lookup, c"OCSP_CERTID_free")?,
            ocsp_resp_find_status: load_symbol(crypto_lookup, c"OCSP_resp_find_status")?,
            ocsp_check_validity: load_symbol(crypto_lookup, c"OCSP_check_validity")?,
            err_clear_error: load_symbol(crypto_lookup, c"ERR_clear_error")?,
            err_peek_last_error: load_symbol(crypto_lookup, c"ERR_peek_last_error")?,
        })
    }
}

unsafe fn load_symbol<Symbol: Copy>(handle: *mut c_void, name: &CStr) -> Option<Symbol> {
    let address = libc::dlsym(handle, name.as_ptr());
    if address.is_null() {
        return None;
    }
    Some(std::mem::transmute_copy(&address))
}
