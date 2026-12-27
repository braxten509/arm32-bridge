//! X.509 certificate trust evaluation delegated to the platform's maintained verifier.
//!
//! Used by `super::trust` to evaluate a `SecTrustRef` via OpenSSL 3 `X509_verify_cert` on PC
//! builds and Android `PKIX CertPathValidator` on phones, preserving caller anchors,
//! `anchor_certificates_only`, `verify_date`, SSL policies, revocation flags, OCSP responses,
//! and saved trust exceptions.
//!
//! Uses `crate::apple::core_data::crypto`, `crate::apple::shared::counted`,
//! `crate::apple_objects::runtime::Id`, `crate::apple_system::secure_channel`, and
//! `super::{certificate, trust}`.
//!
//! Main parts, in order: trust result/failure constants, policy and evaluation types, and
//! `run_evaluation`.

use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use crate::apple::core_data::crypto;
use crate::apple::shared::counted;
use crate::apple_objects::runtime::Id;
use crate::apple_system::secure_channel::{
    verify_certificate_chain, TrustPolicyRequest, TrustVerifyRequest, VERIFY_FAILURE_EXPIRED,
    VERIFY_FAILURE_EXTENDED_USAGE, VERIFY_FAILURE_HOSTNAME_MISMATCH, VERIFY_FAILURE_REVOKED, VERIFY_FAILURE_WEAK_KEY,
};

use super::certificate::Certificate;
use super::trust::make_certificate_object;

/// `SecTrustResultType` values.
pub(super) const TRUST_RESULT_INVALID: u32 = 0;
pub(super) const TRUST_RESULT_PROCEED: u32 = 1;
pub(super) const TRUST_RESULT_UNSPECIFIED: u32 = 4;
pub(super) const TRUST_RESULT_RECOVERABLE_FAILURE: u32 = 5;
pub(super) const TRUST_RESULT_FATAL_FAILURE: u32 = 6;

/// Recoverable trust failure bit flags mapped to `SecTrustEvaluateWithError` codes.
pub(super) const FAILURE_EXPIRED: u32 = VERIFY_FAILURE_EXPIRED;
pub(super) const FAILURE_HOSTNAME_MISMATCH: u32 = VERIFY_FAILURE_HOSTNAME_MISMATCH;
pub(super) const FAILURE_EXTENDED_USAGE: u32 = VERIFY_FAILURE_EXTENDED_USAGE;
pub(super) const FAILURE_WEAK_KEY: u32 = VERIFY_FAILURE_WEAK_KEY;
pub(super) const FAILURE_REVOKED: u32 = VERIFY_FAILURE_REVOKED;

#[derive(Clone)]
pub(super) enum PolicyKind {
    BasicX509,
    Ssl { server: bool, hostname: Option<String> },
    Revocation { flags: usize },
}

#[derive(Clone, Copy)]
pub(super) struct TrustException {
    pub(super) leaf_digest: [u8; 32],
    pub(super) allowed_failures: u32,
}

#[derive(Clone, Copy)]
pub(super) struct EvaluationSummary {
    pub(super) result: u32,
    pub(super) recoverable_failures: u32,
    pub(super) fatal: bool,
    pub(super) evaluated_unix_seconds: f64,
}

pub(super) struct Evaluation {
    pub(super) summary: EvaluationSummary,
    pub(super) evaluated_chain: Vec<Id>,
}

/// Evaluates `certificates` using the platform's maintained X.509 verifier.
#[allow(clippy::too_many_arguments)]
pub(super) fn run_evaluation(
    certificates: &[(Id, Arc<Certificate>)],
    policies: &[PolicyKind],
    custom_anchors: Option<&[Arc<Certificate>]>,
    anchor_certificates_only: bool,
    verify_date_unix: Option<i64>,
    ocsp_responses: &[Vec<u8>],
    exception: Option<TrustException>,
) -> Evaluation {
    let now_seconds = verify_date_unix.map_or_else(
        || {
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0.0, |duration| duration.as_secs_f64())
        },
        |seconds| seconds as f64,
    );

    let Some((leaf_id, leaf)) = certificates.first() else {
        return Evaluation {
            summary: EvaluationSummary {
                result: TRUST_RESULT_FATAL_FAILURE,
                recoverable_failures: 0,
                fatal: true,
                evaluated_unix_seconds: now_seconds,
            },
            evaluated_chain: Vec::new(),
        };
    };

    let certificate_slices: Vec<&[u8]> = certificates.iter().map(|(_, cert)| cert.raw.as_slice()).collect();
    let policy_requests: Vec<TrustPolicyRequest> = policies
        .iter()
        .map(|policy| match policy {
            PolicyKind::BasicX509 => TrustPolicyRequest::BasicX509,
            PolicyKind::Ssl { server, hostname } => TrustPolicyRequest::Ssl {
                server: *server,
                hostname: hostname.clone(),
            },
            PolicyKind::Revocation { flags } => TrustPolicyRequest::Revocation { flags: *flags },
        })
        .collect();
    let anchor_slices: Option<Vec<&[u8]>> =
        custom_anchors.map(|anchors| anchors.iter().map(|cert| cert.raw.as_slice()).collect());
    let ocsp_slices: Vec<&[u8]> = ocsp_responses.iter().map(Vec::as_slice).collect();

    let request = TrustVerifyRequest {
        certificates_der: &certificate_slices,
        policies: &policy_requests,
        custom_anchors_der: anchor_slices.as_deref(),
        anchor_certificates_only,
        verify_date_unix,
        ocsp_responses_der: &ocsp_slices,
    };
    let outcome = verify_certificate_chain(&request);

    let evaluated_chain = if !outcome.verified_chain_der.is_empty() {
        outcome
            .verified_chain_der
            .iter()
            .enumerate()
            .filter_map(|(index, der)| {
                if index == 0 && der.as_slice() == leaf.raw.as_slice() {
                    Some(counted::retain(*leaf_id))
                } else {
                    Certificate::from_der(der).and_then(|parsed| make_certificate_object(Arc::new(parsed)))
                }
            })
            .collect()
    } else {
        certificates.iter().map(|&(id, _)| counted::retain(id)).collect()
    };

    let recoverable = outcome.failure_flags;
    let fatal = outcome.fatal;
    let result = if fatal {
        TRUST_RESULT_FATAL_FAILURE
    } else if recoverable == 0 {
        TRUST_RESULT_UNSPECIFIED
    } else if let Some(saved) = exception {
        let leaf_digest = crypto::sha256(&leaf.raw);
        if saved.leaf_digest == leaf_digest && (recoverable & !saved.allowed_failures) == 0 {
            TRUST_RESULT_PROCEED
        } else {
            TRUST_RESULT_RECOVERABLE_FAILURE
        }
    } else {
        TRUST_RESULT_RECOVERABLE_FAILURE
    };

    Evaluation {
        summary: EvaluationSummary {
            result,
            recoverable_failures: recoverable,
            fatal,
            evaluated_unix_seconds: now_seconds,
        },
        evaluated_chain,
    }
}
