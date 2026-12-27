//! `NSMigrationManager`: orchestrates store-to-store migrations through `NSEntityMigrationPolicy`.
//!
//! Used by `super::{register, store_migration}`. Uses `super::{coordinators, errors, mapping,
//! migration_policy, relations, store_migration}`, `core_data::{collections, string}`,
//! `shared::{counted, described, object, properties}` and `apple_objects::runtime`.
//!
//! Main parts, in order: tables and manager state, `register`, migration execution pipeline with
//! atomic temp-file swap, three-pass policy runner, and association/cancellation methods.

use std::collections::HashMap;
use std::sync::{Mutex, PoisonError};

use super::coordinators::path_of;
use super::errors::{self, failure, give};
use super::mapping::{is_inferred_mapping_model, MAPPING_ADD, MAPPING_REMOVE};
use super::migration_policy::{call_policy_step, collect_instances, fetch_source_instances, instantiate_policy};
use super::{store_files, store_migration};
use crate::apple::core_data::{collections, string};
use crate::apple::shared::counted;
use crate::apple::shared::described::Kind::{Flag, Strong};
use crate::apple::shared::described::{describe, Described, BARE};
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::{property_get, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};

const TABLE: &[Described] = &[Described {
    name: "NSMigrationManager",
    properties: &[
        ("sourceModel", Strong),
        ("destinationModel", Strong),
        ("mappingModel", Strong),
        ("sourceContext", Strong),
        ("destinationContext", Strong),
        ("currentEntityMapping", Strong),
        ("userInfo", Strong),
        ("usesStoreSpecificMigrationManager", Flag(false)),
    ],
    ..BARE
}];

#[derive(Default)]
struct ManagerState {
    associations: HashMap<String, Vec<(Id, Id)>>,
    progress: f32,
    cancelled: bool,
    cancel_error: Id,
}

static MANAGERS: Mutex<Option<HashMap<Id, ManagerState>>> = Mutex::new(None);

/// Registers `NSMigrationManager`.
pub(super) fn register() {
    describe(TABLE);
    let manager = runtime::class_named("NSMigrationManager");
    methods(
        manager,
        &[
            ("initWithSourceModel:destinationModel:", manager_init as usize),
            (
                "migrateStoreFromURL:type:options:withMappingModel:toDestinationURL:destinationType:destinationOptions:error:",
                manager_migrate as usize,
            ),
            (
                "associateSourceInstance:withDestinationInstance:forEntityMapping:",
                manager_associate as usize,
            ),
            (
                "destinationInstancesForEntityMappingNamed:sourceInstances:",
                manager_destination_instances as usize,
            ),
            (
                "sourceInstancesForEntityMappingNamed:destinationInstances:",
                manager_source_instances as usize,
            ),
            ("sourceEntityForEntityMapping:", manager_source_entity as usize),
            ("destinationEntityForEntityMapping:", manager_destination_entity as usize),
            ("migrationProgress", manager_progress as usize),
            ("cancelMigrationWithError:", manager_cancel as usize),
            ("reset", manager_reset as usize),
        ],
    );
    runtime::on_object_finished(manager_finished);
}

fn text(words: &str) -> Id {
    counted::autorelease(string::make(words))
}

fn items(list: Id) -> Vec<Id> {
    if list == 0 {
        Vec::new()
    } else {
        collections::array_items(list)
    }
}

fn array(list: &[Id]) -> Id {
    counted::autorelease(collections::array_from(list))
}

fn manager_finished(object: Id) {
    let removed = {
        let mut table = MANAGERS.lock().unwrap_or_else(PoisonError::into_inner);
        table.as_mut().and_then(|map| map.remove(&object))
    };
    if let Some(state) = removed {
        release_manager_state(state);
    }
}

fn release_manager_state(state: ManagerState) {
    for pairs in state.associations.into_values() {
        for (source, destination) in pairs {
            counted::release(source);
            counted::release(destination);
        }
    }
    if state.cancel_error != 0 {
        counted::release(state.cancel_error);
    }
}

fn set_progress(manager: Id, progress: f32) {
    let mut table = MANAGERS.lock().unwrap_or_else(PoisonError::into_inner);
    table
        .get_or_insert_with(HashMap::new)
        .entry(manager)
        .or_default()
        .progress = progress;
}

fn cancel_error_of(manager: Id) -> Option<Id> {
    let table = MANAGERS.lock().unwrap_or_else(PoisonError::into_inner);
    let state = table.as_ref()?.get(&manager)?;
    if !state.cancelled {
        return None;
    }
    let error = state.cancel_error;
    if error != 0 {
        counted::keep(error);
        Some(counted::autorelease(error))
    } else {
        Some(failure(
            errors::MIGRATION_CANCELLED,
            "The migration was cancelled.",
            &[],
        ))
    }
}

// ----- Migration pipeline -----

extern "C" fn manager_init(this: Id, _: Sel, source_model: Id, destination_model: Id) -> Id {
    runtime::send(this, "setSourceModel:", &[source_model]);
    runtime::send(this, "setDestinationModel:", &[destination_model]);
    MANAGERS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get_or_insert_with(HashMap::new)
        .insert(this, ManagerState::default());
    this
}

#[allow(clippy::too_many_arguments)]
extern "C" fn manager_migrate(
    this: Id,
    _: Sel,
    source_url: Id,
    source_type: Id,
    source_options: Id,
    mapping_model: Id,
    destination_url: Id,
    destination_type: Id,
    destination_options: Id,
    error: *mut Id,
) -> bool {
    match run_migration(
        this,
        source_url,
        source_type,
        source_options,
        mapping_model,
        destination_url,
        destination_type,
        destination_options,
    ) {
        Ok(()) => true,
        Err(problem) => {
            give(error, problem);
            false
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn run_migration(
    manager: Id,
    source_url: Id,
    source_type: Id,
    source_options: Id,
    mapping_model: Id,
    destination_url: Id,
    destination_type: Id,
    destination_options: Id,
) -> Result<(), Id> {
    manager_reset(manager, 0 as Sel);
    let source_model = runtime::send(manager, "sourceModel", &[]);
    let destination_model = runtime::send(manager, "destinationModel", &[]);
    if source_model == 0 || destination_model == 0 || mapping_model == 0 {
        return Err(failure(
            errors::MIGRATION_FAILED,
            "Source model, destination model, and mapping model are required for migration.",
            &[],
        ));
    }
    runtime::send(manager, "setMappingModel:", &[mapping_model]);

    let source_path = path_of(source_url);
    let destination_path = path_of(destination_url);
    let source_type_name = if source_type == 0 {
        "SQLite".to_string()
    } else {
        string::get(source_type)
    };
    let destination_type_name = if destination_type == 0 {
        "SQLite".to_string()
    } else {
        string::get(destination_type)
    };
    // With an inferred mapping model between two SQLite stores, Apple migrates directly in SQL
    // without running entity migration policy overrides or custom value expressions.
    if is_inferred_mapping_model(mapping_model)
        && source_type_name == "SQLite"
        && destination_type_name == "SQLite"
        && !source_path.is_empty()
        && !destination_path.is_empty()
    {
        store_migration::migrate_sqlite_lightweight(
            &source_path,
            &destination_path,
            destination_model,
            destination_options,
        )?;
        set_progress(manager, 1.0);
        return Ok(());
    }
    let use_temp_file = !destination_path.is_empty() && destination_type_name != "InMemory";
    let temp_path = if use_temp_file {
        store_files::temp_path_beside(&destination_path)
    } else {
        destination_path.clone()
    };
    let temp_url = if use_temp_file {
        runtime::send(runtime::class_named("NSURL"), "fileURLWithPath:", &[text(&temp_path)])
    } else {
        destination_url
    };

    let source_coordinator = new_coordinator(source_model);
    let mut problem: Id = 0;
    let source_store = runtime::send(
        source_coordinator,
        "addPersistentStoreWithType:configuration:URL:options:error:",
        &[
            source_type,
            0,
            source_url,
            source_options,
            std::ptr::addr_of_mut!(problem) as usize,
        ],
    );
    if source_store == 0 {
        return Err(if problem != 0 {
            problem
        } else {
            failure(
                errors::MIGRATION_SOURCE_STORE,
                &format!("Could not open source store at {source_path}."),
                &[],
            )
        });
    }

    let destination_coordinator = new_coordinator(destination_model);
    let mut destination_error: Id = 0;
    let destination_store = runtime::send(
        destination_coordinator,
        "addPersistentStoreWithType:configuration:URL:options:error:",
        &[
            destination_type,
            0,
            temp_url,
            destination_options,
            std::ptr::addr_of_mut!(destination_error) as usize,
        ],
    );
    if destination_store == 0 {
        runtime::send(source_coordinator, "removePersistentStore:error:", &[source_store, 0]);
        if use_temp_file {
            store_files::remove_store_files(&temp_path);
        }
        return Err(if destination_error != 0 {
            destination_error
        } else {
            failure(
                errors::MIGRATION_DESTINATION_STORE,
                &format!("Could not create destination store at {destination_path}."),
                &[],
            )
        });
    }

    let source_context = new_context(source_coordinator);
    let destination_context = new_context(destination_coordinator);
    runtime::send(manager, "setSourceContext:", &[source_context]);
    runtime::send(manager, "setDestinationContext:", &[destination_context]);

    let result = execute_passes(manager, source_context, mapping_model);
    if let Err(problem) = result {
        runtime::send(source_coordinator, "removePersistentStore:error:", &[source_store, 0]);
        runtime::send(
            destination_coordinator,
            "removePersistentStore:error:",
            &[destination_store, 0],
        );
        if use_temp_file {
            store_files::remove_store_files(&temp_path);
        }
        return Err(problem);
    }

    let mut save_error: Id = 0;
    let saved = runtime::send(
        destination_context,
        "save:",
        &[std::ptr::addr_of_mut!(save_error) as usize],
    ) & 0xFF
        != 0;
    runtime::send(source_coordinator, "removePersistentStore:error:", &[source_store, 0]);
    runtime::send(
        destination_coordinator,
        "removePersistentStore:error:",
        &[destination_store, 0],
    );
    if !saved {
        if use_temp_file {
            store_files::remove_store_files(&temp_path);
        }
        return Err(if save_error != 0 {
            save_error
        } else {
            failure(
                errors::MIGRATION_DESTINATION_STORE,
                "Could not save migrated destination context.",
                &[],
            )
        });
    }
    if use_temp_file {
        if let Err(problem) = store_files::atomic_replace_store(&temp_path, &destination_path) {
            store_files::remove_store_files(&temp_path);
            return Err(problem);
        }
        store_files::remove_store_files(&temp_path);
    }
    set_progress(manager, 1.0);
    Ok(())
}

fn execute_passes(manager: Id, source_context: Id, mapping_model: Id) -> Result<(), Id> {
    let entity_mappings = items(runtime::send(mapping_model, "entityMappings", &[]));
    let policies: Vec<Id> = entity_mappings
        .iter()
        .map(|&mapping| instantiate_policy(mapping))
        .collect();
    let total = entity_mappings.len().max(1) as f32;

    for (index, (&mapping, &policy)) in entity_mappings.iter().zip(&policies).enumerate() {
        if let Some(error) = cancel_error_of(manager) {
            return Err(error);
        }
        runtime::send(manager, "setCurrentEntityMapping:", &[mapping]);
        call_policy_step(policy, "beginEntityMapping:manager:error:", &[mapping, manager])?;
        let mapping_type = runtime::send(mapping, "mappingType", &[]);
        if mapping_type != MAPPING_ADD && mapping_type != MAPPING_REMOVE {
            let source_objects = fetch_source_instances(manager, source_context, mapping, policy, &entity_mappings)?;
            for source_object in source_objects {
                if let Some(error) = cancel_error_of(manager) {
                    return Err(error);
                }
                call_policy_step(
                    policy,
                    "createDestinationInstancesForSourceInstance:entityMapping:manager:error:",
                    &[source_object, mapping, manager],
                )?;
            }
        }
        call_policy_step(
            policy,
            "endInstanceCreationForEntityMapping:manager:error:",
            &[mapping, manager],
        )?;
        set_progress(manager, 0.5 * ((index + 1) as f32 / total));
    }

    for (index, (&mapping, &policy)) in entity_mappings.iter().zip(&policies).enumerate() {
        if let Some(error) = cancel_error_of(manager) {
            return Err(error);
        }
        runtime::send(manager, "setCurrentEntityMapping:", &[mapping]);
        let mapping_name = string::get(runtime::send(mapping, "name", &[]));
        for destination_object in associated_destinations(manager, &mapping_name) {
            if let Some(error) = cancel_error_of(manager) {
                return Err(error);
            }
            call_policy_step(
                policy,
                "createRelationshipsForDestinationInstance:entityMapping:manager:error:",
                &[destination_object, mapping, manager],
            )?;
        }
        call_policy_step(
            policy,
            "endRelationshipCreationForEntityMapping:manager:error:",
            &[mapping, manager],
        )?;
        set_progress(manager, 0.5 + 0.35 * ((index + 1) as f32 / total));
    }

    for (index, (&mapping, &policy)) in entity_mappings.iter().zip(&policies).enumerate() {
        if let Some(error) = cancel_error_of(manager) {
            return Err(error);
        }
        runtime::send(manager, "setCurrentEntityMapping:", &[mapping]);
        call_policy_step(
            policy,
            "performCustomValidationForEntityMapping:manager:error:",
            &[mapping, manager],
        )?;
        call_policy_step(policy, "endEntityMapping:manager:error:", &[mapping, manager])?;
        set_progress(manager, 0.85 + 0.1 * ((index + 1) as f32 / total));
    }
    runtime::send(manager, "setCurrentEntityMapping:", &[0]);
    Ok(())
}

fn new_coordinator(model: Id) -> Id {
    let allocated = runtime::send(runtime::class_named("NSPersistentStoreCoordinator"), "alloc", &[]);
    counted::autorelease(runtime::send(allocated, "initWithManagedObjectModel:", &[model]))
}

fn new_context(coordinator: Id) -> Id {
    let allocated = runtime::send(runtime::class_named("NSManagedObjectContext"), "alloc", &[]);
    let context = counted::autorelease(runtime::send(allocated, "initWithConcurrencyType:", &[0]));
    runtime::send(context, "setPersistentStoreCoordinator:", &[coordinator]);
    context
}

// ----- Associations, progress, cancellation, reset -----

extern "C" fn manager_associate(this: Id, _: Sel, source: Id, destination: Id, mapping: Id) {
    if source == 0 || destination == 0 || mapping == 0 {
        return;
    }
    let name = runtime::send(mapping, "name", &[]);
    if name == 0 {
        return;
    }
    let key = string::get(name);
    counted::keep(source);
    counted::keep(destination);
    let mut table = MANAGERS.lock().unwrap_or_else(PoisonError::into_inner);
    table
        .get_or_insert_with(HashMap::new)
        .entry(this)
        .or_default()
        .associations
        .entry(key)
        .or_default()
        .push((source, destination));
}

fn associated_destinations(manager: Id, mapping_name: &str) -> Vec<Id> {
    let table = MANAGERS.lock().unwrap_or_else(PoisonError::into_inner);
    let Some(state) = table.as_ref().and_then(|map| map.get(&manager)) else {
        return Vec::new();
    };
    let mut seen = Vec::new();
    if let Some(pairs) = state.associations.get(mapping_name) {
        for &(_, destination) in pairs {
            if !seen.contains(&destination) {
                seen.push(destination);
            }
        }
    }
    seen
}

fn lookup_associated(manager: Id, mapping_name: Id, instances: Id, forward: bool) -> Id {
    let null = runtime::send(runtime::class_named("NSNull"), "null", &[]);
    let wanted = collect_instances(instances, null);
    let name = (mapping_name != 0).then(|| string::get(mapping_name));
    let results: Vec<Id> = {
        let table = MANAGERS.lock().unwrap_or_else(PoisonError::into_inner);
        let Some(state) = table.as_ref().and_then(|map| map.get(&manager)) else {
            return array(&[]);
        };
        let mut found = Vec::new();
        let buckets: Vec<&Vec<(Id, Id)>> = match &name {
            Some(key) => state.associations.get(key).into_iter().collect(),
            None => state.associations.values().collect(),
        };
        for target in &wanted {
            for pairs in &buckets {
                for &(source, destination) in *pairs {
                    let (matched, result) = if forward {
                        (source == *target, destination)
                    } else {
                        (destination == *target, source)
                    };
                    if matched && !found.contains(&result) {
                        found.push(result);
                    }
                }
            }
        }
        found
    };
    array(&results)
}

extern "C" fn manager_destination_instances(this: Id, _: Sel, mapping_name: Id, source_instances: Id) -> Id {
    lookup_associated(this, mapping_name, source_instances, true)
}

extern "C" fn manager_source_instances(this: Id, _: Sel, mapping_name: Id, destination_instances: Id) -> Id {
    lookup_associated(this, mapping_name, destination_instances, false)
}

extern "C" fn manager_source_entity(this: Id, _: Sel, mapping: Id) -> Id {
    let source_model = runtime::send(this, "sourceModel", &[]);
    let name = runtime::send(mapping, "sourceEntityName", &[]);
    if source_model == 0 || name == 0 {
        return 0;
    }
    collections::dictionary_get(runtime::send(source_model, "entitiesByName", &[]), name)
}

extern "C" fn manager_destination_entity(this: Id, _: Sel, mapping: Id) -> Id {
    let destination_model = runtime::send(this, "destinationModel", &[]);
    let name = runtime::send(mapping, "destinationEntityName", &[]);
    if destination_model == 0 || name == 0 {
        return 0;
    }
    collections::dictionary_get(runtime::send(destination_model, "entitiesByName", &[]), name)
}

extern "C" fn manager_progress(this: Id, _: Sel) -> f32 {
    let table = MANAGERS.lock().unwrap_or_else(PoisonError::into_inner);
    table
        .as_ref()
        .and_then(|map| map.get(&this))
        .map_or(0.0, |state| state.progress)
}

extern "C" fn manager_cancel(this: Id, _: Sel, error: Id) {
    let previous = {
        let mut table = MANAGERS.lock().unwrap_or_else(PoisonError::into_inner);
        let entry = table.get_or_insert_with(HashMap::new).entry(this).or_default();
        entry.cancelled = true;
        if error != 0 {
            counted::keep(error);
        }
        std::mem::replace(&mut entry.cancel_error, error)
    };
    if previous != 0 {
        counted::release(previous);
    }
}

extern "C" fn manager_reset(this: Id, _: Sel) {
    let previous = {
        let mut table = MANAGERS.lock().unwrap_or_else(PoisonError::into_inner);
        table
            .get_or_insert_with(HashMap::new)
            .insert(this, ManagerState::default())
    };
    if let Some(state) = previous {
        release_manager_state(state);
    }
    property_set_object(this, "sourceContext", 0);
    property_set_object(this, "destinationContext", 0);
    property_set_object(this, "currentEntityMapping", 0);
    let _ = property_get(this, "userInfo");
}
