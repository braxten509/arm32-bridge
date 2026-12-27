//! What a certificate says: serial number, common name, e-mail addresses and normalized names.
//!
//! Used by `super::register`. Uses `super::{der, trust}` and `crate::apple::core_data::{collections,
//! data, string}`.
//!
//! The normalized form is the name itself, with the text of its printable attributes in capitals and
//! their spaces trimmed and run together. Other kinds of text stay as written.
//!
//! Main parts, in order: `register`, the normalized form, then the calls.

use crate::apple::core_data::{collections, data, string};
use crate::apple::shared::counted;
use crate::apple_objects::runtime::Id;
use crate::loader::symbols::Registry;

use super::der::{self, Reader};
use super::trust::certificate_of;
use super::{set_cf_error, PARAM_ERROR, SUCCESS};

const PRINTABLE_STRING: u8 = 0x13;

pub(super) fn register(registry: &mut Registry) {
    registry.function("SecCertificateCopySerialNumberData", copy_serial_number_data as usize);
    registry.function("SecCertificateCopySerialNumber", copy_serial_number as usize);
    registry.function("SecCertificateCopyCommonName", copy_common_name as usize);
    registry.function("SecCertificateCopyEmailAddresses", copy_email_addresses as usize);
    registry.function(
        "SecCertificateCopyNormalizedIssuerSequence",
        copy_normalized_issuer as usize,
    );
    registry.function(
        "SecCertificateCopyNormalizedSubjectSequence",
        copy_normalized_subject as usize,
    );
}

/// Capitals, no space at either end and single spaces between words.
fn normalized_text(bytes: &[u8]) -> Vec<u8> {
    let words: Vec<Vec<u8>> = bytes
        .split(u8::is_ascii_whitespace)
        .filter(|word| !word.is_empty())
        .map(<[u8]>::to_ascii_uppercase)
        .collect();
    words.join(&b' ')
}

/// One `AttributeTypeAndValue` with its text normalized.
fn normalized_attribute(body: &[u8]) -> Option<Vec<u8>> {
    let mut fields = Reader::new(body);
    let kind = fields.read()?;
    let value = fields.read()?;
    let mut out = kind.full.to_vec();
    if value.tag == PRINTABLE_STRING {
        out.extend(der::element(value.tag, &normalized_text(value.body)));
    } else {
        out.extend_from_slice(value.full);
    }
    Some(der::element(der::SEQUENCE, &out))
}

/// A `Name` with every attribute normalized.
fn normalized_name(name: &[u8]) -> Option<Vec<u8>> {
    let mut sets = Reader::new(der::single(name, der::SEQUENCE)?);
    let mut out = Vec::new();
    while !sets.is_empty() {
        let mut attributes = Reader::new(sets.expect(der::SET)?);
        let mut set = Vec::new();
        while !attributes.is_empty() {
            set.extend(normalized_attribute(attributes.expect(der::SEQUENCE)?)?);
        }
        out.extend(der::element(der::SET, &set));
    }
    Some(der::element(der::SEQUENCE, &out))
}

extern "C" fn copy_serial_number_data(certificate: Id, error_out: *mut Id) -> Id {
    match certificate_of(certificate) {
        Some(parsed) => data::make(&parsed.serial_number),
        None => {
            set_cf_error(error_out, PARAM_ERROR, "This is not a certificate.");
            0
        }
    }
}

/// The old form on iPhone, which takes no error to write.
extern "C" fn copy_serial_number(certificate: Id) -> Id {
    certificate_of(certificate).map_or(0, |parsed| data::make(&parsed.serial_number))
}

extern "C" fn copy_normalized_issuer(certificate: Id) -> Id {
    certificate_of(certificate)
        .and_then(|parsed| normalized_name(&parsed.issuer_raw))
        .map_or(0, |name| data::make(&name))
}

extern "C" fn copy_normalized_subject(certificate: Id) -> Id {
    certificate_of(certificate)
        .and_then(|parsed| normalized_name(&parsed.subject_raw))
        .map_or(0, |name| data::make(&name))
}

/// The last common name of the subject, or null when it has none.
extern "C" fn copy_common_name(certificate: Id, common_name_out: *mut Id) -> i32 {
    if common_name_out.is_null() {
        return PARAM_ERROR;
    }
    let Some(parsed) = certificate_of(certificate) else {
        return PARAM_ERROR;
    };
    let value = parsed.common_names.last().map_or(0, |name| string::make(name));
    unsafe { *common_name_out = value };
    SUCCESS
}

/// Every address, an empty array when there is none.
extern "C" fn copy_email_addresses(certificate: Id, addresses_out: *mut Id) -> i32 {
    if addresses_out.is_null() {
        return PARAM_ERROR;
    }
    let Some(parsed) = certificate_of(certificate) else {
        return PARAM_ERROR;
    };
    let addresses: Vec<Id> = parsed
        .email_addresses
        .iter()
        .map(|address| string::make(address))
        .collect();
    let array = collections::array_from(&addresses);
    addresses.iter().for_each(|&address| counted::release(address));
    unsafe { *addresses_out = array };
    SUCCESS
}
