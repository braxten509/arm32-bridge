//! User defaults of an app group: one file in the group's container, which other processes read and change too.
//!
//! Used by `defaults` for suites named as one of the app's groups. Uses `shared_folder` (where the container is,
//! and one writer at a time), `entitlements`, `bundle`, and `core_data::plist`.
//!
//! A change is recorded per key and merged onto what the file holds now, so another process's keys stay. Only a
//! missing group file counts as empty; an unreadable or broken file is left untouched while pending edits stay
//! queued. On a final flush (background or shutdown), if the lock stays busy within the total budget, pending
//! edits spill to a per-app file beside the group file and merge at the next start.
//!
//! Main parts, in order: group container and path lookup, pending-edit state, `load_into`, `refresh`,
//! `write_through`, `record_replace`, `flush`, `flush_final`, and spill/merge helpers.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
#[cfg(feature = "own_tests")]
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

use super::bundle::bundle_identifier;
use crate::apple::core_data::{collections, plist, string};
use crate::apple::shared::{entitlements, shared_folder};
use crate::apple_objects::runtime::{self, Id};

/// What a group identifier starts with on an iPhone.
const GROUP_START: &str = "group.";
const SPILL_REPLACE_KEY: &str = "replaceAll";
const SPILL_SET_KEY: &str = "set";
const SPILL_REMOVE_KEY: &str = "remove";

/// Outcome of attempting to persist a key edit for a suite.
pub(super) enum WriteOutcome {
    /// The suite is not an app group; caller persists it as a local suite.
    NotGroup,
    /// Pending edits were merged and written to the shared group file.
    Written,
    /// The shared file was busy, unreadable, or unwritable; pending edits stay queued for retry.
    Deferred,
}

#[derive(Clone, Default)]
struct PendingSuite {
    replace_all: Option<Vec<(String, plist::Value)>>,
    edits: HashMap<String, Option<plist::Value>>,
}

impl PendingSuite {
    fn is_empty(&self) -> bool {
        self.replace_all.is_none() && self.edits.is_empty()
    }

    /// Merges older spilled edits underneath newer in-memory edits so newer writes always win.
    fn merge_underneath(&mut self, older: PendingSuite) {
        if self.replace_all.is_some() {
            return;
        }
        if let Some(older_replace) = older.replace_all {
            self.replace_all = Some(older_replace);
        }
        for (key, value) in older.edits {
            self.edits.entry(key).or_insert(value);
        }
    }
}

/// Each suite file as it was when last read or written here.
static SEEN: LazyLock<Mutex<HashMap<String, (i64, i64, u64, u64)>>> = LazyLock::new(Mutex::default);
/// Unwritten per-key changes (or whole-domain replacements) for group suites.
static PENDING: LazyLock<Mutex<HashMap<String, PendingSuite>>> = LazyLock::new(Mutex::default);
/// Group suites whose per-app spill file from an earlier run has already been adopted.
static ADOPTED_SPILLS: LazyLock<Mutex<HashSet<String>>> = LazyLock::new(Mutex::default);

/// Test overrides for mapping a suite name to a temporary group file without real entitlements.
#[cfg(feature = "own_tests")]
pub(super) static TEST_GROUP_FILES: LazyLock<Mutex<HashMap<String, PathBuf>>> = LazyLock::new(Mutex::default);

/// Simulates a busy shared-file lock in unit tests without waiting or sleeping.
#[cfg(feature = "own_tests")]
pub(super) static TEST_LOCK_BUSY: AtomicBool = AtomicBool::new(false);

/// The container of a group the app belongs to. On the phone, an app whose signature can't be read is taken at
/// its word.
pub fn group_container(group: &str) -> Option<PathBuf> {
    let belongs = match entitlements::own() {
        Some(_) => entitlements::app_groups().iter().any(|known| known == group),
        None => shared_folder::on_phone() && group.starts_with(GROUP_START),
    };
    belongs.then(|| shared_folder::kept_path("groups", group))
}

/// Where the settings of a group suite are kept, `None` for a suite that is not a group of the app's.
pub(super) fn file_of(suite: &str) -> Option<PathBuf> {
    #[cfg(feature = "own_tests")]
    if let Some(path) = TEST_GROUP_FILES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(suite)
        .cloned()
    {
        return Some(path);
    }
    let container = group_container(suite)?;
    let name = format!("{}.plist", shared_folder::safe(suite));
    Some(container.join("Library/Preferences").join(name))
}

/// Whether `suite` maps to a shared app-group preferences file.
pub(super) fn is_group(suite: &str) -> bool {
    file_of(suite).is_some()
}

/// Adopts any spilled edits from an earlier run for `suite`, tries to merge them onto disk, and
/// returns `true` if unwritten edits remain queued.
pub(super) fn load_into(suite: &str, values: Id) -> bool {
    let Some(file) = file_of(suite) else {
        return false;
    };
    adopt_spill_once(suite, &file);
    let has_pending = pending_snapshot(suite).is_some_and(|pending| !pending.is_empty());
    if has_pending {
        if flush_file(suite, &file, values, None) {
            return false;
        }
        if let Ok(disk) = read_entries(&file) {
            let pending = pending_snapshot(suite);
            let merged = apply_pending(disk, pending.as_ref());
            replace_dictionary(values, &merged);
            mark_seen(&file);
        }
        return true;
    }
    if read_entries(&file).is_ok() {
        mark_seen(&file);
    }
    false
}

/// Makes `values` reflect what the file holds when another process wrote it, keeping unwritten local edits on top.
///
/// Leaves `values` untouched when the on-disk file is unreadable or damaged.
pub(super) fn refresh(suite: &str, values: Id) {
    let Some(file) = file_of(suite) else { return };
    adopt_spill_once(suite, &file);
    if is_seen(&file) {
        return;
    }
    let Ok(disk) = read_entries(&file) else {
        return;
    };
    let pending = pending_snapshot(suite);
    let merged = apply_pending(disk, pending.as_ref());
    replace_dictionary(values, &merged);
    mark_seen(&file);
}

/// Records one changed key (`value` 0: removed) for a group suite and tries to merge it onto disk at once.
pub(super) fn write_through(suite: &str, values: Id, key: Id, value: Id) -> WriteOutcome {
    let Some(file) = file_of(suite) else {
        return WriteOutcome::NotGroup;
    };
    adopt_spill_once(suite, &file);
    let key_name = string::get(key);
    let change = if value == 0 {
        None
    } else {
        let Some(parsed) = plist::from_object(value) else {
            return WriteOutcome::Written;
        };
        Some(parsed)
    };
    {
        let mut table = PENDING.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        table
            .entry(suite.to_string())
            .or_default()
            .edits
            .insert(key_name, change);
    }
    if flush_file(suite, &file, values, None) {
        WriteOutcome::Written
    } else {
        WriteOutcome::Deferred
    }
}

/// Records a whole-domain replacement for a group suite so subsequent flushes write it under the shared lock.
pub(super) fn record_replace(suite: &str, domain: Id) {
    let Some(file) = file_of(suite) else {
        return;
    };
    adopt_spill_once(suite, &file);
    let entries = match plist::from_object(domain) {
        Some(plist::Value::Dict(entries)) => entries,
        _ => Vec::new(),
    };
    let mut table = PENDING.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    table.insert(
        suite.to_string(),
        PendingSuite {
            replace_all: Some(entries),
            edits: HashMap::new(),
        },
    );
}

/// Merges and writes all queued edits for a group suite onto the newest file on disk.
pub(super) fn flush(suite: &str, values: Id) -> bool {
    let Some(file) = file_of(suite) else {
        return false;
    };
    adopt_spill_once(suite, &file);
    flush_file(suite, &file, values, None)
}

/// Final background/termination flush bounded by `deadline`; spills pending edits beside the group
/// file if the lock stays busy or the group file cannot be updated.
pub(super) fn flush_final(suite: &str, values: Id, deadline: Instant) -> bool {
    let Some(file) = file_of(suite) else {
        return false;
    };
    adopt_spill_once(suite, &file);
    let remaining = deadline.saturating_duration_since(Instant::now());
    if flush_file(suite, &file, values, Some(remaining)) {
        return true;
    }
    if let Some(pending) = pending_snapshot(suite).filter(|suite_pending| !suite_pending.is_empty()) {
        write_spill(&file, &pending);
    }
    false
}

fn acquire_lock(file: &Path, wait_limit: Option<Duration>) -> Option<shared_folder::Held> {
    #[cfg(feature = "own_tests")]
    if TEST_LOCK_BUSY.load(Ordering::Acquire) {
        return None;
    }
    match wait_limit {
        Some(limit) => shared_folder::lock_for(file, limit),
        None => shared_folder::lock(file),
    }
}

fn flush_file(suite: &str, file: &Path, values: Id, wait_limit: Option<Duration>) -> bool {
    let pending = pending_snapshot(suite);
    let Some(pending) = pending.filter(|suite_pending| !suite_pending.is_empty()) else {
        refresh(suite, values);
        return true;
    };
    let Some(_held) = acquire_lock(file, wait_limit) else {
        return false;
    };
    let Ok(disk) = read_entries(file) else {
        return false;
    };
    let merged = apply_pending(disk, Some(&pending));
    let bytes = plist::to_binary(&plist::Value::Dict(merged.clone()));
    if shared_folder::write_atomically(file, &bytes, 0o600).is_err() {
        return false;
    }
    PENDING
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .remove(suite);
    let _ = std::fs::remove_file(spill_path(file));
    mark_seen(file);
    replace_dictionary(values, &merged);
    true
}

fn pending_snapshot(suite: &str) -> Option<PendingSuite> {
    PENDING
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(suite)
        .cloned()
}

fn is_seen(file: &Path) -> bool {
    let now = shared_folder::stamp(file);
    let seen = SEEN.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    seen.get(file.to_string_lossy().as_ref()) == Some(&now)
}

fn mark_seen(file: &Path) {
    let now = shared_folder::stamp(file);
    let mut seen = SEEN.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    seen.insert(file.to_string_lossy().into_owned(), now);
}

/// Reads the group plist. Only a missing file counts as empty; unreadable or broken files return `Err`.
fn read_entries(file: &Path) -> Result<Vec<(String, plist::Value)>, ()> {
    match std::fs::read(file) {
        Ok(bytes) => match plist::parse(&bytes) {
            Some(plist::Value::Dict(entries)) => Ok(entries),
            _ => Err(()),
        },
        Err(problem) if problem.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(_) => Err(()),
    }
}

fn apply_pending(disk: Vec<(String, plist::Value)>, pending: Option<&PendingSuite>) -> Vec<(String, plist::Value)> {
    let Some(pending) = pending else {
        return disk;
    };
    let base = pending.replace_all.clone().unwrap_or(disk);
    let mut merged: Vec<(String, plist::Value)> = Vec::with_capacity(base.len() + pending.edits.len());
    for (key, value) in base {
        if !pending.edits.contains_key(&key) {
            merged.push((key, value));
        }
    }
    for (key, change) in &pending.edits {
        if let Some(value) = change {
            merged.push((key.clone(), value.clone()));
        }
    }
    merged
}

fn replace_dictionary(values: Id, entries: &[(String, plist::Value)]) {
    let replacement = plist::to_immutable_object(&plist::Value::Dict(entries.to_vec()));
    let replacement = if collections::is_dictionary(replacement) {
        replacement
    } else {
        collections::dictionary_from(&[])
    };
    runtime::send(values, "removeAllObjects", &[]);
    runtime::send(values, "addEntriesFromDictionary:", &[replacement]);
}

fn spill_path(file: &Path) -> PathBuf {
    let app = shared_folder::safe(&bundle_identifier());
    let mut name = file.as_os_str().to_os_string();
    name.push(format!(".{app}.pending.plist"));
    PathBuf::from(name)
}

fn adopt_spill_once(suite: &str, file: &Path) {
    let first_time = ADOPTED_SPILLS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(suite.to_string());
    if !first_time {
        return;
    }
    let Some(spilled) = read_spill(file) else {
        return;
    };
    if spilled.is_empty() {
        let _ = std::fs::remove_file(spill_path(file));
        return;
    }
    let mut table = PENDING.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    table.entry(suite.to_string()).or_default().merge_underneath(spilled);
}

fn write_spill(file: &Path, pending: &PendingSuite) {
    let mut set_entries = Vec::new();
    let mut removed_keys = Vec::new();
    for (key, change) in &pending.edits {
        match change {
            Some(value) => set_entries.push((key.clone(), value.clone())),
            None => removed_keys.push(plist::Value::String(key.clone())),
        }
    }
    let mut root = Vec::new();
    if let Some(replace_all) = &pending.replace_all {
        root.push((SPILL_REPLACE_KEY.to_string(), plist::Value::Dict(replace_all.clone())));
    }
    root.push((SPILL_SET_KEY.to_string(), plist::Value::Dict(set_entries)));
    root.push((SPILL_REMOVE_KEY.to_string(), plist::Value::Array(removed_keys)));
    let bytes = plist::to_binary(&plist::Value::Dict(root));
    if let Err(problem) = shared_folder::write_atomically(&spill_path(file), &bytes, 0o600) {
        crate::log!(
            "NSUserDefaults: could not save pending group edits beside {}: {problem}",
            file.display()
        );
    }
}

fn read_spill(file: &Path) -> Option<PendingSuite> {
    let bytes = std::fs::read(spill_path(file)).ok()?;
    let Some(plist::Value::Dict(entries)) = plist::parse(&bytes) else {
        return None;
    };
    let mut suite = PendingSuite::default();
    for (key, value) in entries {
        match (key.as_str(), value) {
            (SPILL_REPLACE_KEY, plist::Value::Dict(replace_entries)) => {
                suite.replace_all = Some(replace_entries);
            }
            (SPILL_SET_KEY, plist::Value::Dict(set_entries)) => {
                for (entry_key, entry_value) in set_entries {
                    suite.edits.insert(entry_key, Some(entry_value));
                }
            }
            (SPILL_REMOVE_KEY, plist::Value::Array(removed)) => {
                for item in removed {
                    if let plist::Value::String(removed_key) = item {
                        suite.edits.insert(removed_key, None);
                    }
                }
            }
            _ => {}
        }
    }
    Some(suite)
}
