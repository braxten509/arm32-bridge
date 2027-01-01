//! Extended `SecCertificate*`, `SecPolicy*`, and `SecTrust*` C APIs.
//!
//! Used by `super::register` to expose certificate key/summary/type-ID calls, revocation policy
//! creation, and trust options (`SecTrustCopyResult`, `SecTrustGetTrustResult`,
//! `SecTrustSetVerifyDate`, `SecTrustSetNetworkFetchAllowed`, `SecTrustSetAnchorCertificatesOnly`,
//! `SecTrustSetOCSPResponse`, and async trust evaluation).
//!
//! Uses `crate::apple::core_data::{collections, data, dates, string}`,
//! `crate::apple::services::{extras, network::support::dispatch_closure}`, and
//! `crate::apple::shared::counted`. Also uses `crate::apple_objects::runtime`,
//! `crate::apple_system::mach`, `crate::loader::symbols`, and `super::{trust, trust_chain}`.
//!
//! Main parts, in order: epoch offset constant, `register`, certificate and policy entry points,
//! and trust option/result/async entry points.

use crate::apple::core_data::{collections, data, dates, string};
use crate::apple::services::extras;
use crate::apple::services::network::support::dispatch_closure;
use crate::apple::shared::counted;
use crate::apple_objects::runtime::Id;
use crate::apple_system::mach::{self, BlockHeader};
use crate::loader::symbols::Registry;

use super::trust::{
    certificate_of, certificate_type_id, ensure_evaluated, make_policy_object, policy_type_id,
    public_key_from_certificate, release_all, sec_trust_copy_public_key, sec_trust_evaluate_with_error, trust_of,
    trust_type_id,
};
use super::trust_chain::{PolicyKind, TRUST_RESULT_INVALID};
use super::{PARAM_ERROR, SUCCESS};

/// Seconds between Unix epoch (1970-01-01) and Apple CoreFoundation epoch (2001-01-01).
const APPLE_EPOCH_OFFSET_SECONDS: f64 = 978_307_200.0;

/// Registers the extended `SecCertificate*`, `SecPolicy*`, and `SecTrust*` entry points.
pub(super) fn register(registry: &mut Registry) {
    registry.function("SecCertificateGetTypeID", sec_certificate_get_type_id as usize);
    registry.function("SecCertificateCopyKey", sec_certificate_copy_key as usize);
    registry.function("SecCertificateCopyPublicKey", sec_certificate_copy_key as usize);
    registry.function(
        "SecCertificateCopySubjectSummary",
        sec_certificate_copy_subject_summary as usize,
    );
    registry.function("SecPolicyGetTypeID", sec_policy_get_type_id as usize);
    registry.function("SecPolicyCreateRevocation", sec_policy_create_revocation as usize);
    registry.function("SecTrustGetTypeID", sec_trust_get_type_id as usize);
    registry.function("SecTrustGetCertificateCount", sec_trust_cert_count as usize);
    registry.function("SecTrustGetCertificateAtIndex", sec_trust_cert_at as usize);
    registry.function(
        "SecTrustCopyCertificateChain",
        sec_trust_copy_certificate_chain as usize,
    );
    registry.function("SecTrustCopyKey", sec_trust_copy_public_key as usize);
    registry.function("SecTrustCopyResult", sec_trust_copy_result as usize);
    registry.function("SecTrustGetTrustResult", sec_trust_get_trust_result as usize);
    registry.function("SecTrustSetVerifyDate", sec_trust_set_verify_date as usize);
    registry.function(
        "SecTrustSetNetworkFetchAllowed",
        sec_trust_set_network_fetch_allowed as usize,
    );
    registry.function(
        "SecTrustGetNetworkFetchAllowed",
        sec_trust_get_network_fetch_allowed as usize,
    );
    registry.function(
        "SecTrustSetAnchorCertificatesOnly",
        sec_trust_set_anchor_certificates_only as usize,
    );
    registry.function("SecTrustSetOCSPResponse", sec_trust_set_ocsp_response as usize);
    registry.function("SecTrustCopyPolicies", sec_trust_copy_policies as usize);
    registry.function(
        "SecTrustCopyCustomAnchorCertificates",
        sec_trust_copy_custom_anchor_certificates as usize,
    );
    registry.function("SecTrustEvaluateAsync", sec_trust_evaluate_async as usize);
    registry.function(
        "SecTrustEvaluateAsyncWithError",
        sec_trust_evaluate_async_with_error as usize,
    );
}

extern "C" fn sec_certificate_get_type_id() -> usize {
    certificate_type_id()
}

extern "C" fn sec_certificate_copy_key(certificate: Id) -> Id {
    let Some(parsed) = certificate_of(certificate) else {
        return 0;
    };
    public_key_from_certificate(&parsed)
}

extern "C" fn sec_certificate_copy_subject_summary(certificate: Id) -> Id {
    let Some(parsed) = certificate_of(certificate) else {
        return 0;
    };
    // Apple names every common name, the last one first.
    let mut names: Vec<&str> = parsed.common_names.iter().rev().map(String::as_str).collect();
    if names.is_empty() {
        names.extend(parsed.san_dns_names.first().map(String::as_str));
    }
    string::make(&names.join(", "))
}

extern "C" fn sec_policy_get_type_id() -> usize {
    policy_type_id()
}

extern "C" fn sec_policy_create_revocation(revocation_flags: usize) -> Id {
    make_policy_object(PolicyKind::Revocation {
        flags: revocation_flags,
    })
    .unwrap_or(0)
}

extern "C" fn sec_trust_get_type_id() -> usize {
    trust_type_id()
}

extern "C" fn sec_trust_cert_count(trust: Id) -> isize {
    let Some(lock) = trust_of(trust) else {
        return 0;
    };
    let state = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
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
    let state = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let list = state
        .evaluation
        .as_ref()
        .filter(|evaluation| !evaluation.evaluated_chain.is_empty())
        .map_or(&state.certificates, |evaluation| &evaluation.evaluated_chain);
    list.get(index as usize).copied().unwrap_or(0)
}

/// Returns a retained array of the evaluated certificate chain (or input certificates before evaluation).
extern "C" fn sec_trust_copy_certificate_chain(trust: Id) -> Id {
    let Some(lock) = trust_of(trust) else {
        return 0;
    };
    let retained: Vec<Id> = {
        let state = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let list = state
            .evaluation
            .as_ref()
            .filter(|evaluation| !evaluation.evaluated_chain.is_empty())
            .map_or(&state.certificates, |evaluation| &evaluation.evaluated_chain);
        list.iter().map(|&cert| counted::retain(cert)).collect()
    };
    if retained.is_empty() {
        return 0;
    }
    let array = collections::array_from(&retained);
    release_all(retained);
    array
}

extern "C" fn sec_trust_copy_result(trust: Id) -> Id {
    let Some(lock) = trust_of(trust) else {
        return 0;
    };
    let evaluation = ensure_evaluated(lock);
    let date = extras::date_from_unix_seconds(evaluation.evaluated_unix_seconds);
    let result_number = collections::number_int(i64::from(evaluation.result));
    let details = collections::array_from(&[]);
    let pairs = [
        (string::make("TrustResultValue"), result_number),
        (string::make("TrustEvaluationDate"), date),
        (string::make("TrustResultDetails"), details),
    ];
    let dictionary = collections::dictionary_from(&pairs);
    for (key_string, value_object) in pairs {
        counted::release(key_string);
        counted::release(value_object);
    }
    dictionary
}

extern "C" fn sec_trust_get_trust_result(trust: Id, result_out: *mut u32) -> i32 {
    if result_out.is_null() {
        return PARAM_ERROR;
    }
    let Some(lock) = trust_of(trust) else {
        return PARAM_ERROR;
    };
    let state = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let value = state
        .evaluation
        .as_ref()
        .map_or(TRUST_RESULT_INVALID, |evaluation| evaluation.summary.result);
    unsafe { *result_out = value };
    SUCCESS
}

extern "C" fn sec_trust_set_verify_date(trust: Id, verify_date: Id) -> i32 {
    let Some(lock) = trust_of(trust) else {
        return PARAM_ERROR;
    };
    let next_unix = if verify_date == 0 {
        None
    } else {
        let apple_seconds = dates::date_seconds(verify_date);
        Some((apple_seconds + APPLE_EPOCH_OFFSET_SECONDS).floor() as i64)
    };
    let old_chain = {
        let mut state = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        state.generation = state.generation.wrapping_add(1);
        state.verify_date_unix = next_unix;
        state
            .evaluation
            .take()
            .map_or_else(Vec::new, |evaluation| evaluation.evaluated_chain)
    };
    release_all(old_chain);
    SUCCESS
}

extern "C" fn sec_trust_set_network_fetch_allowed(trust: Id, allow_fetch: u8) -> i32 {
    let Some(lock) = trust_of(trust) else {
        return PARAM_ERROR;
    };
    let old_chain = {
        let mut state = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        state.generation = state.generation.wrapping_add(1);
        state.network_fetch_allowed = allow_fetch != 0;
        state
            .evaluation
            .take()
            .map_or_else(Vec::new, |evaluation| evaluation.evaluated_chain)
    };
    release_all(old_chain);
    SUCCESS
}

extern "C" fn sec_trust_get_network_fetch_allowed(trust: Id, allow_fetch_out: *mut u8) -> i32 {
    if allow_fetch_out.is_null() {
        return PARAM_ERROR;
    }
    let Some(lock) = trust_of(trust) else {
        return PARAM_ERROR;
    };
    let allowed = lock
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .network_fetch_allowed;
    unsafe { *allow_fetch_out = u8::from(allowed) };
    SUCCESS
}

extern "C" fn sec_trust_set_anchor_certificates_only(trust: Id, anchor_certificates_only: u8) -> i32 {
    let Some(lock) = trust_of(trust) else {
        return PARAM_ERROR;
    };
    let old_chain = {
        let mut state = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        state.generation = state.generation.wrapping_add(1);
        state.anchor_certificates_only = anchor_certificates_only != 0;
        state
            .evaluation
            .take()
            .map_or_else(Vec::new, |evaluation| evaluation.evaluated_chain)
    };
    release_all(old_chain);
    SUCCESS
}

extern "C" fn sec_trust_set_ocsp_response(trust: Id, response_data: Id) -> i32 {
    let Some(lock) = trust_of(trust) else {
        return PARAM_ERROR;
    };
    let responses = if response_data == 0 {
        Vec::new()
    } else if data::is_data(response_data) {
        vec![data::bytes(response_data)]
    } else if collections::is_array(response_data) {
        let items = collections::array_items(response_data);
        if items.iter().any(|&item| !data::is_data(item)) {
            return PARAM_ERROR;
        }
        items.into_iter().map(data::bytes).collect()
    } else {
        return PARAM_ERROR;
    };
    let old_chain = {
        let mut state = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        state.generation = state.generation.wrapping_add(1);
        state.ocsp_responses = responses;
        state
            .evaluation
            .take()
            .map_or_else(Vec::new, |evaluation| evaluation.evaluated_chain)
    };
    release_all(old_chain);
    SUCCESS
}

extern "C" fn sec_trust_copy_policies(trust: Id, policies_out: *mut Id) -> i32 {
    if policies_out.is_null() {
        return PARAM_ERROR;
    }
    let Some(lock) = trust_of(trust) else {
        return PARAM_ERROR;
    };
    let retained: Vec<Id> = {
        let state = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        state.policies.iter().map(|&id| counted::retain(id)).collect()
    };
    let array = collections::array_from(&retained);
    release_all(retained);
    unsafe { *policies_out = array };
    SUCCESS
}

extern "C" fn sec_trust_copy_custom_anchor_certificates(trust: Id, anchors_out: *mut Id) -> i32 {
    if anchors_out.is_null() {
        return PARAM_ERROR;
    }
    let Some(lock) = trust_of(trust) else {
        return PARAM_ERROR;
    };
    let retained: Option<Vec<Id>> = {
        let state = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        state
            .custom_anchors
            .as_ref()
            .map(|items| items.iter().map(|&id| counted::retain(id)).collect())
    };
    let array = match retained {
        Some(items) => {
            let copied = collections::array_from(&items);
            release_all(items);
            copied
        }
        None => 0,
    };
    unsafe { *anchors_out = array };
    SUCCESS
}

extern "C" fn sec_trust_evaluate_async(trust: Id, queue: usize, result_block: usize) -> i32 {
    if trust_of(trust).is_none() || result_block == 0 {
        return PARAM_ERROR;
    }
    let copied_block = mach::block_copy(result_block as *mut BlockHeader) as usize;
    counted::retain(trust);
    dispatch_closure(queue, move || {
        let result = trust_of(trust)
            .map(|lock| ensure_evaluated(lock).result)
            .unwrap_or(TRUST_RESULT_INVALID);
        let invoke: extern "C" fn(usize, Id, u32) =
            unsafe { std::mem::transmute((*(copied_block as *const BlockHeader)).invoke) };
        invoke(copied_block, trust, result);
        counted::release(trust);
        mach::block_release(copied_block as *mut BlockHeader);
    });
    SUCCESS
}

extern "C" fn sec_trust_evaluate_async_with_error(trust: Id, queue: usize, result_block: usize) -> i32 {
    if trust_of(trust).is_none() || result_block == 0 {
        return PARAM_ERROR;
    }
    let copied_block = mach::block_copy(result_block as *mut BlockHeader) as usize;
    counted::retain(trust);
    dispatch_closure(queue, move || {
        let mut error_out: Id = 0;
        let ok = sec_trust_evaluate_with_error(trust, &mut error_out) != 0;
        let invoke: extern "C" fn(usize, Id, bool, Id) =
            unsafe { std::mem::transmute((*(copied_block as *const BlockHeader)).invoke) };
        invoke(copied_block, trust, ok, error_out);
        if error_out != 0 {
            counted::release(error_out);
        }
        counted::release(trust);
        mach::block_release(copied_block as *mut BlockHeader);
    });
    SUCCESS
}
