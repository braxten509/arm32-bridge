//! The methods of `NSManagedObjectContext`: a workspace of managed objects.
//!
//! Used by `super::register`. Uses `super::contexts`, which does most of the work,
//! `super::{errors, merging, names, objects, queues, relations, saving, state, telling}`,
//! `shared::{counted, described, object, properties}` and `apple_objects::runtime`.
//!
//! Main parts, in order: `register`, making a context, its coordinator and parent, its objects, refreshing
//! and undoing, saving, and running a game's blocks.

use super::contexts::{coordinator_of, delete, let_go, refresh, row_for, take_in};
use super::errors::{self, complain, failure, give};
use super::objects::{fill, key_of_either, object_for};
use super::sharing::own_key;
use super::state::{state, Key, News};
use super::{generations, merging, names, queues, relations, saving, telling};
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
            (
                "setQueryGenerationFromToken:error:",
                super::generations::set_for_context as usize,
            ),
        ],
    );
}

extern "C" fn nothing(_: Id, _: Sel) {}

extern "C" fn always(_: Id, _: Sel) -> bool {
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
    let (is_own_ancestor, has_coordinator) = {
        let state = state();
        let above = |&context: &Id| {
            state
                .contexts
                .get(&context)
                .map(|known| known.parent)
                .filter(|&above| above != 0)
        };
        let mut ancestors = std::iter::successors(Some(parent), above);
        let coordinator = state.contexts.get(&this).map_or(0, |known| known.coordinator);
        (ancestors.any(|context| context == this), coordinator != 0)
    };
    if is_own_ancestor {
        return complain(
            "NSInvalidArgumentException",
            "Parent NSManagedObjectContext can't be itself.".into(),
        );
    }
    if has_coordinator {
        return complain(
            "NSInternalInconsistencyException",
            "Context already has a coordinator;  cannot replace.".into(),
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
    telling::tell(this);
}

extern "C" fn detect(_: Id, _: Sel, _object: Id) {}

extern "C" fn process(this: Id, _: Sel) {
    telling::tell(this);
}

extern "C" fn reset(this: Id, _: Sel) {
    let (keys, all): (Vec<Key>, Vec<Id>) = {
        let mut state = state();
        let registered = &state.context(this).registered;
        registered.iter().map(|(&key, &object)| (key, object)).unzip()
    };
    let gone: Vec<Id> = keys.into_iter().map(names::name_of).collect();
    let_go(this, &all);
    let mut state = state();
    let known = state.context(this);
    known.touched.clear();
    known.deleting.clear();
    known.news = News::default();
    drop(state);
    generations::follow_newest(this);
    telling::tell_emptied(this, &gone);
}

/// Undoes everything since the last save.
///
/// What the app wasn't told yet it hears first; then new objects are deleted ones, deleted ones are back,
/// and changed ones are changed again.
extern "C" fn rollback(this: Id, _: Sel) {
    telling::tell(this);
    let touched: Vec<(Id, bool, bool)> = {
        let state = state();
        let all = state.touched(this, |_| true);
        all.into_iter()
            .map(|object| {
                let held = &state.objects[&object];
                (object, held.inserted, held.deleted)
            })
            .collect()
    };
    let mut news = News::default();
    let mut new: Vec<Id> = Vec::new();
    for &(object, is_new, is_deleted) in &touched {
        if is_new {
            new.push(object);
            news.deleted.add(object);
        } else if is_deleted {
            news.inserted.add(object);
        } else {
            news.updated.add(object);
        }
    }
    // Apple's rollback deletes the new ones, and tells them so.
    for &object in &new {
        if let Some(held) = state().objects.get_mut(&object) {
            held.deleted = true;
        }
        runtime::send(object, "prepareForDeletion", &[]);
    }
    state().context(this).deleting.clear();
    let_go(this, &new);
    for (object, is_new, _) in touched {
        if !is_new {
            refresh(object, false);
        }
    }
    // Before the new ones really go.
    telling::tell_going_back(this, &news);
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
    let custom = state().custom_stores.contains_key(&store);
    if custom {
        let _ = super::custom_store_saving::obtain_custom_ids(store, &[object]);
        return;
    }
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
        let work = move || {
            let mark = counted::pool_mark();
            queues::run_block(block);
            counted::pool_drain(mark);
        };
        queues::now(this, Box::new(work));
    }
}
