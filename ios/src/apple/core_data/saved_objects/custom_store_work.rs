//! Runtime opening, faulting, and fetching for custom persistent stores.
//!
//! Used by `super::{coordinators, fetching, objects}`. Uses `super::{cells, custom_stores, errors,
//! names, relations, shapes, state}`, `core_data::{collections, predicate, string}`,
//! `shared::{counted, properties}` and `apple_objects::runtime`.
//!
//! Main parts, in order: class lookup, opening and removing, faulting rows and relationships,
//! and fetching from `NSAtomicStore` and `NSIncrementalStore`.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::Arc;

use super::cells::taken;
use super::custom_stores::ensure_default_metadata;
use super::errors::{self, failure};
use super::shapes::{Model, Sort};
use super::state::{state, Cell, CustomStore, CustomStoreKind, Key, Row};
use super::{names, relations};
use crate::apple::core_data::{collections, string};
use crate::apple::shared::counted;
use crate::apple::shared::properties::property_set_object;
use crate::apple_objects::runtime::{self, Class, Id};

const COUNT_RESULT: usize = 4;

fn text(words: &str) -> Id {
    counted::autorelease(string::make(words))
}

/// Which kind of custom store an open store is, if any.
pub(super) fn custom_kind(store: Id) -> Option<CustomStoreKind> {
    state().custom_stores.get(&store).map(|custom| custom.kind)
}

/// Looks up a registered custom store class for `type_name`.
pub(super) fn custom_class_for(type_name: &str) -> Option<Class> {
    state().custom_store_classes.get(type_name).copied()
}

fn classify_class(store_class: Class) -> CustomStoreKind {
    // Both names are looked up before the class table is locked: a lookup locks it too.
    let atomic = runtime::class_named("NSAtomicStore");
    let incremental = runtime::class_named("NSIncrementalStore");
    let locked = runtime::lock();
    if locked.is_subclass(store_class, atomic) {
        CustomStoreKind::Atomic
    } else if locked.is_subclass(store_class, incremental) {
        CustomStoreKind::Incremental
    } else {
        CustomStoreKind::Other
    }
}

// ----- Opening and removing -----

/// Opens an app-provided persistent store subclass in Apple's documented call order.
#[allow(clippy::too_many_arguments)]
pub(super) fn open_custom_store(
    coordinator: Id,
    store_class: Class,
    type_name: &str,
    configuration: Id,
    url: Id,
    options: Id,
    path: String,
    read_only: bool,
    only: Option<HashSet<usize>>,
    model: Arc<Model>,
) -> Result<Id, Id> {
    let kind = classify_class(store_class);
    let allocated = runtime::send(store_class, "alloc", &[]);
    let store = runtime::send(
        allocated,
        "initWithPersistentStoreCoordinator:configurationName:URL:options:",
        &[coordinator, configuration, url, options],
    );
    if store == 0 {
        return Err(failure(
            errors::FILE_CANNOT_BE_READ,
            "The custom persistent store failed to initialize.",
            &[],
        ));
    }
    property_set_object(store, "storeType", text(type_name));
    let initial_uuid = string::get(runtime::send(
        runtime::send(runtime::class_named("NSUUID"), "UUID", &[]),
        "UUIDString",
        &[],
    ));
    state().custom_stores.insert(
        store,
        CustomStore {
            kind,
            type_name: type_name.to_string(),
            path,
            uuid: initial_uuid,
            read_only,
            only,
            model,
            cache_nodes: HashMap::new(),
            reference_keys: Vec::new(),
            next_number: 0,
        },
    );
    let mut problem: Id = 0;
    let loaded_metadata =
        runtime::send(store, "loadMetadata:", &[std::ptr::addr_of_mut!(problem) as usize]) & 0xFF != 0;
    if !loaded_metadata {
        state().custom_stores.remove(&store);
        counted::release(store);
        return Err(if problem != 0 {
            problem
        } else {
            failure(
                errors::FILE_CANNOT_BE_READ,
                "The store could not load its metadata.",
                &[],
            )
        });
    }
    ensure_default_metadata(store);
    let actual_uuid = runtime::send(store, "identifier", &[]);
    if actual_uuid != 0 && string::is_string(actual_uuid) {
        let uuid_text = string::get(actual_uuid);
        if let Some(custom) = state().custom_stores.get_mut(&store) {
            custom.uuid = uuid_text;
        }
    }
    if kind == CustomStoreKind::Atomic {
        let mut load_error: Id = 0;
        let loaded = runtime::send(store, "load:", &[std::ptr::addr_of_mut!(load_error) as usize]) & 0xFF != 0;
        if !loaded {
            state().custom_stores.remove(&store);
            counted::release(store);
            return Err(if load_error != 0 {
                load_error
            } else {
                failure(errors::FILE_CANNOT_BE_READ, "The atomic store failed to load.", &[])
            });
        }
    }
    if let Some(known) = state().coordinators.get_mut(&coordinator) {
        known.stores.push(store);
        known.custom_store_count += 1;
        if kind == CustomStoreKind::Incremental {
            known.incremental_store_count += 1;
        }
    }
    runtime::send(store, "didAddToPersistentStoreCoordinator:", &[coordinator]);
    Ok(store)
}

/// Removes an open custom store from its coordinator after calling `willRemoveFromPersistentStoreCoordinator:`.
pub(super) fn remove_custom_store(coordinator: Id, store: Id) -> bool {
    if !state().custom_stores.contains_key(&store) {
        return false;
    }
    runtime::send(store, "willRemoveFromPersistentStoreCoordinator:", &[coordinator]);
    let removed = {
        let mut table = state();
        let removed = table.custom_stores.remove(&store);
        if let Some(known) = table.coordinators.get_mut(&coordinator) {
            let before = known.stores.len();
            known.stores.retain(|&other| other != store);
            if known.stores.len() < before {
                known.custom_store_count = known.custom_store_count.saturating_sub(1);
                if removed
                    .as_ref()
                    .is_some_and(|custom| custom.kind == CustomStoreKind::Incremental)
                {
                    known.incremental_store_count = known.incremental_store_count.saturating_sub(1);
                }
            }
        }
        removed
    };
    drop(removed);
    true
}

// ----- Faulting rows and relationships -----

/// Builds a `Row` and any unfetched relationship fault places for an object in a custom store.
pub(super) fn fill_from_custom_store(context: Id, key: Key) -> Option<(Arc<Row>, BTreeSet<usize>)> {
    let (store, kind, model, shape_place) = {
        let table = state();
        let identity = table.identity(key);
        let custom = table.custom_stores.get(&identity.store)?;
        let shape_place = custom.model.place_of(identity.entity)?;
        (identity.store, custom.kind, custom.model.clone(), shape_place)
    };
    let object_id = names::name_of(key);
    match kind {
        CustomStoreKind::Atomic => fill_from_atomic_store(store, object_id, &model, shape_place),
        CustomStoreKind::Incremental => fill_from_incremental_store(store, context, object_id, &model, shape_place),
        CustomStoreKind::Other => None,
    }
}

fn fill_from_atomic_store(
    store: Id,
    object_id: Id,
    model: &Model,
    shape_place: usize,
) -> Option<(Arc<Row>, BTreeSet<usize>)> {
    let node = runtime::send(store, "cacheNodeForObjectID:", &[object_id]);
    if node == 0 {
        return None;
    }
    let shape = &model.shapes[shape_place];
    let null = runtime::send(runtime::class_named("NSNull"), "null", &[]);
    let mut cells = Vec::with_capacity(shape.fields.len());
    for field in &shape.fields {
        if !field.saved() {
            cells.push(Cell::Nothing);
            continue;
        }
        let value = runtime::send(node, "valueForKey:", &[text(&field.name)]);
        let cell = match &field.sort {
            Sort::Attribute { kind, .. } => {
                if value == 0 || value == null {
                    Cell::Nothing
                } else {
                    taken(value, *kind)
                }
            }
            Sort::Link(link) if !link.many => atomic_target_key(value, null).map_or(Cell::Nothing, Cell::One),
            Sort::Link(_) => {
                let target_keys: Vec<Key> = relations::members(value)
                    .into_iter()
                    .filter_map(|item| atomic_target_key(item, null))
                    .collect();
                Cell::Many(Arc::new(target_keys))
            }
            Sort::Search => Cell::Nothing,
        };
        cells.push(cell);
    }
    Some((
        Arc::new(Row {
            shape: shape_place,
            version: 1,
            cells,
        }),
        BTreeSet::new(),
    ))
}

fn atomic_target_key(value: Id, null: Id) -> Option<Key> {
    if value == 0 || value == null {
        return None;
    }
    let object_id = if runtime::is_kind_of(value, runtime::class_named("NSAtomicStoreCacheNode")) {
        runtime::send(value, "objectID", &[])
    } else {
        value
    };
    let key = names::key_of(object_id);
    (key != 0).then_some(key)
}

fn fill_from_incremental_store(
    store: Id,
    context: Id,
    object_id: Id,
    model: &Model,
    shape_place: usize,
) -> Option<(Arc<Row>, BTreeSet<usize>)> {
    let mut problem: Id = 0;
    let node = runtime::send(
        store,
        "newValuesForObjectWithID:withContext:error:",
        &[object_id, context, std::ptr::addr_of_mut!(problem) as usize],
    );
    if node == 0 {
        return None;
    }
    let shape = &model.shapes[shape_place];
    let version = runtime::send(node, "version", &[]) as i64;
    let null = runtime::send(runtime::class_named("NSNull"), "null", &[]);
    let mut cells = Vec::with_capacity(shape.fields.len());
    let mut relationship_faults = BTreeSet::new();
    for (place, field) in shape.fields.iter().enumerate() {
        if !field.saved() {
            cells.push(Cell::Nothing);
            continue;
        }
        match &field.sort {
            Sort::Attribute { kind, .. } => {
                let value = runtime::send(node, "valueForPropertyDescription:", &[field.property]);
                cells.push(if value == 0 || value == null {
                    Cell::Nothing
                } else {
                    taken(value, *kind)
                });
            }
            Sort::Link(link) if !link.many => {
                let value = runtime::send(node, "valueForPropertyDescription:", &[field.property]);
                if value == 0 {
                    relationship_faults.insert(place);
                    cells.push(Cell::Nothing);
                } else if value == null {
                    cells.push(Cell::Nothing);
                } else {
                    let target_key = names::key_of(value);
                    cells.push(if target_key != 0 {
                        Cell::One(target_key)
                    } else {
                        Cell::Nothing
                    });
                }
            }
            Sort::Link(_) => {
                relationship_faults.insert(place);
                cells.push(Cell::Many(Arc::default()));
            }
            Sort::Search => cells.push(Cell::Nothing),
        }
    }
    counted::release(node);
    Some((
        Arc::new(Row {
            shape: shape_place,
            version,
            cells,
        }),
        relationship_faults,
    ))
}

/// Fulfills one unfetched relationship fault on `object` if it is currently faulted.
pub(super) fn fill_relationship_on_object(object: Id, place: usize) {
    let info = {
        let table = state();
        let Some(held) = table.objects.get(&object) else {
            return;
        };
        if !held.relationship_faults.contains(&place) {
            return;
        }
        let field = &held.shape().fields[place];
        let is_many = field.link().is_some_and(|link| link.many);
        (held.context, held.key, field.property, is_many)
    };
    let (context, key, property, is_many) = info;
    let Some(cell) = fulfill_relationship_fault(context, key, property, is_many) else {
        return;
    };
    let old = {
        let mut table = state();
        let Some(held) = table.objects.get_mut(&object) else {
            return;
        };
        held.relationship_faults.remove(&place);
        let filled = held.shape().filled(place, &cell);
        if let Some(saved) = &mut held.saved {
            let mut updated_row = (**saved).clone();
            if let Some(slot) = updated_row.cells.get_mut(place) {
                *slot = cell;
            }
            held.saved = Some(Arc::new(updated_row));
        }
        std::mem::replace(&mut held.values[place], filled)
    };
    drop(old);
}

fn fulfill_relationship_fault(context: Id, key: Key, property: Id, is_many: bool) -> Option<Cell> {
    let store = {
        let table = state();
        let identity = table.identity(key);
        let custom = table.custom_stores.get(&identity.store)?;
        if custom.kind != CustomStoreKind::Incremental {
            return None;
        }
        identity.store
    };
    let object_id = names::name_of(key);
    let mut problem: Id = 0;
    let answer = runtime::send(
        store,
        "newValueForRelationship:forObjectWithID:withContext:error:",
        &[property, object_id, context, std::ptr::addr_of_mut!(problem) as usize],
    );
    if answer == 0 {
        return Some(if is_many {
            Cell::Many(Arc::default())
        } else {
            Cell::Nothing
        });
    }
    let null = runtime::send(runtime::class_named("NSNull"), "null", &[]);
    let cell = if is_many {
        let keys: Vec<Key> = relations::members(answer)
            .into_iter()
            .map(names::key_of)
            .filter(|&target| target != 0)
            .collect();
        Cell::Many(Arc::new(keys))
    } else if answer == null {
        Cell::Nothing
    } else {
        let target = names::key_of(answer);
        if target != 0 {
            Cell::One(target)
        } else {
            Cell::Nothing
        }
    };
    counted::release(answer);
    Some(cell)
}

// ----- Fetching -----

/// Candidate keys from all `NSAtomicStore` instances matching `kin` and configuration.
pub(super) fn atomic_candidates(coordinator: Id, kin: &[usize], only_in: &[Id]) -> Vec<Key> {
    let atomic_stores: Vec<(Id, Arc<Model>)> = {
        let table = state();
        let Some(known) = table.coordinators.get(&coordinator) else {
            return Vec::new();
        };
        if known.custom_store_count == 0 {
            return Vec::new();
        }
        known
            .stores
            .iter()
            .filter(|store| only_in.is_empty() || only_in.contains(store))
            .filter_map(|&store| {
                let custom = table.custom_stores.get(&store)?;
                let config_matches = custom
                    .only
                    .as_ref()
                    .is_none_or(|only| kin.iter().any(|place| only.contains(place)));
                (custom.kind == CustomStoreKind::Atomic && config_matches).then(|| (store, custom.model.clone()))
            })
            .collect()
    };
    let mut keys = Vec::new();
    for (store, model) in atomic_stores {
        let nodes = runtime::send(store, "cacheNodes", &[]);
        for node in relations::members(nodes) {
            let object_id = runtime::send(node, "objectID", &[]);
            let key = names::key_of(object_id);
            if key == 0 {
                continue;
            }
            let entity = state().identity(key).entity;
            if let Some(place) = model.place_of(entity) {
                if kin.contains(&place) {
                    keys.push(key);
                }
            }
        }
    }
    keys
}

/// Returns all `NSIncrementalStore` instances among the affected stores matching `kin` configuration.
pub(super) fn incremental_stores_for(coordinator: Id, kin: &[usize], only_in: &[Id]) -> Vec<Id> {
    let table = state();
    let Some(known) = table.coordinators.get(&coordinator) else {
        return Vec::new();
    };
    if known.incremental_store_count == 0 {
        return Vec::new();
    }
    known
        .stores
        .iter()
        .copied()
        .filter(|store| only_in.is_empty() || only_in.contains(store))
        .filter(|store| {
            table.custom_stores.get(store).is_some_and(|custom| {
                custom.kind == CustomStoreKind::Incremental
                    && custom
                        .only
                        .as_ref()
                        .is_none_or(|only| kin.iter().any(|place| only.contains(place)))
            })
        })
        .collect()
}

/// Executes an `NSFetchRequest` against one or more `NSIncrementalStore` instances and returns raw items.
pub(super) fn query_incremental_stores(context: Id, request: Id, incremental: &[Id]) -> Result<(Vec<Id>, i64), Id> {
    let result_type = runtime::send(request, "resultType", &[]);
    let mut combined: Vec<Id> = Vec::new();
    let mut total_count: i64 = 0;
    for &store in incremental {
        let mut problem: Id = 0;
        let store_result = runtime::send(
            store,
            "executeRequest:withContext:error:",
            &[request, context, std::ptr::addr_of_mut!(problem) as usize],
        );
        if store_result == 0 {
            return Err(if problem != 0 {
                problem
            } else {
                failure(
                    errors::FILE_CANNOT_BE_READ,
                    "The incremental store failed to execute the fetch request.",
                    &[],
                )
            });
        }
        let items = collections::array_items(store_result);
        if result_type == COUNT_RESULT {
            if let Some(&first) = items.first() {
                total_count += collections::number_as_i64(first);
            }
        } else {
            combined.extend(items);
        }
    }
    Ok((combined, total_count))
}
