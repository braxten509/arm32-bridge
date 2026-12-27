//! Keys that a quantum computer cannot break: ML-KEM (FIPS 203) and ML-DSA (FIPS 204).
//!
//! Used by `super::register`. Uses the `ml-kem` and `ml-dsa` crates and `super::{random, read_array, status}`.
//!
//! Main parts, in order: `register`, shared secrets, and signatures.

use ml_dsa::{MlDsa65, MlDsa87, MlDsaParams};
use ml_kem::kem::{Decapsulate, KeyExport, TryKeyInit};
use ml_kem::{MlKem1024, MlKem768};

use super::super::{read_bytes, write_bytes};
use super::{random, read_array, status};
use crate::loader::symbols::Registry;

pub(super) fn register(registry: &mut Registry) {
    registry.function("gamebridge_crypto_mlkem_public", kem_public as usize);
    registry.function("gamebridge_crypto_mlkem_check_public", kem_check as usize);
    registry.function("gamebridge_crypto_mlkem_encapsulate", kem_send as usize);
    registry.function("gamebridge_crypto_mlkem_decapsulate", kem_receive as usize);
    registry.function("gamebridge_crypto_mldsa_public", signer_public as usize);
    registry.function("gamebridge_crypto_mldsa_sign", signer_sign as usize);
    registry.function("gamebridge_crypto_mldsa_verify", signer_verify as usize);
}

// ----- Shared secrets -----

/// Runs `$work` with `$kind` standing for the strength that `$level` names.
macro_rules! strength {
    ($level:expr, $kind:ident, $work:expr) => {
        match $level {
            768 => {
                type $kind = MlKem768;
                $work
            }
            1024 => {
                type $kind = MlKem1024;
                $work
            }
            _ => Default::default(),
        }
    };
}

type Sender<Kind> = ml_kem::EncapsulationKey<Kind>;
type Receiver<Kind> = ml_kem::DecapsulationKey<Kind>;

unsafe extern "C" fn kem_public(level: u32, seed: *const u8, out: *mut u8) {
    let seed = read_array::<64>(seed).into();
    let made: Vec<u8> = strength!(level, Kind, {
        Receiver::<Kind>::from_seed(seed)
            .encapsulation_key()
            .to_bytes()
            .to_vec()
    });
    write_bytes(out, &made);
}

unsafe extern "C" fn kem_check(level: u32, key: *const u8, count: isize) -> i32 {
    let key = read_bytes(key, count.max(0) as usize);
    let good: bool = strength!(level, Kind, Sender::<Kind>::new_from_slice(key).is_ok());
    status(good)
}

unsafe extern "C" fn kem_send(level: u32, key: *const u8, count: isize, sent: *mut u8, shared: *mut u8) -> i32 {
    let key = read_bytes(key, count.max(0) as usize);
    let Some(chance) = random::<32>() else {
        return status(false);
    };
    let made: Option<(Vec<u8>, Vec<u8>)> = strength!(level, Kind, {
        Sender::<Kind>::new_from_slice(key).ok().map(|key| {
            let (sent, shared) = key.encapsulate_deterministic(&chance.into());
            (sent.to_vec(), shared.to_vec())
        })
    });
    if let Some((bytes, secret)) = &made {
        write_bytes(sent, bytes);
        write_bytes(shared, secret);
    }
    status(made.is_some())
}

unsafe extern "C" fn kem_receive(level: u32, seed: *const u8, sent: *const u8, count: isize, shared: *mut u8) -> i32 {
    let seed = read_array::<64>(seed).into();
    let sent = read_bytes(sent, count.max(0) as usize);
    let made: Option<Vec<u8>> = strength!(level, Kind, {
        let sent = ml_kem::kem::Ciphertext::<Kind>::try_from(sent).ok();
        sent.map(|sent| Receiver::<Kind>::from_seed(seed).decapsulate(&sent).to_vec())
    });
    if let Some(secret) = &made {
        write_bytes(shared, secret);
    }
    status(made.is_some())
}

// ----- Signatures -----

fn public_of<Kind: MlDsaParams>(seed: [u8; 32]) -> Vec<u8> {
    ml_dsa::ExpandedSigningKey::<Kind>::from_seed(&seed.into())
        .verifying_key()
        .encode()
        .to_vec()
}

fn signed<Kind: MlDsaParams>(seed: [u8; 32], message: &[u8], context: &[u8]) -> Option<Vec<u8>> {
    let key = ml_dsa::ExpandedSigningKey::<Kind>::from_seed(&seed.into());
    Some(key.sign_deterministic(message, context).ok()?.encode().to_vec())
}

fn is_signed<Kind: MlDsaParams>(key: &[u8], message: &[u8], context: &[u8], signature: &[u8]) -> bool {
    let key = ml_dsa::EncodedVerifyingKey::<Kind>::try_from(key).ok();
    let signature = ml_dsa::Signature::<Kind>::try_from(signature).ok();
    key.zip(signature).is_some_and(|(key, signature)| {
        ml_dsa::VerifyingKey::<Kind>::decode(&key).verify_with_context(message, context, &signature)
    })
}

unsafe extern "C" fn signer_public(level: u32, seed: *const u8, out: *mut u8) {
    let seed = read_array(seed);
    let made = match level {
        65 => public_of::<MlDsa65>(seed),
        87 => public_of::<MlDsa87>(seed),
        _ => return,
    };
    write_bytes(out, &made);
}

unsafe extern "C" fn signer_sign(
    level: u32,
    seed: *const u8,
    message: *const u8,
    count: isize,
    context: *const u8,
    context_count: isize,
    out: *mut u8,
) -> i32 {
    let (seed, message) = (read_array(seed), read_bytes(message, count.max(0) as usize));
    let context = read_bytes(context, context_count.max(0) as usize);
    let made = match level {
        65 => signed::<MlDsa65>(seed, message, context),
        87 => signed::<MlDsa87>(seed, message, context),
        _ => None,
    };
    status(made.is_some_and(|made| !write_bytes(out, &made).is_null()))
}

/// The answer is 1 for a good signature.
#[allow(clippy::too_many_arguments)]
unsafe extern "C" fn signer_verify(
    level: u32,
    key: *const u8,
    message: *const u8,
    count: isize,
    context: *const u8,
    context_count: isize,
    signature: *const u8,
    signature_count: isize,
) -> i32 {
    let text = |data: *const u8, count: isize| read_bytes(data, count.max(0) as usize);
    let (message, context) = (text(message, count), text(context, context_count));
    let signature = text(signature, signature_count);
    let good = match level {
        65 => is_signed::<MlDsa65>(text(key, 1952), message, context, signature),
        87 => is_signed::<MlDsa87>(text(key, 2592), message, context, signature),
        _ => false,
    };
    i32::from(good)
}
