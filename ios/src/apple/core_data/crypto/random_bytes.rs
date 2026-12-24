//! `CCRandomGenerateBytes`: CommonCrypto's way of asking for secure random bytes.
//!
//! Registered by `super::register`. Uses the same source as `SecRandomCopyBytes`
//! (`crate::apple::core_data::security_key`), CommonCrypto's status numbers from `super::cipher`,
//! and `crate::loader::symbols`.
//!
//! Main parts, in order: the failure number, `register`, and the C entry point.

use super::cipher::{PARAM_ERROR, SUCCESS};
use crate::apple::core_data::security_key::sec_random_copy_bytes;
use crate::loader::symbols::Registry;

/// `kCCRNGFailure`: the random source could not be read.
const GENERATOR_FAILURE: i32 = -4307;

pub(super) fn register(registry: &mut Registry) {
    registry.function("CCRandomGenerateBytes", generate as usize);
}

extern "C" fn generate(bytes: *mut u8, count: usize) -> i32 {
    if bytes.is_null() && count != 0 {
        return PARAM_ERROR;
    }
    match sec_random_copy_bytes(0, count, bytes) {
        SUCCESS => SUCCESS,
        _ => GENERATOR_FAILURE,
    }
}
