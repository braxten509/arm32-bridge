//! Smart HTTP request matching and response fidelity (compression, redirects, conditional, Range).
//!
//! Used by `engine.rs` during Offline Play mode to match incoming game requests against the
//! recorded `Vault` using exact matching first, then controlled static-asset and volatile-query
//! fallbacks. Uses `crate::config::HostAction`, `crate::http`, and `crate::vault`.
//!
//! Main parts, in order: volatile query key lists, static asset extension list, `match_vault()`,
//! candidate scoring helpers, and response materialization.

use std::path::Path;

use sha2::{Digest, Sha256};

use crate::config::HostAction;
use crate::http::{
    apply_conditional_and_range, canonicalize_query, reconcile_encoding, status_reason, Request, Response,
};
use crate::vault::{Vault, VaultEntry};

/// Query parameters treated as cache-busters or ephemeral tokens during controlled fallback matching.
const VOLATILE_QUERY_KEYS: &[&str] = &[
    "v",
    "ver",
    "version",
    "cv",
    "cb",
    "cachebuster",
    "t",
    "ts",
    "timestamp",
    "time",
    "nonce",
    "rand",
    "random",
    "r",
    "sig",
    "signature",
    "st",
    "sh",
    "token",
    "session",
    "_",
];

/// File extensions treated as static assets where query-string cache busters may be dropped on fallback.
const STATIC_ASSET_EXTENSIONS: &[&str] = &[
    "png", "jpg", "jpeg", "webp", "gif", "bmp", "tga", "pvr", "pvrz", "ktx", "dds", "s8i", "svg", "ogg", "mp3", "wav",
    "m4a", "aac", "mp4", "webm", "mov", "bundle", "unity3d", "assets", "ress", "bin", "dat", "pak", "obb", "zip", "gz",
    "atlas", "skel", "fnt", "ttf", "otf", "plist", "xml", "css", "js", "html", "htm", "ico",
];

/// Looks up the best matching entry in `vault` for `request`, applying HTTP fidelity rules.
///
/// Order of precedence:
/// 1. Exact `(method, origin, normalized_path, canonical_query, vary_headers, body_fingerprint)`
///    preferring the active `build_id`.
/// 2. Controlled fallback: case-insensitive host, collapsed doubled slashes, and dropping volatile
///    query parameters for static assets / `Files`-routed hosts or matching non-volatile parameters.
/// 3. `HEAD` requests fall back to matching `GET` entries with an empty body.
pub fn match_vault(vault: &Vault, request: &Request, route: Option<&HostAction>, build_id: &str) -> Option<Response> {
    match_vault_with_fingerprint(vault, request, None, route, build_id)
}

/// Like `match_vault`, using `body_fingerprint` when a streamed request body is not held in RAM.
pub fn match_vault_with_fingerprint(
    vault: &Vault,
    request: &Request,
    body_fingerprint: Option<&str>,
    route: Option<&HostAction>,
    build_id: &str,
) -> Option<Response> {
    let entry = find_matching_entry_with_fingerprint(vault, request, body_fingerprint, route, build_id)?;
    materialize_response(vault, request, entry)
}

/// Finds the matching `VaultEntry` without reading its blob yet.
pub fn find_matching_entry<'a>(
    vault: &'a Vault,
    request: &Request,
    route: Option<&HostAction>,
    build_id: &str,
) -> Option<&'a VaultEntry> {
    find_matching_entry_with_fingerprint(vault, request, None, route, build_id)
}

/// Like `find_matching_entry`, accepting an explicit precomputed SHA-256 body fingerprint.
pub fn find_matching_entry_with_fingerprint<'a>(
    vault: &'a Vault,
    request: &Request,
    override_fingerprint: Option<&str>,
    route: Option<&HostAction>,
    build_id: &str,
) -> Option<&'a VaultEntry> {
    let method = request.normalized_method();
    let fallback_method = if method == "HEAD" { "GET" } else { method.as_str() };
    let origin = request.origin();
    let host = request.host.trim().to_ascii_lowercase();
    let normalized_path = request.normalized_path();
    let canonical_query = request.canonical_query();
    let body_fingerprint = override_fingerprint
        .map(str::to_string)
        .or_else(|| request.body_fingerprint());

    // 1. Exact match (same build preferred, then any build).
    let exact = pick_best_build(
        vault.entries().iter().filter(|entry| {
            method_matches(&entry.method, &method, fallback_method)
                && entry.origin == origin
                && entry.normalized_path == normalized_path
                && entry.canonical_query == canonical_query
                && entry.body_fingerprint == body_fingerprint
                && vary_matches(request, entry)
        }),
        build_id,
    );
    if exact.is_some() {
        return exact;
    }

    // 2. Host + normalized path + exact query (scheme/port upgrade safe, e.g. http -> https).
    let same_host_query = pick_best_build(
        vault.entries().iter().filter(|entry| {
            method_matches(&entry.method, &method, fallback_method)
                && entry.host == host
                && entry.normalized_path == normalized_path
                && entry.canonical_query == canonical_query
                && entry.body_fingerprint == body_fingerprint
                && vary_matches(request, entry)
        }),
        build_id,
    );
    if same_host_query.is_some() {
        return same_host_query;
    }

    // 3. Controlled volatile-query fallback: strip volatile keys and compare canonical remaining keys.
    let stable_request_query = canonicalize_query(request.raw_query(), VOLATILE_QUERY_KEYS);
    let stable_match = pick_best_build(
        vault.entries().iter().filter(|entry| {
            method_matches(&entry.method, &method, fallback_method)
                && entry.host == host
                && entry.normalized_path == normalized_path
                && entry.body_fingerprint == body_fingerprint
                && canonicalize_query(&entry.canonical_query, VOLATILE_QUERY_KEYS) == stable_request_query
                && vary_matches(request, entry)
        }),
        build_id,
    );
    if stable_match.is_some() {
        return stable_match;
    }

    // 4. Static assets or `Files`-routed CDN hosts: match by host + normalized path ignoring query.
    let is_static_asset = matches!(route, Some(HostAction::Files(_))) || has_static_extension(&normalized_path);
    if is_static_asset && matches!(method.as_str(), "GET" | "HEAD") {
        return pick_best_build(
            vault.entries().iter().filter(|entry| {
                entry.method == "GET" && entry.host == host && entry.normalized_path == normalized_path
            }),
            build_id,
        );
    }

    None
}

fn materialize_response(vault: &Vault, request: &Request, entry: &VaultEntry) -> Option<Response> {
    let body = if entry.blob_size == 0 {
        Vec::new()
    } else {
        vault.read_blob(entry).ok()?
    };
    let mut response = Response {
        status: entry.status,
        reason: status_reason(entry.status).to_string(),
        headers: entry.headers.clone(),
        body,
        blob_path: None,
        url: None,
    };
    reconcile_encoding(request, &mut response, &entry.original_encoding);
    Some(apply_conditional_and_range(request, response))
}

fn method_matches(entry_method: &str, request_method: &str, fallback_method: &str) -> bool {
    entry_method == request_method || entry_method == fallback_method
}

fn vary_matches(request: &Request, entry: &VaultEntry) -> bool {
    entry.vary_headers.iter().all(|(name, expected)| {
        let actual = request.header(name).unwrap_or("").trim();
        actual.eq_ignore_ascii_case(expected.trim())
    })
}

fn pick_best_build<'a>(candidates: impl Iterator<Item = &'a VaultEntry>, build_id: &str) -> Option<&'a VaultEntry> {
    let mut best: Option<&'a VaultEntry> = None;
    for candidate in candidates {
        let better = match best {
            None => true,
            Some(current) => {
                let candidate_same_build = !build_id.is_empty() && candidate.build_id == build_id;
                let current_same_build = !build_id.is_empty() && current.build_id == build_id;
                (candidate_same_build && !current_same_build)
                    || (candidate_same_build == current_same_build && candidate.recorded_at >= current.recorded_at)
            }
        };
        if better {
            best = Some(candidate);
        }
    }
    best
}

fn has_static_extension(path: &str) -> bool {
    Path::new(path)
        .extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| {
            let lower = extension.to_ascii_lowercase();
            STATIC_ASSET_EXTENSIONS.contains(&lower.as_str())
        })
}

/// Incremental SHA-256 hasher producing the same body fingerprint format as `Request::body_fingerprint`.
pub struct BodyHasher {
    hasher: Sha256,
    bytes: u64,
}

impl BodyHasher {
    pub fn new() -> Self {
        Self {
            hasher: Sha256::new(),
            bytes: 0,
        }
    }

    pub fn update(&mut self, chunk: &[u8]) {
        if !chunk.is_empty() {
            self.hasher.update(chunk);
            self.bytes = self.bytes.saturating_add(chunk.len() as u64);
        }
    }

    pub fn finish(self) -> Option<String> {
        if self.bytes == 0 {
            return None;
        }
        let digest = self.hasher.finalize();
        let mut hex = String::with_capacity(64);
        for byte in digest {
            hex.push_str(&format!("{byte:02x}"));
        }
        Some(hex)
    }
}

impl Default for BodyHasher {
    fn default() -> Self {
        Self::new()
    }
}
