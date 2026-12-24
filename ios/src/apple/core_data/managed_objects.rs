//! Core Data's `NSEntityDescription` and `NSManagedObject`, without a persistent store.
//!
//! Used by `crate::apple::register`. There is no managed object context, model or store here, so
//! an entity is one the game builds itself and an object is a transient one (its context is nil):
//! its attributes are read and written by key, and nothing is saved or generated from a model.
//!
//! Uses `super::{collections, string}`, `crate::apple::shared::{counted, object, properties,
//! stubs}`, and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: the value table, `register`, entity descriptions, managed objects, and
//! their values.

use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard};

use super::{collections, string};
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{define_property, property_get, property_set_object};
use crate::apple::shared::stubs::return_nothing;
use crate::apple_objects::runtime::{self, Class, Id, Sel};

const INSTANCE_SIZE: usize = 8;
const NAME: &str = "entityName";
const PROPERTIES_KEY: &str = "entityProperties";
const SUBENTITIES: &str = "entitySubentities";
const SUPERENTITY: &str = "entitySuperentity";
const ENTITY: &str = "managedEntity";
const DEFAULT_CLASS_NAME: &str = "NSManagedObject";

/// Each managed object's values, by key; the values are retained.
static VALUES: Mutex<Option<HashMap<Id, Vec<(String, Id)>>>> = Mutex::new(None);

/// Registers `NSEntityDescription` and `NSManagedObject`.
pub fn register() {
    register_entity();
    register_object();
}

fn register_entity() {
    let entity = define_class("NSEntityDescription", "NSObject", INSTANCE_SIZE);
    class_methods(
        entity,
        &[
            ("entityForName:inManagedObjectContext:", entity_for_name as usize),
            (
                "insertNewObjectForEntityForName:inManagedObjectContext:",
                entity_for_name as usize,
            ),
        ],
    );
    methods(
        entity,
        &[
            ("name", name as usize),
            ("setName:", set_name as usize),
            ("managedObjectClassName", class_name as usize),
            ("setManagedObjectClassName:", set_class_name as usize),
            ("isAbstract", is_abstract as usize),
            ("setAbstract:", set_abstract as usize),
            ("userInfo", user_info as usize),
            ("setUserInfo:", set_user_info as usize),
            ("renamingIdentifier", renaming as usize),
            ("setRenamingIdentifier:", set_renaming as usize),
            ("versionHashModifier", hash_modifier as usize),
            ("setVersionHashModifier:", set_hash_modifier as usize),
            ("properties", properties as usize),
            ("setProperties:", set_properties as usize),
            ("propertiesByName", properties_by_name as usize),
            ("subentities", subentities as usize),
            ("setSubentities:", set_subentities as usize),
            ("subentitiesByName", subentities_by_name as usize),
            ("superentity", superentity as usize),
            ("managedObjectModel", no_context as usize),
            ("isKindOfEntity:", is_kind_of as usize),
        ],
    );
}

fn register_object() {
    let object = define_class("NSManagedObject", "NSObject", INSTANCE_SIZE);
    class_methods(object, &[("contextShouldIgnoreUnmodeledPropertyChanges", yes as usize)]);
    methods(
        object,
        &[
            ("initWithEntity:insertIntoManagedObjectContext:", init_object as usize),
            ("entity", entity_of as usize),
            ("managedObjectContext", no_context as usize),
            ("valueForUndefinedKey:", value_for_key as usize),
            ("setValue:forUndefinedKey:", set_value_for_key as usize),
            ("primitiveValueForKey:", value_for_key as usize),
            ("setPrimitiveValue:forKey:", set_value_for_key as usize),
            ("changedValues", changed_values as usize),
            ("isFault", no as usize),
            ("isInserted", no as usize),
            ("isUpdated", no as usize),
            ("isDeleted", no as usize),
            ("hasChanges", no as usize),
            ("hasPersistentChangedValues", no as usize),
            ("faultingState", no as usize),
            ("validateForInsert:", valid as usize),
            ("validateForUpdate:", valid as usize),
            ("validateForDelete:", valid as usize),
            ("willAccessValueForKey:", return_nothing as usize),
            ("didAccessValueForKey:", return_nothing as usize),
            ("awakeFromInsert", return_nothing as usize),
            ("awakeFromFetch", return_nothing as usize),
            ("awakeFromSnapshotEvents:", return_nothing as usize),
            ("willSave", return_nothing as usize),
            ("didSave", return_nothing as usize),
            ("prepareForDeletion", return_nothing as usize),
            ("willTurnIntoFault", return_nothing as usize),
            ("didTurnIntoFault", return_nothing as usize),
        ],
    );
}

extern "C" fn yes(_: Class, _: Sel) -> bool {
    true
}

extern "C" fn no(_: Id, _: Sel) -> usize {
    0
}

extern "C" fn valid(_: Id, _: Sel, _error: *mut Id) -> bool {
    true
}

extern "C" fn no_context(_: Id, _: Sel) -> Id {
    0
}

/// No context can exist here, so Apple's complaint about a nil one is the answer.
extern "C" fn entity_for_name(_: Class, _: Sel, name: Id, _context: Id) -> Id {
    let name = if name == 0 { String::new() } else { string::get(name) };
    collections::raise_named(
        "NSInternalInconsistencyException",
        format!(
            "+entityForName: nil is not a legal NSManagedObjectContext parameter searching for entity name '{name}'"
        ),
    );
    0
}

fn stored(this: Id, key: &'static str) -> Id {
    property_get(this, key).unwrap_or(0) as Id
}

define_property!(name, set_name, "entityName", copy, 0);
define_property!(is_abstract, set_abstract, "entityAbstract", bool, false);
define_property!(user_info, set_user_info, "entityUserInfo", copy, 0);
define_property!(given_renaming, set_renaming, "entityRenaming", copy, 0);
define_property!(hash_modifier, set_hash_modifier, "entityHashModifier", copy, 0);
define_property!(given_class_name, set_class_name, "entityClassName", copy, 0);

extern "C" fn class_name(this: Id, selector: Sel) -> Id {
    match given_class_name(this, selector) {
        0 => string::make(DEFAULT_CLASS_NAME),
        set => set,
    }
}

/// The name, unless another was given for migration.
extern "C" fn renaming(this: Id, selector: Sel) -> Id {
    match given_renaming(this, selector) {
        0 => stored(this, NAME),
        set => set,
    }
}

fn list(this: Id, key: &'static str) -> Vec<Id> {
    match stored(this, key) {
        0 => Vec::new(),
        array => collections::array_items(array),
    }
}

extern "C" fn properties(this: Id, _: Sel) -> Id {
    match stored(this, PROPERTIES_KEY) {
        0 => counted::autorelease(collections::array_from(&[])),
        array => array,
    }
}

extern "C" fn set_properties(this: Id, _: Sel, array: Id) {
    let copy = if array == 0 {
        0
    } else {
        runtime::send(array, "copy", &[])
    };
    property_set_object(this, PROPERTIES_KEY, copy);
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
    by_name(list(this, PROPERTIES_KEY))
}

extern "C" fn subentities(this: Id, _: Sel) -> Id {
    match stored(this, SUBENTITIES) {
        0 => counted::autorelease(collections::array_from(&[])),
        array => array,
    }
}

/// Each child also learns its parent.
extern "C" fn set_subentities(this: Id, _: Sel, array: Id) {
    for old in list(this, SUBENTITIES) {
        property_set_object(old, SUPERENTITY, 0);
    }
    let copy = if array == 0 {
        0
    } else {
        runtime::send(array, "copy", &[])
    };
    property_set_object(this, SUBENTITIES, copy);
    for child in list(this, SUBENTITIES) {
        property_set_object(child, SUPERENTITY, this);
    }
}

extern "C" fn subentities_by_name(this: Id, _: Sel) -> Id {
    by_name(list(this, SUBENTITIES))
}

extern "C" fn superentity(this: Id, _: Sel) -> Id {
    stored(this, SUPERENTITY)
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

extern "C" fn init_object(this: Id, _: Sel, entity: Id, _context: Id) -> Id {
    if entity == 0 {
        collections::raise_named(
            "NSInvalidArgumentException",
            "An NSManagedObject cannot be made without an entity.".into(),
        );
        return 0;
    }
    property_set_object(this, ENTITY, entity);
    this
}

extern "C" fn entity_of(this: Id, _: Sel) -> Id {
    stored(this, ENTITY)
}

fn values() -> MutexGuard<'static, Option<HashMap<Id, Vec<(String, Id)>>>> {
    VALUES.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Reports whether the object's entity, or one it descends from, has a property called `key`.
fn modelled(this: Id, key: &str) -> bool {
    let mut entity = stored(this, ENTITY);
    let mut seen = Vec::new();
    while entity != 0 && !seen.contains(&entity) {
        let found = list(entity, PROPERTIES_KEY).into_iter().any(|property| {
            let name = runtime::send(property, "name", &[]);
            name != 0 && string::get(name) == key
        });
        if found {
            return true;
        }
        seen.push(entity);
        entity = stored(entity, SUPERENTITY);
    }
    false
}

fn unknown_key(this: Id, key: &str) {
    let class = runtime::lock().class_of(this);
    let class = runtime::lock().class_name(class);
    collections::raise_named(
        "NSUnknownKeyException",
        format!("[<{class} {this:#x}>]: this class is not key value coding-compliant for the key {key}."),
    );
}

extern "C" fn value_for_key(this: Id, _: Sel, key: Id) -> Id {
    let key = string::get(key);
    if !modelled(this, &key) {
        unknown_key(this, &key);
        return 0;
    }
    values()
        .as_ref()
        .and_then(|table| table.get(&this))
        .and_then(|values| values.iter().find(|(name, _)| *name == key))
        .map_or(0, |&(_, value)| value)
}

extern "C" fn set_value_for_key(this: Id, _: Sel, value: Id, key: Id) {
    let key = string::get(key);
    if !modelled(this, &key) {
        return unknown_key(this, &key);
    }
    if value != 0 {
        counted::keep(value);
    }
    let old = {
        let mut table = values();
        let values = table.get_or_insert_with(HashMap::new).entry(this).or_default();
        match values.iter_mut().find(|(name, _)| *name == key) {
            Some(slot) => std::mem::replace(&mut slot.1, value),
            None => {
                values.push((key, value));
                0
            }
        }
    };
    if old != 0 {
        counted::release(old);
    }
}

/// A transient object has never been saved, so everything set on it is a change.
extern "C" fn changed_values(this: Id, _: Sel) -> Id {
    let set: Vec<(String, Id)> = values()
        .as_ref()
        .and_then(|table| table.get(&this).cloned())
        .unwrap_or_default();
    let null = runtime::send(runtime::class_named("NSNull"), "null", &[]);
    let pairs: Vec<(Id, Id)> = set
        .iter()
        .map(|(key, value)| (string::make(key), if *value == 0 { null } else { *value }))
        .collect();
    counted::autorelease(collections::dictionary_from(&pairs))
}
