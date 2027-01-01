//! Unit tests for app-group `NSUserDefaults` deferred writes and cross-process key merging.
//!
//! Run by `ios-run own-tests` as a companion module of `apple::core_data::foundation`. Uses
//! `super::defaults_shared`, `crate::apple::core_data::{plist, string}`,
//! `crate::apple::shared::shared_folder`, `crate::apple_objects::runtime`, and `crate::loader::run`.
//!
//! Main parts, in order: temporary group fixture guard and the busy-lock merge test.

use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Once;

use super::defaults_shared::{TEST_GROUP_FILES, TEST_LOCK_BUSY};
use crate::apple::core_data::{plist, string};
use crate::apple::shared::shared_folder;
use crate::apple_objects::runtime;
use crate::loader::run;

static NEXT_SUITE_NUMBER: AtomicUsize = AtomicUsize::new(1);

struct TempGroupSuite {
    suite_name: String,
    folder: PathBuf,
    file: PathBuf,
}

impl TempGroupSuite {
    fn new() -> Self {
        let number = NEXT_SUITE_NUMBER.fetch_add(1, Ordering::Relaxed);
        let process = std::process::id();
        let suite_name = format!("group.gamebridge.merge.{process}.{number}");
        let folder = std::env::temp_dir().join(format!("gamebridge-group-defaults-{process}-{number}"));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).expect("create temporary group folder");
        let file = folder.join("group.plist");
        TEST_GROUP_FILES
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .insert(suite_name.clone(), file.clone());
        Self {
            suite_name,
            folder,
            file,
        }
    }
}

impl Drop for TempGroupSuite {
    fn drop(&mut self) {
        TEST_LOCK_BUSY.store(false, Ordering::Release);
        TEST_GROUP_FILES
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .remove(&self.suite_name);
        let _ = std::fs::remove_dir_all(&self.folder);
    }
}

fn read_disk_strings(path: &std::path::Path) -> std::collections::HashMap<String, String> {
    let bytes = std::fs::read(path).expect("read group plist");
    match plist::parse(&bytes) {
        Some(plist::Value::Dict(entries)) => entries
            .into_iter()
            .filter_map(|(key, value)| match value {
                plist::Value::String(text) => Some((key, text)),
                _ => None,
            })
            .collect(),
        _ => panic!("expected dictionary plist on disk"),
    }
}

/// Verifies a busy lock keeps group defaults dirty, preserves unwritten edits across `refresh`,
/// and later merges only changed keys onto the newest file written by another process.
#[own_test]
fn group_defaults_busy_write_merges_later_without_losing_edits() {
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);

    let fixture = TempGroupSuite::new();
    let initial = plist::Value::Dict(vec![("existing".into(), plist::Value::String("v1".into()))]);
    shared_folder::write_atomically(&fixture.file, &plist::to_binary(&initial), 0o600).expect("write initial plist");

    let defaults = runtime::send(
        runtime::send(runtime::class_named("NSUserDefaults"), "alloc", &[]),
        "initWithSuiteName:",
        &[string::hand_out(&fixture.suite_name)],
    );
    assert_ne!(defaults, 0);

    // While the shared lock is busy, local edits must stay queued instead of clearing dirty.
    TEST_LOCK_BUSY.store(true, Ordering::Release);
    runtime::send(
        defaults,
        "setObject:forKey:",
        &[string::hand_out("mine"), string::hand_out("localKey")],
    );
    let before_flush = read_disk_strings(&fixture.file);
    assert!(!before_flush.contains_key("localKey"));

    // Another process updates the shared file while our local edit is still unwritten.
    let updated_by_peer = plist::Value::Dict(vec![
        ("existing".into(), plist::Value::String("v1".into())),
        ("otherKey".into(), plist::Value::String("fromPeer".into())),
    ]);
    shared_folder::write_atomically(&fixture.file, &plist::to_binary(&updated_by_peer), 0o600)
        .expect("write peer plist");

    // Reading refreshes from disk without wiping our unwritten local value.
    let local_seen = runtime::send(defaults, "stringForKey:", &[string::hand_out("localKey")]);
    let peer_seen = runtime::send(defaults, "stringForKey:", &[string::hand_out("otherKey")]);
    assert_eq!(string::get(local_seen), "mine");
    assert_eq!(string::get(peer_seen), "fromPeer");

    // Once the lock is free, synchronizing merges only our pending keys onto the peer's newest file.
    TEST_LOCK_BUSY.store(false, Ordering::Release);
    let synchronized = runtime::send(defaults, "synchronize", &[]) & 0xFF != 0;
    assert!(synchronized);

    let after_flush = read_disk_strings(&fixture.file);
    assert_eq!(after_flush.get("existing").map(String::as_str), Some("v1"));
    assert_eq!(after_flush.get("otherKey").map(String::as_str), Some("fromPeer"));
    assert_eq!(after_flush.get("localKey").map(String::as_str), Some("mine"));
}
