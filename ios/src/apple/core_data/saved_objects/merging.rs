//! Several contexts on the same store: policies for conflicts, and bringing one context's save to another.
//!
//! Used by `super::{contexts, register, saving}`. Uses `super::{contexts, names, objects, queues, relations,
//! state}`, `core_data::{collections, string}`, `shared::described` and `apple_objects::runtime`.
//!
//! Main parts, in order: `Policy`, `register` with Apple's five policy objects, `policy_of`, conflicts as
//! objects, `merge_note` and `merge_into`, and `pass_on` for contexts that follow by themselves.

use std::sync::OnceLock;

use super::contexts::{self, refresh};
use super::objects::{key_of_either, object_for};
use super::relations::members;
use super::sharing::own_key;
use super::state::{state, Key};
use super::telling::{self, tell_later};
use super::{generations, names, queues};
use crate::apple::core_data::{collections, string};
use crate::apple::shared::counted;
use crate::apple::shared::described::Kind::{Strong, Whole};
use crate::apple::shared::described::{describe, Described, BARE};
use crate::apple::shared::object::{class_methods, methods};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::loader::symbols::{leak, Registry};

/// `NSMergePolicyType`: who wins when two saved the same object.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Policy {
    Error,
    /// What the store has stays where both changed something.
    StoreWins,
    ObjectWins,
    Overwrite,
    /// This side's changes are dropped.
    Rollback,
}

const POLICIES: [(Policy, &str, &str); 5] = [
    (Policy::Error, "NSErrorMergePolicy", "errorMergePolicy"),
    (
        Policy::StoreWins,
        "NSMergeByPropertyStoreTrumpMergePolicy",
        "mergeByPropertyStoreTrumpMergePolicy",
    ),
    (
        Policy::ObjectWins,
        "NSMergeByPropertyObjectTrumpMergePolicy",
        "mergeByPropertyObjectTrumpMergePolicy",
    ),
    (Policy::Overwrite, "NSOverwriteMergePolicy", "overwriteMergePolicy"),
    (Policy::Rollback, "NSRollbackMergePolicy", "rollbackMergePolicy"),
];

const TABLE: &[Described] = &[
    Described {
        name: "NSMergePolicy",
        properties: &[("mergeType", Whole(0))],
        ..BARE
    },
    Described {
        name: "NSMergeConflict",
        properties: &[
            ("sourceObject", Strong),
            ("objectSnapshot", Strong),
            ("cachedSnapshot", Strong),
            ("persistedSnapshot", Strong),
            ("newVersionNumber", Whole(0)),
            ("oldVersionNumber", Whole(0)),
        ],
        ..BARE
    },
];

static OBJECTS: OnceLock<[Id; 5]> = OnceLock::new();

pub(super) fn register(registry: &mut Registry) {
    describe(TABLE);
    let class = runtime::class_named("NSMergePolicy");
    methods(
        class,
        &[
            ("initWithMergeType:", init_with_type as usize),
            ("resolveConflicts:error:", resolve as usize),
            ("resolveOptimisticLockingVersionConflicts:error:", resolve as usize),
            ("resolveConstraintConflicts:error:", resolve as usize),
        ],
    );
    let made = POLICIES.map(|(policy, constant, message)| {
        let object = runtime::send(runtime::alloc_instance(class), "initWithMergeType:", &[policy as usize]);
        counted::keep(object);
        registry.data(constant, leak(object));
        class_methods(class, &[(message, known_policy as usize)]);
        object
    });
    OBJECTS.get_or_init(|| made);
}

extern "C" fn init_with_type(this: Id, _: Sel, number: usize) -> Id {
    runtime::send(this, "setMergeType:", &[number]);
    this
}

extern "C" fn known_policy(_: Class, selector: Sel) -> Id {
    let name = runtime::lock().sel_name(selector);
    let place = POLICIES.iter().position(|(_, _, message)| *message == name);
    OBJECTS.get().map_or(0, |objects| objects[place.unwrap_or(0)])
}

/// Conflicts are settled where they are found; a policy only says how.
extern "C" fn resolve(this: Id, _: Sel, _conflicts: Id, _error: *mut Id) -> bool {
    runtime::send(this, "mergeType", &[]) != Policy::Error as usize
}

pub(super) fn usual_policy() -> Id {
    OBJECTS.get().map_or(0, |objects| objects[0])
}

pub(super) fn policy_of(context: Id) -> Policy {
    let number = runtime::send(runtime::send(context, "mergePolicy", &[]), "mergeType", &[]);
    let found = POLICIES.iter().find(|(policy, ..)| *policy as usize == number);
    found.map_or(Policy::Error, |(policy, ..)| *policy)
}

/// An `NSMergeConflict` about an object.
pub(super) fn conflict_object(object: Id, version: i64) -> Id {
    let made = runtime::send(runtime::class_named("NSMergeConflict"), "alloc", &[]);
    let made = counted::autorelease(runtime::send(made, "init", &[]));
    runtime::send(made, "setSourceObject:", &[object]);
    runtime::send(made, "setOldVersionNumber:", &[version as usize]);
    made
}

// ----- What another context saved -----

/// The keys in one set of a save's details; objects, their names and addresses are all understood.
fn keys_in(context: Id, info: Id, name: &str) -> Vec<Key> {
    let mut keys = Vec::new();
    let coordinator = contexts::coordinator_of(context);
    // Newer systems name the objects only ("inserted_objectIDs").
    for name in [name.to_string(), format!("{name}_objectIDs")] {
        let key = counted::autorelease(string::make(&name));
        let list = collections::dictionary_get(info, key);
        for item in members(list) {
            let key = match key_of_either(item) {
                0 if runtime::responds(item, "absoluteString") => {
                    names::key_at(coordinator, &string::get(runtime::send(item, "absoluteString", &[]))).unwrap_or(0)
                }
                key => key,
            };
            if key != 0 {
                keys.push(own_key(context, key));
            }
        }
    }
    keys
}

fn merge(context: Id, inserted: &[Key], updated: &[Key], deleted: &[Key]) {
    generations::follow_newest(context);
    let registered = |key: Key| {
        let state = state();
        let known = state.contexts.get(&context)?;
        known.registered.get(&key).copied()
    };
    for &key in updated {
        if let Some(object) = registered(key) {
            refresh(object, true);
            let mut state = state();
            let news = &mut state.context(context).news;
            news.refreshed.remove(object);
            news.updated.add(object);
        }
    }
    for &key in inserted {
        let known = registered(key).is_some();
        let object = object_for(context, key);
        if object != 0 && !known {
            state().context(context).news.inserted.add(object);
        }
    }
    let mut gone = Vec::new();
    for &key in deleted {
        if let Some(object) = registered(key) {
            let mut state = state();
            if let Some(held) = state.objects.get_mut(&object) {
                held.deleted = true;
            }
            state.context(context).news.deleted.add(object);
            gone.push(object);
        }
    }
    contexts::let_go(context, &gone);
    // Reading the changed objects may have pinned the context again.
    generations::follow_newest(context);
    tell_later(context);
}

fn merge_info(context: Id, info: Id) {
    if info == 0 {
        return;
    }
    let keys = |name: &str| keys_in(context, info, name);
    let mut updated = keys("updated");
    updated.extend(keys("refreshed"));
    merge(context, &keys("inserted"), &updated, &keys("deleted"));
}

/// `mergeChangesFromContextDidSaveNotification:`
pub(super) extern "C" fn merge_note(this: Id, _: Sel, note: Id) {
    if runtime::send(note, "object", &[]) != this {
        merge_info(this, runtime::send(note, "userInfo", &[]));
        telling::tell(this);
    }
}

/// `mergeChangesFromRemoteContextSave:intoContexts:`
pub(super) extern "C" fn merge_into(_: Class, _: Sel, info: Id, contexts: Id) {
    for context in members(contexts) {
        merge_info(context, info);
        telling::tell(context);
    }
}

/// Brings a save to the contexts that asked to follow by themselves.
pub(super) fn pass_on(saved: Id, parent: Id, info: Id) {
    let coordinator = contexts::coordinator_of(saved);
    let others: Vec<Id> = {
        let state = state();
        let beside = |known: &super::state::Context| {
            // Its own children follow it, and those that get their objects from the same place.
            known.parent == saved
                || if parent == 0 {
                    known.parent == 0 && known.coordinator == coordinator
                } else {
                    known.parent == parent
                }
        };
        let all = state.contexts.iter();
        all.filter(|(&context, known)| context != 0 && context != saved && beside(known))
            .map(|(&context, _)| context)
            .collect()
    };
    for context in others {
        if runtime::send(context, "automaticallyMergesChangesFromParent", &[]) & 0xFF == 0 {
            continue;
        }
        let lists = ["inserted", "updated", "deleted"].map(|name| keys_in(context, info, name));
        queues::later(
            context,
            Box::new(move || {
                let mark = counted::pool_mark();
                merge(context, &lists[0], &lists[1], &lists[2]);
                telling::tell(context);
                counted::pool_drain(mark);
            }),
        );
    }
}
