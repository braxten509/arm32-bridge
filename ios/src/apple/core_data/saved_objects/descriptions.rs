//! What a data model is made of: `NSEntityDescription` and the descriptions of its properties and indexes.
//!
//! Used by `super::register`, and through messages by `super::{model_files, models, shapes}`. Uses
//! `core_data::{collections, string}`, `shared::{counted, described, object, properties}`, `super::{contexts,
//! errors, shapes}` and `apple_objects::runtime`.
//!
//! Main parts, in order: the plain ones as tables (`PROPERTIES`), `register`, what a property works out
//! itself, entities, and their lists of properties.

use super::errors::complain;
use super::{contexts, models, shapes};
use crate::apple::core_data::{collections, string};
use crate::apple::shared::counted;
use crate::apple::shared::described::Answer::Fill;
use crate::apple::shared::described::Kind::{Copied, Flag, Strong, Weak, Whole};
use crate::apple::shared::described::{describe, Described, BARE};
use crate::apple::shared::object::{class_methods, methods};
use crate::apple::shared::properties::{property_get, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

const OWN_PROPERTIES: &str = "entityProperties";
const SUBENTITIES: &str = "entitySubentities";
const SUPERENTITY: &str = "superentity";
const DEFAULT_CLASS_NAME: &str = "NSManagedObject";
/// `NSNullifyDeleteRule`.
const NULLIFY: isize = 1;

const PROPERTIES: &[Described] = &[
    Described {
        name: "NSPropertyDescription",
        properties: &[
            ("name", Copied),
            ("entity", Weak),
            ("optional", Flag(true)),
            ("transient", Flag(false)),
            ("indexed", Flag(false)),
            ("indexedBySpotlight", Flag(false)),
            ("storedInExternalRecord", Flag(false)),
            ("userInfo", Copied),
            ("versionHashModifier", Copied),
            ("renamingIdentifier", Copied),
            ("validationPredicates", Copied),
            ("validationWarnings", Copied),
        ],
        ..BARE
    },
    Described {
        name: "NSAttributeDescription",
        parent: "NSPropertyDescription",
        properties: &[
            ("attributeType", Whole(0)),
            ("attributeValueClassName", Copied),
            ("defaultValue", Strong),
            ("valueTransformerName", Copied),
            ("allowsExternalBinaryDataStorage", Flag(false)),
            ("preservesValueInHistoryOnDeletion", Flag(false)),
            ("allowsCloudEncryption", Flag(false)),
        ],
        ..BARE
    },
    Described {
        name: "NSDerivedAttributeDescription",
        parent: "NSAttributeDescription",
        properties: &[("derivationExpression", Strong)],
        ..BARE
    },
    Described {
        name: "NSRelationshipDescription",
        parent: "NSPropertyDescription",
        properties: &[
            ("destinationEntity", Strong),
            ("inverseRelationship", Strong),
            ("maxCount", Whole(0)),
            ("minCount", Whole(0)),
            ("deleteRule", Whole(NULLIFY)),
            ("ordered", Flag(false)),
        ],
        ..BARE
    },
    Described {
        name: "NSFetchedPropertyDescription",
        parent: "NSPropertyDescription",
        properties: &[("fetchRequest", Strong)],
        ..BARE
    },
    Described {
        name: "NSExpressionDescription",
        parent: "NSPropertyDescription",
        properties: &[("expression", Strong), ("expressionResultType", Whole(0))],
        ..BARE
    },
    Described {
        name: "NSFetchIndexElementDescription",
        properties: &[
            ("property", Strong),
            ("collationType", Whole(0)),
            ("ascending", Flag(true)),
            ("indexDescription", Weak),
        ],
        of_object: &[("initWithProperty:collationType:", Fill(&["property", "collationType"]))],
        ..BARE
    },
    Described {
        name: "NSFetchIndexDescription",
        properties: &[
            ("name", Copied),
            ("elements", Copied),
            ("entity", Weak),
            ("partialIndexPredicate", Copied),
        ],
        of_object: &[("initWithName:elements:", Fill(&["name", "elements"]))],
        ..BARE
    },
    Described {
        name: "NSEntityDescription",
        properties: &[
            ("name", Copied),
            ("abstract", Flag(false)),
            ("userInfo", Copied),
            ("renamingIdentifier", Copied),
            ("versionHashModifier", Copied),
            ("managedObjectClassName", Copied),
            ("managedObjectModel", Weak),
            (SUPERENTITY, Weak),
            ("uniquenessConstraints", Copied),
            ("compoundIndexes", Copied),
            ("indexes", Copied),
            ("coreSpotlightDisplayNameExpression", Strong),
        ],
        ..BARE
    },
];

pub(super) fn register() {
    describe(PROPERTIES);
    let class = runtime::class_named;
    methods(
        class("NSPropertyDescription"),
        &[
            ("renamingIdentifier", renaming as usize),
            ("validationPredicates", predicates as usize),
            ("validationWarnings", warnings as usize),
            (
                "setValidationPredicates:withValidationWarnings:",
                set_predicates as usize,
            ),
            ("versionHash", version_hash as usize),
        ],
    );
    methods(
        class("NSAttributeDescription"),
        &[("attributeValueClassName", value_class as usize)],
    );
    methods(class("NSRelationshipDescription"), &[("isToMany", is_to_many as usize)]);
    methods(
        class("NSFetchIndexElementDescription"),
        &[("propertyName", element_name as usize)],
    );
    let entity = class("NSEntityDescription");
    class_methods(
        entity,
        &[
            ("entityForName:inManagedObjectContext:", entity_for_name as usize),
            (
                "insertNewObjectForEntityForName:inManagedObjectContext:",
                insert_new as usize,
            ),
        ],
    );
    methods(
        entity,
        &[
            ("managedObjectClassName", class_name as usize),
            ("renamingIdentifier", renaming as usize),
            ("properties", properties as usize),
            ("setProperties:", set_properties as usize),
            ("propertiesByName", properties_by_name as usize),
            ("attributesByName", attributes_by_name as usize),
            ("relationshipsByName", relationships_by_name as usize),
            ("relationshipsWithDestinationEntity:", relationships_to as usize),
            ("subentities", subentities as usize),
            ("setSubentities:", set_subentities as usize),
            ("subentitiesByName", subentities_by_name as usize),
            ("uniquenessConstraints", unique as usize),
            ("isKindOfEntity:", is_kind_of as usize),
            ("versionHash", version_hash as usize),
        ],
    );
}

fn stored(this: Id, key: &'static str) -> Id {
    property_get(this, key).unwrap_or(0) as Id
}

fn stored_or_empty(this: Id, key: &'static str) -> Id {
    match stored(this, key) {
        0 => counted::autorelease(collections::array_from(&[])),
        list => list,
    }
}

fn list(this: Id, key: &'static str) -> Vec<Id> {
    match stored(this, key) {
        0 => Vec::new(),
        array => collections::array_items(array),
    }
}

/// The name, unless another was given for migration.
extern "C" fn renaming(this: Id, _: Sel) -> Id {
    match stored(this, "renamingIdentifier") {
        0 => stored(this, "name"),
        given => given,
    }
}

extern "C" fn predicates(this: Id, _: Sel) -> Id {
    stored_or_empty(this, "validationPredicates")
}

extern "C" fn warnings(this: Id, _: Sel) -> Id {
    stored_or_empty(this, "validationWarnings")
}

extern "C" fn set_predicates(this: Id, _: Sel, predicates: Id, warnings: Id) {
    property_set_object(this, "validationPredicates", predicates);
    property_set_object(this, "validationWarnings", warnings);
}

extern "C" fn version_hash(this: Id, _: Sel) -> Id {
    models::hash_object(this)
}

extern "C" fn value_class(this: Id, _: Sel) -> Id {
    if let given @ 1.. = stored(this, "attributeValueClassName") {
        return given;
    }
    let name = match runtime::send(this, "attributeType", &[]) {
        100 | 200 | 300 | 500 | 600 | 800 => "NSNumber",
        400 => "NSDecimalNumber",
        700 => "NSString",
        900 => "NSDate",
        1000 => "NSData",
        1100 => "NSUUID",
        1200 => "NSURL",
        _ => return 0,
    };
    counted::autorelease(string::make(name))
}

extern "C" fn is_to_many(this: Id, _: Sel) -> bool {
    runtime::send(this, "maxCount", &[]) != 1
}

extern "C" fn element_name(this: Id, _: Sel) -> Id {
    runtime::send(runtime::send(this, "property", &[]), "name", &[])
}

// ----- Entities -----

/// The entity of that name in the context's model, or an exception as Apple's when there is no context.
fn entity_named(name: Id, context: Id) -> Id {
    let model = contexts::model_of(context);
    if model == 0 {
        let name = if name == 0 { String::new() } else { string::get(name) };
        complain(
            "NSInternalInconsistencyException",
            if context == 0 {
                format!(
                    "+entityForName: nil is not a legal NSManagedObjectContext parameter searching for entity name '{name}'"
                )
            } else {
                format!("+entityForName: could not locate an NSManagedObjectModel for entity name '{name}'")
            },
        );
        return 0;
    }
    collections::dictionary_get(runtime::send(model, "entitiesByName", &[]), name)
}

extern "C" fn entity_for_name(_: Class, _: Sel, name: Id, context: Id) -> Id {
    entity_named(name, context)
}

extern "C" fn insert_new(_: Class, _: Sel, name: Id, context: Id) -> Id {
    let entity = entity_named(name, context);
    if entity == 0 {
        if contexts::model_of(context) != 0 {
            complain(
                "NSInternalInconsistencyException",
                format!(
                    "+entityForName: could not find an entity named '{}' in this model.",
                    string::describe(name)
                ),
            );
        }
        return 0;
    }
    let class = object_class(entity);
    let object = runtime::send(class, "alloc", &[]);
    counted::autorelease(runtime::send(
        object,
        "initWithEntity:insertIntoManagedObjectContext:",
        &[entity, context],
    ))
}

/// The class an entity's objects are of; `NSManagedObject` when the game has none of that name.
pub(super) fn object_class(entity: Id) -> Class {
    let name = string::get(runtime::send(entity, "managedObjectClassName", &[]));
    let found = runtime::class_named(&name);
    let base = runtime::class_named(DEFAULT_CLASS_NAME);
    if found != 0 && runtime::lock().is_subclass(found, base) {
        found
    } else {
        // Swift names a class with its program: "Game.Person".
        let found = runtime::swift_class_named(&name);
        if found != 0 && runtime::lock().is_subclass(found, base) {
            found
        } else {
            base
        }
    }
}

extern "C" fn class_name(this: Id, _: Sel) -> Id {
    match stored(this, "managedObjectClassName") {
        0 => counted::autorelease(string::make(DEFAULT_CLASS_NAME)),
        given => given,
    }
}

/// The properties an entity declares itself.
pub(super) fn own_properties(entity: Id) -> Vec<Id> {
    list(entity, OWN_PROPERTIES)
}

fn name_of(object: Id) -> String {
    match runtime::send(object, "name", &[]) {
        0 => String::new(),
        name => string::get(name),
    }
}

/// Those of the entities above too, unless it has its own of that name.
fn all_properties(this: Id) -> Vec<Id> {
    let mut all: Vec<(String, Id)> = Vec::new();
    let mut current = this;
    let mut seen = Vec::new();
    while current != 0 && !seen.contains(&current) {
        for property in own_properties(current) {
            let name = name_of(property);
            if !all.iter().any(|(known, _)| *known == name) {
                all.push((name, property));
            }
        }
        seen.push(current);
        current = stored(current, SUPERENTITY);
    }
    all.into_iter().map(|(_, property)| property).collect()
}

extern "C" fn properties(this: Id, _: Sel) -> Id {
    counted::autorelease(collections::array_from(&all_properties(this)))
}

fn set_copied(this: Id, key: &'static str, array: Id) {
    let copy = if array == 0 {
        0
    } else {
        runtime::send(array, "copy", &[])
    };
    property_set_object(this, key, copy);
    counted::release_extra_copy(copy);
}

extern "C" fn set_properties(this: Id, _: Sel, array: Id) {
    shapes::forget(this);
    set_copied(this, OWN_PROPERTIES, array);
    for property in own_properties(this) {
        runtime::send(property, "setEntity:", &[this]);
    }
}

fn by_name(objects: Vec<Id>) -> Id {
    let pairs: Vec<(Id, Id)> = objects
        .into_iter()
        .map(|object| (runtime::send(object, "name", &[]), object))
        .filter(|&(name, _)| name != 0)
        .collect();
    counted::autorelease(collections::dictionary_from(&pairs))
}

extern "C" fn properties_by_name(this: Id, _: Sel) -> Id {
    by_name(all_properties(this))
}

fn of_kind(this: Id, class: &str) -> Vec<Id> {
    let class = runtime::class_named(class);
    let mut all = all_properties(this);
    all.retain(|&property| runtime::is_kind_of(property, class));
    all
}

extern "C" fn attributes_by_name(this: Id, _: Sel) -> Id {
    by_name(of_kind(this, "NSAttributeDescription"))
}

extern "C" fn relationships_by_name(this: Id, _: Sel) -> Id {
    by_name(of_kind(this, "NSRelationshipDescription"))
}

extern "C" fn relationships_to(this: Id, _: Sel, entity: Id) -> Id {
    let mut all = of_kind(this, "NSRelationshipDescription");
    all.retain(|&property| runtime::send(property, "destinationEntity", &[]) == entity);
    counted::autorelease(collections::array_from(&all))
}

extern "C" fn subentities(this: Id, _: Sel) -> Id {
    stored_or_empty(this, SUBENTITIES)
}

/// Each child also learns its parent.
extern "C" fn set_subentities(this: Id, _: Sel, array: Id) {
    shapes::forget(this);
    for old in list(this, SUBENTITIES) {
        runtime::send(old, "setSuperentity:", &[0]);
    }
    set_copied(this, SUBENTITIES, array);
    for child in list(this, SUBENTITIES) {
        shapes::forget(child);
        runtime::send(child, "setSuperentity:", &[this]);
    }
}

extern "C" fn subentities_by_name(this: Id, _: Sel) -> Id {
    by_name(list(this, SUBENTITIES))
}

extern "C" fn unique(this: Id, _: Sel) -> Id {
    stored_or_empty(this, "uniquenessConstraints")
}

extern "C" fn is_kind_of(this: Id, _: Sel, other: Id) -> bool {
    let mut current = this;
    let mut seen = Vec::new();
    while current != 0 && !seen.contains(&current) {
        if current == other {
            return true;
        }
        seen.push(current);
        current = stored(current, SUPERENTITY);
    }
    false
}
