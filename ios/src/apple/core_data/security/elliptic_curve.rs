//! Keys on the NIST prime curves P-256, P-384 and P-521; the system does the work with them.
//!
//! Used by `super::keys`, `super::certificate`, `super::trust`, `super::pkcs12` and
//! `super::key_management`. Uses `super::der`, `crate::apple_system::{key_engine, secret_bytes}`, and
//! the `p256`, `p384` and `p521` crates to check that a point is on its curve and to find a secret's point.
//!
//! This file reads and writes key and signature formats. It does no arithmetic of its own.
//!
//! Main parts, in order: object identifiers and `Curve`, `PublicKey`, `PrivateKey`, and the two
//! signature forms.

use super::der::{self, Reader};
use crate::apple_system::key_engine;
use crate::apple_system::secret_bytes::SecretBytes;

/// `id-ecPublicKey` (1.2.840.10045.2.1).
pub const EC_PUBLIC_KEY: &[u8] = &[0x2a, 0x86, 0x48, 0xce, 0x3d, 0x02, 0x01];
/// The first byte of an uncompressed point (X9.63).
const UNCOMPRESSED: u8 = 4;

/// A curve: its name in certificates and its sizes.
pub struct Curve {
    identifier: &'static [u8],
    bits: usize,
    /// Bytes in a coordinate; on these curves also the bytes in a secret and in half a signature.
    field_bytes: usize,
}

const CURVES: [Curve; 3] = [
    // prime256v1 (1.2.840.10045.3.1.7)
    Curve {
        identifier: &[0x2a, 0x86, 0x48, 0xce, 0x3d, 0x03, 0x01, 0x07],
        bits: 256,
        field_bytes: 32,
    },
    // secp384r1 (1.3.132.0.34)
    Curve {
        identifier: &[0x2b, 0x81, 0x04, 0x00, 0x22],
        bits: 384,
        field_bytes: 48,
    },
    // secp521r1 (1.3.132.0.35)
    Curve {
        identifier: &[0x2b, 0x81, 0x04, 0x00, 0x23],
        bits: 521,
        field_bytes: 66,
    },
];

impl Curve {
    /// Bytes in a coordinate.
    pub fn field_bytes(&self) -> usize {
        self.field_bytes
    }

    /// Curve key size in bits (256, 384, or 521).
    pub fn bits(&self) -> usize {
        self.bits
    }
}

/// The curve named by a `SubjectPublicKeyInfo` or private key object identifier.
pub fn curve_named(identifier: &[u8]) -> Option<&'static Curve> {
    CURVES.iter().find(|curve| curve.identifier == identifier)
}

/// The curve for a given key bit size (256, 384, or 521).
pub fn curve_for_bits(bits: usize) -> Option<&'static Curve> {
    CURVES.iter().find(|curve| curve.bits == bits)
}

/// Finds a secret's point, as `04 X Y`; `None` when the number is no secret for the curve.
fn point_of_secret(curve: &Curve, secret: &[u8]) -> Option<Vec<u8>> {
    macro_rules! on {
        ($name:ident) => {{
            use $name::elliptic_curve::sec1::ToSec1Point;
            let key = $name::SecretKey::from_slice(secret).ok()?;
            Some(key.public_key().to_sec1_point(false).as_bytes().to_vec())
        }};
    }
    match curve.bits {
        256 => on!(p256),
        384 => on!(p384),
        _ => on!(p521),
    }
}

/// Whether `04 X Y` names a point of the curve.
fn is_on_curve(curve: &Curve, point: &[u8]) -> bool {
    match curve.bits {
        256 => p256::PublicKey::from_sec1_bytes(point).is_ok(),
        384 => p384::PublicKey::from_sec1_bytes(point).is_ok(),
        _ => p521::PublicKey::from_sec1_bytes(point).is_ok(),
    }
}

/// A point on a curve, checked when read.
#[derive(Clone)]
pub struct PublicKey {
    pub curve: &'static Curve,
    /// The X9.63 form, `04 X Y`.
    pub encoded: Vec<u8>,
}

impl PublicKey {
    /// Reads an X.509 `SubjectPublicKeyInfo` holding an EC public key.
    pub fn from_spki(bytes: &[u8]) -> Option<PublicKey> {
        let mut reader = Reader::new(der::single(bytes, der::SEQUENCE)?);
        let mut algorithm = Reader::new(reader.expect(der::SEQUENCE)?);
        if algorithm.expect(der::OBJECT_ID)? != EC_PUBLIC_KEY {
            return None;
        }
        let curve = curve_named(algorithm.expect(der::OBJECT_ID)?)?;
        let bits = reader.expect(der::BIT_STRING)?;
        if bits.first() != Some(&0) || !reader.is_empty() {
            return None;
        }
        PublicKey::on(curve, &bits[1..])
    }

    /// Reads `04 X Y`; the curve follows from the length.
    pub fn from_x963(bytes: &[u8]) -> Option<PublicKey> {
        let curve = CURVES.iter().find(|curve| bytes.len() == 1 + 2 * curve.field_bytes)?;
        PublicKey::on(curve, bytes)
    }

    /// Reads `04 X Y` on a given curve.
    pub fn on(curve: &'static Curve, bytes: &[u8]) -> Option<PublicKey> {
        let is_shaped = bytes.len() == 1 + 2 * curve.field_bytes && bytes.first() == Some(&UNCOMPRESSED);
        (is_shaped && is_on_curve(curve, bytes)).then(|| PublicKey {
            curve,
            encoded: bytes.to_vec(),
        })
    }

    /// The X.509 `SubjectPublicKeyInfo` encoding.
    pub fn to_public_key_info(&self) -> Vec<u8> {
        let mut bits = vec![0];
        bits.extend_from_slice(&self.encoded);
        let mut body = algorithm_identifier(self.curve);
        body.extend(der::element(der::BIT_STRING, &bits));
        der::element(der::SEQUENCE, &body)
    }

    /// Checks a raw concatenated `r || s` signature (`kSecKeyAlgorithmECDSASignatureRFC4754`).
    pub fn verify_raw(&self, digest: &[u8], signature: &[u8]) -> bool {
        let half = self.curve.field_bytes;
        if signature.len() != 2 * half {
            return false;
        }
        let (first, second) = signature.split_at(half);
        let mut body = der::unsigned_element(first);
        body.extend(der::unsigned_element(second));
        self.verify(digest, &der::element(der::SEQUENCE, &body))
    }

    /// Checks a DER `{ r, s }` signature over `digest`.
    pub fn verify(&self, digest: &[u8], signature: &[u8]) -> bool {
        key_engine::curve_verify(&self.to_public_key_info(), digest, signature)
    }
}

/// A secret number with its public point.
pub struct PrivateKey {
    pub public: PublicKey,
    /// As long as a coordinate.
    secret: SecretBytes,
}

impl PrivateKey {
    /// Builds a key from the secret number, finding its point.
    pub fn from_secret(curve: &'static Curve, secret: &[u8]) -> Option<PrivateKey> {
        let secret = der::unsigned(secret);
        let zeros = curve.field_bytes.checked_sub(secret.len())?;
        let mut whole = SecretBytes::zeroed(curve.field_bytes);
        whole[zeros..].copy_from_slice(secret);
        let encoded = point_of_secret(curve, &whole)?;
        Some(PrivateKey {
            public: PublicKey { curve, encoded },
            secret: whole,
        })
    }

    /// Makes a fresh key on `curve`.
    pub fn generate(curve: &'static Curve) -> Option<PrivateKey> {
        PrivateKey::from_der(&key_engine::generate_curve(curve.bits)?)
    }

    /// Returns Apple's external form `04 X Y K` (the public point and then the secret).
    pub(crate) fn to_x963(&self) -> SecretBytes {
        SecretBytes::concat(&[&self.public.encoded, &self.secret])
    }

    /// Encodes this EC private key as PKCS#8 `PrivateKeyInfo` DER.
    pub(crate) fn to_pkcs8_der(&self) -> SecretBytes {
        let mut bits = vec![0];
        bits.extend_from_slice(&self.public.encoded);
        let point = der::element(der::CONTEXT_ONE, &der::element(der::BIT_STRING, &bits));
        let secret = der::secret_element(der::OCTET_STRING, &[&self.secret]);
        let inner = der::secret_element(der::SEQUENCE, &[&der::unsigned_element(&[1]), &secret, &point]);
        let key = der::secret_element(der::OCTET_STRING, &[&inner]);
        let version = der::unsigned_element(&[]);
        let algorithm = algorithm_identifier(self.public.curve);
        der::secret_element(der::SEQUENCE, &[&version, &algorithm, &key])
    }

    /// Reads Apple's external form `04 X Y K`, checking that the point belongs to `K`.
    pub fn from_x963(bytes: &[u8]) -> Option<PrivateKey> {
        let curve = CURVES.iter().find(|curve| bytes.len() == 1 + 3 * curve.field_bytes)?;
        let (point, secret) = bytes.split_at(1 + 2 * curve.field_bytes);
        let key = PrivateKey::from_secret(curve, secret)?;
        (key.public.encoded == point).then_some(key)
    }

    /// Reads a SEC1 `ECPrivateKey` or PKCS#8 `PrivateKeyInfo` wrapping one.
    pub fn from_der(bytes: &[u8]) -> Option<PrivateKey> {
        let mut reader = Reader::new(der::single(bytes, der::SEQUENCE)?);
        let version = der::unsigned(reader.expect(der::INTEGER)?);
        // PKCS#8: version 0, { ecPublicKey, curve }, OCTET STRING { ECPrivateKey }.
        if version.is_empty() && reader.peek_tag() == Some(der::SEQUENCE) {
            let mut algorithm = Reader::new(reader.expect(der::SEQUENCE)?);
            if algorithm.expect(der::OBJECT_ID)? != EC_PUBLIC_KEY {
                return None;
            }
            let outer_curve = curve_named(algorithm.expect(der::OBJECT_ID)?)?;
            let inner = reader.expect(der::OCTET_STRING)?;
            return parse_curve_private(inner, Some(outer_curve));
        }
        parse_curve_private(bytes, None)
    }

    /// Signs `digest` as DER `{ r, s }`.
    pub fn sign(&self, digest: &[u8]) -> Option<Vec<u8>> {
        key_engine::curve_sign(&self.to_pkcs8_der(), digest)
    }

    /// Signs `digest` as raw concatenated `r || s`, each as long as a coordinate.
    pub fn sign_raw(&self, digest: &[u8]) -> Option<Vec<u8>> {
        let signature = self.sign(digest)?;
        let mut reader = Reader::new(der::single(&signature, der::SEQUENCE)?);
        let mut joined = Vec::new();
        for _ in 0..2 {
            let number = der::unsigned(reader.expect(der::INTEGER)?);
            joined.resize(
                joined.len() + self.public.curve.field_bytes.checked_sub(number.len())?,
                0,
            );
            joined.extend_from_slice(number);
        }
        Some(joined)
    }

    /// The point both sides reach, its first coordinate only; `None` for a key of another curve.
    pub(crate) fn shared_secret(&self, other: &PublicKey) -> Option<SecretBytes> {
        if other.curve.bits != self.public.curve.bits {
            return None;
        }
        let secret = key_engine::shared_secret(&self.to_pkcs8_der(), &other.to_public_key_info())?;
        let size = self.public.curve.field_bytes;
        let zeros = size.checked_sub(secret.len())?;
        let mut whole = SecretBytes::zeroed(size);
        whole[zeros..].copy_from_slice(&secret);
        Some(whole)
    }
}

/// `AlgorithmIdentifier { ecPublicKey, curve }`.
fn algorithm_identifier(curve: &Curve) -> Vec<u8> {
    let mut body = der::element(der::OBJECT_ID, EC_PUBLIC_KEY);
    body.extend(der::element(der::OBJECT_ID, curve.identifier));
    der::element(der::SEQUENCE, &body)
}

fn parse_curve_private(bytes: &[u8], inherited: Option<&'static Curve>) -> Option<PrivateKey> {
    let mut reader = Reader::new(der::single(bytes, der::SEQUENCE)?);
    if der::unsigned(reader.expect(der::INTEGER)?) != [1] {
        return None;
    }
    let secret = reader.expect(der::OCTET_STRING)?;
    let named = reader
        .optional(der::CONTEXT_ZERO)
        .and_then(|body| der::single(body, der::OBJECT_ID))
        .and_then(curve_named);
    let curve = named
        .or(inherited)
        .or_else(|| CURVES.iter().find(|curve| curve.field_bytes == secret.len()))?;
    let key = PrivateKey::from_secret(curve, secret)?;
    if let Some(bits) = reader
        .optional(der::CONTEXT_ONE)
        .and_then(|body| der::single(body, der::BIT_STRING))
    {
        if bits.first() != Some(&0) || bits[1..] != key.public.encoded[..] {
            return None;
        }
    }
    Some(key)
}
