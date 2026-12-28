//! Automatic store migration orchestration and atomic store-file replacement helpers.
//!
//! Used by `super::{coordinators, migration, staged_migration, stores}`. Uses `super::{
//! custom_store_work, database, errors, mapping_inference, models, names, relations, sharing,
//! sqlite_file, staged_migration, state, stores, whole_file}`, `core_data::{collections, plist,
//! string}`, `shared::counted`, and `apple_objects::runtime`.
//!
//! Main parts, in order: `migrate_persistent_store`, `migrate_sqlite_lightweight`,
//! `migrate_before_open`, staged and single-step migration runners, metadata helpers, and durable
//! SQLite backup/atomic-replace file helpers.

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::{Arc, PoisonError};

use super::database::Loaded;
use super::errors::{self, database_failure, failure};
use super::shapes::Model;
use super::state::{state, Cell, CustomStoreKind, Key, Place, Row, StoreKind};
use super::store_files::{atomic_replace_store, copy_store_files, remove_store_files, sync_file, temp_path_beside};
use super::{
    coordinators, custom_store_work, database, mapping_inference, models, names, relations, sharing, sqlite_file,
    staged_migration, stores, whole_file,
};
use crate::apple::core_data::plist::Value;
use crate::apple::core_data::{collections, string};
use crate::apple::shared::counted;
use crate::apple_objects::runtime::{self, Id, Sel};

/// Copies a store attached to `coordinator` into a new store at `url`, preserving object identities.
pub(super) fn migrate_persistent_store(
    coordinator: Id,
    store: Id,
    url: Id,
    options: Id,
    type_name: Id,
) -> Result<Id, Id> {
    let destination_type = if type_name == 0 {
        "SQLite".to_string()
    } else {
        string::get(type_name)
    };
    let Some(destination_kind) = coordinators::kind_of(&destination_type) else {
        return Err(failure(
            if custom_store_work::custom_class_for(&destination_type).is_some() {
                errors::UNSUPPORTED_FEATURE
            } else {
                errors::UNKNOWN_STORE_TYPE
            },
            &format!("Cannot migrate store to unsupported store type “{destination_type}”."),
            &[],
        ));
    };
    let destination_path = coordinators::path_of(url);
    if destination_path.is_empty() && destination_kind != StoreKind::Memory {
        return Err(failure(
            errors::NO_SUCH_FILE,
            "The destination store has no address.",
            &[],
        ));
    }

    let (attached, model_object, source_kind) = {
        let table = state();
        let known = table.coordinators.get(&coordinator);
        let attached = known.is_some_and(|coordinator_state| coordinator_state.stores.contains(&store));
        let model_object = known.map_or(0, |coordinator_state| coordinator_state.model);
        let source_kind = if table.stores.contains_key(&store) {
            Some(None)
        } else {
            table.custom_stores.get(&store).map(|custom| Some(custom.kind))
        };
        (attached, model_object, source_kind)
    };
    if store == 0 || !attached {
        return Err(failure(
            errors::CANNOT_SAVE,
            "The persistent store is not attached to this coordinator.",
            &[],
        ));
    }

    let (mut loaded, existing_keys, shapes, only) = match source_kind {
        Some(None) => collect_builtin_snapshot(store)?,
        Some(Some(CustomStoreKind::Atomic)) => collect_atomic_snapshot(store)?,
        Some(Some(_)) => {
            return Err(failure(
                errors::UNSUPPORTED_FEATURE,
                "Migrating from this custom persistent store type is not supported.",
                &[],
            ));
        }
        None => {
            return Err(failure(
                errors::CANNOT_SAVE,
                "The source persistent store is no longer open.",
                &[],
            ));
        }
    };

    let uuid = new_uuid_string();
    let hashes = models::hashes(model_object);
    let checksum = string::get(runtime::send(model_object, "versionChecksum", &[]));
    loaded.uuid = uuid.clone();
    set_metadata_entry(
        &mut loaded.metadata,
        "NSStoreModelVersionHashes",
        Value::Dict(hashes.clone()),
    );
    if !checksum.is_empty() {
        set_metadata_entry(
            &mut loaded.metadata,
            "NSStoreModelVersionChecksumKey",
            Value::String(checksum.clone()),
        );
    }
    set_metadata_entry(
        &mut loaded.metadata,
        "NSStoreType",
        Value::String(destination_type.clone()),
    );
    set_metadata_entry(&mut loaded.metadata, "NSStoreUUID", Value::String(uuid.clone()));

    let configuration = runtime::send(store, "configurationName", &[]);
    let settings = coordinators::settings(options);
    let is_file_backed = destination_kind != StoreKind::Memory && !destination_path.is_empty();
    if is_file_backed {
        let staged_path = temp_path_beside(&destination_path);
        let stage_result = match destination_kind {
            StoreKind::Database => stores::write_loaded_database(&staged_path, &shapes, &loaded, &settings, false)
                .map_err(|trouble| database_failure(&trouble, &destination_path)),
            StoreKind::Whole => {
                let bytes = whole_file::write_loaded(&shapes, &loaded);
                std::fs::write(&staged_path, &bytes)
                    .and_then(|()| sync_file(&staged_path))
                    .map_err(|problem| {
                        failure(
                            errors::CANNOT_SAVE,
                            &format!("The migrated store could not be written: {problem}"),
                            &[],
                        )
                    })
            }
            StoreKind::Memory => Ok(()),
        };
        if let Err(problem) = stage_result {
            remove_store_files(&staged_path);
            return Err(problem);
        }
        if let Err(problem) = atomic_replace_store(&staged_path, &destination_path) {
            remove_store_files(&staged_path);
            return Err(problem);
        }
        remove_store_files(&staged_path);
    }

    let final_store = runtime::send(runtime::class_named("NSPersistentStore"), "alloc", &[]);
    let final_store = runtime::send(final_store, "init", &[]);
    let memory_loaded = (destination_kind == StoreKind::Memory).then_some(loaded);
    let wish = stores::Wish {
        kind: destination_kind,
        type_name: destination_type,
        path: destination_path,
        read_only: coordinators::is_on(options, "NSReadOnlyPersistentStoreOption"),
        may_renew: false,
        settings,
        only,
        model: shapes,
        hashes,
        checksum,
        uuid,
        history_tracking: coordinators::is_on(options, "NSPersistentHistoryTrackingKey"),
        remote_notifications: coordinators::is_on(options, "NSPersistentStoreRemoteChangeNotificationOptionKey"),
    };
    if let Err(problem) = stores::open_rebound(final_store, wish, memory_loaded, &existing_keys) {
        counted::release(final_store);
        return Err(problem);
    }
    coordinators::attach_store(coordinator, final_store, configuration, url, options);
    coordinators::remove_store(coordinator, 0 as Sel, store, std::ptr::null_mut());
    Ok(final_store)
}

fn collect_builtin_snapshot(
    store: Id,
) -> Result<(Loaded, HashMap<Place, Key>, Arc<Model>, Option<HashSet<usize>>), Id> {
    sharing::catch_up(store);
    let table = state();
    let Some(old) = table.stores.get(&store) else {
        return Err(failure(errors::CANNOT_SAVE, "The source store is no longer open.", &[]));
    };
    let mut entries: Vec<(Place, Key, Row)> = old
        .rows
        .iter()
        .map(|(&place, (key, row))| (place, *key, (**row).clone()))
        .collect();
    let key_to_index: HashMap<Key, Key> = entries
        .iter()
        .enumerate()
        .map(|(index, (_, key, _))| (*key, index as Key + 1))
        .collect();
    let mut existing_keys = HashMap::with_capacity(entries.len());
    let mut rows = Vec::with_capacity(entries.len());
    for (place, key, mut row) in entries.drain(..) {
        for cell in &mut row.cells {
            match cell {
                Cell::One(other) => {
                    *cell = key_to_index.get(other).copied().map_or(Cell::Nothing, Cell::One);
                }
                Cell::Many(list) => {
                    let mapped: Vec<Key> = list
                        .iter()
                        .filter_map(|other| key_to_index.get(other).copied())
                        .collect();
                    *cell = Cell::Many(Arc::new(mapped));
                }
                _ => {}
            }
        }
        existing_keys.insert(place, key);
        rows.push((place, row));
    }
    let loaded = Loaded {
        rows,
        highest: old.highest.clone(),
        uuid: old.uuid.clone(),
        metadata: old.metadata.clone(),
    };
    Ok((loaded, existing_keys, old.model.clone(), old.only.clone()))
}

fn collect_atomic_snapshot(store: Id) -> Result<(Loaded, HashMap<Place, Key>, Arc<Model>, Option<HashSet<usize>>), Id> {
    let (model, only, uuid) = {
        let table = state();
        let Some(custom) = table.custom_stores.get(&store) else {
            return Err(failure(errors::CANNOT_SAVE, "The atomic store is no longer open.", &[]));
        };
        (custom.model.clone(), custom.only.clone(), custom.uuid.clone())
    };
    let nodes = runtime::send(store, "cacheNodes", &[]);
    let mut raw_entries: Vec<(Key, Row)> = Vec::new();
    for node in relations::members(nodes) {
        let object_id = runtime::send(node, "objectID", &[]);
        let key = names::key_of(object_id);
        if key == 0 {
            continue;
        }
        if let Some((row, _)) = custom_store_work::fill_from_custom_store(0, key) {
            raw_entries.push((key, (*row).clone()));
        }
    }
    let key_to_index: HashMap<Key, Key> = raw_entries
        .iter()
        .enumerate()
        .map(|(index, (key, _))| (*key, index as Key + 1))
        .collect();
    let mut highest: HashMap<usize, i64> = HashMap::new();
    let mut existing_keys = HashMap::with_capacity(raw_entries.len());
    let mut rows = Vec::with_capacity(raw_entries.len());
    for (key, mut row) in raw_entries {
        let root = model.shapes[row.shape].root;
        let next_number = highest.entry(root).or_insert(0);
        *next_number += 1;
        let place = (root, *next_number);
        for cell in &mut row.cells {
            match cell {
                Cell::One(other) => {
                    *cell = key_to_index.get(other).copied().map_or(Cell::Nothing, Cell::One);
                }
                Cell::Many(list) => {
                    let mapped: Vec<Key> = list
                        .iter()
                        .filter_map(|other| key_to_index.get(other).copied())
                        .collect();
                    *cell = Cell::Many(Arc::new(mapped));
                }
                _ => {}
            }
        }
        existing_keys.insert(place, key);
        rows.push((place, row));
    }
    let loaded = Loaded {
        rows,
        highest,
        uuid,
        metadata: Vec::new(),
    };
    Ok((loaded, existing_keys, model, only))
}

/// Performs lightweight SQLite-to-SQLite migration directly without invoking custom entity policies.
pub(super) fn migrate_sqlite_lightweight(
    source_path: &str,
    destination_path: &str,
    destination_model: Id,
    destination_options: Id,
) -> Result<(), Id> {
    let destination_shapes = models::shapes_of(destination_model);
    let mut loaded = {
        let turn = sharing::turn_for_path(source_path);
        let _guard = turn.lock().unwrap_or_else(PoisonError::into_inner);
        let source_database = sqlite_file::Database::open(source_path, true)
            .map_err(|trouble| database_failure(&trouble, source_path))?;
        database::load(&source_database, &destination_shapes, source_path)
            .map_err(|trouble| database_failure(&trouble, source_path))?
    };
    if loaded.uuid.is_empty() || source_path != destination_path {
        loaded.uuid = new_uuid_string();
    }
    let hashes = models::hashes(destination_model);
    let checksum = string::get(runtime::send(destination_model, "versionChecksum", &[]));
    set_metadata_entry(&mut loaded.metadata, "NSStoreModelVersionHashes", Value::Dict(hashes));
    if !checksum.is_empty() {
        set_metadata_entry(
            &mut loaded.metadata,
            "NSStoreModelVersionChecksumKey",
            Value::String(checksum),
        );
    }
    set_metadata_entry(&mut loaded.metadata, "NSStoreType", Value::String("SQLite".into()));
    set_metadata_entry(&mut loaded.metadata, "NSStoreUUID", Value::String(loaded.uuid.clone()));

    let settings = coordinators::settings(destination_options);
    let temp_path = temp_path_beside(destination_path);
    let same_store = source_path == destination_path;
    if same_store {
        copy_store_files(source_path, &temp_path)?;
    }
    if let Err(trouble) = stores::write_loaded_database(&temp_path, &destination_shapes, &loaded, &settings, same_store)
    {
        remove_store_files(&temp_path);
        return Err(database_failure(&trouble, destination_path));
    }
    if let Err(problem) = atomic_replace_store(&temp_path, destination_path) {
        remove_store_files(&temp_path);
        return Err(problem);
    }
    remove_store_files(&temp_path);
    Ok(())
}

fn text(words: &str) -> Id {
    counted::autorelease(string::make(words))
}

fn new_uuid_string() -> String {
    string::get(runtime::send(
        runtime::send(runtime::class_named("NSUUID"), "UUID", &[]),
        "UUIDString",
        &[],
    ))
}

fn set_metadata_entry(entries: &mut Vec<(String, Value)>, name: &str, value: Value) {
    entries.retain(|(known, _)| known != name);
    entries.push((name.to_string(), value));
}

/// Runs staged or automatic migration on an existing on-disk store before opening it.
pub(super) fn migrate_before_open(
    model: Id,
    type_name: &str,
    configuration: Id,
    url: Id,
    options: Id,
    path: &str,
) -> Result<bool, Id> {
    if path.is_empty() || type_name == "InMemory" || !Path::new(path).exists() {
        return Ok(false);
    }
    let staged_manager = option_value(options, "NSPersistentStoreStagedMigrationManagerOptionKey");
    let auto_migrate = option_is_on(options, "NSMigratePersistentStoresAutomaticallyOption");
    let infer_mapping = option_is_on(options, "NSInferMappingModelAutomaticallyOption");

    let metadata = read_store_metadata_object(type_name, url);
    if metadata == 0 {
        return Ok(false);
    }
    let compatible = runtime::send(
        model,
        "isConfiguration:compatibleWithStoreMetadata:",
        &[configuration, metadata],
    ) & 0xFF
        != 0;
    if compatible {
        return Ok(false);
    }
    // Apple asks a staged manager only when moving to a new model by itself is on.
    if staged_manager != 0 && auto_migrate {
        run_staged_migration(staged_manager, model, type_name, options, path, metadata)?;
        return Ok(true);
    }
    if !auto_migrate {
        return Err(failure(
            errors::WRONG_MODEL,
            "The managed object model version used to open the persistent store is incompatible with the one that was used to create the persistent store.",
            &[("metadata", metadata)],
        ));
    }
    let source_model = runtime::send(
        runtime::class_named("NSManagedObjectModel"),
        "mergedModelFromBundles:forStoreMetadata:",
        &[0, metadata],
    );
    if source_model != 0 {
        let mut mapping_model = runtime::send(
            runtime::class_named("NSMappingModel"),
            "mappingModelFromBundles:forSourceModel:destinationModel:",
            &[0, source_model, model],
        );
        if mapping_model == 0 {
            if !infer_mapping {
                return Err(failure(
                    errors::MISSING_MAPPING_MODEL,
                    "Can't find mapping model for migration.",
                    &[],
                ));
            }
            mapping_model = mapping_inference::infer_mapping_model(source_model, model)?;
        }
        run_one_step_migration(source_model, model, mapping_model, type_name, url, options)?;
        return Ok(true);
    }
    if !infer_mapping {
        return Err(failure(
            errors::MISSING_MAPPING_MODEL,
            "Can't find or infer mapping model for migration.",
            &[],
        ));
    }
    if type_name == "SQLite" {
        return Ok(false);
    }
    Err(failure(
        errors::MISSING_SOURCE_MODEL,
        "Can't find model for source store.",
        &[],
    ))
}

fn run_staged_migration(
    staged_manager: Id,
    target_model: Id,
    type_name: &str,
    options: Id,
    path: &str,
    metadata: Id,
) -> Result<(), Id> {
    let stages = match runtime::send(staged_manager, "stages", &[]) {
        0 => Vec::new(),
        list => collections::array_items(list),
    };
    if stages.is_empty() {
        return Err(failure(
            errors::MIGRATION_FAILED,
            "Staged migration manager has no migration stages.",
            &[],
        ));
    }
    let mut current_checksum = store_checksum(metadata);
    let target_checksum = string::get(runtime::send(target_model, "versionChecksum", &[]));
    // Refused before anything is copied or written.
    if staged_migration::goes_backwards(&stages, &current_checksum, &target_checksum) {
        return Err(failure(
            errors::BACKWARD_MIGRATION,
            "A store file cannot be migrated backwards with staged migration.",
            &[],
        ));
    }

    let working_path = temp_path_beside(path);
    copy_store_files(path, &working_path)?;
    let working_url = runtime::send(
        runtime::class_named("NSURL"),
        "fileURLWithPath:",
        &[text(&working_path)],
    );

    let outcome = staged_migration::execute_stages(
        staged_manager,
        &stages,
        &mut current_checksum,
        &target_checksum,
        target_model,
        type_name,
        working_url,
        options,
    );
    runtime::send(staged_manager, "setContainer:", &[0]);
    if let Err(problem) = outcome {
        remove_store_files(&working_path);
        return Err(problem);
    }
    if let Err(problem) = atomic_replace_store(&working_path, path) {
        remove_store_files(&working_path);
        return Err(problem);
    }
    remove_store_files(&working_path);
    Ok(())
}

/// Runs a single `NSMigrationManager` step in-place on `url` (which stages beside the target first).
pub(super) fn run_one_step_migration(
    source_model: Id,
    destination_model: Id,
    mapping_model: Id,
    type_name: &str,
    url: Id,
    options: Id,
) -> Result<(), Id> {
    let allocated = runtime::send(runtime::class_named("NSMigrationManager"), "alloc", &[]);
    let manager = counted::autorelease(runtime::send(
        allocated,
        "initWithSourceModel:destinationModel:",
        &[source_model, destination_model],
    ));
    let mut problem: Id = 0;
    let store_type = text(type_name);
    let migrated = runtime::send(
        manager,
        "migrateStoreFromURL:type:options:withMappingModel:toDestinationURL:destinationType:destinationOptions:error:",
        &[
            url,
            store_type,
            0,
            mapping_model,
            url,
            store_type,
            options,
            std::ptr::addr_of_mut!(problem) as usize,
        ],
    ) & 0xFF
        != 0;
    if migrated {
        Ok(())
    } else {
        Err(if problem != 0 {
            problem
        } else {
            failure(errors::MIGRATION_FAILED, "Store migration failed.", &[])
        })
    }
}

/// Reads store metadata via `NSPersistentStoreCoordinator` class metadata lookup.
pub(super) fn read_store_metadata_object(type_name: &str, url: Id) -> Id {
    let mut problem: Id = 0;
    runtime::send(
        runtime::class_named("NSPersistentStoreCoordinator"),
        "metadataForPersistentStoreOfType:URL:options:error:",
        &[text(type_name), url, 0, std::ptr::addr_of_mut!(problem) as usize],
    )
}

fn store_checksum(metadata: Id) -> String {
    let explicit = collections::dictionary_get(metadata, text("NSStoreModelVersionChecksumKey"));
    if explicit != 0 && string::is_string(explicit) {
        return string::get(explicit);
    }
    let hashes = collections::dictionary_get(metadata, text("NSStoreModelVersionHashes"));
    if let Some(Value::Dict(entries)) = crate::apple::core_data::plist::from_object(hashes) {
        return models::checksum_of_hashes(&entries);
    }
    String::new()
}

fn option_value(options: Id, name: &str) -> Id {
    if options == 0 {
        0
    } else {
        collections::dictionary_get(options, text(name))
    }
}

fn option_is_on(options: Id, name: &str) -> bool {
    let value = option_value(options, name);
    value != 0 && collections::is_number(value) && collections::number_as_i64(value) != 0
}
