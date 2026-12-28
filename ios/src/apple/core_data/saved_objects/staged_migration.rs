//! Staged schema migration classes: `NSManagedObjectModelReference`, `NSMigrationStage`, and `NSStagedMigrationManager`.
//!
//! Used by `super::{register, store_migration}`. Uses `super::{errors, mapping_inference,
//! store_migration}`, `core_data::{collections, string}`, `shared::{counted, described, object,
//! properties}`, `apple_objects::runtime` and `apple_system::mach`.
//!
//! Main parts, in order: tables, `register`, `NSManagedObjectModelReference`, stage initializers
//! and handler blocks, and stage execution (`execute_stages`).

use super::errors::{self, failure};
use super::{mapping_inference, store_migration};
use crate::apple::core_data::{collections, string};
use crate::apple::shared::counted;
use crate::apple::shared::described::Kind::{Copied, Strong};
use crate::apple::shared::described::{describe, Described, BARE};
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::{property_get, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};
use crate::apple_system::mach::{self, BlockHeader};

const TABLE: &[Described] = &[
    Described {
        name: "NSManagedObjectModelReference",
        properties: &[("versionChecksum", Copied)],
        ..BARE
    },
    Described {
        name: "NSMigrationStage",
        properties: &[("label", Copied)],
        ..BARE
    },
    Described {
        name: "NSLightweightMigrationStage",
        parent: "NSMigrationStage",
        properties: &[("versionChecksums", Copied)],
        ..BARE
    },
    Described {
        name: "NSCustomMigrationStage",
        parent: "NSMigrationStage",
        properties: &[("currentModel", Strong), ("nextModel", Strong)],
        ..BARE
    },
    Described {
        name: "NSStagedMigrationManager",
        properties: &[("stages", Copied), ("container", Strong)],
        ..BARE
    },
];

/// Registers `NSManagedObjectModelReference`, `NSMigrationStage`, `NSLightweightMigrationStage`,
/// `NSCustomMigrationStage`, and `NSStagedMigrationManager`.
pub(super) fn register() {
    describe(TABLE);
    methods(
        runtime::class_named("NSManagedObjectModelReference"),
        &[
            ("initWithModel:versionChecksum:", reference_init_model as usize),
            ("initWithFileURL:versionChecksum:", reference_init_url as usize),
            (
                "initWithEntityVersionHashes:inBundle:versionChecksum:",
                reference_init_hashes as usize,
            ),
            ("initWithName:inBundle:versionChecksum:", reference_init_name as usize),
            ("resolvedModel", reference_resolved_model as usize),
        ],
    );
    methods(
        runtime::class_named("NSLightweightMigrationStage"),
        &[("initWithVersionChecksums:", lightweight_init as usize)],
    );
    methods(
        runtime::class_named("NSCustomMigrationStage"),
        &[
            (
                "initWithCurrentModelReference:nextModelReference:",
                custom_stage_init as usize,
            ),
            ("willMigrateHandler", custom_stage_will_handler as usize),
            ("setWillMigrateHandler:", custom_stage_set_will_handler as usize),
            ("didMigrateHandler", custom_stage_did_handler as usize),
            ("setDidMigrateHandler:", custom_stage_set_did_handler as usize),
        ],
    );
    methods(
        runtime::class_named("NSStagedMigrationManager"),
        &[("initWithMigrationStages:", staged_manager_init as usize)],
    );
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

fn stored(this: Id, key: &'static str) -> Id {
    property_get(this, key).unwrap_or(0) as Id
}

fn store_block(this: Id, key: &'static str, block: usize) {
    let copied = if block == 0 {
        0
    } else {
        mach::block_copy(block as *mut BlockHeader) as usize
    };
    property_set_object(this, key, copied);
    if copied != 0 {
        mach::block_release(copied as *mut BlockHeader);
    }
}

// ----- NSManagedObjectModelReference -----

extern "C" fn reference_init_model(this: Id, _: Sel, model: Id, checksum: Id) -> Id {
    property_set_object(this, "referenceModel", model);
    let actual_checksum = if checksum != 0 {
        checksum
    } else if model != 0 {
        runtime::send(model, "versionChecksum", &[])
    } else {
        0
    };
    runtime::send(this, "setVersionChecksum:", &[actual_checksum]);
    this
}

extern "C" fn reference_init_url(this: Id, _: Sel, url: Id, checksum: Id) -> Id {
    property_set_object(this, "referenceURL", url);
    runtime::send(this, "setVersionChecksum:", &[checksum]);
    this
}

extern "C" fn reference_init_hashes(this: Id, _: Sel, hashes: Id, bundle: Id, checksum: Id) -> Id {
    property_set_object(this, "referenceHashes", hashes);
    property_set_object(this, "referenceBundle", bundle);
    runtime::send(this, "setVersionChecksum:", &[checksum]);
    this
}

extern "C" fn reference_init_name(this: Id, _: Sel, name: Id, bundle: Id, checksum: Id) -> Id {
    property_set_object(this, "referenceName", name);
    property_set_object(this, "referenceBundle", bundle);
    runtime::send(this, "setVersionChecksum:", &[checksum]);
    this
}

extern "C" fn reference_resolved_model(this: Id, _: Sel) -> Id {
    let existing = stored(this, "referenceModel");
    if existing != 0 {
        return existing;
    }
    let model_class = runtime::class_named("NSManagedObjectModel");
    let resolved = if let url @ 1.. = stored(this, "referenceURL") {
        let allocated = runtime::send(model_class, "alloc", &[]);
        let loaded = runtime::send(allocated, "initWithContentsOfURL:", &[url]);
        if loaded != 0 {
            counted::autorelease(loaded)
        } else {
            0
        }
    } else if let name @ 1.. = stored(this, "referenceName") {
        let bundle = match stored(this, "referenceBundle") {
            0 => runtime::send(runtime::class_named("NSBundle"), "mainBundle", &[]),
            given => given,
        };
        let mut found_url = 0;
        for extension in ["mom", "momd"] {
            if found_url == 0 {
                found_url = runtime::send(bundle, "URLForResource:withExtension:", &[name, text(extension)]);
            }
        }
        if found_url != 0 {
            let allocated = runtime::send(model_class, "alloc", &[]);
            let loaded = runtime::send(allocated, "initWithContentsOfURL:", &[found_url]);
            if loaded != 0 {
                counted::autorelease(loaded)
            } else {
                0
            }
        } else {
            0
        }
    } else if let hashes @ 1.. = stored(this, "referenceHashes") {
        let bundle = stored(this, "referenceBundle");
        let bundles = if bundle != 0 {
            counted::autorelease(collections::array_from(&[bundle]))
        } else {
            0
        };
        let metadata = counted::autorelease(collections::dictionary_from(&[(
            text("NSStoreModelVersionHashes"),
            hashes,
        )]));
        runtime::send(
            model_class,
            "mergedModelFromBundles:forStoreMetadata:",
            &[bundles, metadata],
        )
    } else {
        0
    };
    if resolved != 0 {
        property_set_object(this, "referenceModel", resolved);
    }
    resolved
}

// ----- Stages and manager -----

extern "C" fn lightweight_init(this: Id, _: Sel, checksums: Id) -> Id {
    runtime::send(this, "setVersionChecksums:", &[checksums]);
    this
}

extern "C" fn custom_stage_init(this: Id, _: Sel, current_model: Id, next_model: Id) -> Id {
    runtime::send(this, "setCurrentModel:", &[current_model]);
    runtime::send(this, "setNextModel:", &[next_model]);
    this
}

extern "C" fn custom_stage_will_handler(this: Id, _: Sel) -> usize {
    stored(this, "stageWillMigrateHandler")
}

extern "C" fn custom_stage_set_will_handler(this: Id, _: Sel, block: usize) {
    store_block(this, "stageWillMigrateHandler", block);
}

extern "C" fn custom_stage_did_handler(this: Id, _: Sel) -> usize {
    stored(this, "stageDidMigrateHandler")
}

extern "C" fn custom_stage_set_did_handler(this: Id, _: Sel, block: usize) {
    store_block(this, "stageDidMigrateHandler", block);
}

extern "C" fn staged_manager_init(this: Id, _: Sel, stages: Id) -> Id {
    runtime::send(this, "setStages:", &[stages]);
    this
}

// ----- Running stages -----

/// The checksums of the versions the stages name, oldest first.
fn version_order(stages: &[Id]) -> Vec<String> {
    let custom_class = runtime::class_named("NSCustomMigrationStage");
    let mut order = Vec::new();
    for &stage in stages {
        if runtime::is_kind_of(stage, custom_class) {
            for side in ["currentModel", "nextModel"] {
                let reference = runtime::send(stage, side, &[]);
                let mut checksum = string::get(runtime::send(reference, "versionChecksum", &[]));
                if checksum.is_empty() {
                    let model = runtime::send(reference, "resolvedModel", &[]);
                    checksum = string::get(runtime::send(model, "versionChecksum", &[]));
                }
                order.push(checksum);
            }
        } else {
            let checksums = items(runtime::send(stage, "versionChecksums", &[]));
            order.extend(checksums.into_iter().map(string::get));
        }
    }
    order
}

/// Whether the store's version comes after the wanted one, which Apple's staged migration refuses.
pub(super) fn goes_backwards(stages: &[Id], current_checksum: &str, target_checksum: &str) -> bool {
    let order = version_order(stages);
    let place = |wanted: &str| order.iter().position(|known| known == wanted);
    matches!((place(current_checksum), place(target_checksum)), (Some(from), Some(to)) if from > to)
}

/// Runs the ordered list of staged migration stages against `working_url`.
#[allow(clippy::too_many_arguments)]
pub(super) fn execute_stages(
    staged_manager: Id,
    stages: &[Id],
    current_checksum: &mut String,
    target_checksum: &str,
    target_model: Id,
    type_name: &str,
    working_url: Id,
    options: Id,
) -> Result<(), Id> {
    let custom_class = runtime::class_named("NSCustomMigrationStage");
    let lightweight_class = runtime::class_named("NSLightweightMigrationStage");
    let mut active = false;

    for (index, &stage) in stages.iter().enumerate() {
        if *current_checksum == target_checksum {
            return Ok(());
        }
        if runtime::is_kind_of(stage, custom_class) {
            let current_reference = runtime::send(stage, "currentModel", &[]);
            let next_reference = runtime::send(stage, "nextModel", &[]);
            let stage_checksum = string::get(runtime::send(current_reference, "versionChecksum", &[]));
            if !active && stage_checksum != *current_checksum {
                continue;
            }
            active = true;
            let current_model = runtime::send(current_reference, "resolvedModel", &[]);
            let next_model = runtime::send(next_reference, "resolvedModel", &[]);
            if current_model == 0 || next_model == 0 {
                return Err(failure(
                    errors::MISSING_SOURCE_MODEL,
                    "Custom migration stage could not resolve its model references.",
                    &[],
                ));
            }
            let will_handler = runtime::send(stage, "willMigrateHandler", &[]);
            if will_handler != 0 {
                run_stage_handler(
                    staged_manager,
                    stage,
                    will_handler,
                    current_model,
                    type_name,
                    working_url,
                )?;
            }
            let mut mapping_model = runtime::send(
                runtime::class_named("NSMappingModel"),
                "mappingModelFromBundles:forSourceModel:destinationModel:",
                &[0, current_model, next_model],
            );
            if mapping_model == 0 {
                mapping_model = mapping_inference::infer_mapping_model(current_model, next_model)?;
            }
            store_migration::run_one_step_migration(
                current_model,
                next_model,
                mapping_model,
                type_name,
                working_url,
                options,
            )?;
            let did_handler = runtime::send(stage, "didMigrateHandler", &[]);
            if did_handler != 0 {
                run_stage_handler(staged_manager, stage, did_handler, next_model, type_name, working_url)?;
            }
            *current_checksum = string::get(runtime::send(next_reference, "versionChecksum", &[]));
            if current_checksum.is_empty() {
                *current_checksum = string::get(runtime::send(next_model, "versionChecksum", &[]));
            }
        } else if runtime::is_kind_of(stage, lightweight_class) {
            let checksums: Vec<String> = items(runtime::send(stage, "versionChecksums", &[]))
                .into_iter()
                .map(string::get)
                .collect();
            if !active && !checksums.iter().any(|item| item == current_checksum) {
                continue;
            }
            active = true;
            let next_model = stages[index + 1..]
                .iter()
                .find(|&&later| runtime::is_kind_of(later, custom_class))
                .map(|&later| runtime::send(runtime::send(later, "currentModel", &[]), "resolvedModel", &[]))
                .filter(|&found| found != 0)
                .unwrap_or(target_model);
            let metadata = store_migration::read_store_metadata_object(type_name, working_url);
            let source_model = runtime::send(
                runtime::class_named("NSManagedObjectModel"),
                "mergedModelFromBundles:forStoreMetadata:",
                &[0, metadata],
            );
            if source_model != 0 {
                let inferred = mapping_inference::infer_mapping_model(source_model, next_model)?;
                store_migration::run_one_step_migration(
                    source_model,
                    next_model,
                    inferred,
                    type_name,
                    working_url,
                    options,
                )?;
            }
            *current_checksum = string::get(runtime::send(next_model, "versionChecksum", &[]));
        }
    }
    if !active && *current_checksum != target_checksum {
        return Err(failure(
            errors::MIGRATION_FAILED,
            "No migration stage matched the store's current model version checksum.",
            &[],
        ));
    }
    Ok(())
}

fn run_stage_handler(
    staged_manager: Id,
    stage: Id,
    block: usize,
    model: Id,
    type_name: &str,
    working_url: Id,
) -> Result<(), Id> {
    let container = runtime::send(
        runtime::class_named("NSPersistentContainer"),
        "persistentContainerWithName:managedObjectModel:",
        &[text("StagedMigration"), model],
    );
    let description = runtime::send(
        runtime::class_named("NSPersistentStoreDescription"),
        "persistentStoreDescriptionWithURL:",
        &[working_url],
    );
    runtime::send(description, "setType:", &[text(type_name)]);
    runtime::send(description, "setShouldMigrateStoreAutomatically:", &[0]);
    runtime::send(description, "setShouldInferMappingModelAutomatically:", &[0]);
    let descriptions = counted::autorelease(collections::array_from(&[description]));
    runtime::send(container, "setPersistentStoreDescriptions:", &[descriptions]);
    let coordinator = runtime::send(container, "persistentStoreCoordinator", &[]);
    let mut load_error: Id = 0;
    let store = runtime::send(
        coordinator,
        "addPersistentStoreWithType:configuration:URL:options:error:",
        &[
            text(type_name),
            0,
            working_url,
            0,
            std::ptr::addr_of_mut!(load_error) as usize,
        ],
    );
    if store == 0 {
        return Err(if load_error != 0 {
            load_error
        } else {
            failure(
                errors::MIGRATION_SOURCE_STORE,
                "Could not open store for staged migration handler.",
                &[],
            )
        });
    }
    runtime::send(staged_manager, "setContainer:", &[container]);
    let mut handler_error: Id = 0;
    let header = block as *const BlockHeader;
    // SAFETY: Apple's handler block is `BOOL (^)(NSStagedMigrationManager *, NSCustomMigrationStage *, NSError **)`.
    let invoke: extern "C" fn(usize, Id, Id, *mut Id) -> u8 = unsafe { std::mem::transmute((*header).invoke) };
    let succeeded = invoke(block, staged_manager, stage, std::ptr::addr_of_mut!(handler_error)) != 0;
    runtime::send(staged_manager, "setContainer:", &[0]);
    runtime::send(coordinator, "removePersistentStore:error:", &[store, 0]);
    if succeeded {
        Ok(())
    } else {
        Err(if handler_error != 0 {
            handler_error
        } else {
            failure(
                errors::MIGRATION_POLICY_FAILED,
                "Custom migration stage handler returned NO.",
                &[],
            )
        })
    }
}
