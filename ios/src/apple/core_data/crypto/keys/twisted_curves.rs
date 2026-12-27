//! Curve25519: shared secrets (X25519) and signatures (Ed25519).
//!
//! Used by `super::register`. Uses the `ed25519-dalek` and `x25519-dalek` crates and `super::{read_array, status}`.
//!
//! Main parts, in order: `register`, public keys, shared secrets, signing and checking a signature.

use ed25519_dalek::{Signature, Signer, SigningKey, Verifier, VerifyingKey};
use x25519_dalek::{x25519, X25519_BASEPOINT_BYTES};

use super::super::{read_bytes, write_bytes};
use super::{read_array, same_bytes, status};
use crate::loader::symbols::Registry;

const AGREEMENT: u32 = 1;

pub(super) fn register(registry: &mut Registry) {
    registry.function("gamebridge_crypto_curve25519_public", public_key as usize);
    registry.function("gamebridge_crypto_x25519_shared", shared as usize);
    registry.function("gamebridge_crypto_ed25519_sign", sign as usize);
    registry.function("gamebridge_crypto_ed25519_verify", verify as usize);
}

unsafe extern "C" fn public_key(kind: u32, secret: *const u8, out: *mut u8) {
    let secret = read_array::<32>(secret);
    let made = if kind == AGREEMENT {
        x25519(secret, X25519_BASEPOINT_BYTES)
    } else {
        SigningKey::from_bytes(&secret).verifying_key().to_bytes()
    };
    write_bytes(out, &made);
}

/// All zeros come from a key that was chosen to give away nothing of ours, so there is no secret then.
unsafe extern "C" fn shared(secret: *const u8, other: *const u8, out: *mut u8) -> i32 {
    let made = x25519(read_array(secret), read_array(other));
    let good = !same_bytes(&made, &[0; 32]);
    if good {
        write_bytes(out, &made);
    }
    status(good)
}

unsafe extern "C" fn sign(secret: *const u8, message: *const u8, count: isize, out: *mut u8) {
    let key = SigningKey::from_bytes(&read_array(secret));
    let message = read_bytes(message, count.max(0) as usize);
    write_bytes(out, &key.sign(message).to_bytes());
}

unsafe extern "C" fn verify(key: *const u8, message: *const u8, count: isize, signature: *const u8) -> i32 {
    let signature = Signature::from_bytes(&read_array(signature));
    let message = read_bytes(message, count.max(0) as usize);
    let good = VerifyingKey::from_bytes(&read_array(key)).is_ok_and(|key| key.verify(message, &signature).is_ok());
    i32::from(good)
}
