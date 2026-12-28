//! CloudKit's errors: the codes of `CKErrorDomain`, their words, and what they carry.
//!
//! An error is first a plain value, which the database works with while it holds its lock, and becomes an
//! `NSError` when it is handed to the game.
//!
//! Used by the other files of `cloud_kit`. Uses `core_data::collections`.
//!
//! Main parts, in order: the codes, `CloudError`, the ready errors, and the objects made from them.

use super::{dictionary, text};
use crate::apple::shared::cloud_switch;
use crate::apple_objects::runtime::{self, Id};

pub(super) const INTERNAL_ERROR: isize = 1;
pub(super) const PARTIAL_FAILURE: isize = 2;
pub(super) const MISSING_ENTITLEMENT: isize = 8;
pub(super) const NOT_AUTHENTICATED: isize = 9;
pub(super) const PERMISSION_FAILURE: isize = 10;
pub(super) const UNKNOWN_ITEM: isize = 11;
pub(super) const INVALID_ARGUMENTS: isize = 12;
pub(super) const SERVER_RECORD_CHANGED: isize = 14;
pub(super) const SERVER_REJECTED: isize = 15;
pub(super) const ASSET_NOT_FOUND: isize = 16;
pub(super) const CANCELLED: isize = 20;
pub(super) const TOKEN_EXPIRED: isize = 21;
pub(super) const BATCH_FAILED: isize = 22;
pub(super) const QUOTA_EXCEEDED: isize = 25;
pub(super) const ZONE_NOT_FOUND: isize = 26;
pub(super) const LIMIT_EXCEEDED: isize = 27;

const DOMAIN: &str = "CKErrorDomain";

/// The three records a conflict hands back, as objects the game can read.
#[derive(Clone, Copy, Default)]
pub(super) struct Conflict {
    pub server: Id,
    pub client: Id,
    pub ancestor: Id,
}

#[derive(Clone)]
pub(super) struct CloudError {
    pub code: isize,
    pub words: String,
}

pub(super) fn error(code: isize, words: &str) -> CloudError {
    CloudError {
        code,
        words: words.to_string(),
    }
}

/// Why no database can be used now, if so.
pub(super) fn unusable() -> Option<CloudError> {
    if !cloud_switch::on() {
        Some(error(
            NOT_AUTHENTICATED,
            "This request requires an authenticated account",
        ))
    } else if !cloud_switch::entitlements().cloud_kit {
        Some(error(MISSING_ENTITLEMENT, "Missing entitlement"))
    } else {
        None
    }
}

pub(super) fn unknown_item() -> CloudError {
    error(UNKNOWN_ITEM, "Record not found")
}

pub(super) fn zone_not_found() -> CloudError {
    error(ZONE_NOT_FOUND, "Zone does not exist")
}

fn built(code: isize, words: &str, more: &[(Id, Id)]) -> Id {
    let mut pairs = vec![
        (text("NSDebugDescription"), text(words)),
        (text("NSLocalizedDescription"), text(words)),
    ];
    pairs.extend_from_slice(more);
    runtime::send(
        runtime::class_named("NSError"),
        "errorWithDomain:code:userInfo:",
        &[text(DOMAIN), code as usize, dictionary(&pairs)],
    )
}

/// The `NSError` of a plain error; `0` for none.
pub(super) fn object(problem: Option<&CloudError>) -> Id {
    problem.map_or(0, |problem| built(problem.code, &problem.words, &[]))
}

/// The error of a failed save that found another record on the server.
pub(super) fn conflict(records: Conflict) -> Id {
    let mut more = Vec::new();
    for (key, record) in [
        ("ServerRecord", records.server),
        ("ClientRecord", records.client),
        ("AncestorRecord", records.ancestor),
    ] {
        if record != 0 {
            more.push((text(key), record));
        }
    }
    built(
        SERVER_RECORD_CHANGED,
        "record to insert already exists or has changed",
        &more,
    )
}

/// The error of a request some of whose items failed, each with its own error object; `0` if none did.
pub(super) fn partial(failed: &[(Id, Id)]) -> Id {
    if failed.is_empty() {
        return 0;
    }
    let by_item = dictionary(failed);
    built(
        PARTIAL_FAILURE,
        "Failed to modify some records",
        &[(text("CKPartialErrors"), by_item)],
    )
}
