//! X.509 certificate parsing.
//!
//! Used by `super::trust` and `super::trust_extras` for what a certificate says, by
//! `super::certificate_calls`, and by `super::pkcs12` to pair private keys with certificates.
//! Checking signatures and names is left to the system (`super::trust_chain`).
//!
//! Uses `super::{der, elliptic_curve, rsa}`.
//!
//! Main parts, in order: OID and key-usage constants, `SubjectPublicKey` and `Certificate`, reading,
//! and private DER, extension, name and time helpers.

use super::der::{self, Element, Reader};
use super::{elliptic_curve, rsa};

/// `id-at-commonName` (2.5.4.3).
const OID_COMMON_NAME: &[u8] = &[0x55, 0x04, 0x03];
/// `emailAddress` (1.2.840.113549.1.9.1).
const OID_EMAIL_ADDRESS: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x09, 0x01];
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

/// `keyCertSign` bit inside the X.509 `KeyUsage` bit string (bit 5).
pub const KEY_USAGE_CERT_SIGN: u16 = 1 << 5;
/// The `[1]` tag of an e-mail address among the alternative names.
const IMPLICIT_ONE: u8 = 0x81;
const SECONDS_PER_DAY: i64 = 86_400;
const SECONDS_PER_HOUR: i64 = 3_600;
const SECONDS_PER_MINUTE: i64 = 60;

/// Public key extracted from an X.509 certificate's `SubjectPublicKeyInfo`.
pub enum SubjectPublicKey {
    Rsa(rsa::PublicKey),
    Ec(elliptic_curve::PublicKey),
    Unsupported,
}

/// Parsed X.509 certificate fields needed for key extraction and chain verification.
pub struct Certificate {
    pub raw: Vec<u8>,
    pub version: u8,
    /// The contents of the serial number's `INTEGER`, as the certificate has them.
    pub serial_number: Vec<u8>,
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
    /// From the subject alternative names and then the subject, as Apple lists them.
    pub email_addresses: Vec<String>,
    pub name_constraints_raw: Option<Vec<u8>>,
    pub has_unknown_critical_extension: bool,
}

impl Certificate {
    /// Parses a DER-encoded X.509 certificate.
    pub fn from_der(bytes: &[u8]) -> Option<Certificate> {
        let mut outer = Reader::new(der::single(bytes, der::SEQUENCE)?);
        let tbs_element = outer.read()?;
        if tbs_element.tag != der::SEQUENCE {
            return None;
        }
        outer.expect(der::SEQUENCE)?;
        let signature_field = outer.expect(der::BIT_STRING)?;
        if signature_field.first() != Some(&0) || !outer.is_empty() {
            return None;
        }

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
        let serial_number = tbs.expect(der::INTEGER)?.to_vec();
        // The signature's algorithm.
        tbs.expect(der::SEQUENCE)?;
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
        let common_names = subject_values(subject.body, OID_COMMON_NAME);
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
            version,
            serial_number,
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
            email_addresses: extensions
                .san_emails
                .into_iter()
                .chain(subject_values(subject.body, OID_EMAIL_ADDRESS))
                .collect(),
            name_constraints_raw: extensions.name_constraints_raw,
            has_unknown_critical_extension: extensions.has_unknown_critical,
        })
    }

    /// Reports whether this certificate's validity period includes `unix_seconds`.
    pub fn is_valid_at(&self, unix_seconds: i64) -> bool {
        unix_seconds >= self.not_before && unix_seconds <= self.not_after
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
    san_emails: Vec<String>,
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
        if entry.tag == IMPLICIT_ONE {
            if let Ok(address) = std::str::from_utf8(entry.body) {
                out.san_emails.push(address.to_string());
            }
        } else if entry.tag == der::IMPLICIT_TWO {
            if let Ok(name) = std::str::from_utf8(entry.body) {
                out.san_dns_names.push(name.to_string());
            }
        } else if entry.tag == der::IMPLICIT_SEVEN && (entry.body.len() == 4 || entry.body.len() == 16) {
            out.san_ip_addresses.push(entry.body.to_vec());
        }
    }
    Some(())
}

/// The texts of every attribute of one kind in a name, in the name's order.
fn subject_values(subject_body: &[u8], kind: &[u8]) -> Vec<String> {
    let mut values = Vec::new();
    let mut rdn_list = Reader::new(subject_body);
    while let Some(rdn_set) = rdn_list.optional(der::SET) {
        let mut set_reader = Reader::new(rdn_set);
        while let Some(pair) = set_reader.optional(der::SEQUENCE) {
            let mut fields = Reader::new(pair);
            if fields.expect(der::OBJECT_ID) != Some(kind) {
                continue;
            }
            if let Some(value) = fields.read() {
                let decoded = if value.tag == der::BMP_STRING {
                    der::decode_bmp_string(value.body)
                } else {
                    std::str::from_utf8(value.body).ok().map(String::from)
                };
                values.extend(decoded);
            }
        }
    }
    values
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
