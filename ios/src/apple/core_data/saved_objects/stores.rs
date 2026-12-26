//! Stores: opening one, bringing an older one up to date, and saving changes to it.
//!
//! Used by `super::{coordinators, saving}`. Uses `super::{database, errors, models, shapes, sqlite_file, state,
//! tables, whole_file}` and `core_data::plist`.
//!
//! A store's rows are kept in memory. A save first writes the file and then changes the memory, with the store's
//! writer locked all the while, so nobody ever sees half of it.
//!
//! Main parts, in order: `Wish` (how to open), `open`, updating (`renew`), `give_numbers`, `Change`, `commit`,
//! and `note_metadata`.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::Write as _;
use std::sync::{Arc, Mutex, PoisonError};

use super::database::{self, Fit, Loaded};
use super::database_writing::{self, Write};
use super::errors::{self, database_failure, failure};
use super::shapes::Model;
use super::sqlite_file::{Database, Trouble};
use super::state::{state, Behind, Cell, Identity, Key, Quiet, Row, State, Store, StoreKind, Writer};
use super::tables::{self, Names};
use super::{sharing, whole_file};
use crate::apple::core_data::plist::{self, Value};
use crate::apple_objects::runtime::Id;

/// Files such as this one hold nothing: a store there lives in memory.
const NOWHERE: &str = "/dev/null";
const HASHES: &str = "NSStoreModelVersionHashes";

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
    /// A name for a store that has none yet.
    pub(super) uuid: String,
}

/// Opens a store or makes it; its rows are known from then on under the name `store`.
pub(super) fn open(store: Id, mut wish: Wish) -> Result<(), Id> {
    if wish.path == NOWHERE {
        wish.kind = StoreKind::Memory;
    }
    let (loaded, writer) = match wish.kind {
        StoreKind::Memory => (Loaded::default(), Writer::Nowhere),
        StoreKind::Whole => (read_whole(&wish)?, Writer::Whole),
        StoreKind::Database => {
            let (loaded, database) = open_database(&wish)?;
            (loaded, Writer::Database(database))
        }
    };
    let uuid = if loaded.uuid.is_empty() {
        wish.uuid.clone()
    } else {
        loaded.uuid.clone()
    };
    let mut metadata = loaded.metadata;
    set_entry(&mut metadata, HASHES, Value::Dict(wish.hashes.clone()));
    set_entry(&mut metadata, "NSStoreType", Value::String(wish.type_name.clone()));
    set_entry(&mut metadata, "NSStoreUUID", Value::String(uuid.clone()));
    let mut state = state();
    let before = state.identities.len() as Key;
    let mut rows = BTreeMap::new();
    for (place, mut row) in loaded.rows {
        for cell in &mut row.cells {
            match cell {
                Cell::One(key) => *key += before,
                Cell::Many(list) => *cell = Cell::Many(Arc::new(list.iter().map(|key| key + before).collect())),
                _ => {}
            }
        }
        let key = state.new_key(Identity {
            object: 0,
            entity: wish.model.shapes[row.shape].entity,
            store,
            root: place.0,
            number: place.1,
        });
        rows.insert(place, (key, Arc::new(row)));
    }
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
        writer: Arc::new(Mutex::new(writer)),
    };
    state.stores.insert(store, made);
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

fn open_database(wish: &Wish) -> Result<(Loaded, Database), Id> {
    let told = |trouble: Trouble| database_failure(&trouble, &wish.path);
    let database = Database::open(&wish.path, wish.read_only).map_err(told)?;
    if !wish.read_only {
        for (name, value) in &wish.settings {
            let plain = |text: &str| !text.is_empty() && text.chars().all(|part| part.is_alphanumeric() || part == '_');
            if plain(name) && plain(value) {
                database.run(&format!("PRAGMA {name} = {value}"), &[]).map_err(told)?;
            }
        }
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
        let made = Loaded {
            uuid: wish.uuid.clone(),
            metadata: vec![(HASHES.into(), Value::Dict(wish.hashes.clone()))],
            ..Loaded::default()
        };
        database_writing::in_one_go(&database, || fill(&database, &wish.model, &made)).map_err(told)?;
        return Ok((made, database));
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
            renew(&database, wish, &loaded).map_err(told)?;
        }
    }
    Ok((loaded, database))
}

/// Makes the file anew for the model with what was in it; it stays as it was if a part fails.
fn renew(database: &Database, wish: &Wish, loaded: &Loaded) -> Result<(), Trouble> {
    let tables = database.rows("SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%'")?;
    database_writing::in_one_go(database, || {
        for table in &tables {
            if let Some(Cell::Text(name)) = table.first() {
                // Only the tables of a Core Data store.
                if name.starts_with('Z') || name.starts_with("ACHANGE") || name.starts_with("ATRANSACTION") {
                    database.run(&format!("DROP TABLE \"{name}\""), &[])?;
                }
            }
        }
        fill(database, &wish.model, loaded)
    })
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
            let store = &state.stores[*store];
            !store.read_only && store.only.as_ref().is_none_or(|only| only.contains(&shape))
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

/// Saves changes, all or none.
pub(super) fn commit(store: Id, changes: Vec<Change>) -> Result<(), Refusal> {
    let _quiet = Quiet::begin();
    let turn = sharing::turn_of(store);
    let _turn = turn.lock().unwrap_or_else(PoisonError::into_inner);
    sharing::catch_up(store);
    let Some(writer) = state().stores.get(&store).map(|store| store.writer.clone()) else {
        let failed = failure(errors::CANNOT_SAVE, "The store is no longer open.", &[]);
        return Err(Refusal::Failed(failed));
    };
    let writer = writer.lock().unwrap_or_else(PoisonError::into_inner);
    let (writes, keys, model, path, highest, places) = {
        let state = state();
        let Some(held) = state.stores.get(&store) else {
            return Ok(());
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
        (
            writes,
            keys,
            held.model.clone(),
            held.path.clone(),
            held.highest.clone(),
            places,
        )
    };
    if let Writer::Database(database) = &*writer {
        let at = |key: Key| places.get(&key).copied();
        if let Err(trouble) = database_writing::write(database, &model, &writes, &highest, &at) {
            return Err(Refusal::Failed(database_failure(&trouble, &path)));
        }
    }
    let mut state = state();
    let mut before = Vec::new();
    let Some(held) = state.stores.get_mut(&store) else {
        return Ok(());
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
    sharing::note_saved(&mut state, store);
    Ok(())
}

/// Writes a file beside the old one and puts it in its place at once, so that there is always a whole one.
fn put_in_place(path: &str, bytes: &[u8]) -> std::io::Result<()> {
    let aside = format!("{path}.new");
    let write = || {
        let mut file = std::fs::File::create(&aside)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        std::fs::rename(&aside, path)
    };
    write().inspect_err(|_| {
        // What is left of it is of no use; if it can't be removed either, the next save writes over it.
        let _ = std::fs::remove_file(&aside);
    })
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
