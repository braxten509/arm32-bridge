//! X.509 certificate parsing, hostname matching, and cryptographic signature verification.
//!
//! Used by `super::trust` for chain building and trust evaluation, and by `super::pkcs12`
//! to pair imported private keys with their matching certificates.
//!
//! Uses `crate::apple::core_data::crypto::Hash` and `super::{der, elliptic_curve, rsa,
//! rsa_padding}`. Unrecognized signature algorithms or unknown critical extensions are never
//! accepted during verification.
//!
//! Main parts, in order: OID and key-usage constants, `SubjectPublicKey` and `Certificate`
//! types, public parsing and verification methods, and private DER/extension/time helpers.

use std::net::IpAddr;

use crate::apple::core_data::crypto::Hash;

use super::der::{self, Element, Reader};
use super::{elliptic_curve, rsa, rsa_padding};

/// `id-at-commonName` (2.5.4.3).
const OID_COMMON_NAME: &[u8] = &[0x55, 0x04, 0x03];
/// `id-ce-keyUsage` (2.5.29.15).
const OID_KEY_USAGE: &[u8] = &[0x55, 0x1d, 0x0f];
/// `id-ce-subjectAltName` (2.5.29.17).
const OID_SUBJECT_ALT_NAME: &[u8] = &[0x55, 0x1d, 0x11];
/// `id-ce-basicConstraints` (2.5.29.19).
const OID_BASIC_CONSTRAINTS: &[u8] = &[0x55, 0x1d, 0x13];
/// `id-ce-nameConstraints` (2.5.29.30).
const OID_NAME_CONSTRAINTS: &[u8] = &[0x55, 0x1d, 0x1e];
/// `id-ce-certificatePolicies` (2.5.29.32).
const OID_CERTIFICATE_POLICIES: &[u8] = &[0x55, 0x1d, 0x20];
/// `id-ce-policyMappings` (2.5.29.33).
const OID_POLICY_MAPPINGS: &[u8] = &[0x55, 0x1d, 0x21];
/// `id-ce-policyConstraints` (2.5.29.36).
const OID_POLICY_CONSTRAINTS: &[u8] = &[0x55, 0x1d, 0x24];
/// `id-ce-extKeyUsage` (2.5.29.37).
const OID_EXT_KEY_USAGE: &[u8] = &[0x55, 0x1d, 0x25];
/// `id-ce-inhibitAnyPolicy` (2.5.29.54).
const OID_INHIBIT_ANY_POLICY: &[u8] = &[0x55, 0x1d, 0x36];
/// `id-kp-serverAuth` (1.3.6.1.5.5.7.3.1).
pub const OID_SERVER_AUTH: &[u8] = &[0x2b, 0x06, 0x01, 0x05, 0x05, 0x07, 0x03, 0x01];
/// `id-kp-clientAuth` (1.3.6.1.5.5.7.3.2).
pub const OID_CLIENT_AUTH: &[u8] = &[0x2b, 0x06, 0x01, 0x05, 0x05, 0x07, 0x03, 0x02];

/// RSA signature algorithm OIDs.
const OID_SHA1_RSA: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x01, 0x05];
const OID_SHA256_RSA: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x01, 0x0b];
const OID_SHA384_RSA: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x01, 0x0c];
const OID_SHA512_RSA: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x01, 0x0d];
const OID_SHA224_RSA: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x01, 0x0e];
const OID_MGF1: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x01, 0x08];

/// ECDSA signature algorithm OIDs.
const OID_ECDSA_SHA1: &[u8] = &[0x2a, 0x86, 0x48, 0xce, 0x3d, 0x04, 0x01];
const OID_ECDSA_SHA224: &[u8] = &[0x2a, 0x86, 0x48, 0xce, 0x3d, 0x04, 0x03, 0x01];
const OID_ECDSA_SHA256: &[u8] = &[0x2a, 0x86, 0x48, 0xce, 0x3d, 0x04, 0x03, 0x02];
const OID_ECDSA_SHA384: &[u8] = &[0x2a, 0x86, 0x48, 0xce, 0x3d, 0x04, 0x03, 0x03];
const OID_ECDSA_SHA512: &[u8] = &[0x2a, 0x86, 0x48, 0xce, 0x3d, 0x04, 0x03, 0x04];

/// Hash OIDs used inside `RSASSA-PSS-params`.
const OID_HASH_SHA1: &[u8] = &[0x2b, 0x0e, 0x03, 0x02, 0x1a];
const OID_HASH_SHA256: &[u8] = &[0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x02, 0x01];
const OID_HASH_SHA384: &[u8] = &[0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x02, 0x02];
const OID_HASH_SHA512: &[u8] = &[0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x02, 0x03];
const OID_HASH_SHA224: &[u8] = &[0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x02, 0x04];

/// `keyCertSign` bit inside the X.509 `KeyUsage` bit string (bit 5).
pub const KEY_USAGE_CERT_SIGN: u16 = 1 << 5;
const DEFAULT_PSS_SALT_LENGTH: usize = 20;
const SECONDS_PER_DAY: i64 = 86_400;
const SECONDS_PER_HOUR: i64 = 3_600;
const SECONDS_PER_MINUTE: i64 = 60;
const CONTEXT_TWO: u8 = 0xa2;

/// Public key extracted from an X.509 certificate's `SubjectPublicKeyInfo`.
pub enum SubjectPublicKey {
    Rsa(rsa::PublicKey),
    Ec(elliptic_curve::PublicKey),
    Unsupported,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SignatureAlgorithm {
    RsaPkcs1(Hash),
    RsaPss {
        hash: Hash,
        mgf_hash: Hash,
        salt_length: usize,
    },
    Ecdsa(Hash),
    Unknown,
}

/// Parsed X.509 certificate fields needed for key extraction and chain verification.
pub struct Certificate {
    pub raw: Vec<u8>,
    tbs_raw: Vec<u8>,
    pub version: u8,
    pub issuer_raw: Vec<u8>,
    pub subject_raw: Vec<u8>,
    pub common_names: Vec<String>,
    pub not_before: i64,
    pub not_after: i64,
    pub spki_raw: Vec<u8>,
    pub public_key: SubjectPublicKey,
    pub is_ca: bool,
    pub path_len_constraint: Option<usize>,
    pub key_usage: Option<u16>,
    pub ext_key_usage: Vec<Vec<u8>>,
    pub san_dns_names: Vec<String>,
    pub san_ip_addresses: Vec<Vec<u8>>,
    pub name_constraints_raw: Option<Vec<u8>>,
    pub has_unknown_critical_extension: bool,
    tbs_algorithm: SignatureAlgorithm,
    outer_algorithm: SignatureAlgorithm,
    signature_bits: Vec<u8>,
}

impl Certificate {
    /// Parses a DER-encoded X.509 certificate.
    pub fn from_der(bytes: &[u8]) -> Option<Certificate> {
        let mut outer = Reader::new(der::single(bytes, der::SEQUENCE)?);
        let tbs_element = outer.read()?;
        if tbs_element.tag != der::SEQUENCE {
            return None;
        }
        let outer_algorithm = parse_signature_algorithm(outer.expect(der::SEQUENCE)?);
        let signature_field = outer.expect(der::BIT_STRING)?;
        if signature_field.first() != Some(&0) || !outer.is_empty() {
            return None;
        }
        let signature_bits = signature_field[1..].to_vec();

        let mut tbs = Reader::new(tbs_element.body);
        let version = if let Some(version_box) = tbs.optional(der::CONTEXT_ZERO) {
            let number = der::unsigned(der::single(version_box, der::INTEGER)?);
            if number.len() > 1 {
                return None;
            }
            number.first().copied().unwrap_or(0)
        } else {
            0
        };
        // Serial number.
        tbs.expect(der::INTEGER)?;
        let tbs_algorithm = parse_signature_algorithm(tbs.expect(der::SEQUENCE)?);
        let issuer = tbs.read()?;
        if issuer.tag != der::SEQUENCE {
            return None;
        }
        let mut validity = Reader::new(tbs.expect(der::SEQUENCE)?);
        let not_before = parse_time(validity.read()?)?;
        let not_after = parse_time(validity.read()?)?;
        if !validity.is_empty() {
            return None;
        }
        let subject = tbs.read()?;
        if subject.tag != der::SEQUENCE {
            return None;
        }
        let common_names = extract_common_names(subject.body);
        let spki = tbs.read()?;
        if spki.tag != der::SEQUENCE {
            return None;
        }
        let public_key = parse_subject_public_key(spki.full);

        // Optional issuerUniqueID [1] (0x81) and subjectUniqueID [2] (0x82).
        let _ = tbs.optional(0x81);
        let _ = tbs.optional(0x82);

        let mut extensions = ParsedExtensions::default();
        if let Some(extensions_box) = tbs.optional(der::CONTEXT_THREE) {
            parse_extensions(extensions_box, &mut extensions)?;
        }
        if !tbs.is_empty() {
            return None;
        }

        Some(Certificate {
            raw: bytes.to_vec(),
            tbs_raw: tbs_element.full.to_vec(),
            version,
            issuer_raw: issuer.full.to_vec(),
            subject_raw: subject.full.to_vec(),
            common_names,
            not_before,
            not_after,
            spki_raw: spki.full.to_vec(),
            public_key,
            is_ca: extensions.is_ca,
            path_len_constraint: extensions.path_len_constraint,
            key_usage: extensions.key_usage,
            ext_key_usage: extensions.ext_key_usage,
            san_dns_names: extensions.san_dns_names,
            san_ip_addresses: extensions.san_ip_addresses,
            name_constraints_raw: extensions.name_constraints_raw,
            has_unknown_critical_extension: extensions.has_unknown_critical,
            tbs_algorithm,
            outer_algorithm,
            signature_bits,
        })
    }

    /// Reports whether this certificate's validity period includes `unix_seconds`.
    pub fn is_valid_at(&self, unix_seconds: i64) -> bool {
        unix_seconds >= self.not_before && unix_seconds <= self.not_after
    }

    /// Reports whether this certificate's signature verifies under `issuer`'s public key.
    pub fn verify_signed_by(&self, issuer: &Certificate) -> bool {
        if self.tbs_algorithm != self.outer_algorithm {
            return false;
        }
        match (self.outer_algorithm, &issuer.public_key) {
            (SignatureAlgorithm::RsaPkcs1(hash), SubjectPublicKey::Rsa(public_key)) => {
                if self.signature_bits.len() != public_key.block_size() {
                    return false;
                }
                let Some(opened) = public_key.raw(&self.signature_bits) else {
                    return false;
                };
                let info = rsa_padding::digest_info(hash, &hash.digest(&self.tbs_raw));
                let Some(expected) = rsa_padding::signature_block(&info, public_key.block_size()) else {
                    return false;
                };
                opened == expected
            }
            (
                SignatureAlgorithm::RsaPss {
                    hash,
                    mgf_hash,
                    salt_length,
                },
                SubjectPublicKey::Rsa(public_key),
            ) => {
                if hash != mgf_hash || self.signature_bits.len() != public_key.block_size() {
                    return false;
                }
                let Some(opened) = public_key.raw(&self.signature_bits) else {
                    return false;
                };
                let digest = hash.digest(&self.tbs_raw);
                rsa_padding::pss_matches(hash, &digest, &opened, public_key.bits(), salt_length)
            }
            (SignatureAlgorithm::Ecdsa(hash), SubjectPublicKey::Ec(public_key)) => {
                let digest = hash.digest(&self.tbs_raw);
                public_key.verify(&digest, &self.signature_bits)
            }
            _ => false,
        }
    }

    /// Reports whether this certificate matches `hostname` under RFC 6125 / Apple SSL rules.
    pub fn matches_hostname(&self, hostname: &str) -> bool {
        let has_san = !self.san_dns_names.is_empty() || !self.san_ip_addresses.is_empty();
        if let Ok(address) = hostname.parse::<IpAddr>() {
            let octets: Vec<u8> = match address {
                IpAddr::V4(ipv4) => ipv4.octets().to_vec(),
                IpAddr::V6(ipv6) => ipv6.octets().to_vec(),
            };
            return self.san_ip_addresses.iter().any(|candidate| candidate == &octets);
        }
        if has_san {
            self.san_dns_names
                .iter()
                .any(|pattern| dns_name_matches(pattern, hostname))
        } else {
            self.common_names
                .iter()
                .any(|pattern| dns_name_matches(pattern, hostname))
        }
    }

    /// Reports whether this certificate permits signing subordinate certificates.
    pub fn can_sign_certificates(&self) -> bool {
        if self.version >= 2 && !self.is_ca {
            return false;
        }
        self.key_usage.is_none_or(|bits| bits & KEY_USAGE_CERT_SIGN != 0)
    }

    /// Reports whether this certificate permits the given Extended Key Usage OID when EKU is present.
    pub fn allows_extended_usage(&self, usage_oid: &[u8]) -> bool {
        self.ext_key_usage.is_empty() || self.ext_key_usage.iter().any(|oid| oid == usage_oid)
    }
}

#[derive(Default)]
struct ParsedExtensions {
    is_ca: bool,
    path_len_constraint: Option<usize>,
    key_usage: Option<u16>,
    ext_key_usage: Vec<Vec<u8>>,
    san_dns_names: Vec<String>,
    san_ip_addresses: Vec<Vec<u8>>,
    name_constraints_raw: Option<Vec<u8>>,
    has_unknown_critical: bool,
}

fn parse_subject_public_key(spki_der: &[u8]) -> SubjectPublicKey {
    if let Some(rsa_key) = rsa::PublicKey::from_der(spki_der) {
        SubjectPublicKey::Rsa(rsa_key)
    } else if let Some(ec_key) = elliptic_curve::PublicKey::from_spki(spki_der) {
        SubjectPublicKey::Ec(ec_key)
    } else {
        SubjectPublicKey::Unsupported
    }
}

fn parse_signature_algorithm(body: &[u8]) -> SignatureAlgorithm {
    let mut reader = Reader::new(body);
    let Some(identifier) = reader.expect(der::OBJECT_ID) else {
        return SignatureAlgorithm::Unknown;
    };
    match identifier {
        OID_SHA1_RSA => SignatureAlgorithm::RsaPkcs1(Hash::Sha1),
        OID_SHA224_RSA => SignatureAlgorithm::RsaPkcs1(Hash::Sha224),
        OID_SHA256_RSA => SignatureAlgorithm::RsaPkcs1(Hash::Sha256),
        OID_SHA384_RSA => SignatureAlgorithm::RsaPkcs1(Hash::Sha384),
        OID_SHA512_RSA => SignatureAlgorithm::RsaPkcs1(Hash::Sha512),
        OID_ECDSA_SHA1 => SignatureAlgorithm::Ecdsa(Hash::Sha1),
        OID_ECDSA_SHA224 => SignatureAlgorithm::Ecdsa(Hash::Sha224),
        OID_ECDSA_SHA256 => SignatureAlgorithm::Ecdsa(Hash::Sha256),
        OID_ECDSA_SHA384 => SignatureAlgorithm::Ecdsa(Hash::Sha384),
        OID_ECDSA_SHA512 => SignatureAlgorithm::Ecdsa(Hash::Sha512),
        identifier if identifier == rsa::RSA_PSS => parse_pss_parameters(&mut reader),
        _ => SignatureAlgorithm::Unknown,
    }
}

fn parse_pss_parameters(reader: &mut Reader<'_>) -> SignatureAlgorithm {
    let mut hash = Hash::Sha1;
    let mut mgf_hash = Hash::Sha1;
    let mut salt_length = DEFAULT_PSS_SALT_LENGTH;
    if let Some(sequence) = reader.optional(der::SEQUENCE) {
        let mut inner = Reader::new(sequence);
        if let Some(hash_box) = inner.optional(der::CONTEXT_ZERO) {
            let Some(parsed) = parse_hash_algorithm_box(hash_box) else {
                return SignatureAlgorithm::Unknown;
            };
            hash = parsed;
        }
        if let Some(mgf_box) = inner.optional(der::CONTEXT_ONE) {
            let Some(mgf_seq) = der::single(mgf_box, der::SEQUENCE) else {
                return SignatureAlgorithm::Unknown;
            };
            let mut mgf = Reader::new(mgf_seq);
            if mgf.expect(der::OBJECT_ID) != Some(OID_MGF1) {
                return SignatureAlgorithm::Unknown;
            }
            let Some(inner_hash_seq) = mgf.expect(der::SEQUENCE) else {
                return SignatureAlgorithm::Unknown;
            };
            let Some(parsed) = parse_hash_oid_sequence(inner_hash_seq) else {
                return SignatureAlgorithm::Unknown;
            };
            mgf_hash = parsed;
        }
        if let Some(salt_box) = inner.optional(CONTEXT_TWO) {
            let Some(salt_bytes) = der::single(salt_box, der::INTEGER) else {
                return SignatureAlgorithm::Unknown;
            };
            let Some(parsed) = parse_small_usize(salt_bytes) else {
                return SignatureAlgorithm::Unknown;
            };
            salt_length = parsed;
        }
        if let Some(trailer_box) = inner.optional(der::CONTEXT_THREE) {
            if der::single(trailer_box, der::INTEGER).map(der::unsigned) != Some(&[1]) {
                return SignatureAlgorithm::Unknown;
            }
        }
        if !inner.is_empty() {
            return SignatureAlgorithm::Unknown;
        }
    }
    SignatureAlgorithm::RsaPss {
        hash,
        mgf_hash,
        salt_length,
    }
}

fn parse_hash_algorithm_box(box_body: &[u8]) -> Option<Hash> {
    parse_hash_oid_sequence(der::single(box_body, der::SEQUENCE)?)
}

fn parse_hash_oid_sequence(sequence: &[u8]) -> Option<Hash> {
    let oid = Reader::new(sequence).expect(der::OBJECT_ID)?;
    match oid {
        OID_HASH_SHA1 => Some(Hash::Sha1),
        OID_HASH_SHA224 => Some(Hash::Sha224),
        OID_HASH_SHA256 => Some(Hash::Sha256),
        OID_HASH_SHA384 => Some(Hash::Sha384),
        OID_HASH_SHA512 => Some(Hash::Sha512),
        _ => None,
    }
}

fn parse_extensions(box_body: &[u8], out: &mut ParsedExtensions) -> Option<()> {
    let mut list = Reader::new(der::single(box_body, der::SEQUENCE)?);
    while !list.is_empty() {
        let mut extension = Reader::new(list.expect(der::SEQUENCE)?);
        let oid = extension.expect(der::OBJECT_ID)?;
        let critical = extension
            .optional(der::BOOLEAN)
            .is_some_and(|flag| flag.first().copied().unwrap_or(0) != 0);
        let value = extension.expect(der::OCTET_STRING)?;
        if !extension.is_empty() {
            return None;
        }
        match oid {
            OID_BASIC_CONSTRAINTS => parse_basic_constraints(value, out)?,
            OID_KEY_USAGE => parse_key_usage(value, out)?,
            OID_EXT_KEY_USAGE => parse_ext_key_usage(value, out)?,
            OID_SUBJECT_ALT_NAME => parse_subject_alt_name(value, out)?,
            OID_NAME_CONSTRAINTS => out.name_constraints_raw = Some(value.to_vec()),
            OID_CERTIFICATE_POLICIES | OID_POLICY_MAPPINGS | OID_POLICY_CONSTRAINTS | OID_INHIBIT_ANY_POLICY => {}
            _ if critical => out.has_unknown_critical = true,
            _ => {}
        }
    }
    Some(())
}

fn parse_basic_constraints(value: &[u8], out: &mut ParsedExtensions) -> Option<()> {
    let mut reader = Reader::new(der::single(value, der::SEQUENCE)?);
    if let Some(flag) = reader.optional(der::BOOLEAN) {
        out.is_ca = flag.first().copied().unwrap_or(0) != 0;
    }
    if let Some(limit) = reader.optional(der::INTEGER) {
        out.path_len_constraint = Some(parse_small_usize(limit)?);
    }
    reader.is_empty().then_some(())
}

fn parse_key_usage(value: &[u8], out: &mut ParsedExtensions) -> Option<()> {
    let bits = der::single(value, der::BIT_STRING)?;
    let (&unused, bytes) = bits.split_first()?;
    if unused > 7 {
        return None;
    }
    let total_bits = bytes.len().saturating_mul(8).saturating_sub(usize::from(unused));
    let mut mask = 0u16;
    for bit_index in 0..total_bits.min(16) {
        if (bytes[bit_index / 8] >> (7 - (bit_index % 8))) & 1 != 0 {
            mask |= 1 << bit_index;
        }
    }
    out.key_usage = Some(mask);
    Some(())
}

fn parse_ext_key_usage(value: &[u8], out: &mut ParsedExtensions) -> Option<()> {
    let mut reader = Reader::new(der::single(value, der::SEQUENCE)?);
    while !reader.is_empty() {
        out.ext_key_usage.push(reader.expect(der::OBJECT_ID)?.to_vec());
    }
    Some(())
}

fn parse_subject_alt_name(value: &[u8], out: &mut ParsedExtensions) -> Option<()> {
    let mut reader = Reader::new(der::single(value, der::SEQUENCE)?);
    while !reader.is_empty() {
        let entry = reader.read()?;
        if entry.tag == der::IMPLICIT_TWO {
            if let Ok(name) = std::str::from_utf8(entry.body) {
                out.san_dns_names.push(name.to_string());
            }
        } else if entry.tag == der::IMPLICIT_SEVEN && (entry.body.len() == 4 || entry.body.len() == 16) {
            out.san_ip_addresses.push(entry.body.to_vec());
        }
    }
    Some(())
}

fn extract_common_names(subject_body: &[u8]) -> Vec<String> {
    let mut names = Vec::new();
    let mut rdn_list = Reader::new(subject_body);
    while let Some(rdn_set) = rdn_list.optional(der::SET) {
        let mut set_reader = Reader::new(rdn_set);
        while let Some(pair) = set_reader.optional(der::SEQUENCE) {
            let mut fields = Reader::new(pair);
            if fields.expect(der::OBJECT_ID) == Some(OID_COMMON_NAME) {
                if let Some(value) = fields.read() {
                    let decoded = if value.tag == der::BMP_STRING {
                        der::decode_bmp_string(value.body)
                    } else {
                        std::str::from_utf8(value.body).ok().map(String::from)
                    };
                    if let Some(text) = decoded {
                        names.push(text);
                    }
                }
            }
        }
    }
    names
}

fn parse_small_usize(integer_bytes: &[u8]) -> Option<usize> {
    if integer_bytes.first().is_none_or(|&byte| byte & 0x80 != 0) {
        return None;
    }
    let digits = der::unsigned(integer_bytes);
    if digits.len() > 4 {
        return None;
    }
    Some(
        digits
            .iter()
            .fold(0usize, |total, &byte| (total << 8) | usize::from(byte)),
    )
}

fn parse_time(element: Element<'_>) -> Option<i64> {
    let text = std::str::from_utf8(element.body).ok()?;
    let digits = text.strip_suffix('Z')?;
    if !digits.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    let (year, rest) = match (element.tag, digits.len()) {
        (der::UTC_TIME, 12) => {
            let short_year: i64 = digits[0..2].parse().ok()?;
            let year = if short_year >= 50 {
                1900 + short_year
            } else {
                2000 + short_year
            };
            (year, &digits[2..])
        }
        (der::GENERALIZED_TIME, 14) => (digits[0..4].parse().ok()?, &digits[4..]),
        _ => return None,
    };
    let month: u32 = rest[0..2].parse().ok()?;
    let day: u32 = rest[2..4].parse().ok()?;
    let hour: i64 = rest[4..6].parse().ok()?;
    let minute: i64 = rest[6..8].parse().ok()?;
    let second: i64 = rest[8..10].parse().ok()?;
    if !(1..=12).contains(&month)
        || day == 0
        || day > days_in_month(year, month)
        || !(0..=23).contains(&hour)
        || !(0..=59).contains(&minute)
        || !(0..=60).contains(&second)
    {
        return None;
    }
    let days = days_from_civil(year, month, day);
    Some(days * SECONDS_PER_DAY + hour * SECONDS_PER_HOUR + minute * SECONDS_PER_MINUTE + second)
}

fn is_leap_year(year: i64) -> bool {
    (year % 4 == 0 && year % 100 != 0) || year % 400 == 0
}

fn days_in_month(year: i64, month: u32) -> u32 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => {
            if is_leap_year(year) {
                29
            } else {
                28
            }
        }
        _ => 0,
    }
}

/// Converts a Gregorian `(year, month, day)` date to days since 1970-01-01 (Howard Hinnant).
fn days_from_civil(year: i64, month: u32, day: u32) -> i64 {
    let shifted_year = year - i64::from(month <= 2);
    let era = shifted_year.div_euclid(400);
    let year_of_era = shifted_year - era * 400;
    let shifted_month = i64::from(month) + if month > 2 { -3 } else { 9 };
    let day_of_year = (153 * shifted_month + 2) / 5 + i64::from(day) - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

fn dns_name_matches(pattern: &str, hostname: &str) -> bool {
    let pattern = pattern.trim_end_matches('.').to_ascii_lowercase();
    let hostname = hostname.trim_end_matches('.').to_ascii_lowercase();
    if pattern.is_empty() || hostname.is_empty() {
        return false;
    }
    if pattern == hostname {
        return true;
    }
    let Some(suffix) = pattern.strip_prefix("*.") else {
        return false;
    };
    if suffix.contains('*') || !suffix.contains('.') {
        return false;
    }
    let Some((first_label, host_suffix)) = hostname.split_once('.') else {
        return false;
    };
    !first_label.is_empty() && host_suffix == suffix
}
