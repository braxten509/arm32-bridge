//! Durable store file backup, atomic replacement, live store reopening, and live URL switching.
//!
//! Used by `super::{coordinators, migration, store_migration, stores}`. Uses `super::{database,
//! errors, history_storage, sharing, sqlite_file, state, store_journal, whole_file}`,
//! `core_data::string`, and `apple_objects::runtime`.
//!
//! SQLite backups use `sqlite3_backup` coordinated with the canonical store path lock and
//! inter-process `flock` so concurrent readers/writers cannot race with a replacement. Any store
//! open in this process at the replaced path closes its SQLite handle before the swap and reopens
//! afterward.
//!
//! Main parts, in order: `temp_path_beside`, `remove_store_files`, `copy_store_files`,
//! `recover_interrupted_replace`, `atomic_replace_store`, `switch_store_url`, and copy helpers.

use std::collections::BTreeMap;
use std::io::Read;
use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use super::database::{self, folder_beside, Fit};
use super::errors::{self, database_failure, failure};
use super::sharing::canonical_store_path;
use super::sqlite_file::Database;
use super::state::{state, Behind, Cell, Identity, Key, Quiet, Writer};
use super::store_journal::{
    acquire_process_lock, apply_forward_journal, enter_and_run_rollback, recover_interrupted_replace_locked,
    sync_directory, sync_directory_tree, write_replace_journal, ReplaceJournal, ReplacePhase,
};
use super::{history_storage, sharing, whole_file};
use crate::apple::core_data::string;
use crate::apple_objects::runtime::{self, Id};

const BESIDE: [&str; 3] = ["", "-wal", "-shm"];
const SQLITE_MAGIC: &[u8; 16] = b"SQLite format 3\0";

/// Runs `work` while holding the canonical in-process path lock first, then the inter-process `flock`.
pub(super) fn with_store_lock<Answer>(path: &str, work: impl FnOnce() -> Answer) -> Answer {
    let turn = sharing::turn_for_path(path);
    let _guard = turn.lock().unwrap_or_else(PoisonError::into_inner);
    let _process_lock = acquire_process_lock(path);
    work()
}

/// Builds a unique temporary file path in the same directory as `target_path`.
///
/// Ends with a `.tmp` extension so `folder_beside` always gives the staged store its own support
/// folder without changing `folder_beside`'s naming for any existing store.
pub(super) fn temp_path_beside(target_path: &str) -> String {
    let uuid = new_uuid_string();
    format!("{target_path}.migration-{uuid}.tmp")
}

/// Removes a store file along with its `-wal`, `-shm`, and external support folder.
pub(super) fn remove_store_files(path: &str) {
    for ending in BESIDE {
        let _ = std::fs::remove_file(format!("{path}{ending}"));
    }
    let _ = std::fs::remove_dir_all(folder_beside(path));
}

/// Syncs one file to durable storage.
pub(super) fn sync_file(path: &str) -> std::io::Result<()> {
    std::fs::File::open(path)?.sync_all()
}

/// Copies a store via SQLite online backup (or file copy) coordinated with its support folder.
pub(super) fn copy_store_files(source_path: &str, target_path: &str) -> Result<(), Id> {
    let turn = sharing::turn_for_path(source_path);
    let _guard = turn.lock().unwrap_or_else(PoisonError::into_inner);
    let _process_lock = acquire_process_lock(source_path);
    recover_interrupted_replace_locked(source_path)?;
    copy_store_files_locked(source_path, target_path)
}

/// Finishes or rolls back an interrupted replacement for `target_path`, returning any error.
#[cfg(feature = "own_tests")]
pub(super) fn recover_interrupted_replace(target_path: &str) -> Result<(), Id> {
    if target_path.is_empty() {
        return Ok(());
    }
    with_store_lock(target_path, || recover_interrupted_replace_locked(target_path))
}

/// Durably and recoverably replaces `target_path` with `source_path` without losing committed rows.
pub(super) fn atomic_replace_store(source_path: &str, target_path: &str) -> Result<(), Id> {
    let canonical_source = canonical_store_path(source_path);
    let canonical_target = canonical_store_path(target_path);
    if canonical_source == canonical_target {
        return Ok(());
    }
    let (first_path, second_path) = if canonical_source <= canonical_target {
        (canonical_source.as_str(), canonical_target.as_str())
    } else {
        (canonical_target.as_str(), canonical_source.as_str())
    };
    let first_turn = sharing::turn_for_path(first_path);
    let _first_guard = first_turn.lock().unwrap_or_else(PoisonError::into_inner);
    let second_turn = sharing::turn_for_path(second_path);
    let _second_guard = second_turn.lock().unwrap_or_else(PoisonError::into_inner);
    let _first_process = acquire_process_lock(first_path);
    let _second_process = acquire_process_lock(second_path);

    recover_interrupted_replace_locked(source_path)?;
    atomic_replace_store_locked(source_path, target_path)
}

/// Replaces `target_path` with `source_path` while the caller already holds the canonical path
/// and process locks for `target_path` (and `source_path` if shared).
pub(super) fn atomic_replace_store_locked(source_path: &str, target_path: &str) -> Result<(), Id> {
    let canonical_source = canonical_store_path(source_path);
    let canonical_target = canonical_store_path(target_path);
    if canonical_source == canonical_target {
        return Ok(());
    }
    recover_interrupted_replace_locked(target_path)?;

    let staged_path = temp_path_beside(target_path);
    if let Err(problem) = copy_store_files_locked(source_path, &staged_path) {
        remove_store_files(&staged_path);
        return Err(problem);
    }
    let parent = Path::new(target_path)
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    if let Err(problem) = sync_directory(parent) {
        remove_store_files(&staged_path);
        return Err(failure(
            errors::CANNOT_SAVE,
            &format!("The staged store directory could not be synced: {problem}"),
            &[],
        ));
    }

    let uuid = new_uuid_string();
    let target_support = folder_beside(target_path);
    let staged_support = folder_beside(&staged_path);
    let mut journal = ReplaceJournal {
        phase: ReplacePhase::Forward,
        staged_path: staged_path.clone(),
        staged_support: staged_support.clone(),
        has_staged_support: Path::new(&staged_support).is_dir(),
        had_target_support: Path::new(&target_support).exists(),
        backup_support: format!("{target_support}.backup-{uuid}"),
        backup_wal: format!("{target_path}.backup-{uuid}-wal"),
        backup_shm: format!("{target_path}.backup-{uuid}-shm"),
    };

    if let Err(problem) = write_replace_journal(target_path, &journal) {
        remove_store_files(&staged_path);
        return Err(failure(
            errors::CANNOT_SAVE,
            &format!("Could not record store replacement journal: {problem}"),
            &[],
        ));
    }

    // Close any open in-process SQLite handles at `target_path` before swapping so none can write
    // into the unlinked inode; reopen them once the swap (or rollback) settles.
    let live_stores = collect_open_stores_at(&canonical_target);
    let mut closed_connections = close_live_connections(&live_stores);

    let swap_result = match apply_forward_journal(target_path, &mut journal) {
        Ok(()) => Ok(()),
        Err(problem) => {
            if Path::new(&journal.staged_path).exists() {
                let _ = enter_and_run_rollback(target_path, &mut journal);
            }
            Err(problem)
        }
    };

    let replaced = swap_result.is_ok() || !Path::new(&journal.staged_path).exists();
    reopen_live_connections(&mut closed_connections, target_path, replaced);
    swap_result
}

/// Copies a store and its support folder while the caller already holds the source path lock.
pub(super) fn copy_store_files_locked(source_path: &str, target_path: &str) -> Result<(), Id> {
    if !Path::new(source_path).exists() {
        return Err(failure(
            errors::NO_SUCH_FILE,
            &format!("The source store file does not exist: {source_path}"),
            &[],
        ));
    }
    if is_sqlite_file(source_path) {
        let database = Database::open(source_path, true).map_err(|trouble| database_failure(&trouble, source_path))?;
        database
            .backup_to(target_path)
            .map_err(|trouble| database_failure(&trouble, target_path))?;
    } else {
        std::fs::copy(source_path, target_path).map_err(|problem| {
            failure(
                errors::CANNOT_SAVE,
                &format!("The store file could not be copied: {problem}"),
                &[],
            )
        })?;
    }
    let target_support = folder_beside(target_path);
    copy_directory(&folder_beside(source_path), &target_support).map_err(|problem| {
        failure(
            errors::CANNOT_SAVE,
            &format!("The store support folder could not be copied: {problem}"),
            &[],
        )
    })?;
    sync_file(target_path).map_err(|problem| {
        failure(
            errors::CANNOT_SAVE,
            &format!("The staged store file could not be synced: {problem}"),
            &[],
        )
    })?;
    sync_directory_tree(&target_support).map_err(|problem| {
        failure(
            errors::CANNOT_SAVE,
            &format!("The staged store support folder could not be synced: {problem}"),
            &[],
        )
    })
}

/// Opens and validates an existing destination store file and switches connection and path together.
pub(super) fn switch_store_url(store: Id, new_path: &str) -> bool {
    let info = {
        let table = state();
        let Some(held) = table.stores.get(&store) else {
            return false;
        };
        (
            held.type_name.clone(),
            held.path.clone(),
            held.read_only,
            held.model.clone(),
            held.writer.clone(),
            held.history_tracking,
        )
    };
    let (type_name, old_path, read_only, model, writer, history_tracking) = info;
    if type_name == "InMemory" {
        if let Some(held) = state().stores.get_mut(&store) {
            held.path = new_path.to_string();
            return true;
        }
        return false;
    }
    if new_path.is_empty() {
        return false;
    }
    let canonical_old = canonical_store_path(&old_path);
    let canonical_new = canonical_store_path(new_path);
    if canonical_old == canonical_new {
        if let Some(held) = state().stores.get_mut(&store) {
            held.path = new_path.to_string();
        }
        return true;
    }
    let (first_path, second_path) = if canonical_old <= canonical_new {
        (canonical_old.as_str(), canonical_new.as_str())
    } else {
        (canonical_new.as_str(), canonical_old.as_str())
    };
    let turn_first = sharing::turn_for_path(first_path);
    let _guard_first = turn_first.lock().unwrap_or_else(PoisonError::into_inner);
    let turn_second = sharing::turn_for_path(second_path);
    let _guard_second = turn_second.lock().unwrap_or_else(PoisonError::into_inner);
    let _process_lock = acquire_process_lock(&canonical_new);
    if recover_interrupted_replace_locked(new_path).is_err() || !Path::new(new_path).is_file() {
        return false;
    }
    let _quiet = Quiet::begin();
    let mut writer_guard = writer.lock().unwrap_or_else(PoisonError::into_inner);
    let (loaded, new_writer, wal) = if type_name == "SQLite" {
        let Ok(database) = Database::open(new_path, read_only) else {
            return false;
        };
        if database
            .columns("Z_PRIMARYKEY")
            .map_or(true, |columns| columns.is_empty())
        {
            return false;
        }
        let Ok(loaded) = database::load(&database, &model, new_path) else {
            return false;
        };
        let Ok(fit) = database::fit(&database, &model) else {
            return false;
        };
        if fit == Fit::OtherModel {
            return false;
        }
        let wal = database.is_wal_mode();
        (loaded, Writer::Database(database), wal)
    } else {
        let Ok(bytes) = std::fs::read(new_path) else {
            return false;
        };
        let Some(loaded) = whole_file::read(&bytes, &model) else {
            return false;
        };
        (loaded, Writer::Whole, false)
    };
    *writer_guard = new_writer;
    {
        let mut table = state();
        let Some(held) = table.stores.get_mut(&store) else {
            return false;
        };
        let before = std::mem::take(&mut held.rows);
        held.path = new_path.to_string();
        held.is_sqlite_wal = wal;
        held.behind = Behind::No;
        held.highest = loaded.highest;
        let keys: Vec<Key> = loaded
            .rows
            .iter()
            .map(|(place, row)| match before.get(place) {
                Some((key, _)) => *key,
                None => table.new_key(Identity {
                    object: 0,
                    entity: model.shapes[row.shape].entity,
                    store,
                    root: place.0,
                    number: place.1,
                    reference: None,
                }),
            })
            .collect();
        let key_at = |index: Key| keys[index as usize - 1];
        let mut rows = BTreeMap::new();
        for ((place, mut row), &key) in loaded.rows.into_iter().zip(&keys) {
            for cell in &mut row.cells {
                match cell {
                    Cell::One(other) => *other = key_at(*other),
                    Cell::Many(list) => *cell = Cell::Many(Arc::new(list.iter().map(|&other| key_at(other)).collect())),
                    _ => {}
                }
            }
            rows.insert(place, (key, Arc::new(row)));
        }
        if let Some(held) = table.stores.get_mut(&store) {
            held.rows = rows;
        }
    }
    if history_tracking {
        if let Writer::Database(database) = &*writer_guard {
            history_storage::load_sqlite_history(database, store);
        }
    }
    true
}

struct LiveStore {
    store_id: Id,
    writer: Arc<Mutex<Writer>>,
    read_only: bool,
}

struct ClosedConnection<'a> {
    store_id: Id,
    read_only: bool,
    was_database: bool,
    guard: MutexGuard<'a, Writer>,
}

fn collect_open_stores_at(canonical_target: &str) -> Vec<LiveStore> {
    let table = state();
    let mut found: Vec<LiveStore> = table
        .stores
        .iter()
        .filter(|(_, held)| held.type_name != "InMemory" && canonical_store_path(&held.path) == canonical_target)
        .map(|(&store_id, held)| LiveStore {
            store_id,
            writer: held.writer.clone(),
            read_only: held.read_only,
        })
        .collect();
    found.sort_by_key(|entry| entry.store_id);
    found
}

fn close_live_connections<'a>(stores: &'a [LiveStore]) -> Vec<ClosedConnection<'a>> {
    let mut closed = Vec::with_capacity(stores.len());
    for entry in stores {
        let mut guard = entry.writer.lock().unwrap_or_else(PoisonError::into_inner);
        let was_database = matches!(*guard, Writer::Database(_));
        if was_database {
            *guard = Writer::Nowhere;
        }
        closed.push(ClosedConnection {
            store_id: entry.store_id,
            read_only: entry.read_only,
            was_database,
            guard,
        });
    }
    closed
}

fn reopen_live_connections(closed: &mut [ClosedConnection<'_>], target_path: &str, replaced: bool) {
    let mut reopened_wal: Vec<(Id, bool)> = Vec::new();
    for entry in closed.iter_mut() {
        if entry.was_database {
            if let Ok(database) = Database::open(target_path, entry.read_only) {
                let wal = database.is_wal_mode();
                *entry.guard = Writer::Database(database);
                reopened_wal.push((entry.store_id, wal));
            }
        }
    }
    let mut table = state();
    for (store_id, wal) in reopened_wal {
        if let Some(held) = table.stores.get_mut(&store_id) {
            held.is_sqlite_wal = wal;
            if replaced {
                held.behind = Behind::Yes;
            }
        }
    }
    if replaced {
        for entry in closed.iter() {
            if let Some(held) = table.stores.get_mut(&entry.store_id) {
                held.behind = Behind::Yes;
            }
        }
    }
}

fn new_uuid_string() -> String {
    string::get(runtime::send(
        runtime::send(runtime::class_named("NSUUID"), "UUID", &[]),
        "UUIDString",
        &[],
    ))
}

fn is_sqlite_file(path: &str) -> bool {
    let Ok(mut file) = std::fs::File::open(path) else {
        return false;
    };
    let mut header = [0u8; 16];
    file.read_exact(&mut header).is_ok() && &header == SQLITE_MAGIC
}

fn copy_directory(source: &str, target: &str) -> std::io::Result<()> {
    if !Path::new(source).is_dir() {
        return Ok(());
    }
    std::fs::create_dir_all(target)?;
    for entry in std::fs::read_dir(source)? {
        let entry = entry?;
        let name = entry.file_name().to_string_lossy().into_owned();
        let (from, to) = (format!("{source}/{name}"), format!("{target}/{name}"));
        if entry.file_type()?.is_dir() {
            copy_directory(&from, &to)?;
        } else {
            std::fs::copy(from, to)?;
        }
    }
    Ok(())
}
