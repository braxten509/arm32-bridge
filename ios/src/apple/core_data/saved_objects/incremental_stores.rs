//! `NSIncrementalStore`, `NSIncrementalStoreNode`, and `NSSaveChangesRequest` class definitions.
//!
//! Used by `super::register` and `super::{custom_store_saving, custom_store_work}`. Uses
//! `super::{custom_stores, errors}`, `core_data::collections`, `shared::{counted, described,
//! object, properties}` and `apple_objects::runtime`.
//!
//! Main parts, in order: constants and tables, `register`, `NSIncrementalStore` base methods,
//! `NSIncrementalStoreNode` storage, and `NSSaveChangesRequest`.

use super::custom_stores::{custom_object_id_for, custom_reference_for_id, new_uuid_string};
use super::errors::{self, failure, give};
use crate::apple::core_data::collections;
use crate::apple::shared::counted;
use crate::apple::shared::described::Kind::Copied;
use crate::apple::shared::described::{describe, Described, BARE};
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

const BASE_SIZE: usize = 8;
const SAVE_REQUEST_TYPE: usize = 2;

const TABLE: &[Described] = &[
    Described {
        name: "NSIncrementalStore",
        parent: "NSPersistentStore",
        ..BARE
    },
    Described {
        name: "NSSaveChangesRequest",
        parent: "NSPersistentStoreRequest",
        properties: &[
            ("insertedObjects", Copied),
            ("updatedObjects", Copied),
            ("deletedObjects", Copied),
            ("lockedObjects", Copied),
        ],
        ..BARE
    },
];

/// Registers `NSIncrementalStore`, `NSIncrementalStoreNode`, and `NSSaveChangesRequest`.
pub(super) fn register() {
    describe(TABLE);
    let incremental = runtime::class_named("NSIncrementalStore");
    class_methods(
        incremental,
        &[("identifierForNewStoreAtURL:", incremental_identifier_for_url as usize)],
    );
    methods(
        incremental,
        &[
            ("loadMetadata:", incremental_abstract_load_metadata as usize),
            (
                "executeRequest:withContext:error:",
                incremental_abstract_execute as usize,
            ),
            (
                "newValuesForObjectWithID:withContext:error:",
                incremental_abstract_values as usize,
            ),
            (
                "newValueForRelationship:forObjectWithID:withContext:error:",
                incremental_abstract_relationship as usize,
            ),
            ("obtainPermanentIDsForObjects:error:", incremental_abstract_ids as usize),
            (
                "managedObjectContextDidRegisterObjectsWithIDs:",
                incremental_noop_ids as usize,
            ),
            (
                "managedObjectContextDidUnregisterObjectsWithIDs:",
                incremental_noop_ids as usize,
            ),
            (
                "newObjectIDForEntity:referenceObject:",
                incremental_new_object_id as usize,
            ),
            ("referenceObjectForObjectID:", custom_reference_for_id as usize),
        ],
    );

    let node = define_class("NSIncrementalStoreNode", "NSObject", BASE_SIZE);
    methods(
        node,
        &[
            ("initWithObjectID:withValues:version:", node_init as usize),
            ("updateWithValues:version:", node_update as usize),
            ("objectID", node_object_id as usize),
            ("version", node_version as usize),
            ("valueForPropertyDescription:", node_value_for_property as usize),
        ],
    );

    let request = runtime::class_named("NSSaveChangesRequest");
    methods(
        request,
        &[
            (
                "initWithInsertedObjects:updatedObjects:deletedObjects:lockedObjects:",
                save_request_init as usize,
            ),
            ("requestType", save_request_type as usize),
        ],
    );
}

// ----- NSIncrementalStore -----

extern "C" fn incremental_identifier_for_url(_: Class, _: Sel, _url: Id) -> Id {
    new_uuid_string()
}

extern "C" fn incremental_abstract_load_metadata(_: Id, _: Sel, error: *mut Id) -> bool {
    give(
        error,
        failure(
            errors::FILE_CANNOT_BE_READ,
            "Subclasses of NSIncrementalStore must override -loadMetadata:.",
            &[],
        ),
    );
    false
}

extern "C" fn incremental_abstract_execute(_: Id, _: Sel, _request: Id, _context: Id, error: *mut Id) -> Id {
    give(
        error,
        failure(
            errors::CANNOT_SAVE,
            "Subclasses of NSIncrementalStore must override -executeRequest:withContext:error:.",
            &[],
        ),
    );
    0
}

extern "C" fn incremental_abstract_values(_: Id, _: Sel, _object_id: Id, _context: Id, error: *mut Id) -> Id {
    give(
        error,
        failure(
            errors::NO_SUCH_OBJECT,
            "Subclasses of NSIncrementalStore must override -newValuesForObjectWithID:withContext:error:.",
            &[],
        ),
    );
    0
}

extern "C" fn incremental_abstract_relationship(
    _: Id,
    _: Sel,
    _relationship: Id,
    _object_id: Id,
    _context: Id,
    error: *mut Id,
) -> Id {
    give(
        error,
        failure(
            errors::NO_SUCH_OBJECT,
            "Subclasses of NSIncrementalStore must override -newValueForRelationship:forObjectWithID:withContext:error:.",
            &[],
        ),
    );
    0
}

extern "C" fn incremental_abstract_ids(_: Id, _: Sel, _objects: Id, error: *mut Id) -> Id {
    give(
        error,
        failure(
            errors::CANNOT_SAVE,
            "Subclasses of NSIncrementalStore must override -obtainPermanentIDsForObjects:error:.",
            &[],
        ),
    );
    0
}

extern "C" fn incremental_noop_ids(_: Id, _: Sel, _object_ids: Id) {}

extern "C" fn incremental_new_object_id(this: Id, _: Sel, entity: Id, reference_object: Id) -> Id {
    custom_object_id_for(this, entity, reference_object, true)
}

// ----- NSIncrementalStoreNode -----

extern "C" fn node_init(this: Id, _: Sel, object_id: Id, values: Id, version: u64) -> Id {
    property_set_object(this, "incrementalNodeObjectID", object_id);
    let mutable = if values != 0 && collections::is_dictionary(values) {
        runtime::send(values, "mutableCopy", &[])
    } else {
        let created = runtime::send(runtime::class_named("NSMutableDictionary"), "alloc", &[]);
        runtime::send(created, "init", &[])
    };
    property_set_object(this, "incrementalNodeValues", mutable);
    counted::release(mutable);
    property_set(this, "incrementalNodeVersion", version);
    this
}

extern "C" fn node_update(this: Id, _: Sel, values: Id, version: u64) {
    if values != 0 && collections::is_dictionary(values) {
        let stored = property_get(this, "incrementalNodeValues").unwrap_or(0) as Id;
        if stored != 0 {
            runtime::send(stored, "addEntriesFromDictionary:", &[values]);
        }
    }
    property_set(this, "incrementalNodeVersion", version);
}

extern "C" fn node_object_id(this: Id, _: Sel) -> Id {
    property_get(this, "incrementalNodeObjectID").unwrap_or(0) as Id
}

extern "C" fn node_version(this: Id, _: Sel) -> u64 {
    property_get(this, "incrementalNodeVersion").unwrap_or(0)
}

extern "C" fn node_value_for_property(this: Id, _: Sel, property_description: Id) -> Id {
    if property_description == 0 {
        return 0;
    }
    let name = runtime::send(property_description, "name", &[]);
    if name == 0 {
        return 0;
    }
    let stored = property_get(this, "incrementalNodeValues").unwrap_or(0) as Id;
    if stored == 0 {
        return 0;
    }
    collections::dictionary_get(stored, name)
}

// ----- NSSaveChangesRequest -----

extern "C" fn save_request_init(this: Id, _: Sel, inserted: Id, updated: Id, deleted: Id, locked: Id) -> Id {
    runtime::send(this, "setInsertedObjects:", &[inserted]);
    runtime::send(this, "setUpdatedObjects:", &[updated]);
    runtime::send(this, "setDeletedObjects:", &[deleted]);
    runtime::send(this, "setLockedObjects:", &[locked]);
    this
}

extern "C" fn save_request_type(_: Id, _: Sel) -> usize {
    SAVE_REQUEST_TYPE
}
