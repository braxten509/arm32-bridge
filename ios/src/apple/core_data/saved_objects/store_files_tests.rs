//! Unit tests for Core Data store replacement support-folder isolation and crash recovery.
//!
//! Run by `ios-run own-tests` as a companion module of `apple::core_data::saved_objects`. Uses
//! `super::database::folder_beside`, `super::store_files`, and `crate::loader::run`.
//!
//! Main parts, in order: temporary store directory guard and the replacement/recovery test.

use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Once;

use super::database::folder_beside;
use super::store_files::{atomic_replace_store, recover_interrupted_replace, temp_path_beside};
use crate::loader::run;

static NEXT_FOLDER_NUMBER: AtomicUsize = AtomicUsize::new(1);

struct TempStoreFolder {
    folder: PathBuf,
}

impl TempStoreFolder {
    fn new() -> Self {
        let number = NEXT_FOLDER_NUMBER.fetch_add(1, Ordering::Relaxed);
        let folder = std::env::temp_dir().join(format!("gamebridge-store-replace-{}-{number}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).expect("create temporary store folder");
        Self { folder }
    }
}

impl Drop for TempStoreFolder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.folder);
    }
}

/// Verifies extensionless stores get distinct staged support folders, stale WAL/SHM sidecars are
/// removed on replacement, and an interrupted replacement finishes cleanly on the next open.
#[own_test]
fn store_replacement_isolates_support_folder_and_recovers_after_interruption() {
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);

    let fixture = TempStoreFolder::new();
    let target = fixture.folder.join("Store").to_string_lossy().into_owned();
    let target_support = folder_beside(&target);
    let staged_example = temp_path_beside(&target);
    assert_ne!(
        folder_beside(&staged_example),
        target_support,
        "staged path for an extensionless store must have its own support folder"
    );

    // Set up an extensionless target store with an external-data file and stale WAL/SHM sidecars.
    std::fs::write(&target, b"old-store-bytes").expect("write target store");
    std::fs::write(format!("{target}-wal"), b"stale-wal").expect("write target wal");
    std::fs::write(format!("{target}-shm"), b"stale-shm").expect("write target shm");
    let target_external = PathBuf::from(&target_support).join("_EXTERNAL_DATA");
    std::fs::create_dir_all(&target_external).expect("create target support folder");
    std::fs::write(target_external.join("old-blob"), b"keep-on-failure").expect("write old blob");

    // A failed replacement from a missing source must never delete the destination's support folder.
    let missing_source = fixture.folder.join("MissingSource").to_string_lossy().into_owned();
    assert!(atomic_replace_store(&missing_source, &target).is_err());
    assert_eq!(
        std::fs::read(target_external.join("old-blob")).expect("old blob survives failure"),
        b"keep-on-failure"
    );

    // A full replacement swaps the store and support folder and removes old WAL/SHM sidecars.
    let source = fixture.folder.join("NewSource").to_string_lossy().into_owned();
    std::fs::write(&source, b"new-store-bytes").expect("write source store");
    let source_external = PathBuf::from(folder_beside(&source)).join("_EXTERNAL_DATA");
    std::fs::create_dir_all(&source_external).expect("create source support folder");
    std::fs::write(source_external.join("new-blob"), b"replaced-blob").expect("write new blob");

    atomic_replace_store(&source, &target).expect("atomic store replacement succeeds");
    assert_eq!(std::fs::read(&target).expect("read replaced store"), b"new-store-bytes");
    assert!(!PathBuf::from(format!("{target}-wal")).exists());
    assert!(!PathBuf::from(format!("{target}-shm")).exists());
    assert!(!target_external.join("old-blob").exists());
    assert_eq!(
        std::fs::read(target_external.join("new-blob")).expect("read new blob"),
        b"replaced-blob"
    );

    // Simulate a kill right after moving the old support folder to backup and before renaming the store.
    let staged_crash = temp_path_beside(&target);
    let staged_crash_support = folder_beside(&staged_crash);
    let backup_support = format!("{target_support}.backup-crash");
    let backup_wal = format!("{target}.backup-crash-wal");
    let backup_shm = format!("{target}.backup-crash-shm");
    std::fs::write(&staged_crash, b"recovered-store-bytes").expect("write staged crash store");
    let staged_external = PathBuf::from(&staged_crash_support).join("_EXTERNAL_DATA");
    std::fs::create_dir_all(&staged_external).expect("create staged crash support");
    std::fs::write(staged_external.join("recovered-blob"), b"from-crash-journal").expect("write recovered blob");
    std::fs::rename(&target_support, &backup_support).expect("move old support to backup");
    std::fs::write(&backup_wal, b"backed-up-wal").expect("write backup wal");
    std::fs::write(&backup_shm, b"backed-up-shm").expect("write backup shm");
    let marker = format!("{target}.replace-state");
    let marker_contents = format!(
        "phase=forward\nstaged_path={staged_crash}\nstaged_support={staged_crash_support}\nhas_staged_support=1\nhad_target_support=1\nbackup_support={backup_support}\nbackup_wal={backup_wal}\nbackup_shm={backup_shm}\n"
    );
    std::fs::write(&marker, marker_contents).expect("write crash journal");

    recover_interrupted_replace(&target).expect("recover interrupted store replacement");
    assert_eq!(
        std::fs::read(&target).expect("read recovered store"),
        b"recovered-store-bytes"
    );
    assert_eq!(
        std::fs::read(target_external.join("recovered-blob")).expect("read recovered blob"),
        b"from-crash-journal"
    );
    assert!(!PathBuf::from(&backup_support).exists());
    assert!(!PathBuf::from(&backup_wal).exists());
    assert!(!PathBuf::from(&backup_shm).exists());
    assert!(!PathBuf::from(&marker).exists());
}
