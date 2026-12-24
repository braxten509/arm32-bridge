//! X.509 certificate, policy, and trust C objects (`SecCertificate*`, `SecPolicy*`, `SecTrust*`).
//!
//! Used by `super::register` and `super::pkcs12`. Manages `__SecCertificate`, `__SecPolicy`,
//! and `__SecTrust` lifecycle, policies, custom anchors, exceptions, trust info, and delegates
//! chain evaluation to `super::trust_chain`.
//!
//! Uses `crate::apple::core_data::{collections, crypto, data, string}`,
//! `crate::apple::services::extras`, `crate::apple::shared::{counted, object, type_ids}`,
//! `crate::apple_objects::runtime`, `crate::loader::symbols`, and
//! `super::{certificate, keys, set_cf_error, trust_chain}`.
//!
//! Main parts, in order: exception encoding constants and `TrustState`, public Rust helpers
//! (`register`, `make_certificate_object`, `certificate_of`, `create_trust_for_chain`), C entry
//! points, and private reference/extraction helpers.

use std::sync::{Arc, Mutex, OnceLock};

use crate::apple::core_data::{collections, crypto, data, string};
use crate::apple::services::extras;
use crate::apple::shared::counted;
use crate::apple::shared::object::define_class;
use crate::apple::shared::type_ids;
use crate::apple_objects::runtime::{self, Class, Id};
use crate::loader::symbols::Registry;

use super::certificate::{Certificate, SubjectPublicKey};
use super::keys::{make_key_object, Key};
use super::trust_chain::{
    run_evaluation, Evaluation, PolicyKind, TrustException, FAILURE_EXPIRED, FAILURE_HOSTNAME_MISMATCH,
    TRUST_RESULT_PROCEED, TRUST_RESULT_UNSPECIFIED,
};
use super::{set_cf_error, CERT_EXPIRED, HOST_MISMATCH, NOT_TRUSTED, PARAM_ERROR, SUCCESS};

const EXCEPTION_MAGIC: &[u8; 5] = b"GBTE\x01";
const EXCEPTION_BYTES: usize = 5 + 32 + 4;
const OBJECT_INSTANCE_SIZE: usize = 16;
const PAYLOAD_OFFSET: usize = 8;

static CERTIFICATE_CLASS: OnceLock<Class> = OnceLock::new();
static POLICY_CLASS: OnceLock<Class> = OnceLock::new();
static TRUST_CLASS: OnceLock<Class> = OnceLock::new();

struct TrustState {
    certificates: Vec<Id>,
    policies: Vec<Id>,
    custom_anchors: Option<Vec<Id>>,
    exception: Option<TrustException>,
    evaluation: Option<Evaluation>,
}

/// Registers `__SecCertificate`, `__SecPolicy`, `__SecTrust`, and all certificate/policy/trust APIs.
pub(super) fn register(registry: &mut Registry) {
    let certificate_class = define_class("__SecCertificate", "NSObject", OBJECT_INSTANCE_SIZE);
    let policy_class = define_class("__SecPolicy", "NSObject", OBJECT_INSTANCE_SIZE);
    let trust_class = define_class("__SecTrust", "NSObject", OBJECT_INSTANCE_SIZE);
    type_ids::bind_counted_class(certificate_class);
    type_ids::bind_counted_class(policy_class);
    type_ids::bind_counted_class(trust_class);
    let _ = CERTIFICATE_CLASS.set(certificate_class);
    let _ = POLICY_CLASS.set(policy_class);
    let _ = TRUST_CLASS.set(trust_class);

    registry.function("SecCertificateCreateWithData", sec_certificate_create as usize);
    registry.function("SecCertificateCopyData", sec_certificate_copy_data as usize);
    registry.function("SecPolicyCreateBasicX509", sec_policy_basic_x509 as usize);
    registry.function("SecPolicyCreateSSL", sec_policy_ssl as usize);
    registry.function("SecTrustCreateWithCertificates", sec_trust_create as usize);
    registry.function("SecTrustSetPolicies", sec_trust_set_policies as usize);
    registry.function(
        "SecTrustSetAnchorCertificates",
        sec_trust_set_anchor_certificates as usize,
    );
    registry.function("SecTrustCopyExceptions", sec_trust_copy_exceptions as usize);
    registry.function("SecTrustSetExceptions", sec_trust_set_exceptions as usize);
    registry.function("SecTrustCopyInfo", sec_trust_copy_info as usize);
    registry.function("SecTrustEvaluate", sec_trust_evaluate as usize);
    registry.function("SecTrustEvaluateWithError", sec_trust_evaluate_with_error as usize);
    registry.function("SecTrustGetCertificateCount", sec_trust_cert_count as usize);
    registry.function("SecTrustGetCertificateAtIndex", sec_trust_cert_at as usize);
    registry.function("SecTrustCopyPublicKey", sec_trust_copy_public_key as usize);
}

/// Allocates a retained `SecCertificateRef` wrapping a parsed `Certificate`.
pub fn make_certificate_object(certificate: Arc<Certificate>) -> Option<Id> {
    let class = *CERTIFICATE_CLASS.get()?;
    let object = runtime::alloc_instance(class);
    unsafe { *((object + PAYLOAD_OFFSET) as *mut *mut Arc<Certificate>) = Box::into_raw(Box::new(certificate)) };
    counted::track(object, cleanup_certificate);
    Some(object)
}

/// Returns the parsed `Certificate` inside a `SecCertificateRef`, if valid.
pub fn certificate_of(object: Id) -> Option<Arc<Certificate>> {
    let class = *CERTIFICATE_CLASS.get()?;
    if object == 0 || runtime::lock().class_of(object) != class {
        return None;
    }
    let pointer = unsafe { *((object + PAYLOAD_OFFSET) as *const *const Arc<Certificate>) };
    unsafe { pointer.as_ref().cloned() }
}

/// Creates a retained `SecTrustRef` for an array of already-built `SecCertificateRef` objects.
pub fn create_trust_for_chain(certificates: &[Id]) -> Option<Id> {
    if certificates.is_empty() {
        return None;
    }
    let policy = make_policy_object(PolicyKind::BasicX509)?;
    let retained_certificates: Vec<Id> = certificates
        .iter()
        .map(|&certificate| counted::retain(certificate))
        .collect();
    let state = TrustState {
        certificates: retained_certificates,
        policies: vec![policy],
        custom_anchors: None,
        exception: None,
        evaluation: None,
    };
    let trust = make_trust_object(state);
    if trust.is_none() {
        counted::release(policy);
    }
    trust
}

extern "C" fn sec_certificate_create(_allocator: usize, raw_data: Id) -> Id {
    if raw_data == 0 || !data::is_data(raw_data) {
        return 0;
    }
    let raw = data::bytes(raw_data);
    let Some(parsed) = Certificate::from_der(&raw) else {
        return 0;
    };
    make_certificate_object(Arc::new(parsed)).unwrap_or(0)
}

extern "C" fn sec_certificate_copy_data(certificate: Id) -> Id {
    match certificate_of(certificate) {
        Some(parsed) => data::make(&parsed.raw),
        None => 0,
    }
}

extern "C" fn sec_policy_basic_x509() -> Id {
    make_policy_object(PolicyKind::BasicX509).unwrap_or(0)
}

extern "C" fn sec_policy_ssl(server: u8, hostname: Id) -> Id {
    let name = if hostname != 0 && string::is_string(hostname) {
        let text = string::get(hostname);
        (!text.is_empty()).then_some(text)
    } else {
        None
    };
    make_policy_object(PolicyKind::Ssl {
        server: server != 0,
        hostname: name,
    })
    .unwrap_or(0)
}

extern "C" fn sec_trust_create(certificates: Id, policies: Id, trust_out: *mut Id) -> i32 {
    if certificates == 0 || trust_out.is_null() {
        return PARAM_ERROR;
    }
    let Some(certificate_list) = extract_certificates(certificates) else {
        return PARAM_ERROR;
    };
    let Some(policy_list) = extract_policies(policies) else {
        return PARAM_ERROR;
    };
    let retained_certificates: Vec<Id> = certificate_list.into_iter().map(counted::retain).collect();
    let retained_policies: Vec<Id> = if policy_list.is_empty() {
        match make_policy_object(PolicyKind::BasicX509) {
            Some(default_policy) => vec![default_policy],
            None => {
                release_all(retained_certificates);
                return PARAM_ERROR;
            }
        }
    } else {
        policy_list.into_iter().map(counted::retain).collect()
    };
    let state = TrustState {
        certificates: retained_certificates,
        policies: retained_policies,
        custom_anchors: None,
        exception: None,
        evaluation: None,
    };
    let Some(trust) = make_trust_object(state) else {
        return PARAM_ERROR;
    };
    unsafe { *trust_out = trust };
    SUCCESS
}

extern "C" fn sec_trust_set_policies(trust: Id, policies: Id) -> i32 {
    let Some(lock) = trust_of(trust) else {
        return PARAM_ERROR;
    };
    let Some(policy_list) = extract_policies(policies) else {
        return PARAM_ERROR;
    };
    let next_policies = if policy_list.is_empty() {
        match make_policy_object(PolicyKind::BasicX509) {
            Some(default_policy) => vec![default_policy],
            None => return PARAM_ERROR,
        }
    } else {
        policy_list.into_iter().map(counted::retain).collect()
    };
    let (old_policies, old_chain) = {
        let mut state = lock.lock().unwrap();
        let old_policies = std::mem::replace(&mut state.policies, next_policies);
        let old_chain = state
            .evaluation
            .take()
            .map_or_else(Vec::new, |evaluation| evaluation.evaluated_chain);
        (old_policies, old_chain)
    };
    release_all(old_policies);
    release_all(old_chain);
    SUCCESS
}

extern "C" fn sec_trust_set_anchor_certificates(trust: Id, anchor_certificates: Id) -> i32 {
    let Some(lock) = trust_of(trust) else {
        return PARAM_ERROR;
    };
    let next_anchors = if anchor_certificates == 0 {
        None
    } else if collections::is_array(anchor_certificates) {
        let items = collections::array_items(anchor_certificates);
        if items.iter().any(|&item| certificate_of(item).is_none()) {
            return PARAM_ERROR;
        }
        Some(items.into_iter().map(counted::retain).collect())
    } else {
        return PARAM_ERROR;
    };
    let (old_anchors, old_chain) = {
        let mut state = lock.lock().unwrap();
        let old_anchors = std::mem::replace(&mut state.custom_anchors, next_anchors);
        let old_chain = state
            .evaluation
            .take()
            .map_or_else(Vec::new, |evaluation| evaluation.evaluated_chain);
        (old_anchors.unwrap_or_default(), old_chain)
    };
    release_all(old_anchors);
    release_all(old_chain);
    SUCCESS
}

extern "C" fn sec_trust_copy_exceptions(trust: Id) -> Id {
    let Some(lock) = trust_of(trust) else {
        return 0;
    };
    let evaluation = ensure_evaluated(lock);
    let leaf_digest = {
        let state = lock.lock().unwrap();
        let Some(&leaf_id) = state.certificates.first() else {
            return 0;
        };
        let Some(leaf) = certificate_of(leaf_id) else {
            return 0;
        };
        crypto::sha256(&leaf.raw)
    };
    let mut encoded = Vec::with_capacity(EXCEPTION_BYTES);
    encoded.extend_from_slice(EXCEPTION_MAGIC);
    encoded.extend_from_slice(&leaf_digest);
    encoded.extend_from_slice(&evaluation.recoverable_failures.to_le_bytes());
    data::make(&encoded)
}

extern "C" fn sec_trust_set_exceptions(trust: Id, exceptions: Id) -> u8 {
    let Some(lock) = trust_of(trust) else {
        return 0;
    };
    let parsed = if exceptions == 0 {
        None
    } else if data::is_data(exceptions) {
        let bytes = data::bytes(exceptions);
        if bytes.len() != EXCEPTION_BYTES || &bytes[..5] != EXCEPTION_MAGIC {
            return 0;
        }
        let mut leaf_digest = [0u8; 32];
        leaf_digest.copy_from_slice(&bytes[5..37]);
        let allowed_failures = u32::from_le_bytes([bytes[37], bytes[38], bytes[39], bytes[40]]);
        Some(TrustException {
            leaf_digest,
            allowed_failures,
        })
    } else {
        return 0;
    };
    let old_chain = {
        let mut state = lock.lock().unwrap();
        state.exception = parsed;
        state
            .evaluation
            .take()
            .map_or_else(Vec::new, |evaluation| evaluation.evaluated_chain)
    };
    release_all(old_chain);
    1
}

extern "C" fn sec_trust_copy_info(trust: Id) -> Id {
    let Some(lock) = trust_of(trust) else {
        return 0;
    };
    let evaluation = ensure_evaluated(lock);
    let extended_validation = collections::number_bool(false);
    let date = extras::date_from_unix_seconds(evaluation.evaluated_unix_seconds);
    let result_number = collections::number_int(i64::from(evaluation.result));
    let dictionary = collections::dictionary_from(&[
        (string::make("ExtendedValidation"), extended_validation),
        (string::make("TrustEvaluationDate"), date),
        (string::make("TrustResultValue"), result_number),
    ]);
    counted::release(extended_validation);
    counted::release(date);
    counted::release(result_number);
    dictionary
}

extern "C" fn sec_trust_evaluate(trust: Id, result_out: *mut u32) -> i32 {
    let Some(lock) = trust_of(trust) else {
        return PARAM_ERROR;
    };
    let evaluation = ensure_evaluated(lock);
    if !result_out.is_null() {
        unsafe { *result_out = evaluation.result };
    }
    SUCCESS
}

extern "C" fn sec_trust_evaluate_with_error(trust: Id, error_out: *mut Id) -> u8 {
    let Some(lock) = trust_of(trust) else {
        set_cf_error(error_out, PARAM_ERROR, "Invalid SecTrustRef");
        return 0;
    };
    let evaluation = ensure_evaluated(lock);
    if evaluation.result == TRUST_RESULT_PROCEED || evaluation.result == TRUST_RESULT_UNSPECIFIED {
        return 1;
    }
    let (status, message) = if evaluation.fatal {
        (NOT_TRUSTED, "Certificate trust evaluation failed")
    } else if evaluation.recoverable_failures & FAILURE_HOSTNAME_MISMATCH != 0 {
        (HOST_MISMATCH, "Certificate host name mismatch")
    } else if evaluation.recoverable_failures & FAILURE_EXPIRED != 0 {
        (CERT_EXPIRED, "Certificate has expired or is not yet valid")
    } else {
        (NOT_TRUSTED, "Certificate is not trusted")
    };
    set_cf_error(error_out, status, message);
    0
}

extern "C" fn sec_trust_cert_count(trust: Id) -> isize {
    let Some(lock) = trust_of(trust) else {
        return 0;
    };
    let state = lock.lock().unwrap();
    if let Some(evaluation) = &state.evaluation {
        if !evaluation.evaluated_chain.is_empty() {
            return evaluation.evaluated_chain.len() as isize;
        }
    }
    state.certificates.len() as isize
}

extern "C" fn sec_trust_cert_at(trust: Id, index: isize) -> Id {
    let Some(lock) = trust_of(trust) else {
        return 0;
    };
    if index < 0 {
        return 0;
    }
    let state = lock.lock().unwrap();
    let list = state
        .evaluation
        .as_ref()
        .filter(|evaluation| !evaluation.evaluated_chain.is_empty())
        .map_or(&state.certificates, |evaluation| &evaluation.evaluated_chain);
    list.get(index as usize).copied().unwrap_or(0)
}

extern "C" fn sec_trust_copy_public_key(trust: Id) -> Id {
    let Some(lock) = trust_of(trust) else {
        return 0;
    };
    let leaf = {
        let state = lock.lock().unwrap();
        state.certificates.first().copied().and_then(certificate_of)
    };
    let Some(leaf) = leaf else {
        return 0;
    };
    match leaf.public_key {
        SubjectPublicKey::Rsa(_) => super::rsa::PublicKey::from_der(&leaf.spki_raw)
            .and_then(|key| make_key_object(Key::RsaPublic(key)))
            .unwrap_or(0),
        SubjectPublicKey::Ec(_) => super::elliptic_curve::PublicKey::from_spki(&leaf.spki_raw)
            .and_then(|key| make_key_object(Key::EcPublic(key)))
            .unwrap_or(0),
        SubjectPublicKey::Unsupported => 0,
    }
}

fn make_policy_object(kind: PolicyKind) -> Option<Id> {
    let class = *POLICY_CLASS.get()?;
    let object = runtime::alloc_instance(class);
    unsafe { *((object + PAYLOAD_OFFSET) as *mut *mut PolicyKind) = Box::into_raw(Box::new(kind)) };
    counted::track(object, cleanup_policy);
    Some(object)
}

fn policy_of(object: Id) -> Option<PolicyKind> {
    let class = *POLICY_CLASS.get()?;
    if object == 0 || runtime::lock().class_of(object) != class {
        return None;
    }
    let pointer = unsafe { *((object + PAYLOAD_OFFSET) as *const *const PolicyKind) };
    unsafe { pointer.as_ref().cloned() }
}

fn make_trust_object(state: TrustState) -> Option<Id> {
    let class = *TRUST_CLASS.get()?;
    let object = runtime::alloc_instance(class);
    unsafe { *((object + PAYLOAD_OFFSET) as *mut *mut Mutex<TrustState>) = Box::into_raw(Box::new(Mutex::new(state))) };
    counted::track(object, cleanup_trust);
    Some(object)
}

fn trust_of(object: Id) -> Option<&'static Mutex<TrustState>> {
    let class = *TRUST_CLASS.get()?;
    if object == 0 || runtime::lock().class_of(object) != class {
        return None;
    }
    let pointer = unsafe { *((object + PAYLOAD_OFFSET) as *const *const Mutex<TrustState>) };
    unsafe { pointer.as_ref() }
}

fn cleanup_certificate(object: Id) {
    unsafe {
        let slot = (object + PAYLOAD_OFFSET) as *mut *mut Arc<Certificate>;
        let pointer = *slot;
        *slot = std::ptr::null_mut();
        if !pointer.is_null() {
            drop(Box::from_raw(pointer));
        }
    }
}

fn cleanup_policy(object: Id) {
    unsafe {
        let slot = (object + PAYLOAD_OFFSET) as *mut *mut PolicyKind;
        let pointer = *slot;
        *slot = std::ptr::null_mut();
        if !pointer.is_null() {
            drop(Box::from_raw(pointer));
        }
    }
}

fn cleanup_trust(object: Id) {
    let boxed = unsafe {
        let slot = (object + PAYLOAD_OFFSET) as *mut *mut Mutex<TrustState>;
        let pointer = *slot;
        *slot = std::ptr::null_mut();
        if pointer.is_null() {
            return;
        }
        Box::from_raw(pointer)
    };
    let state = boxed.into_inner().unwrap();
    release_all(state.certificates);
    release_all(state.policies);
    if let Some(anchors) = state.custom_anchors {
        release_all(anchors);
    }
    if let Some(evaluation) = state.evaluation {
        release_all(evaluation.evaluated_chain);
    }
}

fn release_all(objects: Vec<Id>) {
    for object in objects {
        counted::release(object);
    }
}

fn extract_certificates(certificates: Id) -> Option<Vec<Id>> {
    let list = if collections::is_array(certificates) {
        collections::array_items(certificates)
    } else {
        vec![certificates]
    };
    if list.is_empty() || list.iter().any(|&item| certificate_of(item).is_none()) {
        return None;
    }
    Some(list)
}

fn extract_policies(policies: Id) -> Option<Vec<Id>> {
    if policies == 0 {
        return Some(Vec::new());
    }
    let list = if collections::is_array(policies) {
        collections::array_items(policies)
    } else {
        vec![policies]
    };
    if list.iter().any(|&item| policy_of(item).is_none()) {
        return None;
    }
    Some(list)
}

fn ensure_evaluated(lock: &Mutex<TrustState>) -> Evaluation {
    let (certificates, policies, custom_anchors, exception) = {
        let state = lock.lock().unwrap();
        if let Some(existing) = &state.evaluation {
            return existing.clone();
        }
        let certificates: Vec<(Id, Arc<Certificate>)> = state
            .certificates
            .iter()
            .filter_map(|&id| certificate_of(id).map(|certificate| (id, certificate)))
            .collect();
        let policies: Vec<PolicyKind> = state.policies.iter().filter_map(|&id| policy_of(id)).collect();
        let custom_anchors: Option<Vec<Arc<Certificate>>> = state
            .custom_anchors
            .as_ref()
            .map(|ids| ids.iter().filter_map(|&id| certificate_of(id)).collect());
        (certificates, policies, custom_anchors, state.exception)
    };
    let evaluation = run_evaluation(&certificates, &policies, custom_anchors.as_deref(), exception);
    let old_chain = {
        let mut state = lock.lock().unwrap();
        let previous = state.evaluation.replace(evaluation.clone());
        previous.map_or_else(Vec::new, |previous| previous.evaluated_chain)
    };
    release_all(old_chain);
    evaluation
}
