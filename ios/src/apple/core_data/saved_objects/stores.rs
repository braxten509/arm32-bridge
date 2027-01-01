//! Stores: opening one, bringing an older one up to date, and saving changes to it.
//!
//! Used by `super::{coordinators, saving}`. Uses `super::{database, errors, models, shapes, sqlite_file, state,
//! tables, whole_file}` and `core_data::plist`.
//!
//! A store's rows are kept in memory. A save first writes the file and then changes the memory, with the store's
//! writer locked all the while, so nobody ever sees half of it.
//!
//! Main parts, in order: `Wish` (how to open), `open`, updating (`renew`), `give_numbers`, `Change`, `commit_with_history`,
//! and `note_metadata`.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::{Arc, Mutex, PoisonError};

use super::database::{self, Fit, Loaded};
use super::database_writing::{self, Write};
use super::errors::{self, database_failure, failure};
use super::history_storage::{self, PendingHistory};
use super::shapes::Model;
use super::sqlite_file::{quote_identifier, Database, Trouble};
use super::state::{
    state, Behind, Cell, HistoryChangeRecord, HistoryTransactionRecord, Identity, Key, Place, Quiet, Row, State, Store,
    StoreKind, Writer,
};
use super::tables::{self, Names};
use super::{sharing, whole_file};
use crate::apple::core_data::plist::{self, Value};
use crate::apple_objects::runtime::Id;

/// Files such as this one hold nothing: a store there lives in memory.
const NOWHERE: &str = "/dev/null";
const HASHES: &str = "NSStoreModelVersionHashes";
const CHECKSUM_KEY: &str = "NSStoreModelVersionChecksumKey";

/// How a store is to be opened.
pub(super) struct Wish {
    pub(super) kind: StoreKind,
    pub(super) type_name: String,
    pub(super) path: String,
    pub(super) read_only: bool,
    /// Whether a file made for another version of the model may be changed to fit.
    pub(super) may_renew: bool,
    /// Settings for the database, each a name and a value.
    pub(super) settings: Vec<(String, String)>,
    pub(super) only: Option<HashSet<usize>>,
    pub(super) model: Arc<Model>,
    /// The model's version hashes by entity.
    pub(super) hashes: Vec<(String, Value)>,
    /// The model's version checksum.
    pub(super) checksum: String,
    /// A name for a store that has none yet.
    pub(super) uuid: String,
    pub(super) history_tracking: bool,
    pub(super) remote_notifications: bool,
}

/// Opens a store or makes it; its rows are known from then on under the name `store`.
pub(super) fn open(store: Id, wish: Wish) -> Result<(), Id> {
    open_with_existing_keys(store, wish, None, None)
}

/// Opens a validated store and rebinds any existing `Key`s at matching `(root, number)` places.
pub(super) fn open_rebound(
    store: Id,
    wish: Wish,
    memory_loaded: Option<Loaded>,
    existing_keys: &HashMap<Place, Key>,
) -> Result<(), Id> {
    open_with_existing_keys(store, wish, memory_loaded, Some(existing_keys))
}

fn open_with_existing_keys(
    store: Id,
    mut wish: Wish,
    memory_loaded: Option<Loaded>,
    existing_keys: Option<&HashMap<Place, Key>>,
) -> Result<(), Id> {
    if wish.path == NOWHERE {
        wish.kind = StoreKind::Memory;
    }
    let (loaded, writer, is_sqlite_wal) = match wish.kind {
        StoreKind::Memory => (memory_loaded.unwrap_or_default(), Writer::Nowhere, false),
        StoreKind::Whole => super::store_files::with_store_lock(&wish.path, || -> Result<_, Id> {
            super::store_journal::recover_interrupted_replace_locked(&wish.path)?;
            Ok((read_whole(&wish)?, Writer::Whole, false))
        })?,
        StoreKind::Database => super::store_files::with_store_lock(&wish.path, || -> Result<_, Id> {
            super::store_journal::recover_interrupted_replace_locked(&wish.path)?;
            let (loaded, database, wal) = open_database(&wish)?;
            Ok((loaded, Writer::Database(database), wal))
        })?,
    };
    let uuid = if loaded.uuid.is_empty() {
        wish.uuid.clone()
    } else {
        loaded.uuid.clone()
    };
    let mut metadata = loaded.metadata;
    set_entry(&mut metadata, HASHES, Value::Dict(wish.hashes.clone()));
    if !wish.checksum.is_empty() {
        set_entry(&mut metadata, CHECKSUM_KEY, Value::String(wish.checksum.clone()));
    }
    set_entry(&mut metadata, "NSStoreType", Value::String(wish.type_name.clone()));
    set_entry(&mut metadata, "NSStoreUUID", Value::String(uuid.clone()));
    let mut state = state();
    let mut assigned_keys: Vec<Key> = Vec::with_capacity(loaded.rows.len());
    for (place, row) in &loaded.rows {
        let key = if let Some(existing) = existing_keys.and_then(|map| map.get(place).copied()) {
            let identity = state.identity_mut(existing);
            identity.store = store;
            identity.root = place.0;
            identity.number = place.1;
            identity.reference = None;
            identity.object = 0;
            existing
        } else {
            state.new_key(Identity {
                object: 0,
                entity: wish.model.shapes[row.shape].entity,
                store,
                root: place.0,
                number: place.1,
                reference: None,
            })
        };
        assigned_keys.push(key);
    }
    let key_at = |index: Key| assigned_keys[index as usize - 1];
    let mut rows = BTreeMap::new();
    for ((place, mut row), &key) in loaded.rows.into_iter().zip(&assigned_keys) {
        for cell in &mut row.cells {
            match cell {
                Cell::One(other) => *other = key_at(*other),
                Cell::Many(list) => *cell = Cell::Many(Arc::new(list.iter().map(|&other| key_at(other)).collect())),
                _ => {}
            }
        }
        rows.insert(place, (key, Arc::new(row)));
    }
    let load_history = wish.history_tracking && wish.kind == StoreKind::Database;
    let writer_handle = Arc::new(Mutex::new(writer));
    let made = Store {
        type_name: wish.type_name,
        path: wish.path,
        uuid,
        metadata,
        model: wish.model,
        rows,
        highest: loaded.highest,
        read_only: wish.read_only,
        only: wish.only,
        behind: Behind::No,
        writer: writer_handle.clone(),
        history_tracking: wish.history_tracking,
        remote_notifications: wish.remote_notifications,
        is_sqlite_wal,
        generation_number: 1,
        history: Vec::new(),
        next_transaction: 1,
        next_change: 1,
    };
    state.stores.insert(store, made);
    drop(state);
    if load_history {
        let guard = writer_handle.lock().unwrap_or_else(PoisonError::into_inner);
        if let Writer::Database(database) = &*guard {
            history_storage::load_sqlite_history(database, store);
        }
    }
    Ok(())
}

fn set_entry(entries: &mut Vec<(String, Value)>, name: &str, value: Value) {
    entries.retain(|(known, _)| known != name);
    entries.push((name.to_string(), value));
}

fn read_whole(wish: &Wish) -> Result<Loaded, Id> {
    match std::fs::read(&wish.path) {
        Ok(bytes) if bytes.is_empty() => Ok(Loaded::default()),
        Ok(bytes) => whole_file::read(&bytes, &wish.model).ok_or_else(|| {
            crate::log!(
                "Core Data: {} is a one-file store in a form that isn't known",
                wish.path
            );
            failure(errors::FILE_CANNOT_BE_READ, "The store could not be opened.", &[])
        }),
        Err(problem) if problem.kind() == std::io::ErrorKind::NotFound && !wish.read_only => Ok(Loaded::default()),
        Err(_) => Err(failure(errors::NO_SUCH_FILE, "The file couldn’t be opened.", &[])),
    }
}

fn apply_settings(database: &Database, settings: &[(String, String)]) -> Result<(), Trouble> {
    for (name, value) in settings {
        let plain = |text: &str| !text.is_empty() && text.chars().all(|part| part.is_alphanumeric() || part == '_');
        if plain(name) && plain(value) {
            database.run(&format!("PRAGMA {name} = {value}"), &[])?;
        }
    }
    Ok(())
}

fn open_database(wish: &Wish) -> Result<(Loaded, Database, bool), Id> {
    let told = |trouble: Trouble| database_failure(&trouble, &wish.path);
    let database = Database::open(&wish.path, wish.read_only).map_err(told)?;
    if !wish.read_only {
        apply_settings(&database, &wish.settings).map_err(told)?;
    }
    if database.columns("Z_PRIMARYKEY").map_err(told)?.is_empty() {
        let others = database.rows("SELECT name FROM sqlite_master").map_err(told)?;
        if wish.read_only || !others.is_empty() {
            return Err(failure(
                errors::FILE_CANNOT_BE_READ,
                "The file isn’t a Core Data store.",
                &[],
            ));
        }
        let mut initial_metadata = vec![(HASHES.into(), Value::Dict(wish.hashes.clone()))];
        if !wish.checksum.is_empty() {
            initial_metadata.push((CHECKSUM_KEY.into(), Value::String(wish.checksum.clone())));
        }
        let made = Loaded {
            uuid: wish.uuid.clone(),
            metadata: initial_metadata,
            ..Loaded::default()
        };
        database_writing::in_one_go(&database, || fill(&database, &wish.model, &made)).map_err(told)?;
        let wal = database.is_wal_mode();
        return Ok((made, database, wal));
    }
    let mut loaded = database::load(&database, &wish.model, &wish.path).map_err(told)?;
    let fit = database::fit(&database, &wish.model).map_err(told)?;
    if fit != Fit::Just {
        // With a configuration the file is only for a part of the model.
        if fit == Fit::OtherModel && !(wish.may_renew || wish.only.is_some()) {
            return Err(failure(
                errors::WRONG_MODEL,
                "The managed object model version used to open the persistent store is incompatible with the one that was \
                 used to create the persistent store.",
                &[("metadata", plist::to_object(&Value::Dict(loaded.metadata.clone())))],
            ));
        }
        if !wish.read_only {
            crate::log!("Core Data: {} is brought up to date with the model", wish.path);
            set_entry(&mut loaded.metadata, HASHES, Value::Dict(wish.hashes.clone()));
            if !wish.checksum.is_empty() {
                set_entry(&mut loaded.metadata, CHECKSUM_KEY, Value::String(wish.checksum.clone()));
            }
            // Write beside the original file first and swap atomically so failure leaves the old file untouched.
            // Caller (`open_with_existing_keys`) already holds the canonical store and process locks.
            drop(database);
            let temp_path = super::store_files::temp_path_beside(&wish.path);
            super::store_files::copy_store_files_locked(&wish.path, &temp_path)?;
            let temp_database = Database::open(&temp_path, false).map_err(|trouble| {
                super::store_files::remove_store_files(&temp_path);
                database_failure(&trouble, &wish.path)
            })?;
            if let Err(trouble) = renew(&temp_database, &wish.model, &loaded) {
                drop(temp_database);
                super::store_files::remove_store_files(&temp_path);
                return Err(database_failure(&trouble, &wish.path));
            }
            drop(temp_database);
            if let Err(problem) = super::store_files::atomic_replace_store_locked(&temp_path, &wish.path) {
                super::store_files::remove_store_files(&temp_path);
                return Err(problem);
            }
            super::store_files::remove_store_files(&temp_path);
            let reopened = Database::open(&wish.path, wish.read_only).map_err(told)?;
            apply_settings(&reopened, &wish.settings).map_err(told)?;
            let wal = reopened.is_wal_mode();
            return Ok((loaded, reopened, wal));
        }
    }
    let wal = database.is_wal_mode();
    Ok((loaded, database, wal))
}

/// Makes the file anew for the model while keeping persistent history tables intact.
pub(super) fn renew(database: &Database, model: &Model, loaded: &Loaded) -> Result<(), Trouble> {
    let tables = database.rows("SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%'")?;
    database_writing::in_one_go(database, || {
        for table in &tables {
            if let Some(Cell::Text(name)) = table.first() {
                // Only drop Core Data entity/metadata tables (`Z*`), never persistent history tables.
                if name.starts_with('Z') && !history_storage::HISTORY_TABLES.contains(&name.as_ref()) {
                    let quoted = quote_identifier(name);
                    database.run(&format!("DROP TABLE {quoted}"), &[])?;
                }
            }
        }
        fill(database, model, loaded)
    })
}

/// Writes a loaded model snapshot into a SQLite file, either creating fresh tables or renewing in place.
pub(super) fn write_loaded_database(
    path: &str,
    model: &Model,
    loaded: &Loaded,
    settings: &[(String, String)],
    preserve_history_tables: bool,
) -> Result<(), Trouble> {
    let database = Database::open(path, false)?;
    apply_settings(&database, settings)?;
    if preserve_history_tables {
        renew(&database, model, loaded)
    } else {
        database_writing::in_one_go(&database, || fill(&database, model, loaded))
    }
}

/// Makes the tables and puts all rows in; part of a change of the file that is under way.
fn fill(database: &Database, model: &Model, loaded: &Loaded) -> Result<(), Trouble> {
    tables::create(database, model, &Names::of(model))?;
    let writes: Vec<Write> = loaded
        .rows
        .iter()
        .map(|(place, row)| Write {
            place: *place,
            old: None,
            new: Some(Arc::new(row.clone())),
        })
        .collect();
    let at = |key: Key| {
        let (place, row) = loaded.rows.get(key as usize - 1)?;
        Some((place.1, row.shape))
    };
    database_writing::write_all(database, model, &writes, &loaded.highest, &at)?;
    database_writing::write_metadata(database, &loaded.uuid, &loaded.metadata)
}

/// Gives objects that were never saved their place in a store. `false`: no store takes one of them.
pub(super) fn give_numbers(state: &mut State, stores: &[Id], keys: &[(Key, usize)]) -> bool {
    for &(key, shape) in keys {
        if state.identity(key).store != 0 {
            continue;
        }
        let takes = |store: &&Id| {
            state
                .stores
                .get(*store)
                .is_some_and(|store| !store.read_only && store.only.as_ref().is_none_or(|only| only.contains(&shape)))
        };
        let Some(&store) = stores.iter().find(takes) else {
            return false;
        };
        let held = state.stores.get_mut(&store).expect("just found");
        let root = held.model.shapes[shape].root;
        let most = held.highest.entry(root).or_insert(0);
        *most += 1;
        let number = *most;
        let identity = state.identity_mut(key);
        identity.store = store;
        identity.root = root;
        identity.number = number;
        // From now on it goes by a lasting name.
        identity.object = 0;
        sharing::number_taken(state, store, root, number);
    }
    true
}

/// What is to become of one object in a store.
pub(super) struct Change {
    pub(super) key: Key,
    pub(super) shape: usize,
    /// The values, ready to be saved; none removes it.
    pub(super) cells: Option<Vec<Cell>>,
    /// The version these changes were made from; none for a new object.
    pub(super) seen: Option<i64>,
}

pub(super) enum Refusal {
    /// These were saved by somebody else meanwhile.
    Conflicts(Vec<Key>),
    Failed(Id),
}

/// Saves changes, all or none, and optional persistent history in one atomic SQLite transaction.
pub(super) fn commit_with_history(
    store: Id,
    changes: Vec<Change>,
    pending_history: Option<PendingHistory>,
) -> Result<Option<i64>, Refusal> {
    let _quiet = Quiet::begin();
    let turn = sharing::turn_of(store);
    let _turn = turn.lock().unwrap_or_else(PoisonError::into_inner);
    sharing::catch_up(store);
    let Some(writer) = state().stores.get(&store).map(|store| store.writer.clone()) else {
        let failed = failure(errors::CANNOT_SAVE, "The store is no longer open.", &[]);
        return Err(Refusal::Failed(failed));
    };
    let writer = writer.lock().unwrap_or_else(PoisonError::into_inner);
    let (writes, keys, model, path, highest, places, prepared_history) = {
        let state = state();
        let Some(held) = state.stores.get(&store) else {
            return Ok(None);
        };
        let row_of = |key: Key| {
            let identity = state.identity(key);
            held.rows.get(&(identity.root, identity.number)).map(|(_, row)| row)
        };
        let conflicts: Vec<Key> = changes
            .iter()
            .filter(|change| row_of(change.key).map(|row| row.version) != change.seen)
            .map(|change| change.key)
            .collect();
        if !conflicts.is_empty() {
            return Err(Refusal::Conflicts(conflicts));
        }
        let mut writes = Vec::new();
        let mut keys = Vec::new();
        let mut places: HashMap<Key, (i64, usize)> = HashMap::new();
        for change in changes {
            let identity = state.identity(change.key);
            let before = row_of(change.key).map(|row| row.cells.as_slice());
            for cell in change.cells.iter().flatten().chain(before.into_iter().flatten()) {
                let linked = match cell {
                    Cell::One(key) => std::slice::from_ref(key),
                    Cell::Many(list) => list.as_slice(),
                    _ => &[],
                };
                for &key in linked {
                    let other = state.identity(key);
                    if let Some(place) = held.model.place_of(other.entity) {
                        places.insert(key, (other.number, place));
                    }
                }
            }
            keys.push(change.key);
            writes.push(Write {
                place: (identity.root, identity.number),
                old: row_of(change.key).cloned(),
                new: change.cells.map(|cells| {
                    Arc::new(Row {
                        shape: change.shape,
                        version: change.seen.map_or(1, |seen| seen + 1),
                        cells,
                    })
                }),
            });
        }
        let prepared_history = pending_history
            .filter(|pending| held.history_tracking && !pending.changes.is_empty())
            .map(|pending| {
                let transaction_number = held.next_transaction;
                let mut next_change = held.next_change;
                let mut change_records = Vec::with_capacity(pending.changes.len());
                for item in pending.changes {
                    let change_identifier = next_change;
                    next_change += 1;
                    change_records.push(HistoryChangeRecord {
                        change_identifier,
                        entity_name: item.entity_name,
                        object_key: item.key,
                        primary_key: item.primary_key,
                        change_type: item.change_type,
                        updated_properties: item.updated_properties,
                        tombstone: item.tombstone,
                    });
                }
                let record = HistoryTransactionRecord {
                    transaction_number,
                    timestamp: pending.timestamp,
                    bundle_identifier: pending.bundle_identifier,
                    process_identifier: pending.process_identifier,
                    context_name: pending.context_name,
                    author: pending.author,
                    store_identifier: held.uuid.clone(),
                    changes: change_records,
                };
                (record, transaction_number + 1, next_change)
            });
        (
            writes,
            keys,
            held.model.clone(),
            held.path.clone(),
            held.highest.clone(),
            places,
            prepared_history,
        )
    };
    if let Writer::Database(database) = &*writer {
        let at = |key: Key| places.get(&key).copied();
        let done = database_writing::in_one_go(database, || {
            database_writing::write_all(database, &model, &writes, &highest, &at)?;
            if let Some((record, next_transaction, next_change)) = &prepared_history {
                history_storage::persist_transaction_in_open_database(
                    database,
                    record,
                    *next_transaction,
                    *next_change,
                )?;
            }
            Ok(())
        });
        if let Err(trouble) = done {
            return Err(Refusal::Failed(database_failure(&trouble, &path)));
        }
    }
    let mut state = state();
    let mut before = Vec::new();
    let Some(held) = state.stores.get_mut(&store) else {
        return Ok(None);
    };
    for (write, key) in writes.into_iter().zip(keys) {
        let old = match write.new {
            Some(row) => held.rows.insert(write.place, (key, row)),
            None => held.rows.remove(&write.place),
        };
        before.push((write.place, old));
    }
    if let Writer::Whole = &*writer {
        let bytes = whole_file::write(held);
        drop(state);
        let done = put_in_place(&path, &bytes);
        state = self::state();
        if let Err(problem) = done {
            if let Some(held) = state.stores.get_mut(&store) {
                for (place, old) in before {
                    match old {
                        Some(old) => held.rows.insert(place, old),
                        None => held.rows.remove(&place),
                    };
                }
            }
            drop(state);
            let sentence = format!("The store could not be saved: {problem}");
            return Err(Refusal::Failed(failure(errors::CANNOT_SAVE, &sentence, &[])));
        }
    }
    let committed_transaction = prepared_history
        .as_ref()
        .map(|(record, _, _)| record.transaction_number);
    if let Some(held) = state.stores.get_mut(&store) {
        if let Some((record, next_transaction, next_change)) = prepared_history {
            held.history.push(record);
            held.next_transaction = next_transaction;
            held.next_change = next_change;
        }
        held.generation_number += 1;
    }
    sharing::note_saved(&mut state, store);
    Ok(committed_transaction)
}

/// Writes a file beside the old one and puts it in its place at once, so that there is always a whole one.
pub(super) fn put_in_place(path: &str, bytes: &[u8]) -> std::io::Result<()> {
    super::super::files::save_atomically(std::path::Path::new(path), bytes)
}

/// Changes what a store says about itself, in its file too.
pub(super) fn note_metadata(store: Id, entries: Vec<(String, Value)>) {
    let known = {
        let mut state = state();
        state.stores.get_mut(&store).map(|held| {
            for (name, value) in entries {
                if name != "NSStoreUUID" && name != "NSStoreType" {
                    set_entry(&mut held.metadata, &name, value);
                }
            }
            (
                held.writer.clone(),
                held.uuid.clone(),
                held.metadata.clone(),
                held.read_only,
            )
        })
    };
    let Some((writer, uuid, metadata, false)) = known else {
        return;
    };
    let _quiet = Quiet::begin();
    let writer = writer.lock().unwrap_or_else(PoisonError::into_inner);
    if let Writer::Database(database) = &*writer {
        if let Err(trouble) = database_writing::write_metadata(database, &uuid, &metadata) {
            crate::log!("Core Data: the metadata couldn't be saved: {}", trouble.text);
        }
    }
}
