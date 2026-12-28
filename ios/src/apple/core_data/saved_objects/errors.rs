//! The errors and exceptions of Core Data.
//!
//! Used by every other part of `super`. Uses `core_data::{collections, string}` and `apple_objects::runtime`.
//!
//! Main parts, in order: the error numbers (from Apple's public `CoreDataErrors.h`), `failure`, `give` and
//! `complain`.

use super::sqlite_file::Trouble;
use crate::apple::core_data::{collections, string};
use crate::apple::shared::counted;
use crate::apple_objects::runtime::{self, Id};

pub(super) const FILE_CANNOT_BE_READ: isize = 256;
pub(super) const NO_SUCH_FILE: isize = 260;
pub(super) const INVALID_VALUE: isize = 1550;
pub(super) const SEVERAL_INVALID: isize = 1560;
pub(super) const VALUE_MISSING: isize = 1570;
pub(super) const TOO_FEW: isize = 1580;
pub(super) const TOO_MANY: isize = 1590;
pub(super) const DELETE_DENIED: isize = 1600;
pub(super) const NO_SUCH_OBJECT: isize = 133_000;
pub(super) const MERGE_CONFLICT: isize = 133_020;
pub(super) const NOT_UNIQUE: isize = 133_021;
pub(super) const UNKNOWN_STORE_TYPE: isize = 134_000;
pub(super) const CANNOT_SAVE: isize = 134_030;
pub(super) const UNSUPPORTED_FEATURE: isize = 134_060;
pub(super) const WRONG_MODEL: isize = 134_100;
pub(super) const MIGRATION_FAILED: isize = 134_110;
pub(super) const MIGRATION_CANCELLED: isize = 134_120;
pub(super) const MISSING_SOURCE_MODEL: isize = 134_130;
pub(super) const MISSING_MAPPING_MODEL: isize = 134_140;
pub(super) const MIGRATION_SOURCE_STORE: isize = 134_150;
pub(super) const MIGRATION_DESTINATION_STORE: isize = 134_160;
pub(super) const MIGRATION_POLICY_FAILED: isize = 134_170;
pub(super) const INFERRED_MAPPING_FAILED: isize = 134_190;
pub(super) const BACKWARD_MIGRATION: isize = 134_506;

pub(super) fn failure(code: isize, sentence: &str, details: &[(&str, Id)]) -> Id {
    let key = |name: &str| counted::autorelease(string::make(name));
    let mut pairs: Vec<(Id, Id)> = vec![(key("NSLocalizedDescription"), key(sentence))];
    let given = details.iter().filter(|(_, value)| *value != 0);
    pairs.extend(given.map(|(name, value)| (key(name), *value)));
    crate::log!("Core Data error {code}: {sentence}");
    let info = counted::autorelease(collections::dictionary_from(&pairs));
    runtime::send(
        runtime::class_named("NSError"),
        "errorWithDomain:code:userInfo:",
        &[key("NSCocoaErrorDomain"), code as usize, info],
    )
}

/// The error for a database that couldn't do something.
pub(super) fn database_failure(trouble: &Trouble, path: &str) -> Id {
    let text = |words: &str| counted::autorelease(string::make(words));
    crate::log!("Core Data: the file {path} said {}: {}", trouble.code, trouble.text);
    let details = [
        ("NSSQLiteErrorDomain", collections::number_int(i64::from(trouble.code))),
        ("NSFilePath", text(path)),
        ("reason", text(&trouble.text)),
    ];
    failure(
        FILE_CANNOT_BE_READ,
        &format!(
            "The file “{}” couldn’t be opened.",
            path.rsplit('/').next().unwrap_or(path)
        ),
        &details,
    )
}

/// Hands an error to whoever asked to hear of one.
pub(super) fn give(place: *mut Id, error: Id) {
    if !place.is_null() {
        // SAFETY: a caller who gives a place for an error gives one that can be written to.
        unsafe { *place = error };
    }
}

/// Raises an exception, as Apple does for mistakes of the game.
pub(super) fn complain(name: &str, reason: String) {
    collections::raise_named(name, reason);
}
