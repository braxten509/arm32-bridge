//! Query generations (`NSQueryGenerationToken`) for steady point-in-time context views.
//!
//! Pins a context to a captured snapshot of its persistent store rows until unpinned or saved.
//!
//! Used by `super::{context_methods, register, saving}`. Uses `super::{contexts, errors, state}`,
//! `core_data::{collections, string}`, `shared::{counted, object, properties}` and
//! `apple_objects::runtime`.
//!
//! Main parts, in order: token storage and sentinel singleton, `register`, pinning and advancing
//! context generations, and `NSQueryGenerationToken` equality, copying, and coding methods.

use std::collections::{BTreeMap, HashMap};
use std::sync::{Mutex, OnceLock, PoisonError};

use super::contexts::coordinator_of;
use super::errors::{self, failure, give};
use super::sharing;
use super::state::{state, ContextGeneration, GenerationSnapshot};
use crate::apple::core_data::{collections, string};
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::property_set_object;
use crate::apple_objects::runtime::{self, Class, Id, Sel};

const CLASS: &str = "NSQueryGenerationToken";
const SIZE: usize = 8;

#[derive(Clone, Debug, PartialEq, Eq)]
enum TokenData {
    CurrentSentinel,
    Pinned {
        generation_id: u64,
        versions: BTreeMap<String, u64>,
    },
}

static SENTINEL: OnceLock<Id> = OnceLock::new();
static TOKEN_DATA: Mutex<Option<HashMap<Id, TokenData>>> = Mutex::new(None);

/// Registers `NSQueryGenerationToken` and initializes `+currentQueryGenerationToken`.
pub(super) fn register() {
    let class = define_class(CLASS, "NSObject", SIZE);
    class_methods(
        class,
        &[
            ("currentQueryGenerationToken", current_token as usize),
            ("supportsSecureCoding", yes_class as usize),
        ],
    );
    methods(
        class,
        &[
            ("copyWithZone:", copy_self as usize),
            ("isEqual:", is_equal as usize),
            ("hash", hash as usize),
            ("encodeWithCoder:", encode as usize),
            ("initWithCoder:", decode as usize),
            ("description", description as usize),
        ],
    );
    let sentinel = runtime::send(runtime::alloc_instance(class), "init", &[]);
    counted::keep(sentinel);
    TOKEN_DATA
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get_or_insert_with(HashMap::new)
        .insert(sentinel, TokenData::CurrentSentinel);
    let _ = SENTINEL.set(sentinel);

    runtime::on_object_finished(token_finished);
}

fn text(words: &str) -> Id {
    counted::autorelease(string::make(words))
}

fn token_finished(object: Id) {
    let removed = {
        let mut table = TOKEN_DATA.lock().unwrap_or_else(PoisonError::into_inner);
        table.as_mut().and_then(|map| map.remove(&object))
    };
    if let Some(TokenData::Pinned { generation_id, .. }) = removed {
        cleanup_unused_generation(generation_id);
    }
}

/// Drops a stored snapshot once no token and no context references it.
fn cleanup_unused_generation(generation_id: u64) {
    let still_used_by_token = {
        let table = TOKEN_DATA.lock().unwrap_or_else(PoisonError::into_inner);
        table.as_ref().is_some_and(|map| {
            map.values().any(|data| {
                matches!(
                    data,
                    TokenData::Pinned {
                        generation_id: other,
                        ..
                    } if *other == generation_id
                )
            })
        })
    };
    if still_used_by_token {
        return;
    }
    let mut core = state();
    let still_used_by_context = core
        .contexts
        .values()
        .any(|known| known.generation == ContextGeneration::Pinned(generation_id));
    if !still_used_by_context {
        core.generations.remove(&generation_id);
    }
}

extern "C" fn yes_class(_: Class, _: Sel) -> bool {
    true
}

extern "C" fn current_token(_: Class, _: Sel) -> Id {
    SENTINEL.get().copied().unwrap_or(0)
}

extern "C" fn copy_self(this: Id, _: Sel, _zone: usize) -> Id {
    counted::keep(this);
    this
}

fn token_data(token: Id) -> Option<TokenData> {
    TOKEN_DATA
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .as_ref()?
        .get(&token)
        .cloned()
}

fn make_pinned_token(generation_id: u64, versions: BTreeMap<String, u64>) -> Id {
    let allocated = runtime::send(runtime::class_named(CLASS), "alloc", &[]);
    let token = counted::autorelease(runtime::send(allocated, "init", &[]));
    TOKEN_DATA
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get_or_insert_with(HashMap::new)
        .insert(
            token,
            TokenData::Pinned {
                generation_id,
                versions,
            },
        );
    token
}

/// Captures a snapshot of all WAL-mode SQLite stores attached to `coordinator` and returns a pinned token.
/// Other stores, like those in memory, have none: Apple pins them too, but what they give stays live.
fn capture_generation(coordinator: Id) -> Result<(u64, Id), Id> {
    let (generation_id, versions) = {
        let mut core = state();
        let store_ids: Vec<Id> = core
            .coordinators
            .get(&coordinator)
            .map_or_else(Vec::new, |known| known.stores.clone());
        if store_ids.is_empty() {
            return Err(failure(
                errors::UNSUPPORTED_FEATURE,
                "Cannot pin query generation on a coordinator with no persistent stores.",
                &[],
            ));
        }
        let mut store_rows = HashMap::new();
        let mut versions = BTreeMap::new();
        for store_id in store_ids {
            if let Some(store) = core.stores.get(&store_id).filter(|store| store.is_sqlite_wal) {
                store_rows.insert(store_id, store.rows.clone());
                versions.insert(store.uuid.clone(), store.generation_number);
            }
        }
        core.next_generation += 1;
        let generation_id = core.next_generation;
        core.generations
            .insert(generation_id, GenerationSnapshot { store_rows });
        (generation_id, versions)
    };
    Ok((generation_id, make_pinned_token(generation_id, versions)))
}

/// Resolves a deferred `currentQueryGenerationToken` on the context's first fetch or fault.
pub(super) fn resolve_if_pending(context: Id) {
    let pending = state()
        .contexts
        .get(&context)
        .is_some_and(|known| known.generation == ContextGeneration::PendingCurrent);
    if !pending {
        return;
    }
    sharing::catch_up_for(context);
    let coordinator = coordinator_of(context);
    if coordinator == 0 {
        return;
    }
    if let Ok((generation_id, pinned_token)) = capture_generation(coordinator) {
        let mut core = state();
        let known = core.context(context);
        if known.generation == ContextGeneration::PendingCurrent {
            known.generation = ContextGeneration::Pinned(generation_id);
            drop(core);
            property_set_object(context, "queryGenerationToken", pinned_token);
        } else {
            drop(core);
            cleanup_unused_generation(generation_id);
        }
    }
}

/// Implements `-[NSManagedObjectContext setQueryGenerationFromToken:error:]`.
pub(super) extern "C" fn set_for_context(this: Id, _: Sel, token: Id, error: *mut Id) -> bool {
    let previous = state().contexts.get(&this).map(|known| known.generation);
    let previous_id = match previous {
        Some(ContextGeneration::Pinned(id)) => Some(id),
        _ => None,
    };
    if token == 0 {
        state().context(this).generation = ContextGeneration::None;
        property_set_object(this, "queryGenerationToken", 0);
        if let Some(old_id) = previous_id {
            cleanup_unused_generation(old_id);
        }
        return true;
    }
    let coordinator = coordinator_of(this);
    if coordinator == 0 {
        give(
            error,
            failure(
                errors::UNSUPPORTED_FEATURE,
                "Context must have a persistent store coordinator to pin a query generation.",
                &[],
            ),
        );
        return false;
    }
    match token_data(token) {
        Some(TokenData::CurrentSentinel) => {
            state().context(this).generation = ContextGeneration::PendingCurrent;
            property_set_object(this, "queryGenerationToken", token);
            if let Some(old_id) = previous_id {
                cleanup_unused_generation(old_id);
            }
            true
        }
        Some(TokenData::Pinned { generation_id, .. }) => {
            if !state().generations.contains_key(&generation_id) {
                give(
                    error,
                    failure(
                        errors::UNSUPPORTED_FEATURE,
                        "The query generation token is no longer available.",
                        &[],
                    ),
                );
                return false;
            }
            state().context(this).generation = ContextGeneration::Pinned(generation_id);
            property_set_object(this, "queryGenerationToken", token);
            if let Some(old_id) = previous_id.filter(|&old| old != generation_id) {
                cleanup_unused_generation(old_id);
            }
            true
        }
        None => {
            give(
                error,
                failure(errors::UNSUPPORTED_FEATURE, "Invalid NSQueryGenerationToken.", &[]),
            );
            false
        }
    }
}

/// Advances a pinned context's query generation after its own save commits.
pub(super) fn advance_after_save(context: Id) {
    let generation = state().contexts.get(&context).map(|known| known.generation);
    let Some(ContextGeneration::Pinned(previous_id)) = generation else {
        return;
    };
    let coordinator = coordinator_of(context);
    if coordinator == 0 {
        return;
    }
    if let Ok((new_id, new_token)) = capture_generation(coordinator) {
        state().context(context).generation = ContextGeneration::Pinned(new_id);
        property_set_object(context, "queryGenerationToken", new_token);
        cleanup_unused_generation(previous_id);
    }
}

/// Lets a pinned context follow the newest data again: after a reset, and after another context's save was merged.
pub(super) fn follow_newest(context: Id) {
    let pinned_id = {
        let mut core = state();
        let Some(known) = core.contexts.get_mut(&context) else {
            return;
        };
        let Some(pinned_id) = known.generation.pinned_id() else {
            return;
        };
        known.generation = ContextGeneration::PendingCurrent;
        pinned_id
    };
    property_set_object(context, "queryGenerationToken", SENTINEL.get().copied().unwrap_or(0));
    cleanup_unused_generation(pinned_id);
}

extern "C" fn is_equal(this: Id, _: Sel, other: Id) -> bool {
    if this == other {
        return true;
    }
    if other == 0 || !runtime::is_kind_of(other, runtime::class_named(CLASS)) {
        return false;
    }
    match (token_data(this), token_data(other)) {
        (Some(TokenData::CurrentSentinel), Some(TokenData::CurrentSentinel)) => true,
        (Some(TokenData::Pinned { versions: left, .. }), Some(TokenData::Pinned { versions: right, .. })) => {
            left == right
        }
        _ => false,
    }
}

extern "C" fn hash(this: Id, _: Sel) -> usize {
    match token_data(this) {
        Some(TokenData::CurrentSentinel) => 1,
        Some(TokenData::Pinned { versions, .. }) => {
            let mut combined: usize = 29;
            for (uuid, version) in versions {
                for byte in uuid.as_bytes() {
                    combined = combined.wrapping_mul(31).wrapping_add(usize::from(*byte));
                }
                combined = combined.wrapping_mul(31).wrapping_add(version as usize);
            }
            combined
        }
        None => this,
    }
}

extern "C" fn encode(this: Id, _: Sel, coder: Id) {
    match token_data(this) {
        Some(TokenData::CurrentSentinel) => {
            runtime::send(coder, "encodeBool:forKey:", &[1, text("isCurrent")]);
        }
        Some(TokenData::Pinned { versions, .. }) => {
            runtime::send(coder, "encodeBool:forKey:", &[0, text("isCurrent")]);
            let pairs: Vec<(Id, Id)> = versions
                .into_iter()
                .map(|(uuid, version)| (text(&uuid), collections::number_int(version as i64)))
                .collect();
            let dictionary = counted::autorelease(collections::dictionary_from(&pairs));
            runtime::send(coder, "encodeObject:forKey:", &[dictionary, text("storeVersions")]);
        }
        None => {}
    }
}

extern "C" fn decode(this: Id, _: Sel, coder: Id) -> Id {
    let is_current = runtime::send(coder, "decodeBoolForKey:", &[text("isCurrent")]) & 0xFF != 0;
    if is_current {
        counted::release(this);
        let sentinel = current_token(0 as Class, 0 as Sel);
        counted::keep(sentinel);
        return sentinel;
    }
    let dictionary = runtime::send(coder, "decodeObjectForKey:", &[text("storeVersions")]);
    let mut versions = BTreeMap::new();
    if dictionary != 0 && collections::is_dictionary(dictionary) {
        for (key, value) in collections::dictionary_pairs(dictionary) {
            if string::is_string(key) && collections::is_number(value) {
                versions.insert(string::get(key), collections::number_as_i64(value) as u64);
            }
        }
    }
    TOKEN_DATA
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get_or_insert_with(HashMap::new)
        .insert(
            this,
            TokenData::Pinned {
                generation_id: 0,
                versions,
            },
        );
    this
}

extern "C" fn description(this: Id, _: Sel) -> Id {
    match token_data(this) {
        Some(TokenData::CurrentSentinel) => text("<NSQueryGenerationToken: current>"),
        Some(TokenData::Pinned { versions, .. }) => text(&format!("<NSQueryGenerationToken: {this:#x} {versions:?}>")),
        None => text(&format!("<NSQueryGenerationToken: {this:#x}>")),
    }
}
