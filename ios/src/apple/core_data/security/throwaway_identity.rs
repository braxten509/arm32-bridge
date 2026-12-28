//! A certificate of its own for one connection between nearby players: self-signed, gone with it.
//!
//! Used by `crate::apple::services::multipeer`, whose connections are TLS. Uses `super::{der,
//! elliptic_curve}`, `crate::apple::core_data::crypto` for the digest and
//! `crate::apple_system::secure_channel::LocalIdentity`.
//!
//! As with an iPhone's session without a `securityIdentity`, such a certificate proves nothing about who
//! holds it: it is what the two sides encrypt with. The key is made and the certificate signed by the
//! layer's ordinary key code; only the certificate's form (DER) is put together here.
//!
//! Main parts, in order: names and numbers, then `throwaway_identity`.

use crate::apple::core_data::crypto::Hash;
use crate::apple_system::secure_channel::LocalIdentity;

use super::der::{self, element, unsigned_element};
use super::elliptic_curve::{curve_for_bits, PrivateKey};
use super::fill_random;

/// DER tags the certificate needs besides `der`'s: a set, a text, a time and the version's place.
const SET: u8 = 0x31;
const TEXT: u8 = 0x0c;
const TIME: u8 = 0x17;
const VERSION_PLACE: u8 = 0xa0;
/// `ecdsa-with-SHA256` and `commonName`.
const SIGNED_WITH: &[u8] = &[0x2a, 0x86, 0x48, 0xce, 0x3d, 0x04, 0x03, 0x02];
const COMMON_NAME: &[u8] = &[0x55, 0x04, 0x03];
const HOLDER: &[u8] = b"nearby player";
/// Wide enough that no phone's clock is outside it.
const NOT_BEFORE: &[u8] = b"200101000000Z";
const NOT_AFTER: &[u8] = b"491231235959Z";

/// A new key and its self-signed certificate; `None` when the phone can make none.
pub fn throwaway_identity() -> Option<LocalIdentity> {
    let key = PrivateKey::generate(curve_for_bits(256)?)?;
    let mut serial = [0u8; 16];
    if !fill_random(&mut serial) {
        return None;
    }
    let algorithm = element(der::SEQUENCE, &element(der::OBJECT_ID, SIGNED_WITH));
    let attribute = [element(der::OBJECT_ID, COMMON_NAME), element(TEXT, HOLDER)].concat();
    let name = element(der::SEQUENCE, &element(SET, &element(der::SEQUENCE, &attribute)));
    let validity = [element(TIME, NOT_BEFORE), element(TIME, NOT_AFTER)].concat();
    let signed = element(
        der::SEQUENCE,
        &[
            element(VERSION_PLACE, &unsigned_element(&[2])),
            unsigned_element(&serial),
            algorithm.clone(),
            name.clone(),
            element(der::SEQUENCE, &validity),
            name,
            key.public.to_public_key_info(),
        ]
        .concat(),
    );
    let mut signature = vec![0];
    signature.extend(key.sign(&Hash::Sha256.digest(&signed))?);
    let certificate = element(
        der::SEQUENCE,
        &[signed, algorithm, element(der::BIT_STRING, &signature)].concat(),
    );
    Some(LocalIdentity {
        certificate_chain_der: vec![certificate],
        private_key_der: key.to_pkcs8_der(),
    })
}
