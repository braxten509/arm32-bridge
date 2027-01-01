//! One file that is open more than once, as when a game saves in the background through a coordinator of its own.
//!
//! Used by `super::{contexts, fetching, merging, stores}`. Uses `super::{contexts, database, state, whole_file}`.
//!
//! Each opening keeps the rows in memory. A save through one of them makes the others read the file again before
//! they next search or save.
//!
//! Main parts, in order: `others_with`, `note_saved`, `number_taken`, `turn_of`, `catch_up` and `own_key`.

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};

use super::contexts::coordinator_of;
use super::database;
use super::state::{state, Behind, Cell, Identity, Key, Place, Quiet, Row, State, Writer};
use super::whole_file;
use crate::apple_objects::runtime::Id;

/// The other openings of a store's file.
fn others_with(state: &State, store: Id) -> Vec<Id> {
    let Some(own) = state.stores.get(&store).filter(|own| !own.path.is_empty()) else {
        return Vec::new();
    };
    let others = state.stores.iter();
    others
        .filter(|(&other, held)| other != store && held.path == own.path)
        .map(|(&other, _)| other)
        .collect()
}

/// Has the other openings of a store's file read it again before they are used.
pub(super) fn note_saved(state: &mut State, store: Id) {
    for other in others_with(state, store) {
        if let Some(held) = state.stores.get_mut(&other) {
            held.behind = Behind::Yes;
        }
    }
}

/// Keeps the other openings of a file from giving a number out that is taken.
pub(super) fn number_taken(state: &mut State, store: Id, root: usize, number: i64) {
    let others = others_with(state, store);
    if others.is_empty() {
        return;
    }
    let name = state.stores[&store].model.shapes[root].name.clone();
    for other in others {
        let Some(held) = state.stores.get_mut(&other) else {
            continue;
        };
        if let Some(root) = held.model.named(&name) {
            let most = held.highest.entry(root).or_insert(0);
            *most = number.max(*most);
        }
    }
}

/// Resolves parent symlinks and relative segments so aliases of one store share one lock key.
pub(super) fn canonical_store_path(path: &str) -> String {
    if path.is_empty() || path == "/dev/null" {
        return path.to_string();
    }
    let raw = Path::new(path);
    if let Ok(resolved) = std::fs::canonicalize(raw) {
        return resolved.to_string_lossy().into_owned();
    }
    if let Some(name) = raw.file_name() {
        let parent = raw
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        if let Ok(resolved_parent) = std::fs::canonicalize(parent) {
            return resolved_parent.join(name).to_string_lossy().into_owned();
        }
    }
    path.to_string()
}

/// Whose turn it is to save or back up a file path, across all openings of it.
pub(super) fn turn_for_path(path: &str) -> Arc<Mutex<()>> {
    static TURNS: Mutex<BTreeMap<String, Arc<Mutex<()>>>> = Mutex::new(BTreeMap::new());
    let key = canonical_store_path(path);
    let mut turns = TURNS.lock().unwrap_or_else(PoisonError::into_inner);
    turns.entry(key).or_default().clone()
}

/// Whose turn it is to save to a file, for all openings of it.
pub(super) fn turn_of(store: Id) -> Arc<Mutex<()>> {
    let path = state().stores.get(&store).map(|held| held.path.clone());
    let name = path
        .filter(|path| !path.is_empty())
        .unwrap_or_else(|| store.to_string());
    turn_for_path(&name)
}

/// Reads a store's file again if it was saved through another opening since.
pub(super) fn catch_up(store: Id) {
    let writer = {
        let state = state();
        let held = state.stores.get(&store).filter(|held| held.behind != Behind::No);
        held.map(|held| held.writer.clone())
    };
    let Some(writer) = writer else {
        return;
    };
    let _quiet = Quiet::begin();
    let writer = writer.lock().unwrap_or_else(PoisonError::into_inner);
    let (model, path) = {
        let mut state = state();
        // Somebody else may have done it while this one waited.
        let Some(held) = state.stores.get_mut(&store).filter(|held| held.behind != Behind::No) else {
            return;
        };
        held.behind = Behind::Reading;
        (held.model.clone(), held.path.clone())
    };
    let loaded = match &*writer {
        Writer::Database(file) => database::load(file, &model, &path).map_err(|trouble| trouble.text),
        Writer::Whole => std::fs::read(&path)
            .map_err(|problem| problem.to_string())
            .and_then(|bytes| whole_file::read(&bytes, &model).ok_or_else(|| "it is in another form".to_string())),
        Writer::Nowhere => Err("it has no file".to_string()),
    };
    let mut state = state();
    let Some(held) = state.stores.get_mut(&store) else {
        return;
    };
    let loaded = match loaded {
        Ok(loaded) => loaded,
        Err(problem) => {
            held.behind = Behind::Yes;
            crate::log!("Core Data: {path} couldn't be read again: {problem}");
            return;
        }
    };
    // It may have been saved once more since.
    if held.behind == Behind::Reading {
        held.behind = Behind::No;
    }
    let before = std::mem::take(&mut held.rows);
    for (root, number) in loaded.highest {
        let most = held.highest.entry(root).or_insert(0);
        *most = number.max(*most);
    }
    // Rows that were there keep their keys, so that the objects made of them stay the same.
    let keys: Vec<Key> = loaded
        .rows
        .iter()
        .map(|(place, row)| match before.get(place) {
            Some((key, _)) => *key,
            None => state.new_key(Identity {
                object: 0,
                entity: model.shapes[row.shape].entity,
                store,
                root: place.0,
                number: place.1,
                reference: None,
            }),
        })
        .collect();
    let key_at = |place: Key| keys[place as usize - 1];
    let mut rows: BTreeMap<Place, (Key, Arc<Row>)> = BTreeMap::new();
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
    if let Some(held) = state.stores.get_mut(&store) {
        held.rows = rows;
    }
}

/// Reads again what the stores behind a context are behind with.
pub(super) fn catch_up_for(context: Id) {
    let coordinator = coordinator_of(context);
    let behind: Vec<Id> = {
        let state = state();
        let stores = state.coordinators.get(&coordinator).map(|known| &known.stores);
        let is_behind = |store: &&Id| state.stores.get(*store).is_some_and(|held| held.behind != Behind::No);
        stores.into_iter().flatten().filter(is_behind).copied().collect()
    };
    behind.into_iter().for_each(catch_up);
}

/// The key a context's own coordinator has for an object that another one named.
pub(super) fn own_key(context: Id, key: Key) -> Key {
    if key == 0 {
        return 0;
    }
    let coordinator = coordinator_of(context);
    let found = {
        let state = state();
        let identity = state.identity(key);
        let stores = state.coordinators.get(&coordinator).map(|known| &known.stores);
        let own = stores.into_iter().flatten();
        let from = state.stores.get(&identity.store);
        from.filter(|_| own.clone().all(|&store| store != identity.store))
            .and_then(|from| {
                let name = from.model.shapes[identity.root].name.clone();
                let is_same = |store: &&Id| state.stores.get(*store).is_some_and(|held| held.uuid == from.uuid);
                Some((*own.clone().find(is_same)?, name, identity.number))
            })
    };
    let Some((store, name, number)) = found else {
        return key;
    };
    catch_up(store);
    let state = state();
    let Some(held) = state.stores.get(&store) else {
        return key;
    };
    let Some(root) = held.model.named(&name) else {
        return key;
    };
    if let Some((own, _)) = held.rows.get(&(root, number)) {
        return *own;
    }
    // Deleted meanwhile: the context may still have the object.
    let is_same = |own: &&Key| {
        let identity = state.identity(**own);
        (identity.store, identity.root, identity.number) == (store, root, number)
    };
    let known = state.contexts.get(&context);
    let own = known.and_then(|known| known.registered.keys().find(is_same));
    own.copied().unwrap_or(key)
}
