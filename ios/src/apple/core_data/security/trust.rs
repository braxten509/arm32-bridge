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
    run_evaluation, Evaluation, EvaluationSummary, PolicyKind, TrustException, FAILURE_EXPIRED, FAILURE_EXTENDED_USAGE,
    FAILURE_HOSTNAME_MISMATCH, FAILURE_REVOKED, FAILURE_WEAK_KEY, TRUST_RESULT_PROCEED, TRUST_RESULT_UNSPECIFIED,
};
use super::{
    set_cf_error, CERT_EXPIRED, CERT_REVOKED, HOST_MISMATCH, INVALID_PURPOSE, NOT_TRUSTED, PARAM_ERROR, SUCCESS,
    WEAK_KEY,
};

const EXCEPTION_MAGIC: &[u8; 5] = b"GBTE\x01";
const EXCEPTION_BYTES: usize = 5 + 32 + 4;
const OBJECT_INSTANCE_SIZE: usize = 16;
const PAYLOAD_OFFSET: usize = 8;

static CERTIFICATE_CLASS: OnceLock<Class> = OnceLock::new();
static CERTIFICATE_TYPE_ID: OnceLock<usize> = OnceLock::new();
static POLICY_CLASS: OnceLock<Class> = OnceLock::new();
static POLICY_TYPE_ID: OnceLock<usize> = OnceLock::new();
static TRUST_CLASS: OnceLock<Class> = OnceLock::new();
static TRUST_TYPE_ID: OnceLock<usize> = OnceLock::new();

pub(super) struct TrustState {
    pub(super) certificates: Vec<Id>,
    pub(super) policies: Vec<Id>,
    pub(super) custom_anchors: Option<Vec<Id>>,
    pub(super) anchor_certificates_only: bool,
    pub(super) verify_date_unix: Option<i64>,
    pub(super) network_fetch_allowed: bool,
    pub(super) ocsp_responses: Vec<Vec<u8>>,
    pub(super) exception: Option<TrustException>,
    pub(super) generation: u64,
    pub(super) evaluation: Option<Evaluation>,
}

/// Registers `__SecCertificate`, `__SecPolicy`, `__SecTrust`, and all certificate/policy/trust APIs.
pub(super) fn register(registry: &mut Registry) {
    let certificate_class = define_class("__SecCertificate", "NSObject", OBJECT_INSTANCE_SIZE);
    let policy_class = define_class("__SecPolicy", "NSObject", OBJECT_INSTANCE_SIZE);
    let trust_class = define_class("__SecTrust", "NSObject", OBJECT_INSTANCE_SIZE);
    let certificate_type = type_ids::bind_counted_class(certificate_class);
    let policy_type = type_ids::bind_counted_class(policy_class);
    let trust_type = type_ids::bind_counted_class(trust_class);
    let _ = CERTIFICATE_CLASS.set(certificate_class);
    let _ = CERTIFICATE_TYPE_ID.set(certificate_type);
    let _ = POLICY_CLASS.set(policy_class);
    let _ = POLICY_TYPE_ID.set(policy_type);
    let _ = TRUST_CLASS.set(trust_class);
    let _ = TRUST_TYPE_ID.set(trust_type);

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
        anchor_certificates_only: true,
        verify_date_unix: None,
        network_fetch_allowed: true,
        ocsp_responses: Vec::new(),
        exception: None,
        generation: 0,
        evaluation: None,
    };
    let trust = make_trust_object(state);
    if trust.is_none() {
        counted::release(policy);
    }
    trust
}

/// Creates a retained `SecTrustRef` from DER-encoded certificates and an SSL policy.
pub fn create_trust_for_der_chain(
    chain_der: &[Vec<u8>],
    server_name: Option<&str>,
    is_server_check: bool,
) -> Option<Id> {
    let mut cert_ids = Vec::with_capacity(chain_der.len());
    for der in chain_der {
        if let Some(parsed) = Certificate::from_der(der) {
            if let Some(cert_id) = make_certificate_object(Arc::new(parsed)) {
                cert_ids.push(cert_id);
            }
        }
    }
    if cert_ids.is_empty() {
        return None;
    }
    let policy = make_policy_object(PolicyKind::Ssl {
        server: is_server_check,
        hostname: server_name.filter(|name| !name.is_empty()).map(String::from),
    });
    let Some(policy) = policy else {
        release_all(cert_ids);
        return None;
    };
    let state = TrustState {
        certificates: cert_ids,
        policies: vec![policy],
        custom_anchors: None,
        anchor_certificates_only: true,
        verify_date_unix: None,
        network_fetch_allowed: true,
        ocsp_responses: Vec::new(),
        exception: None,
        generation: 0,
        evaluation: None,
    };
    let trust = make_trust_object(state);
    if trust.is_none() {
        counted::release(policy);
    }
    trust
}

/// Evaluates `trust` and reports whether the resulting trust status permits proceeding.
pub fn evaluate_trust_ok(trust: Id) -> Result<bool, i32> {
    let Some(lock) = trust_of(trust) else {
        return Err(PARAM_ERROR);
    };
    let evaluation = ensure_evaluated(lock);
    Ok(evaluation.result == TRUST_RESULT_PROCEED || evaluation.result == TRUST_RESULT_UNSPECIFIED)
}

/// Extracts a `SecKeyRef` public key from a parsed `Certificate`.
pub(super) fn public_key_from_certificate(certificate: &Certificate) -> Id {
    match certificate.public_key {
        SubjectPublicKey::Rsa(_) => super::rsa::PublicKey::from_der(&certificate.spki_raw)
            .and_then(|key| make_key_object(Key::RsaPublic(key)))
            .unwrap_or(0),
        SubjectPublicKey::Ec(_) => super::elliptic_curve::PublicKey::from_spki(&certificate.spki_raw)
            .and_then(|key| make_key_object(Key::EcPublic(key)))
            .unwrap_or(0),
        SubjectPublicKey::Unsupported => 0,
    }
}

pub(super) fn certificate_type_id() -> usize {
    CERTIFICATE_TYPE_ID.get().copied().unwrap_or(0)
}

pub(super) fn policy_type_id() -> usize {
    POLICY_TYPE_ID.get().copied().unwrap_or(0)
}

pub(super) fn trust_type_id() -> usize {
    TRUST_TYPE_ID.get().copied().unwrap_or(0)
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
        anchor_certificates_only: true,
        verify_date_unix: None,
        network_fetch_allowed: true,
        ocsp_responses: Vec::new(),
        exception: None,
        generation: 0,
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
        state.generation = state.generation.wrapping_add(1);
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
        state.generation = state.generation.wrapping_add(1);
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
        state.generation = state.generation.wrapping_add(1);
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
        (string::hand_out("ExtendedValidation"), extended_validation),
        (string::hand_out("TrustEvaluationDate"), date),
        (string::hand_out("TrustResultValue"), result_number),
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

pub(super) extern "C" fn sec_trust_evaluate_with_error(trust: Id, error_out: *mut Id) -> u8 {
    let Some(lock) = trust_of(trust) else {
        set_cf_error(error_out, PARAM_ERROR, "Invalid SecTrustRef");
        return 0;
    };
    let evaluation = ensure_evaluated(lock);
    if evaluation.result == TRUST_RESULT_PROCEED || evaluation.result == TRUST_RESULT_UNSPECIFIED {
        return 1;
    }
    let (status, message) = if evaluation.recoverable_failures & FAILURE_REVOKED != 0 {
        (CERT_REVOKED, "Certificate has been revoked")
    } else if evaluation.fatal {
        (NOT_TRUSTED, "Certificate trust evaluation failed")
    } else if evaluation.recoverable_failures & FAILURE_WEAK_KEY != 0 {
        (WEAK_KEY, "Certificate key size is not allowed")
    } else if evaluation.recoverable_failures & FAILURE_HOSTNAME_MISMATCH != 0 {
        (HOST_MISMATCH, "Certificate host name mismatch")
    } else if evaluation.recoverable_failures & FAILURE_EXTENDED_USAGE != 0 {
        (INVALID_PURPOSE, "Certificate is not valid for this purpose")
    } else if evaluation.recoverable_failures & FAILURE_EXPIRED != 0 {
        (CERT_EXPIRED, "Certificate has expired or is not yet valid")
    } else {
        (NOT_TRUSTED, "Certificate is not trusted")
    };
    set_cf_error(error_out, status, message);
    0
}

pub(super) extern "C" fn sec_trust_copy_public_key(trust: Id) -> Id {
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
    public_key_from_certificate(&leaf)
}

pub(super) fn make_policy_object(kind: PolicyKind) -> Option<Id> {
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

pub(super) fn trust_of(object: Id) -> Option<&'static Mutex<TrustState>> {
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

pub(super) fn release_all(objects: Vec<Id>) {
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

pub(super) fn ensure_evaluated(lock: &Mutex<TrustState>) -> EvaluationSummary {
    let (generation, certificates, policies, custom_anchors, anchor_only, verify_date, ocsp_responses, exception) = {
        let state = lock.lock().unwrap();
        if let Some(existing) = &state.evaluation {
            return existing.summary;
        }
        let certificates: Vec<(Id, Arc<Certificate>)> = state
            .certificates
            .iter()
            .filter_map(|&id| certificate_of(id).map(|certificate| (counted::retain(id), certificate)))
            .collect();
        let policies: Vec<PolicyKind> = state.policies.iter().filter_map(|&id| policy_of(id)).collect();
        let custom_anchors: Option<Vec<Arc<Certificate>>> = state
            .custom_anchors
            .as_ref()
            .map(|ids| ids.iter().filter_map(|&id| certificate_of(id)).collect());
        (
            state.generation,
            certificates,
            policies,
            custom_anchors,
            state.anchor_certificates_only,
            state.verify_date_unix,
            state.ocsp_responses.clone(),
            state.exception,
        )
    };
    let evaluation = run_evaluation(
        &certificates,
        &policies,
        custom_anchors.as_deref(),
        anchor_only,
        verify_date,
        &ocsp_responses,
        exception,
    );
    for (retained_id, _) in certificates {
        counted::release(retained_id);
    }
    let summary = evaluation.summary;
    let discard_chain = {
        let mut state = lock.lock().unwrap();
        if state.generation == generation {
            state
                .evaluation
                .replace(evaluation)
                .map_or_else(Vec::new, |previous| previous.evaluated_chain)
        } else {
            evaluation.evaluated_chain
        }
    };
    release_all(discard_chain);
    summary
}
