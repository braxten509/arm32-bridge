//! What a workspace of managed objects (`NSManagedObjectContext`) does with its objects.
//!
//! Used by `super::context_methods` and most parts. Uses `super::{errors, merging, names, objects, queues,
//! relations, saving, shapes, sharing, state, telling}`, `shared::{counted, properties}` and
//! `apple_objects::runtime`.
//!
//! A context gets its objects from a coordinator's stores, or from a parent context. It holds every object it
//! has given out, new or read, until it is reset.
//!
//! Main parts, in order: where values come from (`row_for`), the model, taking in and deleting
//! objects, and refreshing.

use std::collections::BTreeSet;
use std::sync::Arc;

use super::cells::to_plain;
use super::objects::{self, fill, object_for};
use super::shapes::{Model, Rule, Sort};
use super::state::{state, Cell, Key, Row};
use super::{relations, telling};
use crate::apple::shared::counted;
use crate::apple::shared::properties::property_get;
use crate::apple_objects::runtime::{self, Class, Id};

// ----- Where values come from -----

/// The values an object of a context starts from: those in the store (or pinned generation),
/// or those its parent has now.
pub(super) fn row_for(context: Id, key: Key) -> Option<Arc<Row>> {
    super::generations::resolve_if_pending(context);
    let state = state();
    let generation = state.contexts.get(&context).map(|known| known.generation);
    let mut current = state.contexts.get(&context)?.parent;
    while current != 0 {
        let known = state.contexts.get(&current)?;
        if let Some(held) = known.registered.get(&key).and_then(|object| state.objects.get(object)) {
            if held.deleted {
                return None;
            }
            if held.full {
                let row = Row {
                    shape: held.shape,
                    version: held.saved.as_ref().map_or(0, |row| row.version),
                    cells: held.values.clone(),
                };
                let model = held.model.clone();
                drop(state);
                return Some(Arc::new(as_saved(row, &model)));
            }
        }
        current = known.parent;
    }
    if let Some(super::state::ContextGeneration::Pinned(generation_id)) = generation {
        return state.generation_row(generation_id, key);
    }
    state.stored_row(key)
}

/// A row with its values as they are saved, instead of the objects a game set.
fn as_saved(mut row: Row, model: &Model) -> Row {
    for (cell, field) in row.cells.iter_mut().zip(&model.shapes[row.shape].fields) {
        if let Sort::Attribute { kind, transformer, .. } = &field.sort {
            // One that isn't saved has no other form.
            if field.saved() {
                *cell = to_plain(cell, *kind, transformer);
            }
        }
    }
    row
}

/// The coordinator behind a context, its parents' if it has none itself.
pub(super) fn coordinator_of(context: Id) -> Id {
    let state = state();
    let mut current = context;
    while let Some(known) = state.contexts.get(&current) {
        if known.coordinator != 0 || known.parent == 0 {
            return known.coordinator;
        }
        current = known.parent;
    }
    0
}

pub(super) fn model_of(context: Id) -> Id {
    let coordinator = coordinator_of(context);
    state().coordinators.get(&coordinator).map_or(0, |known| known.model)
}

/// The entity whose objects are of `class`, in the context's model or in any that is in use.
pub(super) fn entity_of_class(class: Class, context: Id) -> Id {
    let name = runtime::lock().class_name(class);
    let own_model = model_of(context);
    let state = state();
    let in_use = |entity: Id| {
        let models = state.coordinators.values().map(|known| known.model);
        let model = property_get(entity, "managedObjectModel").unwrap_or(0) as Id;
        if own_model != 0 {
            model == own_model
        } else {
            models.into_iter().any(|used| used == model)
        }
    };
    // Swift tells a class's name with its program's; a model may have it with or without.
    let short = |name: &str| name.rsplit('.').next().unwrap_or(name).to_string();
    let mut found: Vec<(bool, bool, usize, Id)> = state
        .models
        .iter()
        .filter_map(|(&entity, (model, place))| {
            let shape = &model.shapes[*place];
            let same = shape.class_name == name || short(&shape.class_name) == short(&name);
            // The topmost one of several.
            same.then(|| (!in_use(entity), shape.class_name != name, *place, entity))
        })
        .collect();
    found.sort_unstable();
    found.first().map_or(0, |&(.., entity)| entity)
}

// ----- Taking in and deleting -----

/// Puts a new object into a context, with all it is linked to that is in none.
pub(super) fn take_in(context: Id, object: Id) {
    let linked = {
        let mut state = state();
        let Some(held) = state.objects.get_mut(&object).filter(|held| held.context != context) else {
            return;
        };
        let (before, key) = (held.context, held.key);
        held.context = context;
        held.inserted = true;
        let linked: Vec<Key> = held
            .values
            .iter()
            .flat_map(|cell| match cell {
                Cell::One(key) => vec![*key],
                Cell::Many(list) => list.to_vec(),
                _ => Vec::new(),
            })
            .collect();
        let old = state.context(before);
        old.registered.remove(&key);
        let loose: Vec<Id> = linked
            .iter()
            .filter_map(|key| old.registered.get(key).copied())
            .collect();
        let known = state.context(context);
        known.registered.insert(key, object);
        known.touched.add(object);
        known.news.inserted.add(object);
        loose
    };
    counted::keep(object);
    for other in linked {
        take_in(context, other);
    }
    runtime::send(object, "awakeFromInsert", &[]);
    telling::tell_later(context);
}

/// Deletes an object. What it is linked to hears of that at the end of the current work, as on Apple's side.
pub(super) fn delete(object: Id) {
    let context = {
        let mut state = state();
        let Some(held) = state
            .objects
            .get_mut(&object)
            .filter(|held| !held.deleted && held.context != 0)
        else {
            return;
        };
        held.deleted = true;
        let context = held.context;
        let known = state.context(context);
        known.touched.add(object);
        known.deleting.push(object);
        context
    };
    runtime::send(object, "prepareForDeletion", &[]);
    if runtime::send(context, "propagatesDeletesAtEndOfEvent", &[]) & 0xFF == 0 {
        spread_deleting(context);
    }
    telling::tell_later(context);
}

/// Follows the rules of the deleted objects' relationships: lets go of others, or deletes them too.
pub(super) fn spread_deleting(context: Id) {
    loop {
        let deleted = std::mem::take(&mut state().context(context).deleting);
        if deleted.is_empty() {
            return;
        }
        for object in deleted {
            // It may be back, or gone for good.
            if state()
                .objects
                .get(&object)
                .is_some_and(|held| held.deleted && held.context == context)
            {
                spread_from(context, object);
            }
        }
    }
}

fn spread_from(context: Id, object: Id) {
    let there = {
        let known = state().objects.get(&object).is_some_and(|held| held.full);
        let key = objects::key_of_either(object);
        known || row_for(context, key).is_some()
    };
    let there = there && fill(object);
    let mut also: Vec<Id> = Vec::new();
    if there {
        let rules: Vec<(usize, bool, Key)> = match state().objects.get(&object) {
            Some(held) => {
                let fields = held.shape().fields.iter().enumerate();
                fields
                    .filter_map(|(place, field)| Some((place, field.link()?)))
                    .filter(|(_, link)| link.rule == Rule::Cascade)
                    .map(|(place, link)| match held.values[place] {
                        Cell::One(key) => (place, link.many, key),
                        _ => (place, link.many, 0),
                    })
                    .collect()
            }
            None => Vec::new(),
        };
        for (place, many, key) in rules {
            if many {
                also.extend(objects::linked(object, place));
            } else if key != 0 {
                also.push(object_for(context, key));
            }
        }
    }
    let was_new = {
        let mut state = state();
        let Some(held) = state.objects.get_mut(&object) else {
            return;
        };
        let was_new = held.inserted;
        let known = state.context(context);
        if was_new {
            // Nobody will ever hear of it.
            known.touched.remove(object);
        }
        let was_told = !known.news.inserted.remove(object);
        known.news.updated.remove(object);
        if was_told {
            known.news.deleted.add(object);
        }
        was_new
    };
    if there {
        relations::unlink_all(object, !was_new);
    }
    for other in also {
        delete(other);
    }
    if was_new {
        let mut state = state();
        let key = state.objects.get_mut(&object).map(|held| {
            held.context = 0;
            held.key
        });
        if let Some(key) = key {
            state.context(context).registered.remove(&key);
        }
        drop(state);
        counted::autorelease(object);
    }
}

// ----- Refreshing -----

/// Reads an object anew. With `merge` its own changes stay; without, it is empty until next asked.
pub(super) fn refresh(object: Id, merge: bool) {
    let Some((context, key, full)) = state()
        .objects
        .get(&object)
        .filter(|held| !held.inserted)
        .map(|held| (held.context, held.key, held.full))
    else {
        return;
    };
    if merge && full {
        if let Some(row) = row_for(context, key) {
            let old = {
                let mut state = state();
                state.objects.get_mut(&object).map(|held| {
                    let mut values = row.cells.clone();
                    for &place in &held.changed {
                        values[place] = held.values[place].clone();
                    }
                    for (place, cell) in values.iter_mut().enumerate() {
                        *cell = held.shape().filled(place, cell);
                    }
                    held.saved = Some(row);
                    std::mem::replace(&mut held.values, values)
                })
            };
            drop(old);
        }
    } else if !merge {
        if full {
            runtime::send(object, "willTurnIntoFault", &[]);
        }
        let old = {
            let mut state = state();
            let old = state.objects.get_mut(&object).map(|held| {
                held.full = false;
                held.relationship_faults.clear();
                held.changed = BTreeSet::new();
                held.deleted = false;
                held.saved = None;
                let empty = vec![Cell::Nothing; held.values.len()];
                std::mem::replace(&mut held.values, empty)
            });
            let known = state.context(context);
            known.touched.remove(object);
            known.news.updated.remove(object);
            old
        };
        drop(old);
        if full {
            runtime::send(object, "didTurnIntoFault", &[]);
        }
    }
    let mut state = state();
    // An object that keeps its changes is still a changed one.
    let is_changed = merge && state.objects.get(&object).is_some_and(|held| held.touched());
    let news = &mut state.context(context).news;
    news.refreshed.add(object);
    if is_changed {
        news.updated.add(object);
    }
    drop(state);
    telling::tell_later(context);
}

/// Takes the values out of objects that are no longer saved anywhere.
pub(super) fn empty(gone: &[Id]) {
    let mut old = Vec::new();
    let mut state = state();
    for object in gone {
        if let Some(held) = state.objects.get_mut(object) {
            (held.full, held.inserted, held.deleted) = (false, false, false);
            held.relationship_faults.clear();
            held.changed.clear();
            held.saved = None;
            let nothing = vec![Cell::Nothing; held.values.len()];
            old.push(std::mem::replace(&mut held.values, nothing));
        }
    }
    drop(state);
}

/// Takes the values out of a context's unchanged objects once its work is done; they are read again if somebody
/// still asks for them.
pub(super) fn shed(context: Id) {
    let mut old = Vec::new();
    let mut state = state();
    let objects: Vec<Id> = state.context(context).registered.values().copied().collect();
    for object in objects {
        if let Some(held) = state
            .objects
            .get_mut(&object)
            .filter(|held| held.full && !held.touched())
        {
            held.full = false;
            held.relationship_faults.clear();
            held.saved = None;
            old.push(std::mem::take(&mut held.values));
            held.values = vec![Cell::Nothing; held.shape().fields.len()];
        }
    }
    drop(state);
}

/// Lets go of objects a context held.
pub(super) fn let_go(context: Id, gone: &[Id]) {
    let mut keys = Vec::new();
    let mut state = state();
    for &object in gone {
        let Some(held) = state.objects.get_mut(&object) else {
            continue;
        };
        held.context = 0;
        let key = held.key;
        keys.push(key);
        let known = state.context(context);
        known.registered.remove(&key);
        known.touched.remove(object);
    }
    drop(state);
    super::custom_store_saving::notify_unregistered(&keys);
    for &object in gone {
        counted::autorelease(object);
    }
}
