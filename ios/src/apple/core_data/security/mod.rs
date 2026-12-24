//! Apple Security framework implementation: RSA/EC keys, X.509 trust, PKCS#12, and access control.
//!
//! Used by `super::security_key` (which delegates registration and key lookup here) and
//! `super::keychain` (for `SecAccessControlRef` and `SecKeyRef` persistence).
//!
//! Uses `crate::apple::services::extras` for `CFError`/`NSError` construction,
//! `crate::loader::symbols`, and sibling submodules (`access_control`, `big_number`,
//! `certificate`, `der`, `elliptic_curve`, `keys`, `pkcs12`, `pkcs12_crypto`, `rsa`,
//! `rsa_padding`, `trust`, `trust_chain`).
//!
//! Main parts, in order: submodule declarations, shared Security `OSStatus` constants,
//! `register`, and shared `CFError` and `/dev/urandom` helpers.

pub mod access_control;
mod big_number;
mod certificate;
mod der;
mod elliptic_curve;
pub mod keys;
mod pkcs12;
mod pkcs12_crypto;
mod rsa;
mod rsa_padding;
pub mod trust;
mod trust_chain;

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
pub const VERIFY_FAILED: i32 = -67808;
pub const CERT_EXPIRED: i32 = -67818;
pub const NOT_TRUSTED: i32 = -67843;

const OS_STATUS_ERROR_DOMAIN: &str = "NSOSStatusErrorDomain";

/// Registers all Security keys, trust, certificate, policy, PKCS#12, identity, and access control APIs.
pub fn register(registry: &mut Registry) {
    keys::register(registry);
    trust::register(registry);
    pkcs12::register(registry);
    access_control::register(registry);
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
