//! RSA keys in their PKCS#1 form; the system does the work with them.
//!
//! Used by `super::keys`, `super::certificate`, `super::trust`, `super::pkcs12` and
//! `super::key_management`. Uses `super::{der, rsa_padding, rsa_rejection}` and
//! `crate::apple_system::{key_engine, secret_bytes}`.
//!
//! This file only reads and writes the key's numbers. No arithmetic is done with them here.
//!
//! Main parts, in order: object identifiers, `PublicKey`, then `PrivateKey`.

use super::der::{self, Reader};
use super::{rsa_padding, rsa_rejection};
use crate::apple_system::key_engine::{self, Padding};
use crate::apple_system::secret_bytes::SecretBytes;

/// `rsaEncryption` (1.2.840.113549.1.1.1).
pub const RSA_ENCRYPTION: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x01, 0x01];
/// `id-RSASSA-PSS` (1.2.840.113549.1.1.10).
pub const RSA_PSS: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x01, 0x0a];
/// The largest modulus accepted, in bytes (8192 bits).
const MAXIMUM_MODULUS_BYTES: usize = 1024;
/// The smallest modulus accepted, in bytes (512 bits).
const MINIMUM_MODULUS_BYTES: usize = 64;

/// An RSA public key.
#[derive(Clone)]
pub struct PublicKey {
    /// Big-endian, without leading zeros.
    modulus: Vec<u8>,
    exponent: Vec<u8>,
}

impl PublicKey {
    pub fn new(modulus: &[u8], exponent: &[u8]) -> Option<PublicKey> {
        let (modulus, exponent) = (der::unsigned(modulus), der::unsigned(exponent));
        let is_sized = (MINIMUM_MODULUS_BYTES..=MAXIMUM_MODULUS_BYTES).contains(&modulus.len());
        let is_odd = |number: &[u8]| number.last().is_some_and(|byte| byte & 1 == 1);
        if !is_sized || !is_odd(modulus) || !is_odd(exponent) || exponent.len() > modulus.len() {
            return None;
        }
        Some(PublicKey {
            modulus: modulus.to_vec(),
            exponent: exponent.to_vec(),
        })
    }

    /// Parses a PKCS#1 `RSAPublicKey` or an X.509 `SubjectPublicKeyInfo` containing one.
    pub fn from_der(bytes: &[u8]) -> Option<PublicKey> {
        let mut reader = Reader::new(der::single(bytes, der::SEQUENCE)?);
        if reader.peek_tag() != Some(der::SEQUENCE) {
            return PublicKey::from_pkcs1(bytes);
        }
        // { algorithm, BIT STRING { RSAPublicKey } }
        let algorithm = Reader::new(reader.expect(der::SEQUENCE)?).expect(der::OBJECT_ID)?;
        let bits = reader.expect(der::BIT_STRING)?;
        let known = algorithm == RSA_ENCRYPTION || algorithm == RSA_PSS;
        (known && bits.first() == Some(&0)).then(|| PublicKey::from_pkcs1(&bits[1..]))?
    }

    /// Parses a PKCS#1 `RSAPublicKey`, `{ modulus, exponent }`, and nothing wrapped around one.
    fn from_pkcs1(bytes: &[u8]) -> Option<PublicKey> {
        let mut reader = Reader::new(der::single(bytes, der::SEQUENCE)?);
        let modulus = reader.expect(der::INTEGER)?;
        let exponent = reader.expect(der::INTEGER)?;
        PublicKey::new(modulus, exponent)
    }

    /// The modulus length in bytes (`SecKeyGetBlockSize`), which is also a signature's length.
    pub fn block_size(&self) -> usize {
        self.modulus.len()
    }

    pub fn bits(&self) -> usize {
        self.modulus.len() * 8 - self.modulus.first().map_or(8, |byte| byte.leading_zeros() as usize)
    }

    /// The bare public operation on `input`, which is at most one block; the result is one block.
    ///
    /// Returns `None` when the number is not below the modulus.
    pub fn raw(&self, input: &[u8]) -> Option<Vec<u8>> {
        let block = whole_block(input, self.block_size())?;
        let answer = key_engine::rsa_public(&self.to_public_key_info(), Padding::None, &block)?;
        Some(whole_block(&answer, self.block_size())?.to_vec())
    }

    /// Encrypts with a padding.
    pub(super) fn encrypt(&self, padding: Padding, plain: &[u8]) -> Option<Vec<u8>> {
        if padding == Padding::None {
            return self.raw(plain);
        }
        key_engine::rsa_public(&self.to_public_key_info(), padding, plain)
    }

    /// "Decrypts" with the public key, as Apple allows: the public operation, then the padding off.
    pub(super) fn decrypt(&self, padding: Padding, cipher: &[u8]) -> Option<Vec<u8>> {
        if cipher.len() != self.block_size() {
            return None;
        }
        let block = self.raw(cipher)?;
        match padding {
            Padding::None => Some(block),
            Padding::Pkcs1 => rsa_padding::encrypted_message(&block),
            Padding::Oaep(hash) => rsa_padding::oaep_message(hash, &block),
        }
    }

    /// The PKCS#1 `RSAPublicKey` encoding.
    pub fn to_der(&self) -> Vec<u8> {
        let mut body = der::unsigned_element(&self.modulus);
        body.extend(der::unsigned_element(&self.exponent));
        der::element(der::SEQUENCE, &body)
    }

    /// The X.509 `SubjectPublicKeyInfo` encoding.
    pub fn to_public_key_info(&self) -> Vec<u8> {
        let mut bits = vec![0];
        bits.extend(self.to_der());
        let mut body = algorithm_identifier();
        body.extend(der::element(der::BIT_STRING, &bits));
        der::element(der::SEQUENCE, &body)
    }

    /// Reports whether two RSA public keys have the exact same modulus and public exponent.
    pub fn is_same(&self, other: &PublicKey) -> bool {
        self.modulus == other.modulus && self.exponent == other.exponent
    }
}

/// An RSA private key.
pub struct PrivateKey {
    pub public: PublicKey,
    /// The PKCS#1 `RSAPrivateKey` encoding, written in the shortest form.
    encoded: SecretBytes,
}

impl PrivateKey {
    /// Parses a PKCS#1 `RSAPrivateKey` or PKCS#8 `PrivateKeyInfo` wrapping one.
    pub fn from_der(bytes: &[u8]) -> Option<PrivateKey> {
        let mut reader = Reader::new(der::single(bytes, der::SEQUENCE)?);
        if !der::unsigned(reader.expect(der::INTEGER)?).is_empty() {
            return None;
        }
        // PKCS#8 PrivateKeyInfo starts with { version=0, AlgorithmIdentifier SEQUENCE, OCTET STRING }.
        if reader.peek_tag() == Some(der::SEQUENCE) {
            let algorithm_body = reader.expect(der::SEQUENCE)?;
            let algorithm = Reader::new(algorithm_body).expect(der::OBJECT_ID)?;
            if algorithm != RSA_ENCRYPTION && algorithm != RSA_PSS {
                return None;
            }
            let inner = reader.expect(der::OCTET_STRING)?;
            let mut reader = Reader::new(der::single(inner, der::SEQUENCE)?);
            if !der::unsigned(reader.expect(der::INTEGER)?).is_empty() {
                return None;
            }
            return PrivateKey::from_numbers(&mut reader);
        }
        PrivateKey::from_numbers(&mut reader)
    }

    /// Reads the eight numbers after the version.
    fn from_numbers(reader: &mut Reader<'_>) -> Option<PrivateKey> {
        let mut numbers = [&[][..]; 8];
        for number in &mut numbers {
            *number = der::unsigned(reader.expect(der::INTEGER)?);
            if number.is_empty() || number.len() > MAXIMUM_MODULUS_BYTES {
                return None;
            }
        }
        let public = PublicKey::new(numbers[0], numbers[1])?;
        let version = der::unsigned_element(&[]);
        let written = numbers.map(der::secret_unsigned_element);
        let mut parts = vec![&version[..]];
        parts.extend(written.iter().map(|number| &number[..]));
        Some(PrivateKey {
            public,
            encoded: der::secret_element(der::SEQUENCE, &parts),
        })
    }

    /// Encodes this private key as PKCS#1 `RSAPrivateKey` DER.
    pub fn to_pkcs1_der(&self) -> &[u8] {
        &self.encoded
    }

    /// Encodes this private key as PKCS#8 `PrivateKeyInfo` DER.
    pub(crate) fn to_pkcs8_der(&self) -> SecretBytes {
        let version = der::unsigned_element(&[]);
        let key = der::secret_element(der::OCTET_STRING, &[&self.encoded]);
        der::secret_element(der::SEQUENCE, &[&version, &algorithm_identifier(), &key])
    }

    /// The bare private operation on `input`, which is at most one block; the result is one block.
    pub(crate) fn raw(&self, input: &[u8]) -> Option<SecretBytes> {
        let block = whole_block(input, self.public.block_size())?;
        let answer = key_engine::rsa_private(&self.to_pkcs8_der(), Padding::None, &block)?;
        whole_block(&answer, self.public.block_size())
    }

    /// Decrypts and takes the padding off; the input is exactly one block.
    ///
    /// A wrong v1.5 block still gets an answer: the library's implicit rejection, or ours.
    pub(super) fn decrypt(&self, padding: Padding, cipher: &[u8]) -> Option<SecretBytes> {
        if cipher.len() != self.public.block_size() {
            return None;
        }
        match padding {
            Padding::None => self.raw(cipher),
            Padding::Pkcs1 if !key_engine::has_implicit_rejection() => {
                rsa_rejection::message(&self.encoded, cipher, &self.raw(cipher)?)
            }
            _ => key_engine::rsa_private(&self.to_pkcs8_der(), padding, cipher),
        }
    }
}

/// `AlgorithmIdentifier { rsaEncryption, NULL }`.
fn algorithm_identifier() -> Vec<u8> {
    let mut body = der::element(der::OBJECT_ID, RSA_ENCRYPTION);
    body.extend_from_slice(&[0x05, 0x00]);
    der::element(der::SEQUENCE, &body)
}

/// `number` as exactly `size` bytes, or `None` when it does not fit.
fn whole_block(number: &[u8], size: usize) -> Option<SecretBytes> {
    let number = if number.len() > size {
        der::unsigned(number)
    } else {
        number
    };
    let zeros = size.checked_sub(number.len())?;
    let mut block = SecretBytes::zeroed(size);
    block[zeros..].copy_from_slice(number);
    Some(block)
}
