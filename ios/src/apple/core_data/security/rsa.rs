//! RSA keys and their raw operations (PKCS#1).
//!
//! Used by `super::rsa_padding`, `super::certificate`, `super::identity`, and
//! `crate::apple::core_data::security_key`. Uses `super::{big_number, der}`.
//!
//! The private operation runs in constant time over the key, uses the Chinese remainder theorem,
//! and checks its own answer with the public exponent before handing it out.
//!
//! Main parts, in order: object identifiers, `PublicKey`, then `PrivateKey`.

use super::big_number::{self, Modulus};
use super::der::{self, Reader};

/// `rsaEncryption` (1.2.840.113549.1.1.1).
pub const RSA_ENCRYPTION: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x01, 0x01];
/// `id-RSASSA-PSS` (1.2.840.113549.1.1.10).
pub const RSA_PSS: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x01, 0x0a];
/// The largest modulus accepted, in bytes (8192 bits).
const MAXIMUM_MODULUS_BYTES: usize = 1024;

/// An RSA public key.
#[derive(Clone)]
pub struct PublicKey {
    modulus: Modulus,
    exponent: Vec<u8>,
}

impl PublicKey {
    pub fn new(modulus: &[u8], exponent: &[u8]) -> Option<PublicKey> {
        let (modulus, exponent) = (der::unsigned(modulus), der::unsigned(exponent));
        if modulus.len() > MAXIMUM_MODULUS_BYTES || exponent.is_empty() || exponent.len() > modulus.len() {
            return None;
        }
        Some(PublicKey {
            modulus: Modulus::new(modulus)?,
            exponent: exponent.to_vec(),
        })
    }

    /// Parses a PKCS#1 `RSAPublicKey` or an X.509 `SubjectPublicKeyInfo` containing one.
    pub fn from_der(bytes: &[u8]) -> Option<PublicKey> {
        let mut reader = Reader::new(der::single(bytes, der::SEQUENCE)?);
        let first = reader.read()?;
        match first.tag {
            // { algorithm, BIT STRING { RSAPublicKey } }
            der::SEQUENCE => {
                let algorithm = Reader::new(first.body).expect(der::OBJECT_ID)?;
                let bits = reader.expect(der::BIT_STRING)?;
                let known = algorithm == RSA_ENCRYPTION || algorithm == RSA_PSS;
                (known && bits.first() == Some(&0)).then(|| PublicKey::from_der(&bits[1..]))?
            }
            // { modulus, exponent }
            der::INTEGER => {
                let exponent = reader.expect(der::INTEGER)?;
                PublicKey::new(first.body, exponent)
            }
            _ => None,
        }
    }

    /// The modulus length in bytes (`SecKeyGetBlockSize`), which is also a signature's length.
    pub fn block_size(&self) -> usize {
        self.modulus.byte_length()
    }

    pub fn bits(&self) -> usize {
        self.modulus.bit_length()
    }

    /// Computes `input ^ exponent mod modulus` as big-endian bytes of the key's length.
    ///
    /// Returns `None` when the input is not strictly below the modulus.
    pub fn raw(&self, input: &[u8]) -> Option<Vec<u8>> {
        let value = self.modulus.number(input)?;
        let result = self.modulus.power(&value, &self.exponent);
        Some(big_number::bytes_from(&result, self.block_size()))
    }

    /// The PKCS#1 `RSAPublicKey` encoding.
    pub fn to_der(&self) -> Vec<u8> {
        let mut body = der::unsigned_element(&self.modulus.bytes());
        body.extend(der::unsigned_element(&self.exponent));
        der::element(der::SEQUENCE, &body)
    }

    /// Reports whether two RSA public keys have the exact same modulus and public exponent.
    pub fn is_same(&self, other: &PublicKey) -> bool {
        self.modulus.bytes() == other.modulus.bytes() && self.exponent == other.exponent
    }
}

/// An RSA private key with its two primes.
pub struct PrivateKey {
    pub public: PublicKey,
    private_exponent: Vec<u8>,
    prime_first: Modulus,
    prime_second: Modulus,
    exponent_first: Vec<u8>,
    exponent_second: Vec<u8>,
    /// The inverse of the second prime modulo the first.
    coefficient: Vec<u64>,
    coefficient_bytes: Vec<u8>,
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
            return PrivateKey::from_pkcs1_der(inner);
        }
        PrivateKey::from_pkcs1_fields(&mut reader)
    }

    fn from_pkcs1_der(bytes: &[u8]) -> Option<PrivateKey> {
        let mut reader = Reader::new(der::single(bytes, der::SEQUENCE)?);
        if !der::unsigned(reader.expect(der::INTEGER)?).is_empty() {
            return None;
        }
        PrivateKey::from_pkcs1_fields(&mut reader)
    }

    fn from_pkcs1_fields(reader: &mut Reader<'_>) -> Option<PrivateKey> {
        let mut fields = [&[][..]; 8];
        for field in &mut fields {
            *field = der::unsigned(reader.expect(der::INTEGER)?);
        }
        let [modulus, public_exponent, private_exponent, first, second, exponent_first, exponent_second, coefficient] =
            fields;
        let public = PublicKey::new(modulus, public_exponent)?;
        let prime_first = Modulus::new(first)?;
        let prime_second = Modulus::new(second)?;
        let product = big_number::multiply_add(
            &big_number::limbs_from(first, first.len().div_ceil(8)),
            &big_number::limbs_from(second, second.len().div_ceil(8)),
            &[],
        );
        if big_number::bytes_from(&product, public.block_size()) != public.modulus.bytes()
            || product
                .iter()
                .skip(public.block_size().div_ceil(8))
                .any(|&limb| limb != 0)
        {
            return None;
        }
        let coefficient_limbs = prime_first.number(coefficient)?;
        Some(PrivateKey {
            public,
            private_exponent: private_exponent.to_vec(),
            exponent_first: exponent_first.to_vec(),
            exponent_second: exponent_second.to_vec(),
            coefficient: coefficient_limbs,
            coefficient_bytes: coefficient.to_vec(),
            prime_first,
            prime_second,
        })
    }

    /// Encodes this private key as PKCS#1 `RSAPrivateKey` DER.
    pub fn to_pkcs1_der(&self) -> Vec<u8> {
        let mut body = der::unsigned_element(&[]);
        body.extend(der::unsigned_element(&self.public.modulus.bytes()));
        body.extend(der::unsigned_element(&self.public.exponent));
        body.extend(der::unsigned_element(&self.private_exponent));
        body.extend(der::unsigned_element(&self.prime_first.bytes()));
        body.extend(der::unsigned_element(&self.prime_second.bytes()));
        body.extend(der::unsigned_element(&self.exponent_first));
        body.extend(der::unsigned_element(&self.exponent_second));
        body.extend(der::unsigned_element(&self.coefficient_bytes));
        der::element(der::SEQUENCE, &body)
    }

    /// Encodes this private key as PKCS#8 `PrivateKeyInfo` DER.
    pub fn to_pkcs8_der(&self) -> Vec<u8> {
        let pkcs1 = self.to_pkcs1_der();
        let mut algorithm = der::element(der::OBJECT_ID, RSA_ENCRYPTION);
        algorithm.extend_from_slice(&[0x05, 0x00]);
        let mut body = der::unsigned_element(&[]);
        body.extend(der::element(der::SEQUENCE, &algorithm));
        body.extend(der::element(der::OCTET_STRING, &pkcs1));
        der::element(der::SEQUENCE, &body)
    }

    /// Computes `input ^ private exponent mod modulus`; `None` for input out of range or a bad key.
    pub fn raw(&self, input: &[u8]) -> Option<Vec<u8>> {
        let modulus = &self.public.modulus;
        modulus.number(input)?;
        let first = &self.prime_first;
        let second = &self.prime_second;
        let first_part = first.power(&first.reduce(input), &self.exponent_first);
        let second_part = second.power(&second.reduce(input), &self.exponent_second);
        let second_bytes = big_number::bytes_from(&second_part, second.byte_length());
        let difference = first.subtract(&first_part, &first.reduce(&second_bytes));
        let factor = first.multiply(&self.coefficient, &difference);
        let second_prime = big_number::limbs_from(&second.bytes(), second.byte_length().div_ceil(8));
        let combined = big_number::multiply_add(&factor, &second_prime, &second_part);
        let out = big_number::bytes_from(&combined, self.public.block_size());
        let checked = self.public.raw(&out)?;
        let expected = big_number::bytes_from(&modulus.number(input)?, self.public.block_size());
        (checked == expected).then_some(out)
    }
}
