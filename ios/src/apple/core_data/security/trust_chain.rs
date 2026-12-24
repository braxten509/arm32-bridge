//! X.509 certificate chain building, policy checks, and Linux/Android system root CA loading.
//!
//! Used by `super::trust` to evaluate a `SecTrustRef` against system or custom anchor
//! certificates, SSL hostname and Extended Key Usage policies, validity windows, and saved
//! trust exceptions.
//!
//! Uses `crate::apple::core_data::crypto`, `crate::apple::shared::counted`,
//! `crate::apple_objects::runtime::Id`, and `super::{certificate, der, trust}`.
//!
//! Main parts, in order: trust result/failure constants and system anchor paths, policy and
//! evaluation structs, public `run_evaluation`, and private chain-search and anchor-loader
//! helpers.

use std::sync::{Arc, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::apple::core_data::crypto;
use crate::apple::shared::counted;
use crate::apple_objects::runtime::Id;

use super::certificate::{Certificate, OID_CLIENT_AUTH, OID_SERVER_AUTH};
use super::der;
use super::trust::make_certificate_object;

/// `SecTrustResultType` values.
pub(super) const TRUST_RESULT_PROCEED: u32 = 1;
pub(super) const TRUST_RESULT_UNSPECIFIED: u32 = 4;
pub(super) const TRUST_RESULT_RECOVERABLE_FAILURE: u32 = 5;
pub(super) const TRUST_RESULT_FATAL_FAILURE: u32 = 6;

/// Recoverable trust failure bit flags stored in `SecTrustCopyExceptions` blobs.
pub(super) const FAILURE_UNTRUSTED_ROOT: u32 = 1 << 0;
pub(super) const FAILURE_EXPIRED: u32 = 1 << 1;
pub(super) const FAILURE_HOSTNAME_MISMATCH: u32 = 1 << 2;
pub(super) const FAILURE_EXTENDED_USAGE: u32 = 1 << 3;

const MAXIMUM_CHAIN_DEPTH: usize = 10;

const SYSTEM_PEM_BUNDLES: &[&str] = &[
    "/etc/ssl/certs/ca-certificates.crt",
    "/etc/ssl/cert.pem",
    "/etc/pki/tls/certs/ca-bundle.crt",
];
const SYSTEM_CERT_DIRECTORIES: &[&str] = &["/apex/com.android.conscrypt/cacerts", "/system/etc/security/cacerts"];

#[derive(Clone)]
pub(super) enum PolicyKind {
    BasicX509,
    Ssl { server: bool, hostname: Option<String> },
}

#[derive(Clone, Copy)]
pub(super) struct TrustException {
    pub(super) leaf_digest: [u8; 32],
    pub(super) allowed_failures: u32,
}

#[derive(Clone)]
pub(super) struct Evaluation {
    pub(super) result: u32,
    pub(super) recoverable_failures: u32,
    pub(super) fatal: bool,
    pub(super) evaluated_unix_seconds: f64,
    pub(super) evaluated_chain: Vec<Id>,
}

/// Evaluates `certificates` against `policies`, anchors, current time, and optional `exception`.
pub(super) fn run_evaluation(
    certificates: &[(Id, Arc<Certificate>)],
    policies: &[PolicyKind],
    custom_anchors: Option<&[Arc<Certificate>]>,
    exception: Option<TrustException>,
) -> Evaluation {
    let now_seconds = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0.0, |duration| duration.as_secs_f64());
    let now_unix = now_seconds as i64;

    let Some((leaf_id, leaf)) = certificates.first() else {
        return Evaluation {
            result: TRUST_RESULT_FATAL_FAILURE,
            recoverable_failures: 0,
            fatal: true,
            evaluated_unix_seconds: now_seconds,
            evaluated_chain: Vec::new(),
        };
    };

    let anchors: &[Arc<Certificate>] = match custom_anchors {
        Some(custom) => custom,
        None => system_anchors(),
    };

    let mut recoverable = 0u32;
    let mut fatal = leaf.has_unknown_critical_extension;

    for policy in policies {
        if let PolicyKind::Ssl { server, hostname } = policy {
            if let Some(expected_host) = hostname {
                if !leaf.matches_hostname(expected_host) {
                    recoverable |= FAILURE_HOSTNAME_MISMATCH;
                }
            }
            let required_eku = if *server { OID_SERVER_AUTH } else { OID_CLIENT_AUTH };
            if !leaf.allows_extended_usage(required_eku) {
                recoverable |= FAILURE_EXTENDED_USAGE;
            }
        }
    }

    let intermediates: Vec<&Arc<Certificate>> = certificates[1..].iter().map(|(_, cert)| cert).collect();
    let mut visited = vec![leaf.raw.as_slice()];
    let mut built_chain: Vec<Arc<Certificate>> = vec![Arc::clone(leaf)];
    let mut chain_expired = !leaf.is_valid_at(now_unix);

    let chain_trusted = find_trusted_chain(
        leaf,
        &intermediates,
        anchors,
        0,
        now_unix,
        &mut visited,
        &mut built_chain,
        &mut chain_expired,
        &mut fatal,
    );

    if !chain_trusted {
        recoverable |= FAILURE_UNTRUSTED_ROOT;
    }
    if chain_expired {
        recoverable |= FAILURE_EXPIRED;
    }

    let evaluated_chain = if chain_trusted {
        built_chain
            .into_iter()
            .enumerate()
            .filter_map(|(index, certificate)| {
                if index == 0 {
                    Some(counted::retain(*leaf_id))
                } else {
                    make_certificate_object(certificate)
                }
            })
            .collect()
    } else {
        certificates.iter().map(|&(id, _)| counted::retain(id)).collect()
    };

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
        result,
        recoverable_failures: recoverable,
        fatal,
        evaluated_unix_seconds: now_seconds,
        evaluated_chain,
    }
}

#[allow(clippy::too_many_arguments)]
fn find_trusted_chain<'a>(
    current: &'a Arc<Certificate>,
    intermediates: &[&'a Arc<Certificate>],
    anchors: &'a [Arc<Certificate>],
    depth: usize,
    now_unix: i64,
    visited: &mut Vec<&'a [u8]>,
    chain: &mut Vec<Arc<Certificate>>,
    any_expired: &mut bool,
    fatal: &mut bool,
) -> bool {
    if depth > MAXIMUM_CHAIN_DEPTH {
        return false;
    }
    if anchors.iter().any(|anchor| anchor.raw == current.raw) {
        return true;
    }
    for anchor in anchors {
        if anchor.subject_raw != current.issuer_raw
            || anchor.has_unknown_critical_extension
            || !anchor.can_sign_certificates()
            || !ca_permits_chain(anchor, chain)
        {
            continue;
        }
        if let Some(limit) = anchor.path_len_constraint {
            if depth > limit {
                continue;
            }
        }
        if current.verify_signed_by(anchor) {
            if !anchor.is_valid_at(now_unix) {
                *any_expired = true;
            }
            chain.push(Arc::clone(anchor));
            return true;
        }
    }
    for intermediate in intermediates {
        if intermediate.subject_raw != current.issuer_raw
            || visited.iter().any(|seen| *seen == intermediate.raw.as_slice())
            || !intermediate.can_sign_certificates()
            || !ca_permits_chain(intermediate, chain)
        {
            continue;
        }
        if let Some(limit) = intermediate.path_len_constraint {
            if depth > limit {
                continue;
            }
        }
        if !current.verify_signed_by(intermediate) {
            continue;
        }
        if intermediate.has_unknown_critical_extension {
            *fatal = true;
            return false;
        }
        let saved_expired = *any_expired;
        if !intermediate.is_valid_at(now_unix) {
            *any_expired = true;
        }
        visited.push(intermediate.raw.as_slice());
        chain.push(Arc::clone(intermediate));
        if find_trusted_chain(
            intermediate,
            intermediates,
            anchors,
            depth + 1,
            now_unix,
            visited,
            chain,
            any_expired,
            fatal,
        ) {
            return true;
        }
        chain.pop();
        visited.pop();
        *any_expired = saved_expired;
    }
    false
}

#[derive(Default)]
struct NameConstraints {
    permitted_dns: Vec<String>,
    excluded_dns: Vec<String>,
    permitted_ips: Vec<Vec<u8>>,
    excluded_ips: Vec<Vec<u8>>,
}

/// Checks RFC 5280 `nameConstraints` (if present on `ca`) against every subordinate certificate in `chain`.
fn ca_permits_chain(ca: &Certificate, chain: &[Arc<Certificate>]) -> bool {
    let Some(raw) = ca.name_constraints_raw.as_deref() else {
        return true;
    };
    let Some(constraints) = parse_name_constraints(raw) else {
        return false;
    };
    chain.iter().enumerate().all(|(index, cert)| {
        let use_cn_fallback = index == 0 && cert.san_dns_names.is_empty() && cert.san_ip_addresses.is_empty();
        let dns_names: Vec<&str> = if use_cn_fallback {
            cert.common_names
                .iter()
                .map(String::as_str)
                .filter(|name| name.contains('.') && !name.contains(' '))
                .collect()
        } else {
            cert.san_dns_names.iter().map(String::as_str).collect()
        };
        for dns in dns_names {
            if !constraints.permitted_dns.is_empty()
                && !constraints
                    .permitted_dns
                    .iter()
                    .any(|pattern| dns_subtree_matches(pattern, dns))
            {
                return false;
            }
            if constraints
                .excluded_dns
                .iter()
                .any(|pattern| dns_subtree_matches(pattern, dns))
            {
                return false;
            }
        }
        for ip in &cert.san_ip_addresses {
            if !constraints.permitted_ips.is_empty()
                && !constraints
                    .permitted_ips
                    .iter()
                    .any(|mask| ip_subtree_matches(mask, ip))
            {
                return false;
            }
            if constraints.excluded_ips.iter().any(|mask| ip_subtree_matches(mask, ip)) {
                return false;
            }
        }
        true
    })
}

fn parse_name_constraints(value: &[u8]) -> Option<NameConstraints> {
    let mut reader = der::Reader::new(der::single(value, der::SEQUENCE)?);
    let mut out = NameConstraints::default();
    if let Some(permitted) = reader.optional(der::CONTEXT_ZERO) {
        parse_general_subtrees(permitted, &mut out.permitted_dns, &mut out.permitted_ips)?;
    }
    if let Some(excluded) = reader.optional(der::CONTEXT_ONE) {
        parse_general_subtrees(excluded, &mut out.excluded_dns, &mut out.excluded_ips)?;
    }
    reader.is_empty().then_some(out)
}

fn parse_general_subtrees(body: &[u8], dns_out: &mut Vec<String>, ip_out: &mut Vec<Vec<u8>>) -> Option<()> {
    let mut reader = der::Reader::new(body);
    while !reader.is_empty() {
        let mut subtree = der::Reader::new(reader.expect(der::SEQUENCE)?);
        let base = subtree.read()?;
        if base.tag == der::IMPLICIT_TWO {
            dns_out.push(std::str::from_utf8(base.body).ok()?.to_string());
        } else if base.tag == der::IMPLICIT_SEVEN {
            if base.body.len() != 8 && base.body.len() != 32 {
                return None;
            }
            ip_out.push(base.body.to_vec());
        }
    }
    Some(())
}

fn dns_subtree_matches(constraint: &str, name: &str) -> bool {
    let constraint = constraint.trim_end_matches('.').to_ascii_lowercase();
    let candidate = name
        .strip_prefix("*.")
        .unwrap_or(name)
        .trim_end_matches('.')
        .to_ascii_lowercase();
    if constraint.is_empty() || candidate.is_empty() {
        return false;
    }
    if constraint.starts_with('.') {
        candidate.ends_with(&constraint) && candidate.len() > constraint.len()
    } else if candidate == constraint {
        true
    } else {
        candidate.len() > constraint.len()
            && candidate.ends_with(&constraint)
            && candidate.as_bytes()[candidate.len() - constraint.len() - 1] == b'.'
    }
}

fn ip_subtree_matches(constraint: &[u8], address: &[u8]) -> bool {
    let half = constraint.len() / 2;
    if address.len() != half || constraint.len() != half * 2 {
        return false;
    }
    let (base, mask) = constraint.split_at(half);
    address
        .iter()
        .zip(base)
        .zip(mask)
        .all(|((&addr_byte, &base_byte), &mask_byte)| (addr_byte & mask_byte) == (base_byte & mask_byte))
}

fn system_anchors() -> &'static [Arc<Certificate>] {
    static ANCHORS: OnceLock<Vec<Arc<Certificate>>> = OnceLock::new();
    ANCHORS.get_or_init(load_system_anchors)
}

fn load_system_anchors() -> Vec<Arc<Certificate>> {
    let mut certificates = Vec::new();
    for path in SYSTEM_PEM_BUNDLES {
        if let Ok(text) = std::fs::read_to_string(path) {
            for raw in der::decode_pem_certificates(&text) {
                if let Some(parsed) = Certificate::from_der(&raw) {
                    certificates.push(Arc::new(parsed));
                }
            }
            if !certificates.is_empty() {
                return certificates;
            }
        }
    }
    for directory in SYSTEM_CERT_DIRECTORIES {
        let Ok(entries) = std::fs::read_dir(directory) else {
            continue;
        };
        for entry in entries.flatten() {
            let Ok(bytes) = std::fs::read(entry.path()) else {
                continue;
            };
            if let Ok(text) = std::str::from_utf8(&bytes) {
                for raw in der::decode_pem_certificates(text) {
                    if let Some(parsed) = Certificate::from_der(&raw) {
                        certificates.push(Arc::new(parsed));
                    }
                }
            } else if let Some(parsed) = Certificate::from_der(&bytes) {
                certificates.push(Arc::new(parsed));
            }
        }
        if !certificates.is_empty() {
            return certificates;
        }
    }
    certificates
}
