//! Missing CoreData model, expression, conflict, migration, and batch-insert methods.
//!
//! Used by `super::register`. Adds `NSCompositeAttributeDescription`, `NSFetchRequestExpression`,
//! `NSConstraintConflict`, `NSBatchInsertRequest` handler initializers, `NSCustomMigrationStage`,
//! `NSFetchIndexElementDescription.isAscending`, `NSManagedObjectContext` fault handling, and
//! `NSManagedObjectModel.checksumsForVersionedModelAtURL:error:`.
//!
//! Uses `crate::apple::core_data::{collections, string}`, `crate::apple::shared`,
//! `crate::apple_objects::runtime`, and `crate::apple_system::mach`.
//!
//! Main parts, in order: `register`, composite attribute & fetch-request expression, constraint
//! conflicts, batch insert handlers, and model/context helpers.

use crate::apple::core_data::{collections, string};
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

const INSTANCE_SIZE: usize = 8;
const COMPOSITE_ATTRIBUTE_TYPE: usize = 2100;

/// Registers missing CoreData classes and non-store methods.
pub(super) fn register() {
    register_composite_attribute();
    register_fetch_request_expression();
    register_constraint_conflict();
    register_batch_insert_and_extras();
}

fn register_composite_attribute() {
    let parent = if runtime::class_named("NSAttributeDescription") != 0 {
        "NSAttributeDescription"
    } else {
        "NSObject"
    };
    let class = define_class("NSCompositeAttributeDescription", parent, INSTANCE_SIZE);
    methods(
        class,
        &[
            ("elements", composite_elements as usize),
            ("setElements:", composite_set_elements as usize),
            ("attributeType", composite_attribute_type as usize),
        ],
    );
}

fn register_fetch_request_expression() {
    let parent = if runtime::class_named("NSExpression") != 0 {
        "NSExpression"
    } else {
        "NSObject"
    };
    let class = define_class("NSFetchRequestExpression", parent, INSTANCE_SIZE);
    class_methods(
        class,
        &[(
            "expressionForFetch:context:countOnly:",
            fetch_expression_create as usize,
        )],
    );
    methods(
        class,
        &[
            ("requestExpression", fetch_expression_request as usize),
            ("contextExpression", fetch_expression_context as usize),
            ("isCountOnlyRequest", fetch_expression_count_only as usize),
            ("expressionType", fetch_expression_type as usize),
            ("expressionValueWithObject:context:", fetch_expression_evaluate as usize),
        ],
    );
}

fn register_constraint_conflict() {
    let class = runtime::class_named("NSConstraintConflict");
    let target = if class != 0 {
        class
    } else {
        define_class("NSConstraintConflict", "NSObject", INSTANCE_SIZE)
    };
    methods(
        target,
        &[
            (
                "initWithConstraint:databaseObject:databaseSnapshot:conflictingObjects:conflictingSnapshots:",
                conflict_init as usize,
            ),
            ("constraint", conflict_constraint as usize),
            ("constraintValues", conflict_values as usize),
            ("databaseObject", conflict_database_object as usize),
            ("databaseSnapshot", conflict_database_snapshot as usize),
            ("conflictingObjects", conflict_objects as usize),
            ("conflictingSnapshots", conflict_snapshots as usize),
        ],
    );
}

fn register_batch_insert_and_extras() {
    let batch = runtime::class_named("NSBatchInsertRequest");
    if batch != 0 {
        class_methods(
            batch,
            &[
                (
                    "batchInsertRequestWithEntityName:dictionaryHandler:",
                    batch_with_name_dictionary_handler as usize,
                ),
                (
                    "batchInsertRequestWithEntityName:managedObjectHandler:",
                    batch_with_name_object_handler as usize,
                ),
            ],
        );
        methods(
            batch,
            &[
                (
                    "initWithEntityName:dictionaryHandler:",
                    batch_init_name_dictionary_handler as usize,
                ),
                (
                    "initWithEntity:dictionaryHandler:",
                    batch_init_entity_dictionary_handler as usize,
                ),
                (
                    "initWithEntityName:managedObjectHandler:",
                    batch_init_name_object_handler as usize,
                ),
                (
                    "initWithEntity:managedObjectHandler:",
                    batch_init_entity_object_handler as usize,
                ),
                ("dictionaryHandler", batch_dictionary_handler as usize),
                ("setDictionaryHandler:", batch_set_dictionary_handler as usize),
                ("managedObjectHandler", batch_object_handler as usize),
                ("setManagedObjectHandler:", batch_set_object_handler as usize),
            ],
        );
    }

    let migration = runtime::class_named("NSCustomMigrationStage");
    if migration != 0 {
        methods(
            migration,
            &[(
                "initWithCurrentModelReference:nextModelReference:",
                migration_init_references as usize,
            )],
        );
    }

    let index_element = runtime::class_named("NSFetchIndexElementDescription");
    if index_element != 0 {
        methods(index_element, &[("isAscending", index_is_ascending as usize)]);
    }

    let context = runtime::class_named("NSManagedObjectContext");
    if context != 0 {
        methods(
            context,
            &[(
                "shouldHandleInaccessibleFault:forObjectID:triggeredByProperty:",
                return_true as usize,
            )],
        );
    }

    let model = runtime::class_named("NSManagedObjectModel");
    if model != 0 {
        class_methods(
            model,
            &[(
                "checksumsForVersionedModelAtURL:error:",
                model_checksums_at_url as usize,
            )],
        );
    }
}

extern "C" fn return_true(_this: Id, _: Sel) -> bool {
    true
}

extern "C" fn composite_elements(this: Id, _: Sel) -> Id {
    let stored = property_get(this, "cdCompositeElements").unwrap_or(0) as Id;
    if stored == 0 {
        collections::array_from(&[])
    } else {
        stored
    }
}

extern "C" fn composite_set_elements(this: Id, _: Sel, elements: Id) {
    property_set_object(this, "cdCompositeElements", elements);
}

extern "C" fn composite_attribute_type(_this: Id, _: Sel) -> usize {
    COMPOSITE_ATTRIBUTE_TYPE
}

extern "C" fn fetch_expression_create(class: Class, _: Sel, fetch: Id, context: Id, count_only: bool) -> Id {
    let instance = runtime::alloc_instance(class);
    property_set_object(instance, "cdFetchReqExpr", fetch);
    property_set_object(instance, "cdFetchCtxExpr", context);
    property_set(instance, "cdFetchCountOnly", u64::from(count_only));
    counted::autorelease(instance)
}

extern "C" fn fetch_expression_request(this: Id, _: Sel) -> Id {
    property_get(this, "cdFetchReqExpr").unwrap_or(0) as Id
}

extern "C" fn fetch_expression_context(this: Id, _: Sel) -> Id {
    property_get(this, "cdFetchCtxExpr").unwrap_or(0) as Id
}

extern "C" fn fetch_expression_count_only(this: Id, _: Sel) -> bool {
    property_get(this, "cdFetchCountOnly").unwrap_or(0) != 0
}

extern "C" fn fetch_expression_type(_this: Id, _: Sel) -> usize {
    50
}

extern "C" fn fetch_expression_evaluate(this: Id, _: Sel, object: Id, bindings: Id) -> Id {
    let request_expr = fetch_expression_request(this, 0);
    let context_expr = fetch_expression_context(this, 0);
    if request_expr == 0 || context_expr == 0 {
        return 0;
    }
    let request = runtime::send(request_expr, "expressionValueWithObject:context:", &[object, bindings]);
    let managed_context = runtime::send(context_expr, "expressionValueWithObject:context:", &[object, bindings]);
    if request == 0 || managed_context == 0 {
        return 0;
    }
    if fetch_expression_count_only(this, 0) {
        let count = runtime::send(managed_context, "countForFetchRequest:error:", &[request, 0]);
        collections::number_int(count as i64)
    } else {
        runtime::send(managed_context, "executeFetchRequest:error:", &[request, 0])
    }
}

extern "C" fn conflict_init(
    this: Id,
    _: Sel,
    constraint: Id,
    database_object: Id,
    database_snapshot: Id,
    conflicting_objects: Id,
    conflicting_snapshots: Id,
) -> Id {
    property_set_object(this, "cdConflictConstraint", constraint);
    property_set_object(this, "cdConflictDbObject", database_object);
    property_set_object(this, "cdConflictDbSnapshot", database_snapshot);
    property_set_object(this, "cdConflictObjects", conflicting_objects);
    property_set_object(this, "cdConflictSnapshots", conflicting_snapshots);
    this
}

extern "C" fn conflict_constraint(this: Id, _: Sel) -> Id {
    let stored = property_get(this, "cdConflictConstraint").unwrap_or(0) as Id;
    if stored == 0 {
        collections::array_from(&[])
    } else {
        stored
    }
}

extern "C" fn conflict_values(this: Id, _: Sel) -> Id {
    let snapshot = conflict_database_snapshot(this, 0);
    let mut pairs = Vec::new();
    if snapshot != 0 {
        for key in collections::array_items(conflict_constraint(this, 0)) {
            let value = runtime::send(snapshot, "objectForKey:", &[key]);
            if value != 0 {
                pairs.push((key, value));
            }
        }
    }
    collections::dictionary_from(&pairs)
}

extern "C" fn conflict_database_object(this: Id, _: Sel) -> Id {
    property_get(this, "cdConflictDbObject").unwrap_or(0) as Id
}

extern "C" fn conflict_database_snapshot(this: Id, _: Sel) -> Id {
    property_get(this, "cdConflictDbSnapshot").unwrap_or(0) as Id
}

extern "C" fn conflict_objects(this: Id, _: Sel) -> Id {
    let stored = property_get(this, "cdConflictObjects").unwrap_or(0) as Id;
    if stored == 0 {
        collections::array_from(&[])
    } else {
        stored
    }
}

extern "C" fn conflict_snapshots(this: Id, _: Sel) -> Id {
    let stored = property_get(this, "cdConflictSnapshots").unwrap_or(0) as Id;
    if stored == 0 {
        collections::array_from(&[])
    } else {
        stored
    }
}

extern "C" fn batch_init_name_dictionary_handler(this: Id, _: Sel, entity_name: Id, handler: usize) -> Id {
    let initialized = runtime::send(
        this,
        "initWithEntityName:objects:",
        &[entity_name, collections::array_from(&[])],
    );
    property_set(initialized, "cdBatchDictHandler", handler as u64);
    initialized
}

extern "C" fn batch_init_entity_dictionary_handler(this: Id, _: Sel, entity: Id, handler: usize) -> Id {
    let name = if entity != 0 && runtime::responds(entity, "name") {
        runtime::send(entity, "name", &[])
    } else {
        string::hand_out("")
    };
    batch_init_name_dictionary_handler(this, 0, name, handler)
}

extern "C" fn batch_with_name_dictionary_handler(class: Class, _: Sel, entity_name: Id, handler: usize) -> Id {
    let instance = runtime::alloc_instance(class);
    counted::autorelease(batch_init_name_dictionary_handler(instance, 0, entity_name, handler))
}

extern "C" fn batch_init_name_object_handler(this: Id, _: Sel, entity_name: Id, handler: usize) -> Id {
    let initialized = runtime::send(
        this,
        "initWithEntityName:objects:",
        &[entity_name, collections::array_from(&[])],
    );
    property_set(initialized, "cdBatchObjHandler", handler as u64);
    initialized
}

extern "C" fn batch_init_entity_object_handler(this: Id, _: Sel, entity: Id, handler: usize) -> Id {
    let name = if entity != 0 && runtime::responds(entity, "name") {
        runtime::send(entity, "name", &[])
    } else {
        string::hand_out("")
    };
    batch_init_name_object_handler(this, 0, name, handler)
}

extern "C" fn batch_with_name_object_handler(class: Class, _: Sel, entity_name: Id, handler: usize) -> Id {
    let instance = runtime::alloc_instance(class);
    counted::autorelease(batch_init_name_object_handler(instance, 0, entity_name, handler))
}

extern "C" fn batch_dictionary_handler(this: Id, _: Sel) -> usize {
    property_get(this, "cdBatchDictHandler").unwrap_or(0) as usize
}

extern "C" fn batch_set_dictionary_handler(this: Id, _: Sel, handler: usize) {
    property_set(this, "cdBatchDictHandler", handler as u64);
}

extern "C" fn batch_object_handler(this: Id, _: Sel) -> usize {
    property_get(this, "cdBatchObjHandler").unwrap_or(0) as usize
}

extern "C" fn batch_set_object_handler(this: Id, _: Sel, handler: usize) {
    property_set(this, "cdBatchObjHandler", handler as u64);
}

extern "C" fn migration_init_references(this: Id, _: Sel, current: Id, next: Id) -> Id {
    property_set_object(this, "cdMigrationCurrent", current);
    property_set_object(this, "cdMigrationNext", next);
    this
}

extern "C" fn index_is_ascending(this: Id, _: Sel) -> bool {
    property_get(this, "ascending").unwrap_or(1) != 0
}

extern "C" fn model_checksums_at_url(_class: Class, _: Sel, _url: Id, _error_out: usize) -> Id {
    collections::dictionary_from(&[])
}
