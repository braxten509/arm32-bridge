//! Crash-safe store replacement journal and cross-process store file locking.
//!
//! Used by `super::store_files`, `super::stores`, and `super::coordinators`. Uses
//! `super::{database, errors, sharing}` and `apple_objects::runtime`.
//!
//! Replacements record their staged and backup paths in a synced `.replace-state` journal before
//! modifying the destination. Rollbacks first persist `phase=rollback` and sync the journal so a
//! kill at any step of forward replacement or rollback can resume safely without deleting the only
//! good copy.
//!
//! Main parts, in order: `ProcessLock`, `ReplacePhase` and `ReplaceJournal`, journal persistence,
//! forward replacement, phased rollback, and directory sync helpers.

use std::fs::{File, OpenOptions};
use std::io::Write;
use std::os::fd::AsRawFd;
use std::path::Path;

use super::database::folder_beside;
use super::errors::{self, failure};
use super::sharing::canonical_store_path;
use crate::apple_objects::runtime::Id;

const REPLACE_MARKER_SUFFIX: &str = ".replace-state";
const REPLACE_LOCK_SUFFIX: &str = ".replace-lock";

/// Advisory `flock` lock held beside a store during open, replace, recovery, destroy, or copy.
pub(super) struct ProcessLock {
    _file: File,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum ReplacePhase {
    Forward,
    Rollback,
}

impl ReplacePhase {
    fn as_text(self) -> &'static str {
        match self {
            ReplacePhase::Forward => "forward",
            ReplacePhase::Rollback => "rollback",
        }
    }

    fn parse(text: &str) -> Option<Self> {
        match text {
            "forward" => Some(ReplacePhase::Forward),
            "rollback" => Some(ReplacePhase::Rollback),
            _ => None,
        }
    }
}

/// Paths and phase recorded durably before touching a destination store during replacement.
pub(super) struct ReplaceJournal {
    pub(super) phase: ReplacePhase,
    pub(super) staged_path: String,
    pub(super) staged_support: String,
    pub(super) has_staged_support: bool,
    pub(super) had_target_support: bool,
    pub(super) backup_support: String,
    pub(super) backup_wal: String,
    pub(super) backup_shm: String,
}

/// Takes an exclusive inter-process `flock` on a small lock file beside `path`.
///
/// Returns `None` if the parent folder is not writable (for example a read-only bundled store).
pub(super) fn acquire_process_lock(path: &str) -> Option<ProcessLock> {
    if path.is_empty() || path == "/dev/null" {
        return None;
    }
    let canonical = canonical_store_path(path);
    let lock_path = format!("{canonical}{REPLACE_LOCK_SUFFIX}");
    let file = OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(&lock_path)
        .ok()?;
    loop {
        // SAFETY: `file` holds a valid open descriptor for the duration of the syscall.
        let result = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX) };
        if result == 0 {
            return Some(ProcessLock { _file: file });
        }
        if std::io::Error::last_os_error().raw_os_error() == Some(libc::EINTR) {
            continue;
        }
        return None;
    }
}

/// Persists `journal` atomically and syncs both the file and its parent directory.
pub(super) fn write_replace_journal(target_path: &str, journal: &ReplaceJournal) -> std::io::Result<()> {
    let marker_path = replace_marker_path(target_path);
    let temp_marker = format!("{marker_path}.tmp");
    let contents = format!(
        "phase={}\nstaged_path={}\nstaged_support={}\nhas_staged_support={}\nhad_target_support={}\nbackup_support={}\nbackup_wal={}\nbackup_shm={}\n",
        journal.phase.as_text(),
        journal.staged_path,
        journal.staged_support,
        u8::from(journal.has_staged_support),
        u8::from(journal.had_target_support),
        journal.backup_support,
        journal.backup_wal,
        journal.backup_shm,
    );
    let result = (|| -> std::io::Result<()> {
        let mut file = File::create(&temp_marker)?;
        file.write_all(contents.as_bytes())?;
        file.sync_all()?;
        drop(file);
        std::fs::rename(&temp_marker, &marker_path)?;
        sync_directory(parent_of(target_path))
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&temp_marker);
    }
    result
}

/// Settles any interrupted replacement for `target_path` while the caller holds the store lock.
///
/// Any rename failure stops the caller with an error and never deletes a copy or the journal.
pub(super) fn recover_interrupted_replace_locked(target_path: &str) -> Result<(), Id> {
    if target_path.is_empty() || target_path == "/dev/null" {
        return Ok(());
    }
    let marker_path = replace_marker_path(target_path);
    if !Path::new(&marker_path).exists() {
        return Ok(());
    }
    let Some(mut journal) = read_replace_journal(&marker_path) else {
        return Err(failure(
            errors::CANNOT_SAVE,
            &format!("The store replacement journal at {marker_path} could not be read"),
            &[],
        ));
    };
    match journal.phase {
        ReplacePhase::Forward => apply_forward_journal(target_path, &mut journal),
        ReplacePhase::Rollback => run_rollback_journal(target_path, &journal),
    }
}

/// Executes or resumes the forward phase of `journal` while the caller holds the store lock.
pub(super) fn apply_forward_journal(target_path: &str, journal: &mut ReplaceJournal) -> Result<(), Id> {
    let target_support = folder_beside(target_path);
    let target_wal = format!("{target_path}-wal");
    let target_shm = format!("{target_path}-shm");
    let parent = parent_of(target_path);
    let marker_path = replace_marker_path(target_path);

    let staged_exists = Path::new(&journal.staged_path).exists();
    let staged_support_exists = journal.has_staged_support && Path::new(&journal.staged_support).is_dir();

    // If the staged store disappeared before renaming while its support folder is still unmoved,
    // persist rollback phase and restore the original store rather than discarding the good copy.
    if !staged_exists && staged_support_exists {
        return enter_and_run_rollback(target_path, journal);
    }

    if staged_exists {
        // Move old WAL/SHM sidecars away and sync before renaming the new store in so stale WAL
        // frames can never be replayed into the replacement database.
        move_if_exists(&target_wal, &journal.backup_wal).map_err(|problem| {
            failure(
                errors::CANNOT_SAVE,
                &format!("Could not back up destination WAL file: {problem}"),
                &[],
            )
        })?;
        move_if_exists(&target_shm, &journal.backup_shm).map_err(|problem| {
            failure(
                errors::CANNOT_SAVE,
                &format!("Could not back up destination SHM file: {problem}"),
                &[],
            )
        })?;
        sync_directory(parent).map_err(|problem| {
            failure(
                errors::CANNOT_SAVE,
                &format!("The store directory could not be synced before replacement: {problem}"),
                &[],
            )
        })?;

        let target_support_is_old = Path::new(&target_support).exists()
            && (staged_support_exists
                || (!journal.has_staged_support
                    && journal.had_target_support
                    && !Path::new(&journal.backup_support).exists()));
        if target_support_is_old {
            std::fs::rename(&target_support, &journal.backup_support).map_err(|problem| {
                failure(
                    errors::CANNOT_SAVE,
                    &format!("Could not back up destination support folder: {problem}"),
                    &[],
                )
            })?;
            sync_directory(parent).map_err(|problem| {
                failure(
                    errors::CANNOT_SAVE,
                    &format!("The store directory could not be synced after support backup: {problem}"),
                    &[],
                )
            })?;
        }
        if staged_support_exists {
            std::fs::rename(&journal.staged_support, &target_support).map_err(|problem| {
                failure(
                    errors::CANNOT_SAVE,
                    &format!("Could not move staged support folder into place: {problem}"),
                    &[],
                )
            })?;
            sync_directory(parent).map_err(|problem| {
                failure(
                    errors::CANNOT_SAVE,
                    &format!("The store directory could not be synced after moving support folder: {problem}"),
                    &[],
                )
            })?;
        }
        std::fs::rename(&journal.staged_path, target_path).map_err(|problem| {
            failure(
                errors::CANNOT_SAVE,
                &format!("The store could not be replaced: {problem}"),
                &[],
            )
        })?;
        sync_directory(parent).map_err(|problem| {
            failure(
                errors::CANNOT_SAVE,
                &format!("The store directory could not be synced: {problem}"),
                &[],
            )
        })?;
    }

    for sidecar in [&journal.backup_wal, &journal.backup_shm] {
        remove_file_if_exists(sidecar).map_err(|problem| {
            failure(
                errors::CANNOT_SAVE,
                &format!("The old store sidecar {sidecar} could not be removed: {problem}"),
                &[],
            )
        })?;
    }
    remove_folder_if_exists(&journal.backup_support).map_err(|problem| {
        failure(
            errors::CANNOT_SAVE,
            &format!("The backed up support folder could not be removed: {problem}"),
            &[],
        )
    })?;
    remove_file_if_exists(&marker_path).map_err(|problem| {
        failure(
            errors::CANNOT_SAVE,
            &format!("The store replacement journal could not be removed: {problem}"),
            &[],
        )
    })?;
    sync_directory(parent).map_err(|problem| {
        failure(
            errors::CANNOT_SAVE,
            &format!("The store directory could not be synced: {problem}"),
            &[],
        )
    })
}

/// Persists `phase=rollback` into the journal before moving any file back, then rolls back.
pub(super) fn enter_and_run_rollback(target_path: &str, journal: &mut ReplaceJournal) -> Result<(), Id> {
    journal.phase = ReplacePhase::Rollback;
    write_replace_journal(target_path, journal).map_err(|problem| {
        failure(
            errors::CANNOT_SAVE,
            &format!("Could not record rollback phase in store journal: {problem}"),
            &[],
        )
    })?;
    run_rollback_journal(target_path, journal)
}

/// Resumes a persisted rollback idempotently; keeps the journal until every restore is synced.
///
/// Any rename failure returns an error immediately without removing the journal or any copy.
pub(super) fn run_rollback_journal(target_path: &str, journal: &ReplaceJournal) -> Result<(), Id> {
    let target_support = folder_beside(target_path);
    let target_wal = format!("{target_path}-wal");
    let target_shm = format!("{target_path}-shm");
    let parent = parent_of(target_path);
    let marker_path = replace_marker_path(target_path);

    let target_support_is_staged = journal.has_staged_support
        && !Path::new(&journal.staged_support).exists()
        && Path::new(&target_support).exists()
        && (!journal.had_target_support || Path::new(&journal.backup_support).exists());
    if target_support_is_staged {
        std::fs::rename(&target_support, &journal.staged_support).map_err(|problem| {
            failure(
                errors::CANNOT_SAVE,
                &format!("Could not move staged support folder back during rollback: {problem}"),
                &[],
            )
        })?;
        sync_directory(parent).map_err(|problem| {
            failure(
                errors::CANNOT_SAVE,
                &format!("Could not sync directory during support rollback: {problem}"),
                &[],
            )
        })?;
    }
    if journal.had_target_support && Path::new(&journal.backup_support).exists() && !Path::new(&target_support).exists()
    {
        std::fs::rename(&journal.backup_support, &target_support).map_err(|problem| {
            failure(
                errors::CANNOT_SAVE,
                &format!("Could not restore destination support folder during rollback: {problem}"),
                &[],
            )
        })?;
        sync_directory(parent).map_err(|problem| {
            failure(
                errors::CANNOT_SAVE,
                &format!("Could not sync directory after restoring support folder: {problem}"),
                &[],
            )
        })?;
    }
    if Path::new(&journal.backup_wal).exists() && !Path::new(&target_wal).exists() {
        std::fs::rename(&journal.backup_wal, &target_wal).map_err(|problem| {
            failure(
                errors::CANNOT_SAVE,
                &format!("Could not restore destination WAL file during rollback: {problem}"),
                &[],
            )
        })?;
        sync_directory(parent).map_err(|problem| {
            failure(
                errors::CANNOT_SAVE,
                &format!("Could not sync directory after restoring WAL file: {problem}"),
                &[],
            )
        })?;
    }
    if Path::new(&journal.backup_shm).exists() && !Path::new(&target_shm).exists() {
        std::fs::rename(&journal.backup_shm, &target_shm).map_err(|problem| {
            failure(
                errors::CANNOT_SAVE,
                &format!("Could not restore destination SHM file during rollback: {problem}"),
                &[],
            )
        })?;
        sync_directory(parent).map_err(|problem| {
            failure(
                errors::CANNOT_SAVE,
                &format!("Could not sync directory after restoring SHM file: {problem}"),
                &[],
            )
        })?;
    }

    // All original files are back in place and synced; clean up staged copies and remove journal.
    for ending in ["", "-wal", "-shm"] {
        let _ = remove_file_if_exists(&format!("{}{ending}", journal.staged_path));
    }
    let _ = remove_folder_if_exists(&journal.staged_support);
    remove_file_if_exists(&marker_path).map_err(|problem| {
        failure(
            errors::CANNOT_SAVE,
            &format!("Could not remove store replacement journal after rollback: {problem}"),
            &[],
        )
    })?;
    sync_directory(parent).map_err(|problem| {
        failure(
            errors::CANNOT_SAVE,
            &format!("Could not sync store directory after rollback: {problem}"),
            &[],
        )
    })
}

pub(super) fn sync_directory(path: &Path) -> std::io::Result<()> {
    File::open(path)?.sync_all()
}

pub(super) fn sync_directory_tree(path: &str) -> std::io::Result<()> {
    if !Path::new(path).is_dir() {
        return Ok(());
    }
    for entry in std::fs::read_dir(path)? {
        let entry = entry?;
        let child = entry.path();
        if entry.file_type()?.is_dir() {
            sync_directory_tree(&child.to_string_lossy())?;
        } else {
            File::open(&child)?.sync_all()?;
        }
    }
    sync_directory(Path::new(path))
}

fn parent_of(path: &str) -> &Path {
    Path::new(path)
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."))
}

fn replace_marker_path(target_path: &str) -> String {
    format!("{target_path}{REPLACE_MARKER_SUFFIX}")
}

fn read_replace_journal(marker_path: &str) -> Option<ReplaceJournal> {
    let contents = std::fs::read_to_string(marker_path).ok()?;
    let mut phase = ReplacePhase::Forward;
    let mut staged_path = None;
    let mut staged_support = None;
    let mut has_staged_support = None;
    let mut had_target_support = None;
    let mut backup_support = None;
    let mut backup_wal = None;
    let mut backup_shm = None;
    for line in contents.lines() {
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        match key {
            "phase" => phase = ReplacePhase::parse(value)?,
            "staged_path" if !value.is_empty() => staged_path = Some(value.to_string()),
            "staged_support" if !value.is_empty() => staged_support = Some(value.to_string()),
            "has_staged_support" => has_staged_support = Some(value == "1"),
            "had_target_support" => had_target_support = Some(value == "1"),
            "backup_support" if !value.is_empty() => backup_support = Some(value.to_string()),
            "backup_wal" if !value.is_empty() => backup_wal = Some(value.to_string()),
            "backup_shm" if !value.is_empty() => backup_shm = Some(value.to_string()),
            _ => {}
        }
    }
    Some(ReplaceJournal {
        phase,
        staged_path: staged_path?,
        staged_support: staged_support?,
        has_staged_support: has_staged_support?,
        had_target_support: had_target_support?,
        backup_support: backup_support?,
        backup_wal: backup_wal?,
        backup_shm: backup_shm?,
    })
}

fn move_if_exists(source: &str, destination: &str) -> std::io::Result<()> {
    if Path::new(source).exists() {
        std::fs::rename(source, destination)?;
    }
    Ok(())
}

fn remove_file_if_exists(path: &str) -> std::io::Result<()> {
    match std::fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(problem) if problem.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(problem) => Err(problem),
    }
}

fn remove_folder_if_exists(path: &str) -> std::io::Result<()> {
    match std::fs::remove_dir_all(path) {
        Ok(()) => Ok(()),
        Err(problem) if problem.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(problem) => Err(problem),
    }
}
