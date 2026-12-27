//! Base `NSPersistentStore` subclassing hooks, `NSAtomicStore`, and `NSAtomicStoreCacheNode`.
//!
//! Used by `super::{coordinators, custom_store_saving, custom_store_work, incremental_stores,
//! register}`. Uses `super::{errors, names, relations, shapes, state}`, `core_data::{collections,
//! plist, string}`, `shared::{counted, described, object, properties}` and `apple_objects::runtime`.
//!
//! Main parts, in order: tables, `register`, `NSPersistentStore` subclassing hooks, `NSAtomicStore`
//! and `NSAtomicStoreCacheNode` methods, and shared reference-object identity helpers.

use std::sync::Arc;

use super::errors::{self, complain, failure, give};
use super::names;
use super::shapes::shape_of;
use super::state::{state, Identity, Kept, Key};
use crate::apple::core_data::{collections, string};
use crate::apple::shared::counted;
use crate::apple::shared::described::Kind::Strong;
use crate::apple::shared::described::{describe, Described, BARE};
use crate::apple::shared::object::{class_methods, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

const TABLE: &[Described] = &[
    Described {
        name: "NSAtomicStore",
        parent: "NSPersistentStore",
        ..BARE
    },
    Described {
        name: "NSAtomicStoreCacheNode",
        properties: &[("objectID", Strong)],
        ..BARE
    },
];

/// Registers `NSPersistentStore` subclassing hooks, `NSAtomicStore`, and `NSAtomicStoreCacheNode`.
pub(super) fn register() {
    describe(TABLE);
    register_base_store();
    register_atomic_store();
}

fn register_base_store() {
    let base = runtime::class_named("NSPersistentStore");
    class_methods(
        base,
        &[
            ("metadataForPersistentStoreWithURL:error:", base_class_metadata as usize),
            (
                "setMetadata:forPersistentStoreWithURL:error:",
                base_class_set_metadata as usize,
            ),
            ("migrationManagerClass", base_migration_manager_class as usize),
        ],
    );
    methods(
        base,
        &[
            (
                "initWithPersistentStoreCoordinator:configurationName:URL:options:",
                base_init as usize,
            ),
            ("loadMetadata:", base_load_metadata as usize),
            (
                "willRemoveFromPersistentStoreCoordinator:",
                base_noop_coordinator as usize,
            ),
            ("didAddToPersistentStoreCoordinator:", base_noop_coordinator as usize),
            ("setIdentifier:", base_set_identifier as usize),
            ("setReadOnly:", base_set_read_only as usize),
        ],
    );
}

fn register_atomic_store() {
    let atomic = runtime::class_named("NSAtomicStore");
    methods(
        atomic,
        &[
            (
                "initWithPersistentStoreCoordinator:configurationName:URL:options:",
                atomic_init as usize,
            ),
            ("load:", atomic_abstract_load_or_save as usize),
            ("save:", atomic_abstract_load_or_save as usize),
            ("loadMetadata:", atomic_load_metadata as usize),
            ("newCacheNodeForManagedObject:", atomic_new_cache_node as usize),
            ("updateCacheNode:fromManagedObject:", atomic_update_cache_node as usize),
            ("cacheNodes", atomic_cache_nodes as usize),
            ("addCacheNodes:", atomic_add_cache_nodes as usize),
            ("willRemoveCacheNodes:", atomic_will_remove_nodes as usize),
            ("cacheNodeForObjectID:", atomic_cache_node_for_id as usize),
            ("objectIDForEntity:referenceObject:", atomic_object_id as usize),
            ("newReferenceObjectForManagedObject:", atomic_new_reference as usize),
            ("referenceObjectForObjectID:", custom_reference_for_id as usize),
        ],
    );
    let cache_node = runtime::class_named("NSAtomicStoreCacheNode");
    methods(
        cache_node,
        &[
            ("initWithObjectID:", cache_node_init as usize),
            ("propertyCache", cache_node_property_cache as usize),
            ("setPropertyCache:", cache_node_set_property_cache as usize),
            ("valueForKey:", cache_node_value_for_key as usize),
            ("setValue:forKey:", cache_node_set_value_for_key as usize),
            ("isEqual:", cache_node_is_equal as usize),
            ("hash", cache_node_hash as usize),
        ],
    );
}

fn text(words: &str) -> Id {
    counted::autorelease(string::make(words))
}

pub(super) fn new_uuid_string() -> Id {
    runtime::send(
        runtime::send(runtime::class_named("NSUUID"), "UUID", &[]),
        "UUIDString",
        &[],
    )
}

// ----- NSPersistentStore subclassing hooks -----

extern "C" fn base_init(this: Id, _: Sel, coordinator: Id, configuration_name: Id, url: Id, options: Id) -> Id {
    runtime::send(this, "setPersistentStoreCoordinator:", &[coordinator]);
    runtime::send(this, "setConfigurationName:", &[configuration_name]);
    runtime::send(this, "setURL:", &[url]);
    runtime::send(this, "setOptions:", &[options]);
    let read_only = options != 0 && {
        let value = collections::dictionary_get(options, text("NSReadOnlyPersistentStoreOption"));
        value != 0 && collections::is_number(value) && collections::number_as_i64(value) != 0
    };
    property_set(this, "storeReadOnly", u64::from(read_only));
    this
}

extern "C" fn base_load_metadata(this: Id, _: Sel, _error: *mut Id) -> bool {
    ensure_default_metadata(this);
    true
}

extern "C" fn base_noop_coordinator(_: Id, _: Sel, _coordinator: Id) {}

extern "C" fn base_set_identifier(this: Id, _: Sel, identifier: Id) {
    let copied = if identifier == 0 {
        0
    } else {
        runtime::send(identifier, "copy", &[])
    };
    property_set_object(this, "storeIdentifier", copied);
    counted::release_extra_copy(copied);
    if identifier != 0 {
        let uuid_text = string::get(identifier);
        let mut table = state();
        if let Some(custom) = table.custom_stores.get_mut(&this) {
            custom.uuid = uuid_text.clone();
        }
        if let Some(store) = table.stores.get_mut(&this) {
            store.uuid = uuid_text;
        }
    }
}

extern "C" fn base_set_read_only(this: Id, _: Sel, flag: u8) {
    let read_only = flag != 0;
    property_set(this, "storeReadOnly", u64::from(read_only));
    let mut table = state();
    if let Some(custom) = table.custom_stores.get_mut(&this) {
        custom.read_only = read_only;
    }
    if let Some(store) = table.stores.get_mut(&this) {
        store.read_only = read_only;
    }
}

extern "C" fn base_class_metadata(_: Class, _: Sel, _url: Id, error: *mut Id) -> Id {
    give(
        error,
        failure(
            errors::UNSUPPORTED_FEATURE,
            "Subclasses of NSPersistentStore must implement +metadataForPersistentStoreWithURL:error:.",
            &[],
        ),
    );
    0
}

extern "C" fn base_class_set_metadata(_: Class, _: Sel, _metadata: Id, _url: Id, error: *mut Id) -> bool {
    give(
        error,
        failure(
            errors::UNSUPPORTED_FEATURE,
            "Subclasses of NSPersistentStore must implement +setMetadata:forPersistentStoreWithURL:error:.",
            &[],
        ),
    );
    false
}

extern "C" fn base_migration_manager_class(_: Class, _: Sel) -> Class {
    runtime::class_named("NSMigrationManager")
}

/// Ensures a custom store has `NSStoreType` and `NSStoreUUID` populated in its metadata dictionary.
pub(super) fn ensure_default_metadata(store: Id) {
    let existing = property_get(store, "storeMetadata").unwrap_or(0) as Id;
    let mutable = if existing != 0 && collections::is_dictionary(existing) {
        runtime::send(existing, "mutableCopy", &[])
    } else {
        let created = runtime::send(runtime::class_named("NSMutableDictionary"), "alloc", &[]);
        runtime::send(created, "init", &[])
    };
    let uuid_key = text("NSStoreUUID");
    let current_uuid = collections::dictionary_get(mutable, uuid_key);
    let uuid = if current_uuid != 0 {
        current_uuid
    } else {
        let stored_identifier = property_get(store, "storeIdentifier").unwrap_or(0) as Id;
        let chosen = if stored_identifier != 0 {
            stored_identifier
        } else {
            new_uuid_string()
        };
        runtime::send(mutable, "setObject:forKey:", &[chosen, uuid_key]);
        chosen
    };
    base_set_identifier(store, 0 as Sel, uuid);
    let type_key = text("NSStoreType");
    if collections::dictionary_get(mutable, type_key) == 0 {
        let store_type = runtime::send(store, "type", &[]);
        if store_type != 0 {
            runtime::send(mutable, "setObject:forKey:", &[store_type, type_key]);
        }
    }
    let immutable = runtime::send(mutable, "copy", &[]);
    property_set_object(store, "storeMetadata", immutable);
    counted::release(immutable);
    counted::release(mutable);
}

/// Reads metadata stored on a custom `NSPersistentStore` instance.
pub(super) fn custom_metadata(store: Id) -> Id {
    property_get(store, "storeMetadata").unwrap_or(0) as Id
}

/// Sets metadata stored on a custom `NSPersistentStore` instance and syncs its UUID if present.
pub(super) fn set_custom_metadata(store: Id, metadata: Id) {
    let copied = if metadata == 0 {
        0
    } else {
        runtime::send(metadata, "copy", &[])
    };
    property_set_object(store, "storeMetadata", copied);
    counted::release_extra_copy(copied);
    if metadata != 0 && collections::is_dictionary(metadata) {
        let uuid = collections::dictionary_get(metadata, text("NSStoreUUID"));
        if uuid != 0 && string::is_string(uuid) {
            base_set_identifier(store, 0 as Sel, uuid);
        }
    }
}

// ----- NSAtomicStore and NSAtomicStoreCacheNode -----

extern "C" fn atomic_init(
    this: Id,
    selector: Sel,
    coordinator: Id,
    configuration_name: Id,
    url: Id,
    options: Id,
) -> Id {
    base_init(this, selector, coordinator, configuration_name, url, options)
}

extern "C" fn atomic_abstract_load_or_save(_: Id, selector: Sel, error: *mut Id) -> bool {
    let method = runtime::lock().sel_name(selector);
    give(
        error,
        failure(
            errors::CANNOT_SAVE,
            &format!("Subclasses of NSAtomicStore must override -{method}."),
            &[],
        ),
    );
    false
}

extern "C" fn atomic_load_metadata(this: Id, _: Sel, _error: *mut Id) -> bool {
    ensure_default_metadata(this);
    true
}

extern "C" fn atomic_new_cache_node(_: Id, _: Sel, managed_object: Id) -> Id {
    let object_id = runtime::send(managed_object, "objectID", &[]);
    let node = runtime::send(runtime::class_named("NSAtomicStoreCacheNode"), "alloc", &[]);
    runtime::send(node, "initWithObjectID:", &[object_id])
}

extern "C" fn atomic_update_cache_node(_: Id, _: Sel, _node: Id, _managed_object: Id) {}

extern "C" fn atomic_cache_nodes(this: Id, _: Sel) -> Id {
    let nodes: Vec<Id> = {
        let table = state();
        table
            .custom_stores
            .get(&this)
            .map(|store| store.cache_nodes.values().map(|kept| kept.0).collect())
            .unwrap_or_default()
    };
    let array = counted::autorelease(collections::array_from(&nodes));
    runtime::send(runtime::class_named("NSSet"), "setWithArray:", &[array])
}

extern "C" fn atomic_add_cache_nodes(this: Id, _: Sel, nodes_set: Id) {
    if nodes_set == 0 {
        return;
    }
    let items = super::relations::members(nodes_set);
    let mut pairs: Vec<(Key, Arc<Kept>)> = Vec::with_capacity(items.len());
    for node in items {
        let object_id = runtime::send(node, "objectID", &[]);
        let key = names::key_of(object_id);
        if key != 0 {
            counted::keep(node);
            pairs.push((key, Arc::new(Kept(node))));
        }
    }
    let mut table = state();
    if let Some(store) = table.custom_stores.get_mut(&this) {
        for (key, kept) in pairs {
            store.cache_nodes.insert(key, kept);
        }
    }
}

extern "C" fn atomic_will_remove_nodes(_: Id, _: Sel, _nodes_set: Id) {}

extern "C" fn atomic_cache_node_for_id(this: Id, _: Sel, object_id: Id) -> Id {
    let key = names::key_of(object_id);
    if key == 0 {
        return 0;
    }
    let table = state();
    table
        .custom_stores
        .get(&this)
        .and_then(|store| store.cache_nodes.get(&key))
        .map_or(0, |kept| kept.0)
}

extern "C" fn atomic_object_id(this: Id, _: Sel, entity: Id, reference_object: Id) -> Id {
    custom_object_id_for(this, entity, reference_object, false)
}

extern "C" fn atomic_new_reference(_: Id, _: Sel, _managed_object: Id) -> Id {
    let created = new_uuid_string();
    counted::keep(created);
    created
}

extern "C" fn cache_node_init(this: Id, _: Sel, object_id: Id) -> Id {
    runtime::send(this, "setObjectID:", &[object_id]);
    this
}

extern "C" fn cache_node_property_cache(this: Id, _: Sel) -> Id {
    property_get(this, "cacheNodeProperties").unwrap_or(0) as Id
}

extern "C" fn cache_node_set_property_cache(this: Id, _: Sel, dictionary: Id) {
    let stored = if dictionary == 0 {
        0
    } else {
        runtime::send(dictionary, "mutableCopy", &[])
    };
    property_set_object(this, "cacheNodeProperties", stored);
    counted::release(stored);
}

extern "C" fn cache_node_value_for_key(this: Id, _: Sel, key: Id) -> Id {
    if key == 0 {
        return 0;
    }
    let cache = cache_node_property_cache(this, 0 as Sel);
    if cache == 0 {
        return 0;
    }
    collections::dictionary_get(cache, key)
}

extern "C" fn cache_node_set_value_for_key(this: Id, _: Sel, value: Id, key: Id) {
    if key == 0 {
        return;
    }
    let mut cache = cache_node_property_cache(this, 0 as Sel);
    if cache == 0 {
        let created = runtime::send(runtime::class_named("NSMutableDictionary"), "alloc", &[]);
        cache = runtime::send(created, "init", &[]);
        property_set_object(this, "cacheNodeProperties", cache);
        counted::release(cache);
    }
    if value == 0 {
        runtime::send(cache, "removeObjectForKey:", &[key]);
    } else {
        runtime::send(cache, "setObject:forKey:", &[value, key]);
    }
}

extern "C" fn cache_node_is_equal(this: Id, _: Sel, other: Id) -> bool {
    if this == other {
        return true;
    }
    if other == 0 || !runtime::is_kind_of(other, runtime::class_named("NSAtomicStoreCacheNode")) {
        return false;
    }
    let mine = runtime::send(this, "objectID", &[]);
    let theirs = runtime::send(other, "objectID", &[]);
    mine == theirs || (mine != 0 && runtime::send(mine, "isEqual:", &[theirs]) & 0xFF != 0)
}

extern "C" fn cache_node_hash(this: Id, _: Sel) -> usize {
    let mine = runtime::send(this, "objectID", &[]);
    if mine == 0 {
        this
    } else {
        runtime::send(mine, "hash", &[])
    }
}

// ----- Reference-object identity helpers -----

/// Returns the canonical `NSManagedObjectID` for `(store, entity, reference_object)`.
pub(super) fn custom_object_id_for(store: Id, entity: Id, reference_object: Id, retained: bool) -> Id {
    if entity == 0 || reference_object == 0 {
        complain(
            "NSInvalidArgumentException",
            "Entity and referenceObject must not be nil.".into(),
        );
        return 0;
    }
    let reference_hash = runtime::send(reference_object, "hash", &[]);
    let candidates: Vec<(Arc<Kept>, Key)> = {
        let table = state();
        table
            .custom_stores
            .get(&store)
            .map(|custom| {
                custom
                    .reference_keys
                    .iter()
                    .filter(|(known_entity, hash, _, _)| *known_entity == entity && *hash == reference_hash)
                    .map(|(_, _, kept, key)| (kept.clone(), *key))
                    .collect()
            })
            .unwrap_or_default()
    };
    for (kept, key) in candidates {
        let same = kept.0 == reference_object || runtime::send(kept.0, "isEqual:", &[reference_object]) & 0xFF != 0;
        if same {
            let object_id = names::name_of(key);
            if retained {
                counted::keep(object_id);
            }
            return object_id;
        }
    }
    let (model, shape_place) = shape_of(entity);
    let root = model.shapes[shape_place].root;
    let copied_reference = if runtime::responds(reference_object, "copyWithZone:") {
        runtime::send(reference_object, "copy", &[])
    } else {
        counted::keep(reference_object);
        reference_object
    };
    let kept_reference = Arc::new(Kept(copied_reference));
    let key = {
        let mut table = state();
        let next_number = table
            .custom_stores
            .get_mut(&store)
            .map(|custom| {
                custom.next_number += 1;
                custom.next_number
            })
            .unwrap_or(1);
        let key = table.new_key(Identity {
            object: 0,
            entity,
            store,
            root,
            number: next_number,
            reference: Some(kept_reference.clone()),
        });
        if let Some(custom) = table.custom_stores.get_mut(&store) {
            custom
                .reference_keys
                .push((entity, reference_hash, kept_reference, key));
        }
        key
    };
    let object_id = names::name_of(key);
    if retained {
        counted::keep(object_id);
    }
    object_id
}

/// Resolves the reference object associated with a custom store's `NSManagedObjectID`.
pub(super) extern "C" fn custom_reference_for_id(this: Id, _: Sel, object_id: Id) -> Id {
    let key = names::key_of(object_id);
    if key == 0 {
        complain(
            "NSInvalidArgumentException",
            "Object ID does not belong to this persistent store.".into(),
        );
        return 0;
    }
    let reference = {
        let table = state();
        let identity = table.identity(key);
        if identity.store != this {
            None
        } else {
            identity.reference.clone()
        }
    };
    match reference {
        Some(kept) => {
            counted::keep(kept.0);
            counted::autorelease(kept.0)
        }
        None => {
            complain(
                "NSInvalidArgumentException",
                "Object ID does not belong to this persistent store.".into(),
            );
            0
        }
    }
}
