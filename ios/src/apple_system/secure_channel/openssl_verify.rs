//! OpenSSL 3 `X509_verify_cert` and stapled OCSP verification for `SecTrust` on PC builds.
//!
//! Used by `super::verify_certificate_chain` on Linux PC builds (`cfg(not(target_os = "android"))`).
//! Evaluates X.509 certificate chains, trust anchors, verify dates, SSL purposes, hostnames/IPs,
//! RSA/EC key strength (auth level 2), and stapled OCSP responses through OpenSSL 3 rather than
//! hand-rolled chain logic.
//!
//! Uses `super::openssl_api` and `super::{TrustPolicyRequest, TrustVerifyOutcome,
//! TrustVerifyRequest, VERIFY_FAILURE_*}`.
//!
//! Main parts, in order: revocation flag constants and CA paths, `verify_certificate_chain`,
//! OpenSSL store/chain helpers, and stapled OCSP verification.

use std::ffi::{c_int, c_long, c_void, CStr, CString};
use std::net::IpAddr;

use super::openssl_api::{
    load_openssl, OpenSslApi, OCSP_CERTSTATUS_GOOD, OCSP_CERTSTATUS_REVOKED, OCSP_RESPONSE_STATUS_SUCCESSFUL,
    X509_PURPOSE_SSL_CLIENT, X509_PURPOSE_SSL_SERVER, X509_VERIFY_ERROR_CA_KEY_TOO_SMALL,
    X509_VERIFY_ERROR_CA_MD_TOO_WEAK, X509_VERIFY_ERROR_EE_KEY_TOO_SMALL, X509_VERIFY_ERROR_EXPIRED,
    X509_VERIFY_ERROR_HOSTNAME_MISMATCH, X509_VERIFY_ERROR_INVALID_PURPOSE, X509_VERIFY_ERROR_IP_MISMATCH,
    X509_VERIFY_ERROR_ISSUER_CERT, X509_VERIFY_ERROR_LEAF_SIGNATURE, X509_VERIFY_ERROR_LOCAL_ISSUER,
    X509_VERIFY_ERROR_NOT_YET_VALID, X509_VERIFY_ERROR_REVOKED, X509_VERIFY_ERROR_SELF_SIGNED_CHAIN,
    X509_VERIFY_ERROR_SELF_SIGNED_LEAF, X509_VERIFY_ERROR_UNHANDLED_CRITICAL,
};
use super::{
    TrustPolicyRequest, TrustVerifyOutcome, TrustVerifyRequest, VERIFY_FAILURE_EXPIRED, VERIFY_FAILURE_EXTENDED_USAGE,
    VERIFY_FAILURE_HOSTNAME_MISMATCH, VERIFY_FAILURE_REVOCATION_INCOMPLETE, VERIFY_FAILURE_REVOKED,
    VERIFY_FAILURE_UNTRUSTED_ROOT, VERIFY_FAILURE_WEAK_KEY,
};

const REVOCATION_CRL_METHOD: usize = 1 << 1;
const REVOCATION_OCSP_METHOD: usize = 1 << 0;
const REVOCATION_REQUIRE_POSITIVE_RESPONSE: usize = 1 << 3;
const OCSP_CLOCK_SKEW_SECONDS: c_long = 300;
const AUTH_LEVEL_STANDARD: c_int = 2;

const SYSTEM_CA_BUNDLES: &[&CStr] = &[
    c"/etc/ssl/certs/ca-certificates.crt",
    c"/etc/ssl/cert.pem",
    c"/etc/pki/tls/certs/ca-bundle.crt",
];
const SYSTEM_CA_DIRECTORY: &CStr = c"/etc/ssl/certs";

/// Evaluates `request` with OpenSSL 3 `X509_verify_cert` (auth level 2) and optional OCSP checks.
pub(super) fn verify_certificate_chain(request: &TrustVerifyRequest<'_>) -> TrustVerifyOutcome {
    let Some(api) = load_openssl() else {
        return TrustVerifyOutcome {
            failure_flags: VERIFY_FAILURE_UNTRUSTED_ROOT,
            fatal: true,
            verified_chain_der: Vec::new(),
        };
    };
    let Some((leaf_der, intermediate_ders)) = request.certificates_der.split_first() else {
        return TrustVerifyOutcome {
            failure_flags: VERIFY_FAILURE_UNTRUSTED_ROOT,
            fatal: true,
            verified_chain_der: Vec::new(),
        };
    };

    let Some(leaf) = decode_x509_der(api, leaf_der) else {
        return TrustVerifyOutcome {
            failure_flags: VERIFY_FAILURE_UNTRUSTED_ROOT,
            fatal: true,
            verified_chain_der: Vec::new(),
        };
    };
    let Some(store) = build_x509_store(api, request.custom_anchors_der, request.anchor_certificates_only) else {
        unsafe { (api.x509_free)(leaf) };
        return TrustVerifyOutcome {
            failure_flags: VERIFY_FAILURE_UNTRUSTED_ROOT,
            fatal: true,
            verified_chain_der: Vec::new(),
        };
    };
    let untrusted = build_x509_stack(api, intermediate_ders);

    let mut outcome = TrustVerifyOutcome::default();
    let mut ran_chain_policy = false;
    let mut verified_stack: *mut c_void = std::ptr::null_mut();

    for policy in request.policies {
        match policy {
            TrustPolicyRequest::BasicX509 => {
                ran_chain_policy = true;
                let stack = run_single_verify(
                    api,
                    store,
                    leaf,
                    untrusted,
                    request.verify_date_unix,
                    None,
                    &mut outcome,
                );
                replace_verified_stack(api, &mut verified_stack, stack);
            }
            TrustPolicyRequest::Ssl { server, hostname } => {
                ran_chain_policy = true;
                let stack = run_single_verify(
                    api,
                    store,
                    leaf,
                    untrusted,
                    request.verify_date_unix,
                    Some((*server, hostname.as_deref())),
                    &mut outcome,
                );
                replace_verified_stack(api, &mut verified_stack, stack);
            }
            TrustPolicyRequest::Revocation { .. } => {}
        }
    }

    if !ran_chain_policy {
        let stack = run_single_verify(
            api,
            store,
            leaf,
            untrusted,
            request.verify_date_unix,
            None,
            &mut outcome,
        );
        replace_verified_stack(api, &mut verified_stack, stack);
    }

    if !verified_stack.is_null() {
        outcome.verified_chain_der = extract_stack_der(api, verified_stack);
    }

    evaluate_revocation(api, store, leaf, verified_stack, request, &mut outcome);

    if !verified_stack.is_null() {
        unsafe { (api.openssl_sk_pop_free)(verified_stack, api.x509_free) };
    }
    if !untrusted.is_null() {
        unsafe { (api.openssl_sk_pop_free)(untrusted, api.x509_free) };
    }
    unsafe {
        (api.x509_store_free)(store);
        (api.x509_free)(leaf);
    }
    outcome
}

fn run_single_verify(
    api: &'static OpenSslApi,
    store: *mut c_void,
    leaf: *mut c_void,
    untrusted: *mut c_void,
    verify_date_unix: Option<i64>,
    ssl_policy: Option<(bool, Option<&str>)>,
    outcome: &mut TrustVerifyOutcome,
) -> *mut c_void {
    unsafe { (api.err_clear_error)() };
    let store_context = unsafe { (api.x509_store_ctx_new)() };
    if store_context.is_null() {
        outcome.fatal = true;
        return std::ptr::null_mut();
    }
    if unsafe { (api.x509_store_ctx_init)(store_context, store, leaf, untrusted) } != 1 {
        unsafe { (api.x509_store_ctx_free)(store_context) };
        outcome.fatal = true;
        return std::ptr::null_mut();
    }
    let param = unsafe { (api.x509_store_ctx_get0_param)(store_context) };
    if param.is_null() {
        unsafe { (api.x509_store_ctx_free)(store_context) };
        outcome.fatal = true;
        return std::ptr::null_mut();
    }
    unsafe { (api.x509_verify_param_set_auth_level)(param, AUTH_LEVEL_STANDARD) };
    if let Some(unix_seconds) = verify_date_unix {
        unsafe { (api.x509_verify_param_set_time)(param, unix_seconds as libc::time_t) };
    }
    if let Some((is_server, hostname)) = ssl_policy {
        let purpose = if is_server {
            X509_PURPOSE_SSL_SERVER
        } else {
            X509_PURPOSE_SSL_CLIENT
        };
        if unsafe { (api.x509_verify_param_set_purpose)(param, purpose) } != 1 {
            unsafe { (api.x509_store_ctx_free)(store_context) };
            outcome.fatal = true;
            return std::ptr::null_mut();
        }
        if let Some(host) = hostname.filter(|name| !name.is_empty()) {
            let set_ok = if host.parse::<IpAddr>().is_ok() {
                CString::new(host)
                    .ok()
                    .is_some_and(|cstr| unsafe { (api.x509_verify_param_set1_ip_asc)(param, cstr.as_ptr()) == 1 })
            } else {
                unsafe { (api.x509_verify_param_set1_host)(param, host.as_ptr().cast(), host.len()) == 1 }
            };
            if !set_ok {
                unsafe { (api.x509_store_ctx_free)(store_context) };
                outcome.failure_flags |= VERIFY_FAILURE_HOSTNAME_MISMATCH;
                return std::ptr::null_mut();
            }
        }
    }

    let verified = unsafe { (api.x509_verify_cert)(store_context) };
    if verified == 1 {
        let chain = unsafe { (api.x509_store_ctx_get1_chain)(store_context) };
        unsafe { (api.x509_store_ctx_free)(store_context) };
        return chain;
    }

    let code = c_long::from(unsafe { (api.x509_store_ctx_get_error)(store_context) });
    unsafe { (api.x509_store_ctx_free)(store_context) };
    classify_verify_error_code(code, outcome);
    std::ptr::null_mut()
}

fn classify_verify_error_code(code: c_long, outcome: &mut TrustVerifyOutcome) {
    match code {
        X509_VERIFY_ERROR_EXPIRED | X509_VERIFY_ERROR_NOT_YET_VALID => {
            outcome.failure_flags |= VERIFY_FAILURE_EXPIRED;
        }
        X509_VERIFY_ERROR_HOSTNAME_MISMATCH | X509_VERIFY_ERROR_IP_MISMATCH => {
            outcome.failure_flags |= VERIFY_FAILURE_HOSTNAME_MISMATCH;
        }
        X509_VERIFY_ERROR_EE_KEY_TOO_SMALL | X509_VERIFY_ERROR_CA_KEY_TOO_SMALL | X509_VERIFY_ERROR_CA_MD_TOO_WEAK => {
            outcome.failure_flags |= VERIFY_FAILURE_WEAK_KEY;
        }
        X509_VERIFY_ERROR_INVALID_PURPOSE => {
            outcome.failure_flags |= VERIFY_FAILURE_EXTENDED_USAGE;
        }
        X509_VERIFY_ERROR_REVOKED => {
            outcome.failure_flags |= VERIFY_FAILURE_REVOKED;
            outcome.fatal = true;
        }
        X509_VERIFY_ERROR_UNHANDLED_CRITICAL => {
            outcome.fatal = true;
        }
        X509_VERIFY_ERROR_SELF_SIGNED_LEAF
        | X509_VERIFY_ERROR_SELF_SIGNED_CHAIN
        | X509_VERIFY_ERROR_LOCAL_ISSUER
        | X509_VERIFY_ERROR_ISSUER_CERT
        | X509_VERIFY_ERROR_LEAF_SIGNATURE => {
            outcome.failure_flags |= VERIFY_FAILURE_UNTRUSTED_ROOT;
        }
        _ => {
            outcome.failure_flags |= VERIFY_FAILURE_UNTRUSTED_ROOT;
        }
    }
}

fn evaluate_revocation(
    api: &'static OpenSslApi,
    store: *mut c_void,
    leaf: *mut c_void,
    verified_stack: *mut c_void,
    request: &TrustVerifyRequest<'_>,
    outcome: &mut TrustVerifyOutcome,
) {
    let mut require_positive = false;
    let mut crl_only = false;
    for policy in request.policies {
        if let TrustPolicyRequest::Revocation { flags } = *policy {
            if (flags & REVOCATION_REQUIRE_POSITIVE_RESPONSE) != 0 {
                require_positive = true;
            }
            if (flags & REVOCATION_CRL_METHOD) != 0 && (flags & REVOCATION_OCSP_METHOD) == 0 {
                crl_only = true;
            }
        }
    }

    let mut positive_ocsp = false;
    if !request.ocsp_responses_der.is_empty() && !verified_stack.is_null() {
        let issuer = find_issuer_in_chain(api, verified_stack);
        if !issuer.is_null() {
            for response_der in request.ocsp_responses_der {
                match check_ocsp_response(api, store, verified_stack, leaf, issuer, response_der) {
                    OcspCheck::Good => positive_ocsp = true,
                    OcspCheck::Revoked => {
                        outcome.failure_flags |= VERIFY_FAILURE_REVOKED;
                        outcome.fatal = true;
                        return;
                    }
                    OcspCheck::Unverified => {}
                }
            }
        }
    }

    if require_positive && (crl_only || !positive_ocsp) {
        outcome.failure_flags |= VERIFY_FAILURE_REVOCATION_INCOMPLETE;
    }
}

enum OcspCheck {
    Good,
    Revoked,
    Unverified,
}

fn check_ocsp_response(
    api: &'static OpenSslApi,
    store: *mut c_void,
    chain: *mut c_void,
    leaf: *mut c_void,
    issuer: *mut c_void,
    response_der: &[u8],
) -> OcspCheck {
    if response_der.is_empty() {
        return OcspCheck::Unverified;
    }
    let mut pointer = response_der.as_ptr();
    let response = unsafe { (api.d2i_ocsp_response)(std::ptr::null_mut(), &mut pointer, response_der.len() as c_long) };
    if response.is_null() {
        return OcspCheck::Unverified;
    }
    if unsafe { (api.ocsp_response_status)(response) } != OCSP_RESPONSE_STATUS_SUCCESSFUL {
        unsafe { (api.ocsp_response_free)(response) };
        return OcspCheck::Unverified;
    }
    let basic = unsafe { (api.ocsp_response_get1_basic)(response) };
    unsafe { (api.ocsp_response_free)(response) };
    if basic.is_null() {
        return OcspCheck::Unverified;
    }
    let verified = unsafe { (api.ocsp_basic_verify)(basic, chain, store, 0) };
    if verified != 1 {
        unsafe { (api.ocsp_basicresp_free)(basic) };
        return OcspCheck::Unverified;
    }
    let cert_id = unsafe { (api.ocsp_cert_to_id)(std::ptr::null(), leaf, issuer) };
    if cert_id.is_null() {
        unsafe { (api.ocsp_basicresp_free)(basic) };
        return OcspCheck::Unverified;
    }
    let mut status: c_int = -1;
    let mut reason: c_int = 0;
    let mut rev_time: *mut c_void = std::ptr::null_mut();
    let mut this_update: *mut c_void = std::ptr::null_mut();
    let mut next_update: *mut c_void = std::ptr::null_mut();
    let found = unsafe {
        (api.ocsp_resp_find_status)(
            basic,
            cert_id,
            &mut status,
            &mut reason,
            &mut rev_time,
            &mut this_update,
            &mut next_update,
        )
    };
    let valid_time =
        found == 1 && unsafe { (api.ocsp_check_validity)(this_update, next_update, OCSP_CLOCK_SKEW_SECONDS, -1) == 1 };
    unsafe {
        (api.ocsp_certid_free)(cert_id);
        (api.ocsp_basicresp_free)(basic);
    }
    if !valid_time {
        return OcspCheck::Unverified;
    }
    match status {
        OCSP_CERTSTATUS_GOOD => OcspCheck::Good,
        OCSP_CERTSTATUS_REVOKED => OcspCheck::Revoked,
        _ => OcspCheck::Unverified,
    }
}

fn find_issuer_in_chain(api: &'static OpenSslApi, chain: *mut c_void) -> *mut c_void {
    let count = unsafe { (api.openssl_sk_num)(chain) };
    if count >= 2 {
        unsafe { (api.openssl_sk_value)(chain, 1) }
    } else if count == 1 {
        unsafe { (api.openssl_sk_value)(chain, 0) }
    } else {
        std::ptr::null_mut()
    }
}

fn replace_verified_stack(api: &'static OpenSslApi, slot: &mut *mut c_void, next: *mut c_void) {
    if next.is_null() {
        return;
    }
    if !slot.is_null() {
        unsafe { (api.openssl_sk_pop_free)(*slot, api.x509_free) };
    }
    *slot = next;
}

fn build_x509_store(
    api: &'static OpenSslApi,
    custom_anchors_der: Option<&[&[u8]]>,
    anchor_certificates_only: bool,
) -> Option<*mut c_void> {
    let store = unsafe { (api.x509_store_new)() };
    if store.is_null() {
        return None;
    }
    let load_system = custom_anchors_der.is_none() || !anchor_certificates_only;
    if load_system {
        load_system_store_roots(api, store);
    }
    if let Some(anchors) = custom_anchors_der {
        for der in anchors {
            if let Some(certificate) = decode_x509_der(api, der) {
                unsafe {
                    let _ = (api.x509_store_add_cert)(store, certificate);
                    (api.x509_free)(certificate);
                }
            }
        }
    }
    Some(store)
}

fn load_system_store_roots(api: &'static OpenSslApi, store: *mut c_void) {
    let _ = unsafe { (api.x509_store_set_default_paths)(store) };
    for bundle in SYSTEM_CA_BUNDLES {
        if let Ok(path) = bundle.to_str() {
            if std::path::Path::new(path).exists() {
                let _ =
                    unsafe { (api.x509_store_load_locations)(store, bundle.as_ptr(), SYSTEM_CA_DIRECTORY.as_ptr()) };
                return;
            }
        }
    }
    let _ = unsafe { (api.x509_store_load_locations)(store, std::ptr::null(), SYSTEM_CA_DIRECTORY.as_ptr()) };
}

fn build_x509_stack(api: &'static OpenSslApi, certificates_der: &[&[u8]]) -> *mut c_void {
    let stack = unsafe { (api.openssl_sk_new_null)() };
    if stack.is_null() {
        return std::ptr::null_mut();
    }
    for der in certificates_der {
        if let Some(certificate) = decode_x509_der(api, der) {
            if unsafe { (api.openssl_sk_push)(stack, certificate) } == 0 {
                unsafe { (api.x509_free)(certificate) };
            }
        }
    }
    stack
}

fn extract_stack_der(api: &'static OpenSslApi, stack: *mut c_void) -> Vec<Vec<u8>> {
    let count = unsafe { (api.openssl_sk_num)(stack) };
    let mut output = Vec::with_capacity(count.max(0) as usize);
    for index in 0..count {
        let item = unsafe { (api.openssl_sk_value)(stack, index) };
        if item.is_null() {
            continue;
        }
        if let Some(der) = encode_x509_der(api, item) {
            output.push(der);
        }
    }
    output
}

fn decode_x509_der(api: &'static OpenSslApi, der: &[u8]) -> Option<*mut c_void> {
    if der.is_empty() {
        return None;
    }
    let mut pointer = der.as_ptr();
    let certificate = unsafe { (api.d2i_x509)(std::ptr::null_mut(), &mut pointer, der.len() as c_long) };
    (!certificate.is_null()).then_some(certificate)
}

fn encode_x509_der(api: &'static OpenSslApi, certificate: *mut c_void) -> Option<Vec<u8>> {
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
