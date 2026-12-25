//! Saving a context: checking, writing to its stores or its parent, and settling conflicts.
//!
//! Used by `super::{contexts, objects}`. Uses `super::{contexts, errors, merging, names, objects, shapes, state,
//! stores, unique, validation}`, `core_data::{collections, foundation}`, `shared::counted` and `apple_objects::runtime`.
//!
//! Main parts, in order: `save`, checking, `obtain_ids`, saving to a parent, saving to stores with `settle` for
//! conflicts, and cleaning up.

use std::collections::{BTreeMap, HashSet};
use std::sync::Arc;

use super::contexts::{self, coordinator_of, let_go};
use super::errors::{self, failure};
use super::merging::{self, Policy};
use super::state::{state, Cell, Key, Row};
use super::stores::{self, Change, Refusal};
use super::telling::{self, sets, tell};
use super::{names, objects, unique, validation};
use crate::apple::core_data::{collections, foundation};
use crate::apple::shared::counted;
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
}

/// Saves everything a context has changed.
pub(super) fn save(context: Id) -> Result<(), Id> {
    if work_of(context).all().is_empty() {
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
    }
    let work = work_of(context);
    check(&work)?;
    if parent == 0 {
        save_to_stores(context, &work)?;
    } else {
        save_to_parent(parent, &work);
    }
    clean(context, &work);
    for object in work.all() {
        runtime::send(object, "didSave", &[]);
    }
    tell(context);
    let info = sets(&[
        ("inserted", &work.inserted),
        ("updated", &work.updated),
        ("deleted", &work.deleted),
    ]);
    foundation::post(DID_SAVE, context, info);
    merging::pass_on(context, parent, info);
    let_go(context, &work.deleted);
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
    let mut state = state();
    let stores = state
        .coordinators
        .get(&coordinator)
        .map_or_else(Vec::new, |known| known.stores.clone());
    let new: Vec<(Key, usize)> = keys
        .iter()
        .filter(|&&key| key != 0 && state.identity(key).store == 0)
        .filter_map(|&key| Some((key, state.models.get(&state.identity(key).entity)?.1)))
        .collect();
    if stores::give_numbers(&mut state, &stores, &new) {
        return Ok(());
    }
    drop(state);
    Err(failure(
        errors::CANNOT_SAVE,
        "This NSPersistentStoreCoordinator has no persistent stores that can take the objects.",
        &[],
    ))
}

fn save_to_parent(parent: Id, work: &Work) {
    for &object in work.inserted.iter().chain(&work.updated) {
        let Some((key, new, changed, values)) = state()
            .objects
            .get(&object)
            .map(|held| (held.key, held.inserted, held.changed.clone(), held.values.clone()))
        else {
            continue;
        };
        let above = objects::object_for(parent, key);
        if above == 0 {
            continue;
        }
        if new {
            let mut state = state();
            let Some(held) = state.objects.get_mut(&above) else {
                continue;
            };
            held.values = values;
            held.full = true;
            held.inserted = true;
            let known = state.context(parent);
            known.touched.add(above);
            known.news.inserted.add(above);
        } else if objects::fill(above) {
            for place in changed {
                let old = {
                    let mut state = state();
                    let held = state.objects.get_mut(&above);
                    held.map(|held| std::mem::replace(&mut held.values[place], values[place].clone()))
                };
                drop(old);
                objects::mark(above, place);
            }
        }
    }
    for &object in &work.deleted {
        let key = objects::key_of_either(object);
        let above = objects::object_for(parent, key);
        if above != 0 {
            contexts::delete(above);
        }
    }
    telling::tell_later(parent);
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

fn save_to_stores(context: Id, work: &Work) -> Result<(), Id> {
    let keys: Vec<Key> = work
        .inserted
        .iter()
        .map(|&object| objects::key_of_either(object))
        .collect();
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
    unique::settle(&mut going, policy)?;
    let mut by_store: BTreeMap<Id, Vec<Going>> = BTreeMap::new();
    for one in going {
        let store = state().identity(one.key).store;
        by_store.entry(store).or_default().push(one);
    }
    for (store, mut going) in by_store {
        if state().stores.get(&store).is_none_or(|store| store.read_only) {
            return Err(failure(errors::CANNOT_SAVE, "The store can only be read.", &[]));
        }
        let mut tries = 0;
        loop {
            let changes = going
                .iter()
                .map(|one| Change {
                    key: one.key,
                    shape: one.shape,
                    cells: one.cells.clone(),
                    seen: one.seen.as_ref().map(|row| row.version),
                })
                .collect();
            match stores::commit(store, changes) {
                Ok(()) => break,
                Err(Refusal::Failed(problem)) => return Err(problem),
                Err(Refusal::Conflicts(keys)) => {
                    tries += 1;
                    if tries > MOST_TRIES || !settle(&mut going, &keys, policy) {
                        return Err(conflict(&going, &keys));
                    }
                }
            }
        }
    }
    Ok(())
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

/// Brings objects somebody else saved meanwhile in line with the store; false if the policy forbids it.
fn settle(going: &mut Vec<Going>, keys: &[Key], policy: Policy) -> bool {
    if policy == Policy::Error {
        return false;
    }
    let keys: HashSet<Key> = keys.iter().copied().collect();
    let mut dropped: HashSet<Key> = HashSet::new();
    for one in going.iter_mut().filter(|one| keys.contains(&one.key)) {
        let there = state().stored_row(one.key);
        let Some(there) = there else {
            // Deleted by somebody else: it stays so, unless this side is to win.
            if one.cells.is_none() || policy != Policy::Overwrite {
                dropped.insert(one.key);
            }
            one.seen = None;
            continue;
        };
        if let Some(cells) = &mut one.cells {
            for (place, cell) in cells.iter_mut().enumerate() {
                let mine = one.changed.contains(&place);
                let theirs = one
                    .seen
                    .as_ref()
                    .is_none_or(|seen| seen.cells[place] != there.cells[place]);
                let take = match policy {
                    Policy::Overwrite | Policy::Error => false,
                    Policy::Rollback => true,
                    Policy::ObjectWins => !mine,
                    Policy::StoreWins => !mine || theirs,
                };
                if take {
                    *cell = there.cells[place].clone();
                    // What the object has now is overruled, and is read from the row after the save.
                    if let Some(held) = state().objects.get_mut(&one.object) {
                        held.changed.remove(&place);
                    }
                }
            }
        }
        one.seen = Some(there);
    }
    for key in &dropped {
        crate::log!("Core Data: object {key} was deleted by somebody else");
    }
    going.retain(|one| !dropped.contains(&one.key));
    true
}

// ----- After a save -----

/// The objects are as saved now.
fn clean(context: Id, work: &Work) {
    let mut old = Vec::new();
    for &object in work.inserted.iter().chain(&work.updated) {
        let key = objects::key_of_either(object);
        let row = contexts::row_for(context, key);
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
                let differs = !held.changed.contains(&place)
                    && held
                        .saved
                        .as_ref()
                        .is_some_and(|saved| saved.cells[place] != row.cells[place]);
                if differs {
                    old.push(std::mem::replace(&mut held.values[place], row.cells[place].clone()));
                }
            }
        }
        held.changed.clear();
        held.saved = row;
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
