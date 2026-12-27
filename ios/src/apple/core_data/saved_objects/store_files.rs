//! Durable store file backup, atomic replacement, and live URL switching.
//!
//! Used by `super::{coordinators, migration, store_migration, stores}`. Uses `super::{database,
//! errors, history_storage, sharing, sqlite_file, state, whole_file}`, `core_data::string`, and
//! `apple_objects::runtime`.
//!
//! SQLite backups use `sqlite3_backup` coordinated with the store path lock so concurrent writers
//! cannot race with the copy. Replacements sync staged files and directories before renaming.
//!
//! Main parts, in order: `temp_path_beside`, `remove_store_files`, `copy_store_files`,
//! `atomic_replace_store`, `switch_store_url`, and filesystem sync helpers.

use std::collections::BTreeMap;
use std::io::Read;
use std::path::Path;
use std::sync::{Arc, PoisonError};

use super::database::{self, folder_beside, Fit};
use super::errors::{self, database_failure, failure};
use super::sqlite_file::Database;
use super::state::{state, Behind, Cell, Identity, Key, Quiet, Writer};
use super::{history_storage, sharing, whole_file};
use crate::apple::core_data::string;
use crate::apple_objects::runtime::{self, Id};

const BESIDE: [&str; 3] = ["", "-wal", "-shm"];
const SQLITE_MAGIC: &[u8; 16] = b"SQLite format 3\0";

/// Builds a unique temporary file path in the same directory as `target_path`.
pub(super) fn temp_path_beside(target_path: &str) -> String {
    let uuid = new_uuid_string();
    format!("{target_path}.migration-{uuid}")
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
    copy_store_files_locked(source_path, target_path)
}

/// Durably and recoverably replaces `target_path` with `source_path` without losing committed rows.
pub(super) fn atomic_replace_store(source_path: &str, target_path: &str) -> Result<(), Id> {
    if source_path == target_path {
        return Ok(());
    }
    let (first_path, second_path) = if source_path <= target_path {
        (source_path, target_path)
    } else {
        (target_path, source_path)
    };
    let first_turn = sharing::turn_for_path(first_path);
    let _first_guard = first_turn.lock().unwrap_or_else(PoisonError::into_inner);
    let second_turn = sharing::turn_for_path(second_path);
    let _second_guard = second_turn.lock().unwrap_or_else(PoisonError::into_inner);

    let staged_path = temp_path_beside(target_path);
    if let Err(problem) = copy_store_files_locked(source_path, &staged_path) {
        remove_store_files(&staged_path);
        return Err(problem);
    }

    let target_support = folder_beside(target_path);
    let staged_support = folder_beside(&staged_path);
    let backup_support = format!("{target_support}.backup-{}", new_uuid_string());
    let had_target_support = Path::new(&target_support).exists();
    let has_staged_support = Path::new(&staged_support).is_dir();

    if had_target_support {
        if let Err(problem) = std::fs::rename(&target_support, &backup_support) {
            remove_store_files(&staged_path);
            return Err(failure(
                errors::CANNOT_SAVE,
                &format!("Could not back up destination support folder: {problem}"),
                &[],
            ));
        }
    }
    if has_staged_support {
        if let Err(problem) = std::fs::rename(&staged_support, &target_support) {
            if had_target_support {
                let _ = std::fs::rename(&backup_support, &target_support);
            }
            remove_store_files(&staged_path);
            return Err(failure(
                errors::CANNOT_SAVE,
                &format!("Could not move staged support folder into place: {problem}"),
                &[],
            ));
        }
    }
    if let Err(problem) = std::fs::rename(&staged_path, target_path) {
        if has_staged_support {
            let _ = std::fs::remove_dir_all(&target_support);
        }
        if had_target_support {
            let _ = std::fs::rename(&backup_support, &target_support);
        }
        remove_store_files(&staged_path);
        return Err(failure(
            errors::CANNOT_SAVE,
            &format!("The store could not be replaced: {problem}"),
            &[],
        ));
    }
    for ending in ["-wal", "-shm"] {
        let sidecar = format!("{target_path}{ending}");
        match std::fs::remove_file(&sidecar) {
            Ok(()) => {}
            Err(problem) if problem.kind() == std::io::ErrorKind::NotFound => {}
            Err(problem) => {
                return Err(failure(
                    errors::CANNOT_SAVE,
                    &format!("The old store sidecar {sidecar} could not be removed: {problem}"),
                    &[],
                ));
            }
        }
    }
    if had_target_support {
        if let Err(problem) = std::fs::remove_dir_all(&backup_support) {
            if problem.kind() != std::io::ErrorKind::NotFound {
                return Err(failure(
                    errors::CANNOT_SAVE,
                    &format!("The backed up support folder could not be removed: {problem}"),
                    &[],
                ));
            }
        }
    }
    let parent = Path::new(target_path).parent().unwrap_or_else(|| Path::new("."));
    sync_directory(parent).map_err(|problem| {
        failure(
            errors::CANNOT_SAVE,
            &format!("The store directory could not be synced: {problem}"),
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
    if new_path.is_empty() || !Path::new(new_path).is_file() {
        return false;
    }
    if old_path == new_path {
        return true;
    }
    let (first_path, second_path) = if old_path.as_str() <= new_path {
        (old_path.as_str(), new_path)
    } else {
        (new_path, old_path.as_str())
    };
    let turn_first = sharing::turn_for_path(first_path);
    let _guard_first = turn_first.lock().unwrap_or_else(PoisonError::into_inner);
    let turn_second = sharing::turn_for_path(second_path);
    let _guard_second = turn_second.lock().unwrap_or_else(PoisonError::into_inner);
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

fn sync_directory(path: &Path) -> std::io::Result<()> {
    std::fs::File::open(path)?.sync_all()
}

fn sync_directory_tree(path: &str) -> std::io::Result<()> {
    if !Path::new(path).is_dir() {
        return Ok(());
    }
    for entry in std::fs::read_dir(path)? {
        let entry = entry?;
        let child = entry.path();
        if entry.file_type()?.is_dir() {
            sync_directory_tree(&child.to_string_lossy())?;
        } else {
            std::fs::File::open(&child)?.sync_all()?;
        }
    }
    sync_directory(Path::new(path))
}

fn copy_store_files_locked(source_path: &str, target_path: &str) -> Result<(), Id> {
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
