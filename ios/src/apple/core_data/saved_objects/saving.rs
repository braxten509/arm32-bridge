//! Saving a context: checking, writing to its stores or its parent, and settling conflicts.
//!
//! Used by `super::{contexts, objects}`. Uses `super::{contexts, errors, merging, names, objects, queues, settling,
//! shapes, state, stores, unique, validation}`, `core_data::{collections, foundation}`, `shared::counted` and `apple_objects::runtime`.
//!
//! Main parts, in order: `save`, checking, `obtain_ids`, saving to a parent, saving to stores, and cleaning up.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::Arc;

use super::contexts::{self, coordinator_of, let_go};
use super::errors::{self, failure};
use super::merging;
use super::settling::{self, Settled};
use super::state::{state, Cell, Key, Row};
use super::stores::{self, Change, Refusal};
use super::telling::{sets, tell};
use super::{custom_store_saving, generations, history_storage, names, objects, queues, unique, validation};
use crate::apple::core_data::{collections, foundation};
use crate::apple::shared::counted;
use crate::apple::shared::object::{did_change, will_change};
use crate::apple_objects::runtime::{self, Id};

const WILL_SAVE: &str = "NSManagingContextWillSaveChangesNotification";
const DID_SAVE: &str = "NSManagingContextDidSaveChangesNotification";
/// `willSave` may change objects, which then get a `willSave` too; this often at most.
const MOST_ROUNDS: usize = 1000;
/// How often a save starts over because somebody else saved the same objects.
const MOST_TRIES: usize = 8;

/// The objects of a save by what happened to them.
struct Work {
    inserted: Vec<Id>,
    updated: Vec<Id>,
    deleted: Vec<Id>,
}

fn work_of(context: Id) -> Work {
    let state = state();
    Work {
        inserted: state.touched(context, |held| held.inserted && !held.deleted),
        updated: state.touched(context, |held| !held.inserted && !held.deleted),
        deleted: state.touched(context, |held| held.deleted),
    }
}

impl Work {
    fn all(&self) -> Vec<Id> {
        [&self.inserted[..], &self.updated, &self.deleted].concat()
    }

    /// Brings the lists in line with how conflicts were settled. Gives back the objects that are no more.
    fn follow(&mut self, context: Id, settled: &Settled) -> Vec<Id> {
        let registered = |keys: &[Key]| -> Vec<Id> {
            let state = state();
            let known = state.contexts.get(&context).map(|known| &known.registered);
            let objects = keys.iter().filter_map(|key| known?.get(key).copied());
            objects.collect()
        };
        let [back, gone, deleted] = [&settled.back, &settled.gone, &settled.deleted].map(|keys| registered(keys));
        let out: HashSet<Id> = [&back[..], &gone, &deleted].concat().into_iter().collect();
        for list in [&mut self.inserted, &mut self.updated, &mut self.deleted] {
            list.retain(|object| !out.contains(object));
        }
        self.deleted.extend(deleted);
        let known: HashSet<Id> = self.all().into_iter().collect();
        let mut others: Vec<Key> = settled.overruled.keys().copied().collect();
        others.sort_unstable();
        let others = registered(&others).into_iter();
        self.updated
            .extend(others.filter(|object| !known.contains(object) && !out.contains(object)));
        for object in back {
            contexts::refresh(object, false);
        }
        gone
    }
}

/// Saves everything a context has changed.
pub(super) fn save(context: Id) -> Result<(), Id> {
    if work_of(context).all().is_empty() {
        // Listeners hear of a save with nothing in it too.
        foundation::post(WILL_SAVE, context, 0);
        foundation::post(DID_SAVE, context, sets(context, &[]));
        return Ok(());
    }
    let parent = state().context(context).parent;
    if parent == 0 && coordinator_of(context) == 0 {
        errors::complain(
            "NSInternalInconsistencyException",
            "This NSPersistentStoreCoordinator has no persistent stores.  It cannot perform a save operation.".into(),
        );
        return Err(failure(errors::CANNOT_SAVE, "The context has no store.", &[]));
    }
    // Listeners hear of the changes first, also when the save fails.
    tell(context);
    foundation::post(WILL_SAVE, context, 0);
    let mut told: HashSet<Id> = HashSet::new();
    for _ in 0..MOST_ROUNDS {
        let new: Vec<Id> = work_of(context)
            .all()
            .into_iter()
            .filter(|object| !told.contains(object))
            .collect();
        if new.is_empty() {
            break;
        }
        for object in new {
            runtime::send(object, "willSave", &[]);
            told.insert(object);
        }
        contexts::spread_deleting(context);
    }
    let mut work = work_of(context);
    check(&work)?;
    let mut settled = Settled::default();
    if parent == 0 {
        save_to_stores(context, &work, &mut settled)?;
        generations::advance_after_save(context);
    } else {
        save_to_parent(parent, &work);
    }
    let gone = work.follow(context, &settled);
    clean(context, &work, &settled.overruled);
    for object in work.all() {
        runtime::send(object, "didSave", &[]);
    }
    tell(context);
    let info = sets(
        context,
        &[
            ("inserted", &work.inserted),
            ("updated", &work.updated),
            ("deleted", &work.deleted),
        ],
    );
    foundation::post(DID_SAVE, context, info);
    merging::pass_on(context, parent, info);
    contexts::empty(&work.deleted);
    let_go(context, &work.deleted);
    contexts::empty(&gone);
    let_go(context, &gone);
    Ok(())
}

fn check(work: &Work) -> Result<(), Id> {
    let mut problems = Vec::new();
    for (list, message) in [
        (&work.deleted, "validateForDelete:"),
        (&work.inserted, "validateForInsert:"),
        (&work.updated, "validateForUpdate:"),
    ] {
        for &object in list {
            let mut problem: Id = 0;
            let place = std::ptr::addr_of_mut!(problem) as usize;
            if runtime::send(object, message, &[place]) & 0xFF == 0 {
                problems.push(if problem == 0 {
                    failure(errors::INVALID_VALUE, "The object is not valid.", &[])
                } else {
                    problem
                });
            }
        }
    }
    if problems.is_empty() {
        Ok(())
    } else {
        Err(validation::together(problems))
    }
}

/// Gives new objects their lasting names, before they are saved.
pub(super) fn obtain_ids(context: Id, keys: &[Key]) -> Result<(), Id> {
    let coordinator = coordinator_of(context);
    let (stores, new): (Vec<Id>, Vec<(Key, usize, Id)>) = {
        let table = state();
        let stores = table
            .coordinators
            .get(&coordinator)
            .map_or_else(Vec::new, |known| known.stores.clone());
        let registered = table.contexts.get(&context).map(|known| &known.registered);
        let new = keys
            .iter()
            .filter(|&&key| key != 0 && table.identity(key).store == 0)
            .filter_map(|&key| {
                let shape = table.models.get(&table.identity(key).entity)?.1;
                let object = registered.and_then(|map| map.get(&key).copied()).unwrap_or(0);
                Some((key, shape, object))
            })
            .collect();
        (stores, new)
    };
    let mut built_in: Vec<(Key, usize)> = Vec::new();
    let mut by_custom: BTreeMap<Id, Vec<Id>> = BTreeMap::new();
    {
        let table = state();
        for &(key, shape, object) in &new {
            let built_in_store = stores.iter().find(|store| {
                table.stores.get(store).is_some_and(|known| {
                    !known.read_only && known.only.as_ref().is_none_or(|only| only.contains(&shape))
                })
            });
            if built_in_store.is_some() {
                built_in.push((key, shape));
            } else if let Some(custom_store) = stores.iter().copied().find(|store| {
                table.custom_stores.get(store).is_some_and(|known| {
                    !known.read_only && known.only.as_ref().is_none_or(|only| only.contains(&shape))
                })
            }) {
                if object != 0 {
                    by_custom.entry(custom_store).or_default().push(object);
                }
            } else {
                drop(table);
                return Err(failure(
                    errors::CANNOT_SAVE,
                    "This NSPersistentStoreCoordinator has no persistent stores that can take the objects.",
                    &[],
                ));
            }
        }
    }
    if !built_in.is_empty() {
        let mut table = state();
        if !stores::give_numbers(&mut table, &stores, &built_in) {
            drop(table);
            return Err(failure(
                errors::CANNOT_SAVE,
                "This NSPersistentStoreCoordinator has no persistent stores that can take the objects.",
                &[],
            ));
        }
    }
    for (custom_store, objects_list) in by_custom {
        custom_store_saving::obtain_custom_ids(custom_store, &objects_list)?;
    }
    Ok(())
}

/// Gives the changes to the parent context, on the queue it works on.
fn save_to_parent(parent: Id, work: &Work) {
    let changed: Vec<Id> = work.inserted.iter().chain(&work.updated).copied().collect();
    let deleted = work.deleted.clone();
    let hand_over = move || {
        changed.iter().for_each(|&object| give_to_parent(parent, object));
        for &object in &deleted {
            let above = objects::object_for(parent, objects::key_of_either(object));
            if above != 0 {
                contexts::delete(above);
            }
        }
        tell(parent);
    };
    let manner = state().context(parent).manner;
    match manner {
        // One that is bound to no queue is used from wherever its child is.
        0 => hand_over(),
        _ => queues::now(parent, Box::new(hand_over)),
    }
}

fn give_to_parent(parent: Id, object: Id) {
    let Some((key, new, changed, values)) = state()
        .objects
        .get(&object)
        .map(|held| (held.key, held.inserted, held.changed.clone(), held.values.clone()))
    else {
        return;
    };
    let above = objects::object_for(parent, key);
    if above == 0 {
        return;
    }
    let is_there = state().objects.get(&above).is_some_and(|held| held.inserted);
    if new && !is_there {
        let mut state = state();
        let Some(held) = state.objects.get_mut(&above) else {
            return;
        };
        held.values = values;
        held.full = true;
        held.inserted = true;
        let known = state.context(parent);
        known.touched.add(above);
        known.news.inserted.add(above);
    } else if objects::fill(above) {
        for place in changed {
            let name = objects::ask(above, |held| held.shape().fields[place].name.clone()).unwrap_or_default();
            will_change(above, &name);
            let old = {
                let mut state = state();
                let held = state.objects.get_mut(&above);
                held.map(|held| std::mem::replace(&mut held.values[place], values[place].clone()))
            };
            drop(old);
            objects::mark(above, place);
            did_change(above, &name);
        }
    }
}

/// One object of a save on its way to a store.
pub(super) struct Going {
    pub(super) object: Id,
    pub(super) key: Key,
    pub(super) shape: usize,
    /// None: it is deleted.
    pub(super) cells: Option<Vec<Cell>>,
    /// The row it had when the context last read it.
    pub(super) seen: Option<Arc<Row>>,
    pub(super) changed: Vec<usize>,
}

fn save_to_stores(context: Id, work: &Work, settled: &mut Settled) -> Result<(), Id> {
    let keys: Vec<Key> = work
        .inserted
        .iter()
        .map(|&object| objects::key_of_either(object))
        .collect();
    let unnamed = unnamed(&keys);
    obtain_ids(context, &keys)?;
    let mut going: Vec<Going> = Vec::new();
    for object in work.all() {
        let Some((key, shape, model, deleted, saved)) = state().objects.get(&object).map(|held| {
            (
                held.key,
                held.shape,
                held.model.clone(),
                held.deleted,
                held.saved.clone(),
            )
        }) else {
            continue;
        };
        let cells = (!deleted).then(|| {
            let fields = model.shapes[shape].fields.iter().enumerate();
            fields
                .map(|(place, field)| {
                    if field.saved() {
                        validation::plain_value(object, place)
                    } else {
                        Cell::Nothing
                    }
                })
                .collect()
        });
        let changed = objects::really_changed(object);
        going.push(Going {
            object,
            key,
            shape,
            cells,
            seen: saved.or_else(|| state().stored_row(key).filter(|_| deleted)),
            changed,
        });
    }
    let policy = merging::policy_of(context);
    let model = work
        .all()
        .first()
        .and_then(|&object| objects::ask(object, |held| held.model.clone()));
    if let Some(model) = model {
        unique::settle(context, &model, &mut going, policy, settled)?;
    }
    let coordinator = coordinator_of(context);
    let has_custom = state()
        .coordinators
        .get(&coordinator)
        .is_some_and(|known| known.custom_store_count > 0);
    let mut by_store: BTreeMap<Id, Vec<Going>> = BTreeMap::new();
    let mut custom_inserted: BTreeMap<Id, Vec<Id>> = BTreeMap::new();
    let mut custom_updated: BTreeMap<Id, Vec<Id>> = BTreeMap::new();
    let mut custom_deleted: BTreeMap<Id, Vec<Id>> = BTreeMap::new();
    let mut custom_store_ids: BTreeSet<Id> = BTreeSet::new();
    if has_custom {
        let inserted_set: HashSet<Id> = work.inserted.iter().copied().collect();
        let deleted_set: HashSet<Id> = work.deleted.iter().copied().collect();
        for one in going {
            let (store, is_custom) = {
                let table = state();
                let store = table.identity(one.key).store;
                (store, table.custom_stores.contains_key(&store))
            };
            if is_custom {
                custom_store_ids.insert(store);
                if deleted_set.contains(&one.object) {
                    custom_deleted.entry(store).or_default().push(one.object);
                } else if inserted_set.contains(&one.object) {
                    custom_inserted.entry(store).or_default().push(one.object);
                } else {
                    custom_updated.entry(store).or_default().push(one.object);
                }
            } else {
                by_store.entry(store).or_default().push(one);
            }
        }
    } else {
        for one in going {
            let store = state().identity(one.key).store;
            by_store.entry(store).or_default().push(one);
        }
    }
    // Pre-check all target stores (read-only / open) before committing any store.
    {
        let table = state();
        for &store in by_store.keys() {
            if table.stores.get(&store).is_none_or(|held| held.read_only) {
                drop(table);
                take_back_ids(&unnamed, &HashSet::new());
                return Err(failure(errors::CANNOT_SAVE, "The store can only be read.", &[]));
            }
        }
        for &store in &custom_store_ids {
            if table.custom_stores.get(&store).is_none_or(|held| held.read_only) {
                drop(table);
                take_back_ids(&unnamed, &HashSet::new());
                return Err(failure(errors::CANNOT_SAVE, "The store can only be read.", &[]));
            }
        }
    }
    // Pre-check optimistic-lock conflicts across built-in stores before committing any store.
    for (&store, store_going) in &mut by_store {
        super::sharing::catch_up(store);
        let conflicts: Vec<Key> = {
            let table = state();
            let Some(held) = table.stores.get(&store) else {
                continue;
            };
            store_going
                .iter()
                .filter(|one| {
                    let identity = table.identity(one.key);
                    let current = held
                        .rows
                        .get(&(identity.root, identity.number))
                        .map(|(_, row)| row.version);
                    current != one.seen.as_ref().map(|row| row.version)
                })
                .map(|one| one.key)
                .collect()
        };
        if !conflicts.is_empty() && !settling::settle(store_going, &conflicts, policy, settled) {
            take_back_ids(&unnamed, &HashSet::new());
            return Err(conflict(store_going, &conflicts));
        }
    }

    let mut committed_keys: HashSet<Key> = HashSet::new();
    let mut history_metadata: Option<(f64, String, String, String, String)> = None;
    for (store, mut store_going) in by_store {
        let (track, notify) = {
            let table = state();
            table.stores.get(&store).map_or((false, false), |held| {
                (held.history_tracking, held.remote_notifications)
            })
        };
        let mut tries = 0;
        loop {
            let changes = store_going
                .iter()
                .map(|one| Change {
                    key: one.key,
                    shape: one.shape,
                    cells: one.cells.clone(),
                    seen: one.seen.as_ref().map(|row| row.version),
                })
                .collect();
            let pending_history = if track && !store_going.is_empty() {
                let (timestamp, bundle_identifier, process_identifier, context_name, author) = history_metadata
                    .get_or_insert_with(|| history_storage::capture_metadata(context))
                    .clone();
                let recorded = history_storage::collect_changes_for_store(store, &store_going);
                Some(history_storage::PendingHistory {
                    timestamp,
                    bundle_identifier,
                    process_identifier,
                    context_name,
                    author,
                    changes: recorded,
                })
            } else {
                None
            };
            match stores::commit_with_history(store, changes, pending_history) {
                Ok(token_number) => {
                    for one in &store_going {
                        committed_keys.insert(one.key);
                    }
                    if notify {
                        history_storage::post_remote_change_notification(context, store, token_number);
                    }
                    break;
                }
                Err(Refusal::Failed(problem)) => {
                    take_back_ids(&unnamed, &committed_keys);
                    return Err(problem);
                }
                Err(Refusal::Conflicts(keys)) => {
                    tries += 1;
                    if tries > MOST_TRIES || !settling::settle(&mut store_going, &keys, policy, settled) {
                        take_back_ids(&unnamed, &committed_keys);
                        return Err(conflict(&store_going, &keys));
                    }
                }
            }
        }
    }
    for store in custom_store_ids {
        let inserted_list = custom_inserted.remove(&store).unwrap_or_default();
        let updated_list = custom_updated.remove(&store).unwrap_or_default();
        let deleted_list = custom_deleted.remove(&store).unwrap_or_default();
        if let Err(problem) =
            custom_store_saving::save_to_custom_store(context, store, &inserted_list, &updated_list, &deleted_list)
        {
            take_back_ids(&unnamed, &committed_keys);
            return Err(problem);
        }
        for object in inserted_list.into_iter().chain(updated_list).chain(deleted_list) {
            committed_keys.insert(objects::key_of_either(object));
        }
    }
    Ok(())
}

/// The new ones among these and the names they go by.
fn unnamed(keys: &[Key]) -> Vec<(Key, Id)> {
    let state = state();
    let new = keys.iter().filter(|&&key| key != 0 && state.identity(key).store == 0);
    new.map(|&key| (key, state.identity(key).object)).collect()
}

/// After a save that failed, objects that did not commit go by their first names again.
fn take_back_ids(unnamed: &[(Key, Id)], committed_keys: &HashSet<Key>) {
    let mut state = state();
    for &(key, name) in unnamed {
        if committed_keys.contains(&key) {
            continue;
        }
        let in_custom = {
            let store = state.identity(key).store;
            state
                .custom_stores
                .get(&store)
                .is_some_and(|custom| custom.cache_nodes.contains_key(&key))
        };
        if state.stored_row(key).is_none() && !in_custom {
            let store = state.identity(key).store;
            if let Some(custom) = state.custom_stores.get_mut(&store) {
                custom.reference_keys.retain(|entry| entry.3 != key);
            }
            let identity = state.identity_mut(key);
            (identity.store, identity.number, identity.object, identity.reference) = (0, 0, name, None);
        }
    }
}

fn conflict(going: &[Going], keys: &[Key]) -> Id {
    let keys: HashSet<Key> = keys.iter().copied().collect();
    let list: Vec<Id> = going
        .iter()
        .filter(|one| keys.contains(&one.key))
        .map(|one| merging::conflict_object(one.object, one.seen.as_ref().map_or(0, |row| row.version)))
        .collect();
    let list = counted::autorelease(collections::array_from(&list));
    failure(
        errors::MERGE_CONFLICT,
        "Could not merge changes.",
        &[("conflictList", list)],
    )
}

// ----- After a save -----

/// The objects are as saved now.
fn clean(context: Id, work: &Work, overruled: &HashMap<Key, BTreeSet<usize>>) {
    let mut old = Vec::new();
    for &object in work.inserted.iter().chain(&work.updated) {
        let key = objects::key_of_either(object);
        let row = contexts::row_for(context, key);
        let overruled = overruled.get(&key);
        let mut state = state();
        let Some(held) = state.objects.get_mut(&object) else {
            continue;
        };
        held.inserted = false;
        if let Some(row) = &row {
            // What a merge put in place shows in the object too; the rest keeps the objects the game knows.
            for place in 0..held.values.len() {
                if !held.model.shapes[held.shape].fields[place].saved() {
                    continue;
                }
                let is_another = |saved: &Arc<Row>| saved.cells[place] != row.cells[place];
                let differs = !held.changed.contains(&place) && held.saved.as_ref().is_some_and(is_another);
                if held.full && (differs || overruled.is_some_and(|places| places.contains(&place))) {
                    let value = held.shape().filled(place, &row.cells[place]);
                    old.push(std::mem::replace(&mut held.values[place], value));
                }
            }
        }
        held.changed.clear();
        if held.full {
            held.saved = row.or_else(|| {
                Some(Arc::new(Row {
                    shape: held.shape,
                    version: held.saved.as_ref().map_or(1, |previous| previous.version + 1),
                    cells: held.values.clone(),
                }))
            });
        }
    }
    let mut state = state();
    let known = state.context(context);
    for object in work.all() {
        known.touched.remove(object);
    }
    drop(state);
    drop(old);
    // Objects are known by their lasting names from here on.
    for &object in &work.inserted {
        names::name_of(objects::key_of_either(object));
    }
}
