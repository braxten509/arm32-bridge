//! `NSManagedObjectContext`: a workspace of managed objects.
//!
//! Used by `super::register` and most parts. Uses `super::{errors, merging, names, objects, queues,
//! relations, saving, shapes, state, telling}`,
//! `shared::{counted, described, object, properties}` and `apple_objects::runtime`.
//!
//! A context gets its objects from a coordinator's stores, or from a parent context. It holds every object it
//! has given out, new or read, until it is reset.
//!
//! Main parts, in order: `register`, where values come from (`row_for`), the model, taking in and deleting
//! objects, refreshing, and the methods.

use std::collections::BTreeSet;
use std::sync::Arc;

use super::errors::{self, complain, failure, give};
use super::objects::{self, fill, key_of_either, object_for};
use super::shapes::Rule;
use super::sharing::own_key;
use super::state::{state, Cell, Key, News, Row};
use super::{merging, names, queues, relations, saving, telling};
use crate::apple::shared::counted;
use crate::apple::shared::described::Kind::{Copied, Flag, Real, Strong};
use crate::apple::shared::described::{describe, Described, BARE};
use crate::apple::shared::object::{class_methods, methods};
use crate::apple::shared::properties::{property_get, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::apple_system::mach;

const CLASS: &str = "NSManagedObjectContext";
/// `NSManagedObjectContextConcurrencyType`.
const OWN_QUEUE: usize = 1;
const MAIN_QUEUE: usize = 2;

const TABLE: &[Described] = &[Described {
    name: CLASS,
    properties: &[
        ("undoManager", Strong),
        ("name", Copied),
        ("transactionAuthor", Copied),
        ("stalenessInterval", Real(-1.0)),
        ("propagatesDeletesAtEndOfEvent", Flag(true)),
        ("retainsRegisteredObjects", Flag(false)),
        ("shouldDeleteInaccessibleFaults", Flag(true)),
        ("automaticallyMergesChangesFromParent", Flag(false)),
        ("queryGenerationToken", Strong),
    ],
    ..BARE
}];

pub(super) fn register() {
    describe(TABLE);
    let class = runtime::class_named(CLASS);
    class_methods(
        class,
        &[
            ("new", new_context as usize),
            (
                "mergeChangesFromRemoteContextSave:intoContexts:",
                merging::merge_into as usize,
            ),
        ],
    );
    methods(
        class,
        &[
            ("init", init as usize),
            ("initWithConcurrencyType:", init_with_type as usize),
            ("concurrencyType", concurrency_type as usize),
            ("persistentStoreCoordinator", coordinator as usize),
            ("setPersistentStoreCoordinator:", set_coordinator as usize),
            ("parentContext", parent as usize),
            ("setParentContext:", set_parent as usize),
            ("userInfo", user_info as usize),
            ("mergePolicy", merge_policy as usize),
            ("setMergePolicy:", set_merge_policy as usize),
            ("insertObject:", insert as usize),
            ("deleteObject:", delete_object as usize),
            ("insertedObjects", inserted_objects as usize),
            ("updatedObjects", updated_objects as usize),
            ("deletedObjects", deleted_objects as usize),
            ("registeredObjects", registered_objects as usize),
            ("hasChanges", has_changes as usize),
            ("objectWithID:", object_with_id as usize),
            ("objectRegisteredForID:", registered_object as usize),
            ("existingObjectWithID:error:", existing_object as usize),
            ("refreshObject:mergeChanges:", refresh_object as usize),
            ("refreshAllObjects", refresh_all as usize),
            ("detectConflictsForObject:", detect as usize),
            ("processPendingChanges", process as usize),
            ("reset", reset as usize),
            ("rollback", rollback as usize),
            ("undo", undo as usize),
            ("redo", redo as usize),
            ("save:", save as usize),
            ("obtainPermanentIDsForObjects:error:", obtain_ids as usize),
            ("assignObject:toPersistentStore:", assign as usize),
            (
                "mergeChangesFromContextDidSaveNotification:",
                merging::merge_note as usize,
            ),
            ("performBlock:", perform as usize),
            ("performBlockAndWait:", perform_and_wait as usize),
            ("lock", nothing as usize),
            ("unlock", nothing as usize),
            ("tryLock", always as usize),
            ("setQueryGenerationFromToken:error:", take_token as usize),
        ],
    );
}

// ----- Where values come from -----

/// The values an object of a context starts from: those in the store, or those its parent has now.
pub(super) fn row_for(context: Id, key: Key) -> Option<Arc<Row>> {
    let state = state();
    let mut current = state.contexts.get(&context)?.parent;
    while current != 0 {
        let known = state.contexts.get(&current)?;
        if let Some(held) = known.registered.get(&key).and_then(|object| state.objects.get(object)) {
            if held.deleted {
                return None;
            }
            if held.full {
                return Some(Arc::new(Row {
                    shape: held.shape,
                    version: held.saved.as_ref().map_or(0, |row| row.version),
                    cells: held.values.clone(),
                }));
            }
        }
        current = known.parent;
    }
    state.stored_row(key)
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

/// Deletes an object and, by the rules of its relationships, others with it.
pub(super) fn delete(object: Id) {
    let Some((context, deleted)) = state().objects.get(&object).map(|held| (held.context, held.deleted)) else {
        return;
    };
    if deleted || context == 0 {
        return;
    }
    runtime::send(object, "prepareForDeletion", &[]);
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
        held.deleted = true;
        let was_new = held.inserted;
        let known = state.context(context);
        if was_new {
            // Nobody will ever hear of it.
            known.touched.remove(object);
        } else {
            known.touched.add(object);
        }
        let was_told = !known.news.inserted.remove(object);
        known.news.updated.remove(object);
        if was_told {
            known.news.deleted.add(object);
        }
        was_new
    };
    if there {
        relations::unlink_all(object);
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
    telling::tell_later(context);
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
                    for (cell, field) in values.iter_mut().zip(&held.model.shapes[held.shape].fields) {
                        if *cell == Cell::Nothing && field.link().is_some_and(|link| link.many) {
                            *cell = Cell::Many(Arc::default());
                        }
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
    state.context(context).news.refreshed.add(object);
    drop(state);
    telling::tell_later(context);
}

/// Lets go of objects a context held.
pub(super) fn let_go(context: Id, gone: &[Id]) {
    let mut state = state();
    for &object in gone {
        let Some(held) = state.objects.get_mut(&object) else {
            continue;
        };
        held.context = 0;
        let key = held.key;
        let known = state.context(context);
        known.registered.remove(&key);
        known.touched.remove(object);
    }
    drop(state);
    for &object in gone {
        counted::autorelease(object);
    }
}

// ----- Methods -----

extern "C" fn nothing(_: Id, _: Sel) {}

extern "C" fn always(_: Id, _: Sel) -> bool {
    true
}

extern "C" fn take_token(_: Id, _: Sel, _token: Id, _error: *mut Id) -> bool {
    true
}

extern "C" fn new_context(class: Class, _: Sel) -> Id {
    runtime::send(runtime::send(class, "alloc", &[]), "init", &[])
}

extern "C" fn init(this: Id, _: Sel) -> Id {
    runtime::send(this, "initWithConcurrencyType:", &[0])
}

extern "C" fn init_with_type(this: Id, _: Sel, manner: usize) -> Id {
    let queue = if manner == OWN_QUEUE { queues::new_queue() } else { 0 };
    let mut state = state();
    let known = state.context(this);
    known.manner = manner.min(MAIN_QUEUE);
    known.queue = queue;
    this
}

extern "C" fn concurrency_type(this: Id, _: Sel) -> usize {
    state().context(this).manner
}

extern "C" fn coordinator(this: Id, _: Sel) -> Id {
    coordinator_of(this)
}

extern "C" fn set_coordinator(this: Id, _: Sel, coordinator: Id) {
    // Held for as long as the context is.
    property_set_object(this, "contextCoordinator", coordinator);
    state().context(this).coordinator = coordinator;
}

extern "C" fn parent(this: Id, _: Sel) -> Id {
    state().context(this).parent
}

extern "C" fn set_parent(this: Id, _: Sel, parent: Id) {
    if parent == this {
        return complain(
            "NSInvalidArgumentException",
            "Parent NSManagedObjectContext can't be itself.".into(),
        );
    }
    property_set_object(this, "contextParent", parent);
    state().context(this).parent = parent;
}

extern "C" fn user_info(this: Id, _: Sel) -> Id {
    if let Some(known) = property_get(this, "contextInfo").filter(|&known| known != 0) {
        return known as Id;
    }
    let made = runtime::send(runtime::class_named("NSMutableDictionary"), "dictionary", &[]);
    property_set_object(this, "contextInfo", made);
    made
}

extern "C" fn merge_policy(this: Id, _: Sel) -> Id {
    match property_get(this, "contextPolicy") {
        Some(policy) if policy != 0 => policy as Id,
        _ => merging::usual_policy(),
    }
}

extern "C" fn set_merge_policy(this: Id, _: Sel, policy: Id) {
    property_set_object(this, "contextPolicy", policy);
}

extern "C" fn insert(this: Id, _: Sel, object: Id) {
    if state().objects.contains_key(&object) {
        take_in(this, object);
    }
}

extern "C" fn delete_object(this: Id, _: Sel, object: Id) {
    let context = state().objects.get(&object).map(|held| held.context);
    match context {
        Some(context) if context != 0 && context != this => complain(
            "NSInvalidArgumentException",
            "An NSManagedObjectContext cannot delete objects in other contexts.".into(),
        ),
        Some(_) => delete(object),
        None if object == 0 => complain(
            "NSInvalidArgumentException",
            "-deleteObject: requires a non-nil argument".into(),
        ),
        None => {}
    }
}

extern "C" fn inserted_objects(this: Id, _: Sel) -> Id {
    let list = state().touched(this, |held| held.inserted && !held.deleted);
    telling::set_of(&list)
}

extern "C" fn updated_objects(this: Id, _: Sel) -> Id {
    let list = state().touched(this, |held| !held.inserted && !held.deleted);
    telling::set_of(&list)
}

extern "C" fn deleted_objects(this: Id, _: Sel) -> Id {
    let list = state().touched(this, |held| held.deleted);
    telling::set_of(&list)
}

extern "C" fn registered_objects(this: Id, _: Sel) -> Id {
    let list: Vec<Id> = state().context(this).registered.values().copied().collect();
    telling::set_of(&list)
}

extern "C" fn has_changes(this: Id, _: Sel) -> bool {
    !state().touched(this, |_| true).is_empty()
}

extern "C" fn object_with_id(this: Id, _: Sel, id: Id) -> Id {
    match own_key(this, names::key_of(id)) {
        0 => 0,
        key => object_for(this, key),
    }
}

extern "C" fn registered_object(this: Id, _: Sel, id: Id) -> Id {
    let key = own_key(this, names::key_of(id));
    state().context(this).registered.get(&key).copied().unwrap_or(0)
}

extern "C" fn existing_object(this: Id, _: Sel, id: Id, error: *mut Id) -> Id {
    let key = own_key(this, names::key_of(id));
    if key != 0 {
        let known = {
            let state = state();
            let object = state.contexts.get(&this).and_then(|known| known.registered.get(&key));
            object
                .filter(|object| state.objects.get(object).is_some_and(|held| held.full && !held.deleted))
                .copied()
        };
        if let Some(known) = known {
            return known;
        }
        if row_for(this, key).is_some() {
            let object = object_for(this, key);
            if fill(object) {
                return object;
            }
        }
    }
    give(
        error,
        failure(
            errors::NO_SUCH_OBJECT,
            "Attempt to access an object not found in store.",
            &[(
                "NSAffectedObjectsErrorKey",
                telling::set_of(&[id][..usize::from(id != 0)]),
            )],
        ),
    );
    0
}

extern "C" fn refresh_object(_: Id, _: Sel, object: Id, merge: u8) {
    refresh(object, merge != 0);
}

extern "C" fn refresh_all(this: Id, _: Sel) {
    let all: Vec<Id> = state().context(this).registered.values().copied().collect();
    for object in all {
        let changed = state().objects.get(&object).is_some_and(|held| held.touched());
        refresh(object, changed);
    }
}

extern "C" fn detect(_: Id, _: Sel, _object: Id) {}

extern "C" fn process(this: Id, _: Sel) {
    telling::tell(this);
}

extern "C" fn reset(this: Id, _: Sel) {
    let all: Vec<Id> = state().context(this).registered.values().copied().collect();
    let_go(this, &all);
    let mut state = state();
    let known = state.context(this);
    known.touched.clear();
    known.news = News::default();
}

/// Undoes everything since the last save.
extern "C" fn rollback(this: Id, _: Sel) {
    let touched: Vec<(Id, bool)> = {
        let state = state();
        let all = state.touched(this, |_| true);
        all.into_iter()
            .map(|object| (object, state.objects[&object].inserted))
            .collect()
    };
    let new: Vec<Id> = touched
        .iter()
        .filter(|(_, new)| *new)
        .map(|(object, _)| *object)
        .collect();
    {
        let mut state = state();
        let news = &mut state.context(this).news;
        new.iter().for_each(|&object| news.deleted.add(object));
        news.inserted.clear();
    }
    let_go(this, &new);
    for (object, new) in touched {
        if !new {
            refresh(object, false);
        }
    }
}

fn ask_undo_manager(this: Id, message: &str) {
    let manager = runtime::send(this, "undoManager", &[]);
    if manager != 0 {
        runtime::send(manager, message, &[]);
    }
}

extern "C" fn undo(this: Id, _: Sel) {
    ask_undo_manager(this, "undo");
}

extern "C" fn redo(this: Id, _: Sel) {
    ask_undo_manager(this, "redo");
}

extern "C" fn save(this: Id, _: Sel, error: *mut Id) -> bool {
    match saving::save(this) {
        Ok(()) => true,
        Err(problem) => {
            give(error, problem);
            false
        }
    }
}

extern "C" fn obtain_ids(this: Id, _: Sel, objects: Id, error: *mut Id) -> bool {
    let keys: Vec<Key> = relations::members(objects).into_iter().map(key_of_either).collect();
    match saving::obtain_ids(this, &keys) {
        Ok(()) => true,
        Err(problem) => {
            give(error, problem);
            false
        }
    }
}

extern "C" fn assign(_: Id, _: Sel, object: Id, store: Id) {
    let mut state = state();
    if let Some((key, shape)) = state.objects.get(&object).map(|held| (held.key, held.shape)) {
        super::stores::give_numbers(&mut state, &[store], &[(key, shape)]);
    }
}

extern "C" fn perform(this: Id, _: Sel, block: usize) {
    if block == 0 {
        return;
    }
    let copy = mach::block_copy(block as *mut mach::BlockHeader) as usize;
    queues::later(
        this,
        Box::new(move || {
            let mark = counted::pool_mark();
            queues::run_block(copy);
            telling::tell(this);
            counted::pool_drain(mark);
            mach::block_release(copy as *mut mach::BlockHeader);
        }),
    );
}

extern "C" fn perform_and_wait(this: Id, _: Sel, block: usize) {
    if block != 0 {
        queues::now(this, Box::new(move || queues::run_block(block)));
    }
}
