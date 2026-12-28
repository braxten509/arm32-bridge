//! Ciphers, key pairs and signatures that our own CryptoKit (`ios/swift_libraries/frameworks/crypto_kit`) asks for.
//!
//! Used by `super::register` and `super::wide_streams`. Uses `super::{read_bytes, write_bytes}`,
//! `core_data::security_key` and `loader::symbols`.
//!
//! Main parts, in order: `register`, reading what is handed over, and comparing without telling where two differ.

mod authenticated;
mod curves;
mod lattices;
mod twisted_curves;
pub(super) mod wrapping;

#[cfg(feature = "own_tests")]
mod keys_tests;

use super::read_bytes;
use crate::apple::core_data::security_key::sec_random_copy_bytes;
use crate::loader::symbols::Registry;

const DONE: i32 = 0;
const REFUSED: i32 = 1;

pub(super) fn register(registry: &mut Registry) {
    authenticated::register(registry);
    curves::register(registry);
    lattices::register(registry);
    twisted_curves::register(registry);
    wrapping::register(registry);
}

/// Copies `SIZE` bytes the caller handed over; zeros for a null pointer.
unsafe fn read_array<const SIZE: usize>(data: *const u8) -> [u8; SIZE] {
    let mut out = [0; SIZE];
    if !data.is_null() {
        out.copy_from_slice(read_bytes(data, SIZE));
    }
    out
}

/// Fresh random bytes, or None when the system has none to give.
fn random<const SIZE: usize>() -> Option<[u8; SIZE]> {
    let mut bytes = [0; SIZE];
    (sec_random_copy_bytes(0, SIZE, bytes.as_mut_ptr()) == 0).then_some(bytes)
}

/// Whether two are the same, in a time that does not tell how much of them is.
fn same_bytes(one: &[u8], other: &[u8]) -> bool {
    let differing = one.iter().zip(other).fold(0, |all, (one, other)| all | (one ^ other));
    one.len() == other.len() && std::hint::black_box(differing) == 0
}

const fn status(good: bool) -> i32 {
    if good {
        DONE
    } else {
        REFUSED
    }
}
