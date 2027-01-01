//! Staged request bodies and per-request fetch credentials metadata for real web pages.
//!
//! Used by `super::requests` (to join staged request bodies and credentials modes before executing
//! scheme tasks or native fetches), `super` (to clean up on page close), and `loader::android_web`
//! (receiving staged bytes and credentials from Android's `IosWebPage`).
//!
//! Main parts, in order: limits and store types, staging/refusal/dropping, credentials tracking, and
//! taking staged bodies by server ID or origin-matched headerless fallback.

use std::collections::{HashMap, HashSet};
use std::sync::{Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant};

use crate::apple::media::web::CredentialsMode;

/// Header name used by `page_bodies.js` on same-origin requests to pair a staged body.
pub const BODY_ID_HEADER: &str = "X-GameBridge-Body-Id";
/// Maximum staged request body bytes kept across all pending uploads per page.
pub const MAX_STAGED_BYTES_PER_PAGE: usize = 32 * 1024 * 1024;
/// Maximum time `shouldInterceptRequest` waits for an in-flight sync-XHR body post.
const BODY_WAIT_TIMEOUT: Duration = Duration::from_secs(5);
/// Maximum age of an unclaimed staged body or credentials entry before eviction.
const STAGED_ENTRY_TTL: Duration = Duration::from_secs(60);

/// Result of attempting to claim a staged body by header or request fallback.
pub enum BodyOutcome {
    /// No staged body applies to this request.
    None,
    /// Staged bytes and optional fallback `Content-Type` header.
    Found { bytes: Vec<u8>, content_type: String },
    /// The upload was explicitly refused (for example, exceeded the 32 MiB per-page limit).
    Refused,
}

struct StagedBody {
    document_id: u64,
    origin: String,
    method: String,
    address: String,
    content_type: String,
    bytes: Vec<u8>,
    created_at: Instant,
}

struct CredentialsEntry {
    document_id: u64,
    origin: String,
    method: String,
    address: String,
    mode: CredentialsMode,
    sequence: u64,
    created_at: Instant,
}

#[derive(Default)]
struct BodyTable {
    by_id: HashMap<(u64, u64), StagedBody>,
    refused: HashMap<(u64, u64), Instant>,
    total_bytes: HashMap<u64, usize>,
    closed_pages: HashSet<u64>,
    credentials: HashMap<u64, Vec<CredentialsEntry>>,
    next_sequence: u64,
}

struct BodyStore {
    table: Mutex<BodyTable>,
    changed: Condvar,
}

static BODIES: OnceLock<BodyStore> = OnceLock::new();

fn body_store() -> &'static BodyStore {
    BODIES.get_or_init(|| BodyStore {
        table: Mutex::new(BodyTable::default()),
        changed: Condvar::new(),
    })
}

/// Marks page `token` open so staged-body waits know it has not been torn down.
pub fn page_opened(token: u64) {
    let store = body_store();
    let mut table = store.table.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    table.closed_pages.remove(&token);
}

/// Stores a staged body bound to `(token, body_id, document_id)`.
///
/// Returns `true` if accepted within the per-page 32 MiB limit, or `false` if refused (recording
/// the refusal so any waiting request wakes immediately with [`BodyOutcome::Refused`]).
#[allow(clippy::too_many_arguments)]
pub fn stage_body(
    token: u64,
    body_id: u64,
    document_id: u64,
    origin: String,
    method: String,
    address: String,
    content_type: String,
    bytes: Vec<u8>,
) -> bool {
    let store = body_store();
    let mut table = store.table.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if table.closed_pages.contains(&token) {
        return false;
    }
    prune_expired(&mut table, token);
    let existing_size = table.by_id.get(&(token, body_id)).map_or(0, |entry| entry.bytes.len());
    let current = table
        .total_bytes
        .get(&token)
        .copied()
        .unwrap_or(0)
        .saturating_sub(existing_size);
    if current.saturating_add(bytes.len()) > MAX_STAGED_BYTES_PER_PAGE {
        table.refused.insert((token, body_id), Instant::now());
        store.changed.notify_all();
        crate::log!("web page: staged body {body_id} refused (limit reached for page {token})");
        return false;
    }
    let size = bytes.len();
    table.refused.remove(&(token, body_id));
    if let Some(replaced) = table.by_id.insert(
        (token, body_id),
        StagedBody {
            document_id,
            origin,
            method: method.to_ascii_uppercase(),
            address,
            content_type,
            bytes,
            created_at: Instant::now(),
        },
    ) {
        let entry = table.total_bytes.entry(token).or_insert(0);
        *entry = entry.saturating_sub(replaced.bytes.len());
    }
    *table.total_bytes.entry(token).or_insert(0) += size;
    store.changed.notify_all();
    true
}

/// Records that Android refused upload `body_id` before buffering so sync waiters wake immediately.
pub fn refuse_body(token: u64, body_id: u64) {
    let store = body_store();
    let mut table = store.table.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    table.refused.insert((token, body_id), Instant::now());
    store.changed.notify_all();
}

/// Removes an aborted staged body before it is claimed.
pub fn drop_body(token: u64, body_id: u64) {
    let store = body_store();
    let mut table = store.table.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(removed) = table.by_id.remove(&(token, body_id)) {
        if let Some(total) = table.total_bytes.get_mut(&token) {
            *total = total.saturating_sub(removed.bytes.len());
        }
    }
    table.refused.remove(&(token, body_id));
    store.changed.notify_all();
}

/// Removes every unclaimed staged body and credentials entry belonging to a navigated document.
pub fn clear_document_bodies(token: u64, document_id: u64) {
    if document_id == 0 {
        return;
    }
    let store = body_store();
    let mut table = store.table.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let mut freed = 0usize;
    table.by_id.retain(|&(page_token, _), entry| {
        if page_token == token && entry.document_id == document_id {
            freed += entry.bytes.len();
            false
        } else {
            true
        }
    });
    if freed > 0 {
        if let Some(total) = table.total_bytes.get_mut(&token) {
            *total = total.saturating_sub(freed);
        }
    }
    if let Some(list) = table.credentials.get_mut(&token) {
        list.retain(|entry| entry.document_id != document_id);
    }
    store.changed.notify_all();
}

/// Removes every staged body and credentials entry belonging to a closed page and wakes waiters.
pub fn clear_bodies(token: u64) {
    let store = body_store();
    let mut table = store.table.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    table.closed_pages.insert(token);
    table.by_id.retain(|&(page_token, _), _| page_token != token);
    table.refused.retain(|&(page_token, _), _| page_token != token);
    table.total_bytes.remove(&token);
    table.credentials.remove(&token);
    store.changed.notify_all();
}

/// Records the fetch/XHR credentials mode for an upcoming request from `document_id`.
pub fn record_credentials(
    token: u64,
    document_id: u64,
    origin: String,
    method: String,
    address: String,
    mode_text: &str,
) {
    let mode = match mode_text {
        "omit" => CredentialsMode::Omit,
        "include" => CredentialsMode::Include,
        _ => CredentialsMode::SameOrigin,
    };
    let store = body_store();
    let mut table = store.table.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if table.closed_pages.contains(&token) {
        return;
    }
    prune_expired(&mut table, token);
    table.next_sequence += 1;
    let sequence = table.next_sequence;
    table.credentials.entry(token).or_default().push(CredentialsEntry {
        document_id,
        origin,
        method: method.to_ascii_uppercase(),
        address,
        mode,
        sequence,
        created_at: Instant::now(),
    });
}

/// Claims a previously recorded credentials mode for `(method, address)`, matching origin if known.
pub fn take_credentials(
    token: u64,
    method: &str,
    address: &str,
    request_origin: Option<&str>,
) -> Option<CredentialsMode> {
    let store = body_store();
    let mut table = store.table.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    prune_expired(&mut table, token);
    let list = table.credentials.get_mut(&token)?;
    let wanted_method = method.to_ascii_uppercase();
    let wanted_address = address.split('#').next().unwrap_or(address);
    let index = list
        .iter()
        .enumerate()
        .filter(|(_, entry)| {
            entry.method == wanted_method
                && entry.address.split('#').next().unwrap_or(&entry.address) == wanted_address
                && origin_matches(&entry.origin, request_origin)
        })
        .min_by_key(|(_, entry)| entry.sequence)
        .map(|(index, _)| index)?;
    Some(list.remove(index).mode)
}

/// Strips the internal body-id header and joins any staged body to the request.
///
/// Looks up by `X-GameBridge-Body-Id` first (waking immediately on arrival, refusal, or page
/// close), then falls back to matching `(method, address, origin)` for requests that cannot carry
/// custom headers (`<form>`, `sendBeacon`, or cross-origin requests).
pub fn take_body_and_clean_headers(
    token: u64,
    method: &str,
    address: &str,
    request_origin: Option<&str>,
    headers: &mut Vec<(String, String)>,
) -> BodyOutcome {
    let mut body_id: Option<u64> = None;
    headers.retain(|(name, value)| {
        if name.eq_ignore_ascii_case(BODY_ID_HEADER) {
            body_id = value.trim().parse::<u64>().ok();
            false
        } else {
            true
        }
    });
    let outcome = if let Some(identifier) = body_id {
        take_by_id(token, identifier)
    } else if !method.eq_ignore_ascii_case("GET") && !method.eq_ignore_ascii_case("HEAD") {
        take_by_request(token, method, address, request_origin)
    } else {
        BodyOutcome::None
    };
    if let BodyOutcome::Found { ref content_type, .. } = outcome {
        if !content_type.is_empty()
            && !headers
                .iter()
                .any(|(name, _)| name.eq_ignore_ascii_case("Content-Type"))
        {
            headers.push(("Content-Type".to_string(), content_type.clone()));
        }
    }
    outcome
}

fn take_by_id(token: u64, body_id: u64) -> BodyOutcome {
    let store = body_store();
    let deadline = Instant::now() + BODY_WAIT_TIMEOUT;
    let mut table = store.table.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    loop {
        if table.refused.remove(&(token, body_id)).is_some() {
            return BodyOutcome::Refused;
        }
        if let Some(found) = table.by_id.remove(&(token, body_id)) {
            if let Some(total) = table.total_bytes.get_mut(&token) {
                *total = total.saturating_sub(found.bytes.len());
            }
            return BodyOutcome::Found {
                bytes: found.bytes,
                content_type: found.content_type,
            };
        }
        if table.closed_pages.contains(&token) {
            return BodyOutcome::None;
        }
        let Some(remaining) = deadline.checked_duration_since(Instant::now()) else {
            return BodyOutcome::None;
        };
        let (guard, _) = store
            .changed
            .wait_timeout(table, remaining)
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        table = guard;
    }
}

fn take_by_request(token: u64, method: &str, address: &str, request_origin: Option<&str>) -> BodyOutcome {
    let store = body_store();
    let mut table = store.table.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    prune_expired(&mut table, token);
    let wanted_method = method.to_ascii_uppercase();
    let wanted_address = address.split('#').next().unwrap_or(address);
    let key = table
        .by_id
        .iter()
        .filter(|(&(page_token, _), entry)| {
            page_token == token
                && entry.method == wanted_method
                && entry.address.split('#').next().unwrap_or(&entry.address) == wanted_address
                && origin_matches(&entry.origin, request_origin)
        })
        .min_by_key(|(&(_, identifier), _)| identifier)
        .map(|(&key, _)| key);
    let Some(key) = key else {
        return BodyOutcome::None;
    };
    let Some(found) = table.by_id.remove(&key) else {
        return BodyOutcome::None;
    };
    if let Some(total) = table.total_bytes.get_mut(&token) {
        *total = total.saturating_sub(found.bytes.len());
    }
    BodyOutcome::Found {
        bytes: found.bytes,
        content_type: found.content_type,
    }
}

fn origin_matches(entry_origin: &str, request_origin: Option<&str>) -> bool {
    let Some(wanted) = request_origin.filter(|value| !value.is_empty() && *value != "null") else {
        return true;
    };
    if entry_origin.is_empty() || entry_origin == "null" {
        return true;
    }
    entry_origin.eq_ignore_ascii_case(wanted)
}

fn prune_expired(table: &mut BodyTable, token: u64) {
    let now = Instant::now();
    let mut freed = 0usize;
    table.by_id.retain(|&(page_token, _), entry| {
        if page_token == token && now.duration_since(entry.created_at) > STAGED_ENTRY_TTL {
            freed += entry.bytes.len();
            false
        } else {
            true
        }
    });
    if freed > 0 {
        if let Some(total) = table.total_bytes.get_mut(&token) {
            *total = total.saturating_sub(freed);
        }
    }
    table
        .refused
        .retain(|&(page_token, _), created| !(page_token == token && now.duration_since(*created) > STAGED_ENTRY_TTL));
    if let Some(list) = table.credentials.get_mut(&token) {
        list.retain(|entry| now.duration_since(entry.created_at) <= STAGED_ENTRY_TTL);
    }
}
