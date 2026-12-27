//! Permanent IDs, saving, and context registration notifications for custom persistent stores.
//!
//! Used by `super::{context_methods, contexts, objects, saving}`. Uses `super::{custom_store_work,
//! errors, names, objects, state, telling}`, `core_data::collections`, `shared::counted`, and
//! `apple_objects::runtime`.
//!
//! Main parts, in order: adopting permanent IDs, obtaining IDs, saving to `NSAtomicStore` and
//! `NSIncrementalStore`, and context registration/unregistration notifications.

use std::collections::HashMap;
use std::sync::Arc;

use super::custom_store_work::custom_kind;
use super::errors::{self, failure};
use super::state::{state, CustomStoreKind, Kept, Key};
use super::{names, objects, telling};
use crate::apple::core_data::collections;
use crate::apple::shared::counted;
use crate::apple_objects::runtime::{self, Id};

fn adopt_permanent_id(temp_key: Key, permanent_id: Id) -> bool {
    let permanent_key = names::key_of(permanent_id);
    if permanent_key == 0 || permanent_key == temp_key {
        return permanent_key == temp_key;
    }
    let mut table = state();
    let (store, root, number, reference) = {
        let source = table.identity(permanent_key);
        (source.store, source.root, source.number, source.reference.clone())
    };
    let target = table.identity_mut(temp_key);
    target.store = store;
    target.root = root;
    target.number = number;
    target.reference = reference;
    target.object = permanent_id;
    table.keys.insert(permanent_id, temp_key);
    if let Some(custom) = table.custom_stores.get_mut(&store) {
        for entry in &mut custom.reference_keys {
            if entry.3 == permanent_key {
                entry.3 = temp_key;
            }
        }
    }
    true
}

/// Obtains permanent IDs from an `NSAtomicStore` or `NSIncrementalStore` for newly inserted objects.
pub(super) fn obtain_custom_ids(store: Id, managed_objects: &[Id]) -> Result<(), Id> {
    let Some(kind) = custom_kind(store) else {
        return Ok(());
    };
    if managed_objects.is_empty() {
        return Ok(());
    }
    match kind {
        CustomStoreKind::Atomic => {
            for &managed_object in managed_objects {
                let temp_key = objects::key_of_either(managed_object);
                if temp_key == 0 || state().identity(temp_key).store != 0 {
                    continue;
                }
                let entity = state().identity(temp_key).entity;
                let reference = runtime::send(store, "newReferenceObjectForManagedObject:", &[managed_object]);
                if reference == 0 {
                    return Err(failure(
                        errors::CANNOT_SAVE,
                        "The atomic store did not provide a reference object.",
                        &[],
                    ));
                }
                let permanent_id = runtime::send(store, "objectIDForEntity:referenceObject:", &[entity, reference]);
                counted::release(reference);
                if permanent_id == 0 || !adopt_permanent_id(temp_key, permanent_id) {
                    return Err(failure(
                        errors::CANNOT_SAVE,
                        "The atomic store did not return a valid object ID.",
                        &[],
                    ));
                }
            }
            Ok(())
        }
        CustomStoreKind::Incremental => {
            let pending: Vec<Id> = managed_objects
                .iter()
                .copied()
                .filter(|&managed_object| {
                    let key = objects::key_of_either(managed_object);
                    key != 0 && state().identity(key).store == 0
                })
                .collect();
            if pending.is_empty() {
                return Ok(());
            }
            let array = counted::autorelease(collections::array_from(&pending));
            let mut problem: Id = 0;
            let permanent_ids = runtime::send(
                store,
                "obtainPermanentIDsForObjects:error:",
                &[array, std::ptr::addr_of_mut!(problem) as usize],
            );
            if permanent_ids == 0 {
                return Err(if problem != 0 {
                    problem
                } else {
                    failure(
                        errors::CANNOT_SAVE,
                        "The incremental store failed to obtain permanent object IDs.",
                        &[],
                    )
                });
            }
            let ids = collections::array_items(permanent_ids);
            if ids.len() != pending.len() {
                return Err(failure(
                    errors::CANNOT_SAVE,
                    "The incremental store returned the wrong number of permanent object IDs.",
                    &[],
                ));
            }
            for (managed_object, permanent_id) in pending.into_iter().zip(ids) {
                let temp_key = objects::key_of_either(managed_object);
                if !adopt_permanent_id(temp_key, permanent_id) {
                    return Err(failure(
                        errors::CANNOT_SAVE,
                        "The incremental store returned an invalid permanent object ID.",
                        &[],
                    ));
                }
            }
            Ok(())
        }
        CustomStoreKind::Other => Err(failure(
            errors::CANNOT_SAVE,
            "Custom store cannot assign permanent object IDs.",
            &[],
        )),
    }
}

/// Saves inserted, updated, and deleted managed objects to one custom store.
pub(super) fn save_to_custom_store(
    context: Id,
    store: Id,
    inserted: &[Id],
    updated: &[Id],
    deleted: &[Id],
) -> Result<(), Id> {
    let (kind, read_only) = {
        let table = state();
        let Some(custom) = table.custom_stores.get(&store) else {
            return Err(failure(errors::CANNOT_SAVE, "The store is no longer open.", &[]));
        };
        (custom.kind, custom.read_only)
    };
    if read_only {
        return Err(failure(errors::CANNOT_SAVE, "The store can only be read.", &[]));
    }
    match kind {
        CustomStoreKind::Atomic => save_to_atomic_store(store, inserted, updated, deleted),
        CustomStoreKind::Incremental => save_to_incremental_store(context, store, inserted, updated, deleted),
        CustomStoreKind::Other => Err(failure(
            errors::CANNOT_SAVE,
            "This persistent store does not support saving.",
            &[],
        )),
    }
}

fn save_to_atomic_store(store: Id, inserted: &[Id], updated: &[Id], deleted: &[Id]) -> Result<(), Id> {
    let mut added_keys: Vec<Key> = Vec::new();
    let mut new_nodes: Vec<Id> = Vec::new();
    for &managed_object in inserted {
        let node = runtime::send(store, "newCacheNodeForManagedObject:", &[managed_object]);
        if node == 0 {
            for created in new_nodes {
                counted::release(created);
            }
            return Err(failure(
                errors::CANNOT_SAVE,
                "The atomic store did not create a cache node for an inserted object.",
                &[],
            ));
        }
        new_nodes.push(node);
        added_keys.push(objects::key_of_either(managed_object));
    }
    if !new_nodes.is_empty() {
        let set = telling::set_of(&new_nodes);
        runtime::send(store, "addCacheNodes:", &[set]);
        for node in new_nodes {
            counted::release(node);
        }
    }
    let mut updated_snapshots: Vec<(Id, Id)> = Vec::new();
    for &managed_object in updated {
        let object_id = runtime::send(managed_object, "objectID", &[]);
        let node = runtime::send(store, "cacheNodeForObjectID:", &[object_id]);
        if node != 0 {
            let existing_cache = runtime::send(node, "propertyCache", &[]);
            let snapshot = if existing_cache != 0 {
                runtime::send(existing_cache, "mutableCopy", &[])
            } else {
                0
            };
            counted::keep(node);
            updated_snapshots.push((node, snapshot));
            runtime::send(store, "updateCacheNode:fromManagedObject:", &[node, managed_object]);
        }
    }
    let mut removed_nodes: Vec<(Key, Arc<Kept>)> = Vec::new();
    let deleted_nodes: Vec<Id> = deleted
        .iter()
        .filter_map(|&managed_object| {
            let object_id = runtime::send(managed_object, "objectID", &[]);
            let node = runtime::send(store, "cacheNodeForObjectID:", &[object_id]);
            (node != 0).then_some(node)
        })
        .collect();
    let deleted_set = telling::set_of(&deleted_nodes);
    runtime::send(store, "willRemoveCacheNodes:", &[deleted_set]);
    if !deleted.is_empty() {
        let mut table = state();
        let deleted_keys: Vec<Key> = deleted
            .iter()
            .map(|managed_object| table.objects.get(managed_object).map(|held| held.key).unwrap_or(0))
            .collect();
        if let Some(custom) = table.custom_stores.get_mut(&store) {
            for key in deleted_keys {
                if let Some(kept) = custom.cache_nodes.remove(&key) {
                    removed_nodes.push((key, kept));
                }
            }
        }
    }
    let mut problem: Id = 0;
    let saved = runtime::send(store, "save:", &[std::ptr::addr_of_mut!(problem) as usize]) & 0xFF != 0;
    if !saved {
        for (node, snapshot) in updated_snapshots {
            runtime::send(node, "setPropertyCache:", &[snapshot]);
            if snapshot != 0 {
                counted::release(snapshot);
            }
            counted::release(node);
        }
        let mut table = state();
        if let Some(custom) = table.custom_stores.get_mut(&store) {
            for key in added_keys {
                custom.cache_nodes.remove(&key);
            }
            for (key, kept) in removed_nodes {
                custom.cache_nodes.insert(key, kept);
            }
        }
        return Err(if problem != 0 {
            problem
        } else {
            failure(errors::CANNOT_SAVE, "The atomic store failed to save.", &[])
        });
    }
    for (node, snapshot) in updated_snapshots {
        if snapshot != 0 {
            counted::release(snapshot);
        }
        counted::release(node);
    }
    Ok(())
}

fn save_to_incremental_store(
    context: Id,
    store: Id,
    inserted: &[Id],
    updated: &[Id],
    deleted: &[Id],
) -> Result<(), Id> {
    let inserted_set = if inserted.is_empty() {
        0
    } else {
        telling::set_of(inserted)
    };
    let updated_set = if updated.is_empty() {
        0
    } else {
        telling::set_of(updated)
    };
    let deleted_set = if deleted.is_empty() {
        0
    } else {
        telling::set_of(deleted)
    };
    let allocated = runtime::send(runtime::class_named("NSSaveChangesRequest"), "alloc", &[]);
    let request = counted::autorelease(runtime::send(
        allocated,
        "initWithInsertedObjects:updatedObjects:deletedObjects:lockedObjects:",
        &[inserted_set, updated_set, deleted_set, 0],
    ));
    let mut problem: Id = 0;
    let answer = runtime::send(
        store,
        "executeRequest:withContext:error:",
        &[request, context, std::ptr::addr_of_mut!(problem) as usize],
    );
    if answer == 0 {
        return Err(if problem != 0 {
            problem
        } else {
            failure(errors::CANNOT_SAVE, "The incremental store failed to save.", &[])
        });
    }
    Ok(())
}

// ----- Context registration notifications -----

/// Notifies an `NSIncrementalStore` when a context registers an object ID belonging to it.
pub(super) fn notify_registered(key: Key) {
    let store = {
        let table = state();
        let store = table.identity(key).store;
        let is_incremental = table
            .custom_stores
            .get(&store)
            .is_some_and(|custom| custom.kind == CustomStoreKind::Incremental);
        is_incremental.then_some(store)
    };
    if let Some(store) = store {
        let object_id = names::name_of(key);
        let list = counted::autorelease(collections::array_from(&[object_id]));
        runtime::send(store, "managedObjectContextDidRegisterObjectsWithIDs:", &[list]);
    }
}

/// Notifies `NSIncrementalStore` instances when a context unregisters object IDs belonging to them.
pub(super) fn notify_unregistered(keys: &[Key]) {
    if keys.is_empty() {
        return;
    }
    let by_store: HashMap<Id, Vec<Key>> = {
        let table = state();
        let mut grouped: HashMap<Id, Vec<Key>> = HashMap::new();
        for &key in keys {
            if key == 0 {
                continue;
            }
            let store = table.identity(key).store;
            if table
                .custom_stores
                .get(&store)
                .is_some_and(|custom| custom.kind == CustomStoreKind::Incremental)
            {
                grouped.entry(store).or_default().push(key);
            }
        }
        grouped
    };
    for (store, store_keys) in by_store {
        let ids: Vec<Id> = store_keys.into_iter().map(names::name_of).collect();
        let list = counted::autorelease(collections::array_from(&ids));
        runtime::send(store, "managedObjectContextDidUnregisterObjectsWithIDs:", &[list]);
    }
}
