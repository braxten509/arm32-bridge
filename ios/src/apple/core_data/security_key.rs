//! Security RSA public keys and PKCS#1 v1.5 signature verification (`SecKeyRef`).
//!
//! Used by `crate::apple::register` at startup and `super::keychain` when handing out `kSecReturnRef`
//! objects for stored `kSecClassKey` items. Uses `crate::apple::shared::object`,
//! `crate::apple_objects::runtime`, and `crate::loader::symbols`.
//!
//! Main parts, in order: status/padding/DigestInfo constants, `PublicKey` and Montgomery modular
//! arithmetic types, public verification and C entry points (`verify`, `key_object`,
//! `sec_key_raw_verify`, `register`), private DER/arithmetic helpers, and unit tests.

use std::io::Read;
use std::sync::OnceLock;

use super::{collections, data};
use crate::apple::shared::counted;
use crate::apple::shared::object::define_class;
use crate::apple::shared::properties::{property_get, property_set_object};
use crate::apple_objects::runtime::{self, Id};
use crate::loader::symbols::{leak, Registry};

/// `errSecSuccess`: operation succeeded.
pub const SUCCESS: i32 = 0;
/// `errSecParam`: one or more parameters were not valid.
pub const PARAM_ERROR: i32 = -50;
/// `errSSLCrypto`: Apple's status when a signature does not verify.
pub const VERIFY_FAILED: i32 = -9809;

// SecPadding constants.
const PADDING_NONE: u32 = 0;
const PADDING_PKCS1: u32 = 1;
const PADDING_PKCS1_MD2: u32 = 0x8000;
const PADDING_PKCS1_MD5: u32 = 0x8001;
const PADDING_PKCS1_SHA1: u32 = 0x8002;
const PADDING_PKCS1_SHA224: u32 = 0x8003;
const PADDING_PKCS1_SHA256: u32 = 0x8004;
const PADDING_PKCS1_SHA384: u32 = 0x8005;
const PADDING_PKCS1_SHA512: u32 = 0x8006;

/// DER `DigestInfo` prefixes placed before each hash kind's digest bytes.
const MD2_PREFIX: &[u8] = &[
    0x30, 0x20, 0x30, 0x0c, 0x06, 0x08, 0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x02, 0x02, 0x05, 0x00, 0x04, 0x10,
];
const MD5_PREFIX: &[u8] = &[
    0x30, 0x20, 0x30, 0x0c, 0x06, 0x08, 0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x02, 0x05, 0x05, 0x00, 0x04, 0x10,
];
const SHA1_PREFIX: &[u8] = &[
    0x30, 0x21, 0x30, 0x09, 0x06, 0x05, 0x2b, 0x0e, 0x03, 0x02, 0x1a, 0x05, 0x00, 0x04, 0x14,
];
const SHA2_PREFIX: [u8; 19] = [
    0x30, 0, 0x30, 0x0d, 0x06, 0x09, 0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x02, 0, 0x05, 0x00, 0x04, 0,
];

/// Instance size (`isa` plus boxed `PublicKey` pointer) for `__SecKey`.
const KEY_INSTANCE_SIZE: usize = 16;
/// Byte offset of the `PublicKey` pointer inside a `__SecKey` instance.
const KEY_POINTER_OFFSET: usize = 8;
/// Minimum overhead in PKCS#1 v1.5 block framing (`00 01`, at least 8 `FF` bytes, `00`).
const PKCS1_MIN_OVERHEAD: usize = 11;
/// `kSecTrustResultRecoverableTrustFailure`: safe offline default without trusting unverified chains.
const TRUST_RESULT_RECOVERABLE_FAILURE: u32 = 5;
const TRUST_OBJECT_SIZE: usize = 8;

static CLASS: OnceLock<usize> = OnceLock::new();

/// An RSA public key with its modulus as little-endian 32-bit limbs and big-endian exponent.
pub struct PublicKey {
    modulus: Vec<u32>,
    exponent: Vec<u8>,
    /// The modulus length in bytes (which is also the expected signature length).
    bytes: usize,
}

impl PublicKey {
    /// Parses a PKCS#1 `RSAPublicKey` or an X.509 `SubjectPublicKeyInfo` containing one.
    pub fn from_der(bytes: &[u8]) -> Option<PublicKey> {
        let (tag, body, _) = parse_der(bytes)?;
        if tag != 0x30 {
            return None;
        }
        let (first_tag, first, rest) = parse_der(body)?;
        match first_tag {
            // { algorithm, BIT STRING { RSAPublicKey } }
            0x30 => {
                let (bits_tag, bits, _) = parse_der(rest)?;
                (bits_tag == 0x03 && bits.first() == Some(&0)).then(|| PublicKey::from_der(&bits[1..]))?
            }
            // { modulus, exponent }
            0x02 => {
                let (exponent_tag, exponent, _) = parse_der(rest)?;
                let (modulus, exponent) = (strip_leading_zeros(first), strip_leading_zeros(exponent));
                if exponent_tag != 0x02
                    || modulus.is_empty()
                    || modulus[modulus.len() - 1] & 1 == 0
                    || exponent.is_empty()
                {
                    return None;
                }
                Some(PublicKey {
                    modulus: big_endian_to_limbs(modulus, modulus.len().div_ceil(4)),
                    exponent: exponent.to_vec(),
                    bytes: modulus.len(),
                })
            }
            _ => None,
        }
    }

    /// Returns the modulus length in bytes (`SecKeyGetBlockSize`).
    pub fn block_size(&self) -> usize {
        self.bytes
    }

    /// Computes `signature ^ exponent mod modulus` as big-endian bytes of the key's length.
    ///
    /// Returns `None` when the signature value is not strictly below the modulus.
    fn raw(&self, signature: &[u8]) -> Option<Vec<u8>> {
        let modulus = &self.modulus;
        let value = big_endian_to_limbs(signature, modulus.len());
        if !is_below(&value, modulus) {
            return None;
        }
        let montgomery = Montgomery::new(modulus);
        let base = montgomery.multiply(&value, &montgomery.radix_squared);
        let mut one = vec![0u32; modulus.len()];
        one[0] = 1;
        let mut result = montgomery.multiply(&one, &montgomery.radix_squared);
        for byte in &self.exponent {
            for bit in (0..8).rev() {
                result = montgomery.multiply(&result, &result);
                if byte >> bit & 1 == 1 {
                    result = montgomery.multiply(&result, &base);
                }
            }
        }
        let result = montgomery.multiply(&result, &one);
        let mut out: Vec<u8> = result.iter().flat_map(|limb| limb.to_le_bytes()).collect();
        out.truncate(self.bytes);
        out.reverse();
        Some(out)
    }
}

/// Montgomery multiplication modulo an odd modulus (`R = 2^(32 * limbs)`).
struct Montgomery<'a> {
    modulus: &'a [u32],
    /// `-modulus^-1 mod 2^32`.
    inverse_low: u32,
    radix_squared: Vec<u32>,
}

impl<'a> Montgomery<'a> {
    fn new(modulus: &'a [u32]) -> Montgomery<'a> {
        let mut inverse = 1u32;
        for _ in 0..5 {
            inverse = inverse.wrapping_mul(2u32.wrapping_sub(modulus[0].wrapping_mul(inverse)));
        }
        // Compute R^2 mod modulus by doubling 1 across 2 * 32 * limbs steps.
        let mut radix = vec![0u32; modulus.len() + 1];
        radix[0] = 1;
        for _ in 0..64 * modulus.len() {
            let mut carry = 0;
            for limb in radix.iter_mut() {
                let next = *limb >> 31;
                *limb = *limb << 1 | carry;
                carry = next;
            }
            if !is_below(&radix, modulus) {
                subtract_in_place(&mut radix, modulus);
            }
        }
        radix.truncate(modulus.len());
        Montgomery {
            modulus,
            inverse_low: inverse.wrapping_neg(),
            radix_squared: radix,
        }
    }

    /// Computes `left * right / R mod modulus` using CIOS reduction.
    fn multiply(&self, left: &[u32], right: &[u32]) -> Vec<u32> {
        let (modulus, limb_count) = (self.modulus, self.modulus.len());
        let mut accumulator = vec![0u32; limb_count + 2];
        for &right_limb in right.iter().take(limb_count) {
            let mut carry = 0u64;
            for j in 0..limb_count {
                let sum = accumulator[j] as u64 + left[j] as u64 * right_limb as u64 + carry;
                accumulator[j] = sum as u32;
                carry = sum >> 32;
            }
            let sum = accumulator[limb_count] as u64 + carry;
            accumulator[limb_count] = sum as u32;
            accumulator[limb_count + 1] = (sum >> 32) as u32;
            let factor = accumulator[0].wrapping_mul(self.inverse_low);
            let mut carry = (accumulator[0] as u64 + factor as u64 * modulus[0] as u64) >> 32;
            for j in 1..limb_count {
                let sum = accumulator[j] as u64 + factor as u64 * modulus[j] as u64 + carry;
                accumulator[j - 1] = sum as u32;
                carry = sum >> 32;
            }
            let sum = accumulator[limb_count] as u64 + carry;
            accumulator[limb_count - 1] = sum as u32;
            accumulator[limb_count] = accumulator[limb_count + 1] + (sum >> 32) as u32;
        }
        let mut result = accumulator[..=limb_count].to_vec();
        if !is_below(&result, modulus) {
            subtract_in_place(&mut result, modulus);
        }
        result.truncate(limb_count);
        result
    }
}

/// Checks `SecKeyRawVerify`: the opened signature must match the expected PKCS#1 v1.5 block.
///
/// `data` is a hash digest for hash-specific paddings, a whole `DigestInfo` for
/// `kSecPaddingPKCS1`, or the raw block for `kSecPaddingNone`.
pub fn verify(key: &PublicKey, padding: u32, data: &[u8], signature: &[u8]) -> i32 {
    if signature.len() != key.bytes {
        return VERIFY_FAILED;
    }
    let Some(opened) = key.raw(signature) else {
        return VERIFY_FAILED;
    };
    let content = match padding {
        PADDING_NONE => {
            let mut expected = vec![0u8; key.bytes.saturating_sub(data.len())];
            expected.extend_from_slice(data);
            return if expected == opened { SUCCESS } else { VERIFY_FAILED };
        }
        PADDING_PKCS1 => data.to_vec(),
        PADDING_PKCS1_MD2 => [MD2_PREFIX, data].concat(),
        PADDING_PKCS1_MD5 => [MD5_PREFIX, data].concat(),
        PADDING_PKCS1_SHA1 => [SHA1_PREFIX, data].concat(),
        PADDING_PKCS1_SHA224 => [&sha2_prefix(0x2d, 4, 28)[..], data].concat(),
        PADDING_PKCS1_SHA256 => [&sha2_prefix(0x31, 1, 32)[..], data].concat(),
        PADDING_PKCS1_SHA384 => [&sha2_prefix(0x41, 2, 48)[..], data].concat(),
        PADDING_PKCS1_SHA512 => [&sha2_prefix(0x51, 3, 64)[..], data].concat(),
        _ => return PARAM_ERROR,
    };
    // 00 01 FF..FF 00 content, with at least 8 bytes of FF.
    if content.len() + PKCS1_MIN_OVERHEAD > key.bytes {
        return PARAM_ERROR;
    }
    let mut expected = vec![0x00, 0x01];
    expected.resize(key.bytes - content.len() - 1, 0xFF);
    expected.push(0);
    expected.extend(content);
    if expected == opened {
        SUCCESS
    } else {
        VERIFY_FAILED
    }
}

/// Creates a `SecKeyRef` object from DER-encoded RSA public key bytes, or `None` if invalid.
pub fn key_object(der_bytes: &[u8]) -> Option<Id> {
    let key = PublicKey::from_der(der_bytes)?;
    let object = runtime::alloc_instance(*CLASS.get()?);
    unsafe { *((object + KEY_POINTER_OFFSET) as *mut *const PublicKey) = Box::into_raw(Box::new(key)) };
    Some(object)
}

/// Verifies a signature against a `SecKeyRef` (`SecKeyRawVerify`).
///
/// Only public keys created by the keychain from stored RSA public-key items exist here.
pub extern "C" fn sec_key_raw_verify(
    key: Id,
    padding: u32,
    data: *const u8,
    length: usize,
    signature: *const u8,
    signature_length: usize,
) -> i32 {
    let Some(key) = key_of(key) else { return PARAM_ERROR };
    if (data.is_null() && length != 0) || signature.is_null() {
        return PARAM_ERROR;
    }
    let data = if length == 0 {
        &[][..]
    } else {
        unsafe { std::slice::from_raw_parts(data, length) }
    };
    let signature = unsafe { std::slice::from_raw_parts(signature, signature_length) };
    verify(key, padding, data, signature)
}

/// Registers Security key, random, certificate, policy, and trust C entry points.
pub fn register(registry: &mut Registry) {
    let _ = CLASS.set(define_class("__SecKey", "NSObject", KEY_INSTANCE_SIZE));
    let certificate_class = define_class("__SecCertificate", "NSObject", TRUST_OBJECT_SIZE);
    let policy_class = define_class("__SecPolicy", "NSObject", TRUST_OBJECT_SIZE);
    let trust_class = define_class("__SecTrust", "NSObject", TRUST_OBJECT_SIZE);
    counted::count_class(certificate_class);
    counted::count_class(policy_class);
    counted::count_class(trust_class);
    registry.data("kSecRandomDefault", leak(0usize));
    registry.function("SecKeyRawVerify", sec_key_raw_verify as usize);
    registry.function("SecKeyGetBlockSize", sec_key_get_block_size as usize);
    registry.function("SecRandomCopyBytes", sec_random_copy_bytes as usize);
    registry.function("SecCertificateCreateWithData", sec_certificate_create as usize);
    registry.function("SecCertificateCopyData", sec_certificate_copy_data as usize);
    registry.function("SecPolicyCreateBasicX509", sec_policy_basic_x509 as usize);
    registry.function("SecPolicyCreateSSL", sec_policy_ssl as usize);
    registry.function("SecTrustCreateWithCertificates", sec_trust_create as usize);
    registry.function("SecTrustEvaluate", sec_trust_evaluate as usize);
    registry.function("SecTrustGetCertificateCount", sec_trust_cert_count as usize);
    registry.function("SecTrustGetCertificateAtIndex", sec_trust_cert_at as usize);
    registry.function("SecTrustCopyPublicKey", sec_trust_copy_public_key as usize);
}

/// Fills `count` bytes from `/dev/urandom` (`SecRandomCopyBytes`), returning `0` on success.
pub extern "C" fn sec_random_copy_bytes(_random: usize, count: usize, bytes: *mut u8) -> i32 {
    if count == 0 {
        return SUCCESS;
    }
    if bytes.is_null() {
        return -1;
    }
    let slice = unsafe { std::slice::from_raw_parts_mut(bytes, count) };
    match std::fs::File::open("/dev/urandom").and_then(|mut file| file.read_exact(slice)) {
        Ok(()) => SUCCESS,
        Err(_) => -1,
    }
}

fn cleanup_certificate(certificate: Id) {
    property_set_object(certificate, "derData", 0);
}

fn cleanup_trust(trust: Id) {
    property_set_object(trust, "certificates", 0);
}

extern "C" fn sec_certificate_create(_allocator: usize, raw_data: Id) -> Id {
    let data_class = runtime::class_named("NSData");
    if raw_data == 0 || data_class == 0 || runtime::send(raw_data, "isKindOfClass:", &[data_class]) & 0xFF == 0 {
        return 0;
    }
    let raw = data::bytes(raw_data);
    if raw.is_empty() {
        return 0;
    }
    let copy = data::make(&raw);
    let certificate = runtime::alloc_instance(runtime::class_named("__SecCertificate"));
    counted::track(certificate, cleanup_certificate);
    property_set_object(certificate, "derData", copy);
    counted::release(copy);
    certificate
}

extern "C" fn sec_certificate_copy_data(certificate: Id) -> Id {
    if certificate == 0 {
        return 0;
    }
    let stored = property_get(certificate, "derData").unwrap_or(0) as Id;
    if stored == 0 {
        return 0;
    }
    data::make(&data::bytes(stored))
}

extern "C" fn sec_policy_basic_x509() -> Id {
    let policy = runtime::alloc_instance(runtime::class_named("__SecPolicy"));
    counted::track(policy, |_| {});
    policy
}

extern "C" fn sec_policy_ssl(_server: u8, _hostname: Id) -> Id {
    let policy = runtime::alloc_instance(runtime::class_named("__SecPolicy"));
    counted::track(policy, |_| {});
    policy
}

extern "C" fn sec_trust_create(certificates: Id, _policies: Id, trust_out: *mut Id) -> i32 {
    if certificates == 0 || trust_out.is_null() {
        return PARAM_ERROR;
    }
    let list = if runtime::responds(certificates, "count") {
        collections::array_items(certificates)
    } else {
        vec![certificates]
    };
    let stored = collections::array_from(&list);
    let trust = runtime::alloc_instance(runtime::class_named("__SecTrust"));
    counted::track(trust, cleanup_trust);
    property_set_object(trust, "certificates", stored);
    counted::release(stored);
    unsafe { *trust_out = trust };
    SUCCESS
}

extern "C" fn sec_trust_evaluate(trust: Id, result_out: *mut u32) -> i32 {
    if trust == 0 {
        return PARAM_ERROR;
    }
    if !result_out.is_null() {
        unsafe { *result_out = TRUST_RESULT_RECOVERABLE_FAILURE };
    }
    SUCCESS
}

extern "C" fn sec_trust_cert_count(trust: Id) -> isize {
    if trust == 0 {
        return 0;
    }
    collections::array_items(property_get(trust, "certificates").unwrap_or(0) as Id).len() as isize
}

extern "C" fn sec_trust_cert_at(trust: Id, index: isize) -> Id {
    if trust == 0 || index < 0 {
        return 0;
    }
    collections::array_items(property_get(trust, "certificates").unwrap_or(0) as Id)
        .get(index as usize)
        .copied()
        .unwrap_or(0)
}

extern "C" fn sec_trust_copy_public_key(_trust: Id) -> Id {
    0
}

/// Builds a SHA-2 `DigestInfo` prefix from its total length, hash OID index, and digest length.
fn sha2_prefix(total: u8, number: u8, digest: u8) -> Vec<u8> {
    let mut prefix = SHA2_PREFIX.to_vec();
    (prefix[1], prefix[14], prefix[18]) = (total, number, digest);
    prefix
}

/// Parses one DER TLV element into `(tag, contents, trailing_bytes)`.
fn parse_der(bytes: &[u8]) -> Option<(u8, &[u8], &[u8])> {
    let (&tag, rest) = bytes.split_first()?;
    let (&first, rest) = rest.split_first()?;
    let (length, rest) = if first < 0x80 {
        (first as usize, rest)
    } else {
        let count = (first & 0x7f) as usize;
        if count == 0 || count > 4 || rest.len() < count {
            return None;
        }
        (
            rest[..count]
                .iter()
                .fold(0usize, |accumulated, &byte| accumulated << 8 | byte as usize),
            &rest[count..],
        )
    };
    (rest.len() >= length).then(|| (tag, &rest[..length], &rest[length..]))
}

/// Strips leading zero bytes from a big-endian DER integer.
fn strip_leading_zeros(bytes: &[u8]) -> &[u8] {
    let start = bytes.iter().position(|&byte| byte != 0).unwrap_or(bytes.len());
    &bytes[start..]
}

/// Converts big-endian bytes into `count` little-endian 32-bit limbs.
fn big_endian_to_limbs(big_endian: &[u8], count: usize) -> Vec<u32> {
    let mut out = vec![0u32; count];
    for (i, &byte) in big_endian.iter().rev().enumerate() {
        out[i / 4] |= (byte as u32) << (8 * (i % 4));
    }
    out
}

/// Returns whether `left < right` (`left` may hold one extra limb over `right`).
fn is_below(left: &[u32], right: &[u32]) -> bool {
    for i in (0..left.len().max(right.len())).rev() {
        let (x, y) = (left.get(i).copied().unwrap_or(0), right.get(i).copied().unwrap_or(0));
        if x != y {
            return x < y;
        }
    }
    false
}

/// Subtracts `subtrahend` from `target` in place, assuming `target >= subtrahend`.
fn subtract_in_place(target: &mut [u32], subtrahend: &[u32]) {
    let mut borrow = 0i64;
    for (i, limb) in target.iter_mut().enumerate() {
        let difference = *limb as i64 - subtrahend.get(i).copied().unwrap_or(0) as i64 - borrow;
        *limb = difference as u32;
        borrow = (difference < 0) as i64;
    }
}

/// Extracts the Rust `PublicKey` stored inside a `__SecKey` instance, if valid.
fn key_of(object: Id) -> Option<&'static PublicKey> {
    let class = *CLASS.get()?;
    if object == 0 || runtime::lock().class_of(object) != class {
        return None;
    }
    unsafe { (*((object + KEY_POINTER_OFFSET) as *const *const PublicKey)).as_ref() }
}

extern "C" fn sec_key_get_block_size(key: Id) -> usize {
    key_of(key).map_or(0, PublicKey::block_size)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A made-up 1024-bit test key (openssl genrsa), as PKCS#1 and as X.509.
    const PUBLIC_PKCS1: &str = "30818902818100db2f7433bd294d7e90f47030f70c1b8a59d18b4685f881d0900f8d33bad371feffcc8c2850f38ee5dbf5498e1cf969e76a5802125027edce16a41b3db0db75489d0cbbb55d75e34e534eb04838a53fe75b0f4a9c40924dbb6807f35f77f889c0f56eded39965a8a2565f1279224b645b60cc5aa2474d9a04ea0fe4eba17c85d30203010001";
    const PUBLIC_X509: &str = "30819f300d06092a864886f70d010101050003818d0030818902818100db2f7433bd294d7e90f47030f70c1b8a59d18b4685f881d0900f8d33bad371feffcc8c2850f38ee5dbf5498e1cf969e76a5802125027edce16a41b3db0db75489d0cbbb55d75e34e534eb04838a53fe75b0f4a9c40924dbb6807f35f77f889c0f56eded39965a8a2565f1279224b645b60cc5aa2474d9a04ea0fe4eba17c85d30203010001";
    /// That key's PKCS#1 v1.5 SHA-1 signature of "abc" (openssl dgst -sha1 -sign).
    const SIGNATURE: &str = "526c531910ecdc9b3a198d95b743bb0c29af8536d592460859dabbdf8871bb09e3969202a43b07af3207461a66d0ed8e4b1b84648e49f02fea3aa0ac5aa60bd75b7fa39e70da1495f51a989440b19aad310bad1473c7e17a3b1daa05cd00da98a7a42a4c0f463c7e986d9cef9fb2d7ac7b7dffdeca53705a450974ee229816b6";

    fn decode_hex(text: &str) -> Vec<u8> {
        (0..text.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&text[i..i + 2], 16).unwrap())
            .collect()
    }

    #[test]
    fn raw_verify_checks_pkcs1_signatures() {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(crate::loader::run::setup);
        let digest = super::super::crypto::sha1(b"abc");
        let signature = decode_hex(SIGNATURE);
        for encoded_key in [PUBLIC_PKCS1, PUBLIC_X509] {
            let key = PublicKey::from_der(&decode_hex(encoded_key)).expect("an RSA public key");
            assert_eq!(key.block_size(), 128);
            assert_eq!(verify(&key, PADDING_PKCS1_SHA1, &digest, &signature), SUCCESS);
            // kSecPaddingPKCS1: the caller's data is the DigestInfo itself.
            let info = [SHA1_PREFIX, &digest[..]].concat();
            assert_eq!(verify(&key, PADDING_PKCS1, &info, &signature), SUCCESS);
            let mut wrong = signature.clone();
            wrong[5] ^= 1;
            assert_eq!(verify(&key, PADDING_PKCS1_SHA1, &digest, &wrong), VERIFY_FAILED);
            assert_eq!(
                verify(
                    &key,
                    PADDING_PKCS1_SHA1,
                    &super::super::crypto::sha1(b"abd"),
                    &signature
                ),
                VERIFY_FAILED
            );
            assert_eq!(
                verify(&key, PADDING_PKCS1_SHA256, &digest, &signature),
                VERIFY_FAILED,
                "another hash kind"
            );
        }
        assert!(PublicKey::from_der(b"not a key").is_none());
        // Through the C function, with a key object as the keychain hands out.
        let key = key_object(&decode_hex(PUBLIC_PKCS1)).expect("a SecKey");
        let raw_check = |key: Id, signature: &[u8]| {
            sec_key_raw_verify(
                key,
                PADDING_PKCS1_SHA1,
                digest.as_ptr(),
                20,
                signature.as_ptr(),
                signature.len(),
            )
        };
        assert_eq!(raw_check(key, &signature), SUCCESS);
        assert_eq!(
            raw_check(key, &signature[1..]),
            VERIFY_FAILED,
            "a signature of the wrong length"
        );
        assert_eq!(raw_check(0, &signature), PARAM_ERROR, "no key");
    }
}
