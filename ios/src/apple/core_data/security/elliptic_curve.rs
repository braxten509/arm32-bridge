//! ECDSA over the NIST prime curves P-256, P-384 and P-521.
//!
//! Used by `super::certificate`, `super::identity`, and `crate::apple::core_data::security_key`.
//! Uses `super::{big_number, der}`.
//!
//! Points use projective coordinates and the complete addition formulas of Renes, Costello and
//! Batina (2015, algorithm 1), which also double and handle infinity, so multiplying by a secret
//! number takes the same steps whatever its bits are.
//!
//! Main parts, in order: object identifiers and curve constants, `Curve` and `Point`,
//! `PublicKey`, `PrivateKey`, and the private signature helpers.

use std::sync::OnceLock;

use super::big_number::{self, Modulus};
use super::der::{self, Reader};

/// `id-ecPublicKey` (1.2.840.10045.2.1).
pub const EC_PUBLIC_KEY: &[u8] = &[0x2a, 0x86, 0x48, 0xce, 0x3d, 0x02, 0x01];
/// `prime256v1` (1.2.840.10045.3.1.7).
const CURVE_256: &[u8] = &[0x2a, 0x86, 0x48, 0xce, 0x3d, 0x03, 0x01, 0x07];
/// `secp384r1` (1.3.132.0.34).
const CURVE_384: &[u8] = &[0x2b, 0x81, 0x04, 0x00, 0x22];
/// `secp521r1` (1.3.132.0.35).
const CURVE_521: &[u8] = &[0x2b, 0x81, 0x04, 0x00, 0x23];
/// The first byte of an uncompressed point (X9.63).
const UNCOMPRESSED: u8 = 4;

/// Field prime, constant term, generator, and group order, as hexadecimal.
struct Parameters {
    identifier: &'static [u8],
    prime: &'static str,
    constant_term: &'static str,
    generator_x: &'static str,
    generator_y: &'static str,
    order: &'static str,
}

const PARAMETERS: [Parameters; 3] = [
    Parameters {
        identifier: CURVE_256,
        prime: "ffffffff00000001000000000000000000000000ffffffffffffffffffffffff",
        constant_term: "5ac635d8aa3a93e7b3ebbd55769886bc651d06b0cc53b0f63bce3c3e27d2604b",
        generator_x: "6b17d1f2e12c4247f8bce6e563a440f277037d812deb33a0f4a13945d898c296",
        generator_y: "4fe342e2fe1a7f9b8ee7eb4a7c0f9e162bce33576b315ececbb6406837bf51f5",
        order: "ffffffff00000000ffffffffffffffffbce6faada7179e84f3b9cac2fc632551",
    },
    Parameters {
        identifier: CURVE_384,
        prime: "fffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffeffffffff0000000000000000ffffffff",
        constant_term: "b3312fa7e23ee7e4988e056be3f82d19181d9c6efe8141120314088f5013875ac656398d8a2ed19d2a85c8edd3ec2aef",
        generator_x: "aa87ca22be8b05378eb1c71ef320ad746e1d3b628ba79b9859f741e082542a385502f25dbf55296c3a545e3872760ab7",
        generator_y: "3617de4a96262c6f5d9e98bf9292dc29f8f41dbd289a147ce9da3113b5f0b8c00a60b1ce1d7e819d7a431d7c90ea0e5f",
        order: "ffffffffffffffffffffffffffffffffffffffffffffffffc7634d81f4372ddf581a0db248b0a77aecec196accc52973",
    },
    Parameters {
        identifier: CURVE_521,
        prime: "01ffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff",
        constant_term: "0051953eb9618e1c9a1f929a21a0b68540eea2da725b99b315f3b8b489918ef109e156193951ec7e937b1652c0bd3bb1bf073573df883d2c34f1ef451fd46b503f00",
        generator_x: "00c6858e06b70404e9cd9e3ecb662395b4429c648139053fb521f828af606b4d3dbaa14b5e77efe75928fe1dc127a2ffa8de3348b3c1856a429bf97e7e31c2e5bd66",
        generator_y: "011839296a789a3bc0045c8a5fb42c7d1bd998f54449579b446817afbd17273e662c97ee72995ef42640c550b9013fad0761353c7086a272c24088be94769fd16650",
        order: "01fffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffa51868783bf2f966b7fcc0148f709a5d03bb5c9b8899c47aebb6fb71e91386409",
    },
];

/// A point `(X : Y : Z)` with coordinates in Montgomery form.
#[derive(Clone)]
struct Point {
    x: Vec<u64>,
    y: Vec<u64>,
    z: Vec<u64>,
}

/// A curve `y^2 = x^3 - 3x + b` over a prime field.
pub struct Curve {
    identifier: &'static [u8],
    field: Modulus,
    order: Modulus,
    linear_term: Vec<u64>,
    constant_term: Vec<u64>,
    triple_constant: Vec<u64>,
    generator: Point,
}

impl Curve {
    /// Bytes in a coordinate.
    pub fn field_bytes(&self) -> usize {
        self.field.byte_length()
    }

    /// Curve key size in bits (256, 384, or 521).
    pub fn bits(&self) -> usize {
        self.field.bit_length()
    }

    /// Bytes in a group-order scalar (`r` or `s`).
    pub fn order_bytes(&self) -> usize {
        self.order.byte_length()
    }

    fn build(parameters: &Parameters) -> Option<Curve> {
        let field = Modulus::new(&hex(parameters.prime))?;
        let order = Modulus::new(&hex(parameters.order))?;
        let number = |text: &str| field.number(&hex(text)).map(|value| field.to_montgomery(&value));
        let mut three = field.zero();
        three[0] = 3;
        let linear_term = field.to_montgomery(&field.subtract(&field.zero(), &three));
        let constant_term = number(parameters.constant_term)?;
        let triple_constant = field.add(&field.add(&constant_term, &constant_term), &constant_term);
        let mut one = field.zero();
        one[0] = 1;
        let generator = Point {
            x: number(parameters.generator_x)?,
            y: number(parameters.generator_y)?,
            z: field.to_montgomery(&one),
        };
        Some(Curve {
            identifier: parameters.identifier,
            field,
            order,
            linear_term,
            constant_term,
            triple_constant,
            generator,
        })
    }

    fn infinity(&self) -> Point {
        let mut one = self.field.zero();
        one[0] = 1;
        Point {
            x: self.field.zero(),
            y: self.field.to_montgomery(&one),
            z: self.field.zero(),
        }
    }

    /// The complete addition of any two points, including equal ones and infinity.
    fn add(&self, first: &Point, second: &Point) -> Point {
        let field = &self.field;
        let times = |left: &[u64], right: &[u64]| field.montgomery_multiply(left, right);
        let plus = |left: &[u64], right: &[u64]| field.add(left, right);
        let minus = |left: &[u64], right: &[u64]| field.subtract(left, right);
        let product_x = times(&first.x, &second.x);
        let product_y = times(&first.y, &second.y);
        let product_z = times(&first.z, &second.z);
        let cross_x_y = minus(
            &times(&plus(&first.x, &first.y), &plus(&second.x, &second.y)),
            &plus(&product_x, &product_y),
        );
        let cross_x_z = minus(
            &times(&plus(&first.x, &first.z), &plus(&second.x, &second.z)),
            &plus(&product_x, &product_z),
        );
        let cross_y_z = minus(
            &times(&plus(&first.y, &first.z), &plus(&second.y, &second.z)),
            &plus(&product_y, &product_z),
        );
        let slope = plus(
            &times(&self.linear_term, &cross_x_z),
            &times(&self.triple_constant, &product_z),
        );
        let lower = minus(&product_y, &slope);
        let upper = plus(&product_y, &slope);
        let scaled_z = times(&self.linear_term, &product_z);
        let tangent = plus(&plus(&product_x, &plus(&product_x, &product_x)), &scaled_z);
        let other = plus(
            &times(&self.triple_constant, &cross_x_z),
            &times(&self.linear_term, &minus(&product_x, &scaled_z)),
        );
        Point {
            x: minus(&times(&cross_x_y, &lower), &times(&cross_y_z, &other)),
            y: plus(&times(&lower, &upper), &times(&tangent, &other)),
            z: plus(&times(&cross_y_z, &upper), &times(&cross_x_y, &tangent)),
        }
    }

    /// `scalar * point`, adding at every bit and keeping the sum only where the bit is set.
    fn multiply(&self, scalar: &[u8], point: &Point) -> Point {
        let mut result = self.infinity();
        for &byte in scalar {
            for bit in (0..8).rev() {
                result = self.add(&result, &result);
                let sum = self.add(&result, point);
                let mask = big_number::mask_of(u64::from(byte >> bit & 1));
                result = Point {
                    x: big_number::select(mask, &sum.x, &result.x),
                    y: big_number::select(mask, &sum.y, &result.y),
                    z: big_number::select(mask, &sum.z, &result.z),
                };
            }
        }
        result
    }

    /// The ordinary coordinates of a point, or `None` for infinity.
    fn affine(&self, point: &Point) -> Option<(Vec<u8>, Vec<u8>)> {
        let field = &self.field;
        let depth = field.leave_montgomery(&point.z);
        if big_number::is_zero(&depth) {
            return None;
        }
        let inverse = field.to_montgomery(&field.prime_inverse(&depth));
        let coordinate = |value: &[u64]| {
            let ordinary = field.leave_montgomery(&field.montgomery_multiply(value, &inverse));
            big_number::bytes_from(&ordinary, self.field_bytes())
        };
        Some((coordinate(&point.x), coordinate(&point.y)))
    }

    /// The point with these coordinates, when it lies on the curve.
    fn point(&self, x: &[u8], y: &[u8]) -> Option<Point> {
        let field = &self.field;
        let x = field.to_montgomery(&field.number(x)?);
        let y = field.to_montgomery(&field.number(y)?);
        let times = |left: &[u64], right: &[u64]| field.montgomery_multiply(left, right);
        let cube = times(&times(&x, &x), &x);
        let right = field.add(&field.add(&cube, &times(&self.linear_term, &x)), &self.constant_term);
        if !big_number::is_equal(&times(&y, &y), &right) {
            return None;
        }
        let mut one = field.zero();
        one[0] = 1;
        Some(Point {
            x,
            y,
            z: field.to_montgomery(&one),
        })
    }

    /// The leftmost bits of a digest, as many as the group order has, reduced by the order.
    fn digest_number(&self, digest: &[u8]) -> Vec<u64> {
        let bytes = self.order.byte_length();
        let mut value = digest[..digest.len().min(bytes)].to_vec();
        let extra = (value.len() * 8).saturating_sub(self.order.bit_length());
        if extra > 0 {
            let mut carry = 0;
            for byte in &mut value {
                let next = *byte << (8 - extra);
                *byte = *byte >> extra | carry;
                carry = next;
            }
        }
        self.order.reduce(&value)
    }
}

/// The curve named by a `SubjectPublicKeyInfo` or private key object identifier.
pub fn curve_named(identifier: &[u8]) -> Option<&'static Curve> {
    curves().iter().find(|curve| curve.identifier == identifier)
}

/// The curve for a given key bit size (256, 384, or 521).
pub fn curve_for_bits(bits: usize) -> Option<&'static Curve> {
    match bits {
        256 => curve_named(CURVE_256),
        384 => curve_named(CURVE_384),
        521 => curve_named(CURVE_521),
        _ => None,
    }
}

/// A point on a curve, checked when read.
#[derive(Clone)]
pub struct PublicKey {
    pub curve: &'static Curve,
    point: Point,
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
        let curve = curves()
            .iter()
            .find(|curve| bytes.len() == 1 + 2 * curve.field_bytes())?;
        PublicKey::on(curve, bytes)
    }

    /// Reads `04 X Y` on a given curve.
    pub fn on(curve: &'static Curve, bytes: &[u8]) -> Option<PublicKey> {
        if bytes.len() != 1 + 2 * curve.field_bytes() || bytes[0] != UNCOMPRESSED {
            return None;
        }
        let (x, y) = bytes[1..].split_at(curve.field_bytes());
        Some(PublicKey {
            curve,
            point: curve.point(x, y)?,
            encoded: bytes.to_vec(),
        })
    }

    /// Checks a raw concatenated `r || s` signature (`kSecKeyAlgorithmECDSASignatureRFC4754`).
    pub fn verify_raw(&self, digest: &[u8], signature: &[u8]) -> bool {
        let half = self.curve.order_bytes();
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
        let curve = self.curve;
        let order = &curve.order;
        let Some((first, second)) = signature_numbers(order, signature) else {
            return false;
        };
        let inverse = order.prime_inverse(&second);
        let factor = order.multiply(&curve.digest_number(digest), &inverse);
        let other = order.multiply(&first, &inverse);
        let factor = big_number::bytes_from(&factor, order.byte_length());
        let other = big_number::bytes_from(&other, order.byte_length());
        let sum = curve.add(
            &curve.multiply(&factor, &curve.generator),
            &curve.multiply(&other, &self.point),
        );
        curve.affine(&sum).is_some_and(|(x, _)| {
            let reduced = order.reduce(&x);
            big_number::is_equal(&reduced, &first)
        })
    }
}

/// A secret number with its public point.
pub struct PrivateKey {
    pub public: PublicKey,
    scalar: Vec<u8>,
}

impl PrivateKey {
    /// Builds a key from the secret number, computing the public point.
    pub fn from_scalar(curve: &'static Curve, scalar: &[u8]) -> Option<PrivateKey> {
        let number = curve.order.number(scalar)?;
        if big_number::is_zero(&number) {
            return None;
        }
        let scalar = big_number::bytes_from(&number, curve.order.byte_length());
        let point = curve.multiply(&scalar, &curve.generator);
        let (x, y) = curve.affine(&point)?;
        let encoded = [&[UNCOMPRESSED][..], &x, &y].concat();
        Some(PrivateKey {
            public: PublicKey { curve, point, encoded },
            scalar,
        })
    }

    /// Generates a fresh random EC private key on `curve`.
    pub fn generate(curve: &'static Curve, random: impl Fn(&mut [u8]) -> bool) -> Option<PrivateKey> {
        let length = curve.order.byte_length();
        let bit_length = curve.order.bit_length();
        loop {
            let mut bytes = vec![0u8; length];
            if !random(&mut bytes) {
                return None;
            }
            bytes[0] &= 0xff >> (length * 8 - bit_length);
            if let Some(key) = PrivateKey::from_scalar(curve, &bytes) {
                return Some(key);
            }
        }
    }

    /// Returns Apple's external form `04 X Y K` (X9.63 public point followed by scalar).
    pub fn to_x963(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(self.public.encoded.len() + self.scalar.len());
        out.extend_from_slice(&self.public.encoded);
        out.extend_from_slice(&self.scalar);
        out
    }

    /// Encodes this EC private key as PKCS#8 `PrivateKeyInfo` DER for OpenSSL/JSSE.
    pub fn to_pkcs8_der(&self) -> Vec<u8> {
        let mut sec1_body = der::unsigned_element(&[1]);
        sec1_body.extend(der::element(der::OCTET_STRING, &self.scalar));
        let mut public_bits = Vec::with_capacity(1 + self.public.encoded.len());
        public_bits.push(0);
        public_bits.extend_from_slice(&self.public.encoded);
        sec1_body.extend(der::element(
            der::CONTEXT_ONE,
            &der::element(der::BIT_STRING, &public_bits),
        ));
        let sec1 = der::element(der::SEQUENCE, &sec1_body);

        let mut algorithm = der::element(der::OBJECT_ID, EC_PUBLIC_KEY);
        algorithm.extend(der::element(der::OBJECT_ID, self.public.curve.identifier));

        let mut pkcs8 = der::unsigned_element(&[]);
        pkcs8.extend(der::element(der::SEQUENCE, &algorithm));
        pkcs8.extend(der::element(der::OCTET_STRING, &sec1));
        der::element(der::SEQUENCE, &pkcs8)
    }

    /// Reads Apple's external form `04 X Y K`, checking that the point belongs to `K`.
    pub fn from_x963(bytes: &[u8]) -> Option<PrivateKey> {
        let curve = curves()
            .iter()
            .find(|curve| bytes.len() == 1 + 2 * curve.field_bytes() + curve.order.byte_length())?;
        let (point, scalar) = bytes.split_at(1 + 2 * curve.field_bytes());
        let key = PrivateKey::from_scalar(curve, scalar)?;
        (key.public.encoded == point).then_some(key)
    }

    /// Reads a SEC1 `ECPrivateKey` or PKCS#8 `PrivateKeyInfo` wrapping one.
    pub fn from_der(bytes: &[u8]) -> Option<PrivateKey> {
        let mut reader = Reader::new(der::single(bytes, der::SEQUENCE)?);
        let version = der::unsigned(reader.expect(der::INTEGER)?);
        // PKCS#8 PrivateKeyInfo: version = 0, AlgorithmIdentifier { ecPublicKey, curveOid }, OCTET STRING { ECPrivateKey }.
        if version.is_empty() && reader.peek_tag() == Some(der::SEQUENCE) {
            let mut algorithm = Reader::new(reader.expect(der::SEQUENCE)?);
            if algorithm.expect(der::OBJECT_ID)? != EC_PUBLIC_KEY {
                return None;
            }
            let outer_curve = curve_named(algorithm.expect(der::OBJECT_ID)?)?;
            let inner = reader.expect(der::OCTET_STRING)?;
            return parse_sec1_private(inner, Some(outer_curve));
        }
        parse_sec1_private(bytes, None)
    }

    /// Signs `digest` as DER `{ r, s }`; `random` fills a buffer and says whether it could.
    pub fn sign(&self, digest: &[u8], random: impl Fn(&mut [u8]) -> bool) -> Option<Vec<u8>> {
        let (first, second) = self.sign_pair(digest, random)?;
        let mut body = der::unsigned_element(&first);
        body.extend(der::unsigned_element(&second));
        Some(der::element(der::SEQUENCE, &body))
    }

    /// Signs `digest` as raw concatenated `r || s` (`kSecPaddingSigRaw`), each `order_bytes()` long.
    pub fn sign_raw(&self, digest: &[u8], random: impl Fn(&mut [u8]) -> bool) -> Option<Vec<u8>> {
        let (mut first, second) = self.sign_pair(digest, random)?;
        first.extend_from_slice(&second);
        Some(first)
    }

    /// Produces big-endian `(r, s)`, each zero-padded to `order_bytes()`.
    fn sign_pair(&self, digest: &[u8], random: impl Fn(&mut [u8]) -> bool) -> Option<(Vec<u8>, Vec<u8>)> {
        let curve = self.public.curve;
        let order = &curve.order;
        let length = order.byte_length();
        let message = curve.digest_number(digest);
        let secret = order.number(&self.scalar)?;
        loop {
            let mut bytes = vec![0u8; length];
            if !random(&mut bytes) {
                return None;
            }
            bytes[0] &= 0xff >> (length * 8 - order.bit_length());
            // Rejection keeps the nonce uniform; a rejected value is never used.
            let Some(nonce) = order.number(&bytes).filter(|nonce| !big_number::is_zero(nonce)) else {
                continue;
            };
            let Some((x, _)) = curve.affine(&curve.multiply(&bytes, &curve.generator)) else {
                continue;
            };
            let first = order.reduce(&x);
            let sum = order.add(&message, &order.multiply(&first, &secret));
            let second = order.multiply(&order.prime_inverse(&nonce), &sum);
            if big_number::is_zero(&first) || big_number::is_zero(&second) {
                continue;
            }
            return Some((
                big_number::bytes_from(&first, length),
                big_number::bytes_from(&second, length),
            ));
        }
    }
}

fn parse_sec1_private(bytes: &[u8], inherited_curve: Option<&'static Curve>) -> Option<PrivateKey> {
    let mut reader = Reader::new(der::single(bytes, der::SEQUENCE)?);
    if der::unsigned(reader.expect(der::INTEGER)?) != [1] {
        return None;
    }
    let scalar = reader.expect(der::OCTET_STRING)?;
    let named_curve = reader
        .optional(der::CONTEXT_ZERO)
        .and_then(|body| der::single(body, der::OBJECT_ID))
        .and_then(curve_named);
    let curve = named_curve.or(inherited_curve).or_else(|| {
        curves()
            .iter()
            .find(|candidate| candidate.order.byte_length() == scalar.len())
    })?;
    let key = PrivateKey::from_scalar(curve, scalar)?;
    if let Some(public_bits) = reader
        .optional(der::CONTEXT_ONE)
        .and_then(|body| der::single(body, der::BIT_STRING))
    {
        if public_bits.first() != Some(&0) || public_bits[1..] != key.public.encoded[..] {
            return None;
        }
    }
    Some(key)
}

fn curves() -> &'static [Curve] {
    static CURVES: OnceLock<Vec<Curve>> = OnceLock::new();
    CURVES.get_or_init(|| PARAMETERS.iter().filter_map(Curve::build).collect())
}

/// Reads `{ r, s }`, both in `1..order`.
fn signature_numbers(order: &Modulus, signature: &[u8]) -> Option<(Vec<u64>, Vec<u64>)> {
    let mut reader = Reader::new(der::single(signature, der::SEQUENCE)?);
    let mut number = || {
        let body = reader.expect(der::INTEGER)?;
        if body.first().is_none_or(|&byte| byte & 0x80 != 0) {
            return None;
        }
        order.number(body).filter(|value| !big_number::is_zero(value))
    };
    let pair = (number()?, number()?);
    reader.is_empty().then_some(pair)
}

fn hex(text: &str) -> Vec<u8> {
    (0..text.len())
        .step_by(2)
        .filter_map(|i| u8::from_str_radix(&text[i..i + 2], 16).ok())
        .collect()
}
