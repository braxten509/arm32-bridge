//! Apple Security framework implementation: RSA/EC keys, X.509 trust, PKCS#12, and access control.
//!
//! Used by `super::security_key` (which delegates registration and key lookup here) and
//! `super::keychain` (for `SecAccessControlRef` and `SecKeyRef` persistence).
//!
//! Uses `crate::apple::services::extras` for `CFError`/`NSError` construction, `crate::loader::symbols`,
//! and sibling submodules.
//!
//! Keys: `keys`, `key_algorithms`, `key_signing`, `key_encryption`, `key_legacy`, `key_management` and
//! `key_protection`, with `rsa`, `rsa_padding`, `rsa_rejection` and `elliptic_curve`.
//!
//! Certificates: `certificate`, `certificate_calls`, `trust`, `trust_chain` and `trust_extras`. Also
//! `access_control`, `der`, `pkcs12`, `pkcs12_crypto` and the `sec_protocol` and Secure Transport files.
//!
//! Main parts, in order: submodule declarations, shared Security `OSStatus` constants,
//! `register`, and shared `CFError` and `/dev/urandom` helpers.

pub mod access_control;
mod certificate;
mod certificate_calls;
mod der;
mod elliptic_curve;
mod key_algorithms;
mod key_encryption;
pub mod key_legacy;
pub mod key_management;
pub mod key_protection;
mod key_signing;
pub mod keys;
mod pkcs12;
mod pkcs12_crypto;
pub mod protocol_metadata;
pub mod protocol_options;
pub mod protocol_types;
mod rsa;
mod rsa_padding;
mod rsa_rejection;
mod secure_transport;
mod secure_transport_io;
mod secure_transport_settings;
pub mod throwaway_identity;
pub mod trust;
mod trust_chain;
mod trust_extras;

use std::io::Read;

use crate::apple::services::extras;
use crate::apple_objects::runtime::Id;
use crate::loader::symbols::Registry;

/// Standard Security `OSStatus` codes.
pub const SUCCESS: i32 = 0;
pub const PARAM_ERROR: i32 = -50;
pub const SSL_CRYPTO: i32 = -9809;
pub const AUTH_FAILED: i32 = -25293;
pub const BUFFER_TOO_SMALL: i32 = -25301;
pub const DECODE_ERROR: i32 = -26275;
pub const HOST_MISMATCH: i32 = -67602;
pub const INVALID_PURPOSE: i32 = -67609;
pub const WEAK_KEY: i32 = -67735;
pub const VERIFY_FAILED: i32 = -67808;
pub const CERT_EXPIRED: i32 = -67818;
pub const CERT_REVOKED: i32 = -67819;
pub const NOT_TRUSTED: i32 = -67843;

const OS_STATUS_ERROR_DOMAIN: &str = "NSOSStatusErrorDomain";

/// Registers all Security keys, trust, certificate, policy, PKCS#12, identity, access control,
/// `sec_protocol_*`, and Secure Transport (`SSL*`) APIs.
pub fn register(registry: &mut Registry) {
    keys::register(registry);
    key_algorithms::register(registry);
    key_signing::register(registry);
    key_encryption::register(registry);
    key_legacy::register(registry);
    key_management::register(registry);
    trust::register(registry);
    trust_extras::register(registry);
    certificate_calls::register(registry);
    pkcs12::register(registry);
    access_control::register(registry);
    protocol_types::register(registry);
    protocol_options::register(registry);
    protocol_metadata::register(registry);
    secure_transport::register(registry);
}

/// Parses a DER-encoded X.509 certificate for sibling Apple framework layers.
pub fn certificate_from_der(bytes: &[u8]) -> Option<certificate::Certificate> {
    certificate::Certificate::from_der(bytes)
}

/// Writes a retained `CFErrorRef` (`NSOSStatusErrorDomain`) to `error_out` when non-null.
pub(super) fn set_cf_error(error_out: *mut Id, status: i32, description: &str) {
    if !error_out.is_null() {
        let error = extras::error(OS_STATUS_ERROR_DOMAIN, status as isize, description);
        unsafe { *error_out = error };
    }
}

/// Fills `target` with cryptographically secure random bytes from `/dev/urandom`.
pub(super) fn fill_random(target: &mut [u8]) -> bool {
    if target.is_empty() {
        return true;
    }
    std::fs::File::open("/dev/urandom")
        .and_then(|mut file| file.read_exact(target))
        .is_ok()
}
