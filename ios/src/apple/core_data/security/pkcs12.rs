//! PKCS#12 archive import (`SecPKCS12Import`) and `SecIdentityRef` (`SecIdentityCopyCertificate`).
//!
//! Used by `super::register`. Parses RFC 7292 `.p12`/`.pfx` containers (including BER
//! indefinite-length encodings), delegates MAC checks and bag decryption to
//! `super::pkcs12_crypto`, and pairs RSA/EC private keys with X.509 certificates into
//! `SecIdentityRef` instances.
//!
//! Uses `crate::apple::core_data::{collections, data, string}`,
//! `crate::apple::shared::{counted, object, type_ids}`, `crate::apple_objects::runtime`,
//! `crate::apple_system::secret_bytes`, `crate::loader::symbols`, and `super::{certificate, der,
//! elliptic_curve, keys, pkcs12_crypto, rsa, trust}`.
//!
//! Main parts, in order: PKCS#12 bag OIDs, identity and bag structs, `register`, C entry points
//! (`SecIdentityCopyCertificate`, `SecPKCS12Import`), and private PFX/SafeBag/pairing helpers.

use std::sync::{Arc, OnceLock};

use crate::apple::core_data::{collections, data, string};
use crate::apple::shared::counted;
use crate::apple::shared::object::define_class;
use crate::apple::shared::type_ids;
use crate::apple_objects::runtime::{self, Class, Id};
use crate::apple_system::secret_bytes::SecretBytes;
use crate::loader::symbols::Registry;

use super::certificate::{Certificate, SubjectPublicKey};
use super::der::{self, Reader};
use super::keys::{make_key_object, Key};
use super::pkcs12_crypto::{decrypt_pbe, verify_mac_data};
use super::trust::{create_trust_for_chain, make_certificate_object};
use super::{elliptic_curve, rsa, DECODE_ERROR, PARAM_ERROR, SUCCESS};

/// PKCS#7 / PKCS#12 content and bag OIDs.
const OID_DATA: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x07, 0x01];
const OID_ENCRYPTED_DATA: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x07, 0x06];
const OID_KEY_BAG: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x0c, 0x0a, 0x01, 0x01];
const OID_SHROUDED_KEY_BAG: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x0c, 0x0a, 0x01, 0x02];
const OID_CERT_BAG: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x0c, 0x0a, 0x01, 0x03];
const OID_SAFE_CONTENTS_BAG: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x0c, 0x0a, 0x01, 0x06];
const OID_X509_CERT_TYPE: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x09, 0x16, 0x01];
const OID_FRIENDLY_NAME: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x09, 0x14];
const OID_LOCAL_KEY_ID: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x09, 0x15];

const IDENTITY_INSTANCE_SIZE: usize = 16;
const PAYLOAD_OFFSET: usize = 8;
const MAX_SAFE_CONTENTS_DEPTH: usize = 16;

static IDENTITY_CLASS: OnceLock<Class> = OnceLock::new();
static IDENTITY_TYPE_ID: OnceLock<usize> = OnceLock::new();

struct IdentityState {
    certificate: Id,
    private_key: Id,
}

struct BagKey {
    key: Key,
    label: Option<String>,
    key_id: Option<Vec<u8>>,
}

struct BagCertificate {
    certificate: Arc<Certificate>,
    label: Option<String>,
    key_id: Option<Vec<u8>>,
}

#[derive(Default)]
struct ExtractedBags {
    keys: Vec<BagKey>,
    certificates: Vec<BagCertificate>,
}

/// Registers `__SecIdentity`, `SecIdentityGetTypeID`, `SecIdentityCopyCertificate`,
/// `SecIdentityCopyPrivateKey`, and `SecPKCS12Import`.
pub(super) fn register(registry: &mut Registry) {
    let class = define_class("__SecIdentity", "NSObject", IDENTITY_INSTANCE_SIZE);
    let type_id = type_ids::bind_counted_class(class);
    let _ = IDENTITY_CLASS.set(class);
    let _ = IDENTITY_TYPE_ID.set(type_id);
    registry.function("SecIdentityGetTypeID", sec_identity_get_type_id as usize);
    registry.function("SecIdentityCopyCertificate", sec_identity_copy_certificate as usize);
    registry.function("SecIdentityCopyPrivateKey", sec_identity_copy_private_key as usize);
    registry.function("SecPKCS12Import", sec_pkcs12_import as usize);
}

/// Returns `(certificate, private_key)` owned handles inside a `SecIdentityRef`, if valid.
pub fn identity_parts(identity: Id) -> Option<(Id, Id)> {
    let state = identity_of(identity)?;
    Some((counted::retain(state.certificate), counted::retain(state.private_key)))
}

/// Reports whether `object` is a `__SecIdentity` instance.
pub fn is_identity(object: Id) -> bool {
    identity_of(object).is_some()
}

extern "C" fn sec_identity_get_type_id() -> usize {
    IDENTITY_TYPE_ID.get().copied().unwrap_or(0)
}

/// Returns the retained `SecCertificateRef` belonging to a `SecIdentityRef` (`SecIdentityCopyCertificate`).
extern "C" fn sec_identity_copy_certificate(identity: Id, certificate_out: *mut Id) -> i32 {
    if certificate_out.is_null() {
        return PARAM_ERROR;
    }
    let Some(state) = identity_of(identity) else {
        return PARAM_ERROR;
    };
    unsafe { *certificate_out = counted::retain(state.certificate) };
    SUCCESS
}

/// Returns the retained `SecKeyRef` private key belonging to a `SecIdentityRef` (`SecIdentityCopyPrivateKey`).
extern "C" fn sec_identity_copy_private_key(identity: Id, key_out: *mut Id) -> i32 {
    if key_out.is_null() {
        return PARAM_ERROR;
    }
    let Some(state) = identity_of(identity) else {
        return PARAM_ERROR;
    };
    unsafe { *key_out = counted::retain(state.private_key) };
    SUCCESS
}

/// Imports keys and certificates from a PKCS#12 archive (`SecPKCS12Import`).
extern "C" fn sec_pkcs12_import(pkcs12_data: Id, options: Id, items_out: *mut Id) -> i32 {
    if pkcs12_data == 0 || !data::is_data(pkcs12_data) || items_out.is_null() {
        return PARAM_ERROR;
    }
    let passphrase = if options != 0 && collections::is_dictionary(options) {
        let value = collections::dictionary_named(options, "passphrase");
        if value != 0 && string::is_string(value) {
            Some(SecretBytes::from_vector(string::get(value).into_bytes()))
        } else {
            None
        }
    } else {
        None
    };
    let raw = data::bytes(pkcs12_data);
    let passphrase = passphrase.as_deref().map(std::str::from_utf8).and_then(Result::ok);
    let bags = match parse_pfx(&raw, passphrase) {
        Ok(bags) => bags,
        Err(status) => return status,
    };
    let result_items = build_import_items(bags);
    let array = collections::array_from(&result_items);
    for item in result_items {
        counted::release(item);
    }
    unsafe { *items_out = array };
    SUCCESS
}

fn make_identity_object(certificate: Id, private_key: Id) -> Option<Id> {
    let class = *IDENTITY_CLASS.get()?;
    let object = runtime::alloc_instance(class);
    let state = IdentityState {
        certificate: counted::retain(certificate),
        private_key: counted::retain(private_key),
    };
    unsafe { *((object + PAYLOAD_OFFSET) as *mut *mut IdentityState) = Box::into_raw(Box::new(state)) };
    counted::track(object, cleanup_identity);
    Some(object)
}

fn identity_of(object: Id) -> Option<&'static IdentityState> {
    let class = *IDENTITY_CLASS.get()?;
    if object == 0 || runtime::lock().class_of(object) != class {
        return None;
    }
    let pointer = unsafe { *((object + PAYLOAD_OFFSET) as *const *const IdentityState) };
    unsafe { pointer.as_ref() }
}

fn cleanup_identity(object: Id) {
    let state = unsafe {
        let slot = (object + PAYLOAD_OFFSET) as *mut *mut IdentityState;
        let pointer = *slot;
        *slot = std::ptr::null_mut();
        if pointer.is_null() {
            return;
        }
        Box::from_raw(pointer)
    };
    counted::release(state.certificate);
    counted::release(state.private_key);
}

fn parse_pfx(bytes: &[u8], passphrase: Option<&str>) -> Result<ExtractedBags, i32> {
    let mut outer = Reader::new(bytes);
    let pfx_body = outer.expect_ber(der::SEQUENCE).ok_or(DECODE_ERROR)?;
    let mut pfx = Reader::new(pfx_body);
    let version = pfx.expect_ber(der::INTEGER).ok_or(DECODE_ERROR)?;
    if der::unsigned(version) != [3] {
        return Err(DECODE_ERROR);
    }
    let auth_safe_body = pfx.expect_ber(der::SEQUENCE).ok_or(DECODE_ERROR)?;
    let auth_safe_content = read_data_content_info(auth_safe_body).ok_or(DECODE_ERROR)?;

    if pfx.peek_tag() == Some(der::SEQUENCE) {
        let mac_body = pfx.expect_ber(der::SEQUENCE).ok_or(DECODE_ERROR)?;
        verify_mac_data(mac_body, &auth_safe_content, passphrase)?;
    }

    let mut safes_reader = Reader::new(&auth_safe_content);
    let safes_body = safes_reader.expect_ber(der::SEQUENCE).ok_or(DECODE_ERROR)?;
    let mut safes = Reader::new(safes_body);
    let mut bags = ExtractedBags::default();

    while !safes.is_empty() {
        let info_body = safes.expect_ber(der::SEQUENCE).ok_or(DECODE_ERROR)?;
        let mut info = Reader::new(info_body);
        let content_type = info.expect_ber(der::OBJECT_ID).ok_or(DECODE_ERROR)?;
        let safe_bytes = if content_type == OID_DATA {
            let wrapped = info.expect_ber(der::CONTEXT_ZERO).ok_or(DECODE_ERROR)?;
            let mut inner = Reader::new(wrapped);
            let content = der::ber_octet_string(inner.read_ber().ok_or(DECODE_ERROR)?).ok_or(DECODE_ERROR)?;
            SecretBytes::from_vector(content)
        } else if content_type == OID_ENCRYPTED_DATA {
            let wrapped = info.expect_ber(der::CONTEXT_ZERO).ok_or(DECODE_ERROR)?;
            decrypt_encrypted_data(wrapped, passphrase)?
        } else {
            return Err(DECODE_ERROR);
        };
        parse_safe_contents(&safe_bytes, passphrase, &mut bags, MAX_SAFE_CONTENTS_DEPTH)?;
    }
    Ok(bags)
}

fn read_data_content_info(body: &[u8]) -> Option<Vec<u8>> {
    let mut reader = Reader::new(body);
    if reader.expect_ber(der::OBJECT_ID)? != OID_DATA {
        return None;
    }
    let wrapped = reader.expect_ber(der::CONTEXT_ZERO)?;
    let mut inner = Reader::new(wrapped);
    der::ber_octet_string(inner.read_ber()?)
}

fn decrypt_encrypted_data(wrapped: &[u8], passphrase: Option<&str>) -> Result<SecretBytes, i32> {
    let mut outer = Reader::new(wrapped);
    let encrypted_data_body = outer.expect_ber(der::SEQUENCE).ok_or(DECODE_ERROR)?;
    let mut encrypted_data = Reader::new(encrypted_data_body);
    let _version = encrypted_data.expect_ber(der::INTEGER).ok_or(DECODE_ERROR)?;
    let info_body = encrypted_data.expect_ber(der::SEQUENCE).ok_or(DECODE_ERROR)?;
    let mut info = Reader::new(info_body);
    let _content_type = info.expect_ber(der::OBJECT_ID).ok_or(DECODE_ERROR)?;
    let algorithm_body = info.expect_ber(der::SEQUENCE).ok_or(DECODE_ERROR)?;
    let cipher_element = info.read_ber().ok_or(DECODE_ERROR)?;
    if cipher_element.tag != der::IMPLICIT_ZERO && cipher_element.tag != der::CONTEXT_ZERO {
        return Err(DECODE_ERROR);
    }
    let ciphertext = der::ber_octet_string(cipher_element).ok_or(DECODE_ERROR)?;
    decrypt_pbe(algorithm_body, &ciphertext, passphrase)
}

fn parse_safe_contents(
    bytes: &[u8],
    passphrase: Option<&str>,
    out: &mut ExtractedBags,
    remaining_depth: usize,
) -> Result<(), i32> {
    let next_depth = remaining_depth.checked_sub(1).ok_or(DECODE_ERROR)?;
    let mut outer = Reader::new(bytes);
    let list_body = outer.expect_ber(der::SEQUENCE).ok_or(DECODE_ERROR)?;
    let mut list = Reader::new(list_body);
    while !list.is_empty() {
        let bag_body = list.expect_ber(der::SEQUENCE).ok_or(DECODE_ERROR)?;
        let mut bag = Reader::new(bag_body);
        let bag_id = bag.expect_ber(der::OBJECT_ID).ok_or(DECODE_ERROR)?;
        let bag_value = bag.expect_ber(der::CONTEXT_ZERO).ok_or(DECODE_ERROR)?;
        let (label, key_id) = if bag.peek_tag() == Some(der::SET) {
            parse_bag_attributes(bag.expect_ber(der::SET).ok_or(DECODE_ERROR)?)
        } else {
            (None, None)
        };
        if bag_id == OID_KEY_BAG {
            if let Some(key) = parse_private_key(bag_value) {
                out.keys.push(BagKey { key, label, key_id });
            }
        } else if bag_id == OID_SHROUDED_KEY_BAG {
            let decrypted = decrypt_encrypted_private_key(bag_value, passphrase)?;
            let key = parse_private_key(&decrypted).ok_or(DECODE_ERROR)?;
            out.keys.push(BagKey { key, label, key_id });
        } else if bag_id == OID_CERT_BAG {
            if let Some(certificate) = parse_cert_bag(bag_value) {
                out.certificates.push(BagCertificate {
                    certificate: Arc::new(certificate),
                    label,
                    key_id,
                });
            }
        } else if bag_id == OID_SAFE_CONTENTS_BAG {
            parse_safe_contents(bag_value, passphrase, out, next_depth)?;
        }
    }
    Ok(())
}

fn decrypt_encrypted_private_key(bag_value: &[u8], passphrase: Option<&str>) -> Result<SecretBytes, i32> {
    let mut outer = Reader::new(bag_value);
    let sequence_body = outer.expect_ber(der::SEQUENCE).ok_or(DECODE_ERROR)?;
    let mut reader = Reader::new(sequence_body);
    let algorithm_body = reader.expect_ber(der::SEQUENCE).ok_or(DECODE_ERROR)?;
    let cipher_element = reader.read_ber().ok_or(DECODE_ERROR)?;
    if cipher_element.tag != der::OCTET_STRING && cipher_element.tag != der::CONSTRUCTED_OCTET_STRING {
        return Err(DECODE_ERROR);
    }
    let ciphertext = der::ber_octet_string(cipher_element).ok_or(DECODE_ERROR)?;
    decrypt_pbe(algorithm_body, &ciphertext, passphrase)
}

fn parse_cert_bag(bag_value: &[u8]) -> Option<Certificate> {
    let mut outer = Reader::new(bag_value);
    let mut reader = Reader::new(outer.expect_ber(der::SEQUENCE)?);
    if reader.expect_ber(der::OBJECT_ID)? != OID_X509_CERT_TYPE {
        return None;
    }
    let wrapped = reader.expect_ber(der::CONTEXT_ZERO)?;
    let mut inner = Reader::new(wrapped);
    let cert_bytes = der::ber_octet_string(inner.read_ber()?)?;
    Certificate::from_der(&cert_bytes)
}

fn parse_bag_attributes(set_body: &[u8]) -> (Option<String>, Option<Vec<u8>>) {
    let mut label = None;
    let mut key_id = None;
    let mut reader = Reader::new(set_body);
    while let Some(attribute_body) = reader.expect_ber(der::SEQUENCE) {
        let mut fields = Reader::new(attribute_body);
        let Some(oid) = fields.expect_ber(der::OBJECT_ID) else {
            continue;
        };
        let Some(values_body) = fields.expect_ber(der::SET) else {
            continue;
        };
        let mut values = Reader::new(values_body);
        let Some(first) = values.read_ber() else {
            continue;
        };
        if oid == OID_FRIENDLY_NAME {
            label = if first.tag == der::BMP_STRING {
                der::decode_bmp_string(first.body)
            } else {
                std::str::from_utf8(first.body).ok().map(String::from)
            };
        } else if oid == OID_LOCAL_KEY_ID
            && (first.tag == der::OCTET_STRING || first.tag == der::CONSTRUCTED_OCTET_STRING)
        {
            key_id = der::ber_octet_string(first);
        }
    }
    (label, key_id)
}

fn parse_private_key(der_bytes: &[u8]) -> Option<Key> {
    rsa::PrivateKey::from_der(der_bytes)
        .map(|key| Key::RsaPrivate(Box::new(key)))
        .or_else(|| elliptic_curve::PrivateKey::from_der(der_bytes).map(Key::EcPrivate))
}

fn build_import_items(bags: ExtractedBags) -> Vec<Id> {
    let certificate_objects: Vec<Id> = bags
        .certificates
        .iter()
        .filter_map(|bag| make_certificate_object(Arc::clone(&bag.certificate)))
        .collect();
    let mut items = Vec::new();
    for key_bag in bags.keys {
        let Some(certificate_index) = find_matching_certificate(&key_bag, &bags.certificates) else {
            continue;
        };
        let Some(&leaf_certificate_id) = certificate_objects.get(certificate_index) else {
            continue;
        };
        let Some(private_key_id) = make_key_object(key_bag.key) else {
            continue;
        };
        let Some(identity_id) = make_identity_object(leaf_certificate_id, private_key_id) else {
            counted::release(private_key_id);
            continue;
        };
        counted::release(private_key_id);

        let mut chain = vec![leaf_certificate_id];
        for (index, &certificate_id) in certificate_objects.iter().enumerate() {
            if index != certificate_index {
                chain.push(certificate_id);
            }
        }
        let chain_array = collections::array_from(&chain);
        let trust_id = create_trust_for_chain(&chain).unwrap_or(0);
        let label_text = key_bag
            .label
            .or_else(|| bags.certificates[certificate_index].label.clone())
            .or_else(|| {
                bags.certificates[certificate_index]
                    .certificate
                    .common_names
                    .first()
                    .cloned()
            })
            .unwrap_or_default();
        let label_object = string::make(&label_text);
        let key_id_bytes = key_bag
            .key_id
            .or_else(|| bags.certificates[certificate_index].key_id.clone())
            .unwrap_or_default();
        let key_id_object = data::make(&key_id_bytes);

        let mut pairs = vec![
            (string::hand_out("label"), label_object),
            (string::hand_out("keyid"), key_id_object),
            (string::hand_out("chain"), chain_array),
            (string::hand_out("identity"), identity_id),
        ];
        if trust_id != 0 {
            pairs.push((string::hand_out("trust"), trust_id));
        }
        let dictionary = collections::dictionary_from(&pairs);
        counted::release(label_object);
        counted::release(key_id_object);
        counted::release(chain_array);
        counted::release(identity_id);
        if trust_id != 0 {
            counted::release(trust_id);
        }
        items.push(crate::apple::shared::counted::autorelease(dictionary));
    }
    for certificate_id in certificate_objects {
        counted::release(certificate_id);
    }
    items
}

fn find_matching_certificate(key_bag: &BagKey, certificates: &[BagCertificate]) -> Option<usize> {
    if let Some(target_id) = &key_bag.key_id {
        if let Some(index) = certificates.iter().position(|certificate| {
            certificate.key_id.as_ref() == Some(target_id) && key_matches_cert(&key_bag.key, &certificate.certificate)
        }) {
            return Some(index);
        }
    }
    certificates
        .iter()
        .position(|certificate| key_matches_cert(&key_bag.key, &certificate.certificate))
}

fn key_matches_cert(key: &Key, certificate: &Certificate) -> bool {
    match (key, &certificate.public_key) {
        (Key::RsaPrivate(private_key), SubjectPublicKey::Rsa(public_key)) => private_key.public.is_same(public_key),
        (Key::EcPrivate(private_key), SubjectPublicKey::Ec(public_key)) => {
            private_key.public.encoded == public_key.encoded
        }
        _ => false,
    }
}
