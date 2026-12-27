//! NIST's curves P-256, P-384 and P-521: public keys, shared secrets and ECDSA signatures.
//!
//! Used by `super::register`. Uses the `p256`, `p384` and `p521` crates and `super::status`.
//!
//! Main parts, in order: `register`, what is the same for all three curves, and the entry points.

use super::super::{read_bytes, write_bytes};
use super::status;
use crate::loader::symbols::Registry;

pub(super) fn register(registry: &mut Registry) {
    registry.function("gamebridge_crypto_ec_public", public_key as usize);
    registry.function("gamebridge_crypto_ec_check_public", check_public as usize);
    registry.function("gamebridge_crypto_ec_decompress", decompress as usize);
    registry.function("gamebridge_crypto_ec_shared", shared as usize);
    registry.function("gamebridge_crypto_ec_sign", sign as usize);
    registry.function("gamebridge_crypto_ec_verify", verify as usize);
}

/// The work on one curve. A point is its two coordinates one after the other, without the mark in front.
struct Curve {
    /// The bytes of a coordinate and of a secret.
    size: usize,
    public_key: fn(&[u8]) -> Option<Vec<u8>>,
    /// Reads a point with its mark in front, and gives it with both coordinates.
    whole_point: fn(&[u8]) -> Option<Vec<u8>>,
    shared: fn(&[u8], &[u8]) -> Option<Vec<u8>>,
    sign: fn(&[u8], &[u8]) -> Option<Vec<u8>>,
    verify: fn(&[u8], &[u8], &[u8]) -> bool,
}

/// The mark in front of a point with both coordinates, and of one with the first alone.
const BOTH: u8 = 4;
const EVEN: u8 = 2;

fn marked(point: &[u8]) -> Vec<u8> {
    [&[BOTH], point].concat()
}

macro_rules! curve {
    ($name:ident, $size:literal) => {{
        use $name::ecdsa::signature::hazmat::{PrehashSigner, PrehashVerifier};
        use $name::ecdsa::{Signature, SigningKey, VerifyingKey};
        use $name::elliptic_curve::sec1::ToSec1Point;
        use $name::{PublicKey, SecretKey};
        fn plain(key: &PublicKey) -> Vec<u8> {
            key.to_sec1_point(false).as_bytes()[1..].to_vec()
        }
        Curve {
            size: $size,
            public_key: |secret| Some(plain(&SecretKey::from_slice(secret).ok()?.public_key())),
            whole_point: |point| Some(plain(&PublicKey::from_sec1_bytes(point).ok()?)),
            shared: |secret, point| {
                let secret = SecretKey::from_slice(secret).ok()?;
                let other = PublicKey::from_sec1_bytes(&marked(point)).ok()?;
                let made = $name::ecdh::diffie_hellman(secret.to_nonzero_scalar(), other.as_affine());
                Some(made.raw_secret_bytes().to_vec())
            },
            sign: |secret, digest| {
                let key = SigningKey::from_slice(secret).ok()?;
                let made: Signature = key.sign_prehash(digest).ok()?;
                Some(made.to_bytes().to_vec())
            },
            verify: |point, digest, signature| {
                let key = VerifyingKey::from_sec1_bytes(&marked(point)).ok();
                let signature = Signature::from_slice(signature).ok();
                key.zip(signature)
                    .is_some_and(|(key, signature)| key.verify_prehash(digest, &signature).is_ok())
            },
        }
    }};
}

fn curve_named(bits: u32) -> Option<Curve> {
    match bits {
        256 => Some(curve!(p256, 32)),
        384 => Some(curve!(p384, 48)),
        521 => Some(curve!(p521, 66)),
        _ => None,
    }
}

/// A digest shorter than the curve's numbers is filled up in front, as FIPS 186 reads it as a number.
unsafe fn read_digest(curve: &Curve, digest: *const u8, count: isize) -> Vec<u8> {
    let digest = read_bytes(digest, count.max(0) as usize);
    let mut whole = vec![0; curve.size.saturating_sub(digest.len())];
    whole.extend_from_slice(digest);
    whole
}

/// Writes what was made; the answer is 0 only when there is something.
unsafe fn hand_out(made: Option<Vec<u8>>, out: *mut u8) -> i32 {
    status(made.is_some_and(|made| !write_bytes(out, &made).is_null()))
}

// ----- Entry points -----

unsafe extern "C" fn public_key(bits: u32, secret: *const u8, out: *mut u8) -> i32 {
    let made = curve_named(bits).and_then(|curve| (curve.public_key)(read_bytes(secret, curve.size)));
    hand_out(made, out)
}

unsafe extern "C" fn check_public(bits: u32, point: *const u8) -> i32 {
    let found = curve_named(bits).and_then(|curve| (curve.whole_point)(&marked(read_bytes(point, curve.size * 2))));
    status(found.is_some())
}

unsafe extern "C" fn decompress(bits: u32, first: *const u8, is_odd: u32, out: *mut u8) -> i32 {
    let made = curve_named(bits).and_then(|curve| {
        let mark = EVEN + u8::from(is_odd != 0);
        (curve.whole_point)(&[&[mark], read_bytes(first, curve.size)].concat())
    });
    hand_out(made, out)
}

unsafe extern "C" fn shared(bits: u32, secret: *const u8, point: *const u8, out: *mut u8) -> i32 {
    let made = curve_named(bits)
        .and_then(|curve| (curve.shared)(read_bytes(secret, curve.size), read_bytes(point, curve.size * 2)));
    hand_out(made, out)
}

unsafe extern "C" fn sign(bits: u32, secret: *const u8, digest: *const u8, count: isize, out: *mut u8) -> i32 {
    let made = curve_named(bits).and_then(|curve| {
        let digest = read_digest(&curve, digest, count);
        (curve.sign)(read_bytes(secret, curve.size), &digest)
    });
    hand_out(made, out)
}

/// The answer is 1 for a good signature.
unsafe extern "C" fn verify(bits: u32, point: *const u8, digest: *const u8, count: isize, signature: *const u8) -> i32 {
    let good = curve_named(bits).is_some_and(|curve| {
        let digest = read_digest(&curve, digest, count);
        let (point, signature) = (read_bytes(point, curve.size * 2), read_bytes(signature, curve.size * 2));
        (curve.verify)(point, &digest, signature)
    });
    i32::from(good)
}
