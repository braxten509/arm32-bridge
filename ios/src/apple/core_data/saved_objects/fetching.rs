//! Searching: `NSFetchRequest` and what a context answers to one.
//!
//! Used by `super::{objects, register, results}`. Uses `super::{batches, contexts, errors, names, objects, screening,
//! shapes, state}`, `core_data::{collections, predicate, string}`, `shared::{counted, described, object}` and
//! `apple_objects::runtime`.
//!
//! Every search goes over the rows in memory. Rows that plainly don't fit are passed over before an object is
//! made for them (`super::screening`), so looking for one word among many thousands is quick.
//!
//! Main parts, in order: `register`, `search`, the kinds of answers, grouping, and the methods.

use std::cell::Cell as Flag;

use super::errors::{self, complain, failure, give};
use super::objects::{linked, object_for, read};
use super::shapes::{shape_of, Sort};
use super::state::{state, Key};
use super::{batches, contexts, names, screening, sharing};
use crate::apple::core_data::predicate::{matches, sorted_by};
use crate::apple::core_data::{collections, string};
use crate::apple::shared::counted;
use crate::apple::shared::described::Kind::{self as Holds, Copied, Strong, Whole};
use crate::apple::shared::described::{describe, Described, BARE};
use crate::apple::shared::object::{class_methods, methods};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

/// `NSFetchRequestResultType`.
const OBJECTS: usize = 0;
const NAMES: usize = 1;
const DICTIONARIES: usize = 2;
const COUNT: usize = 4;

const TABLE: &[Described] = &[
    Described {
        name: "NSPersistentStoreRequest",
        properties: &[("affectedStores", Copied)],
        ..BARE
    },
    Described {
        name: "NSFetchRequest",
        parent: "NSPersistentStoreRequest",
        properties: &[
            ("entity", Strong),
            ("entityName", Copied),
            ("predicate", Strong),
            ("sortDescriptors", Copied),
            ("fetchLimit", Whole(0)),
            ("fetchOffset", Whole(0)),
            ("fetchBatchSize", Whole(0)),
            ("resultType", Whole(0)),
            ("includesSubentities", Holds::Flag(true)),
            ("includesPropertyValues", Holds::Flag(true)),
            ("includesPendingChanges", Holds::Flag(true)),
            ("returnsObjectsAsFaults", Holds::Flag(true)),
            ("returnsDistinctResults", Holds::Flag(false)),
            ("shouldRefreshRefetchedObjects", Holds::Flag(false)),
            ("propertiesToFetch", Copied),
            ("propertiesToGroupBy", Copied),
            ("havingPredicate", Strong),
            ("relationshipKeyPathsForPrefetching", Copied),
        ],
        ..BARE
    },
    Described {
        name: "NSAsynchronousFetchRequest",
        parent: "NSPersistentStoreRequest",
        properties: &[("fetchRequest", Strong), ("estimatedResultCount", Whole(0))],
        ..BARE
    },
    Described {
        name: "NSPersistentStoreResult",
        properties: &[("result", Strong), ("resultType", Whole(0))],
        ..BARE
    },
    Described {
        name: "NSPersistentStoreAsynchronousResult",
        parent: "NSPersistentStoreResult",
        properties: &[
            ("managedObjectContext", Strong),
            ("operationError", Strong),
            ("progress", Strong),
        ],
        ..BARE
    },
    Described {
        name: "NSAsynchronousFetchResult",
        parent: "NSPersistentStoreAsynchronousResult",
        properties: &[("finalResult", Strong), ("fetchRequest", Strong)],
        ..BARE
    },
];

thread_local! {
    static SEARCHING: Flag<bool> = const { Flag::new(false) };
}

/// Whether this thread is searching: an object then also equals its twin of another context.
pub(super) fn is_searching() -> bool {
    SEARCHING.with(Flag::get)
}

pub(super) fn register() {
    describe(TABLE);
    let request = runtime::class_named("NSFetchRequest");
    class_methods(request, &[("fetchRequestWithEntityName:", with_entity_name as usize)]);
    methods(
        request,
        &[
            ("initWithEntityName:", init_with_entity_name as usize),
            ("entityName", entity_name as usize),
            ("requestType", fetch_type as usize),
            ("execute:", execute_here as usize),
        ],
    );
    methods(
        runtime::class_named("NSAsynchronousFetchRequest"),
        &[
            ("initWithFetchRequest:completionBlock:", init_async as usize),
            ("requestType", fetch_type as usize),
        ],
    );
    methods(
        runtime::class_named("NSManagedObjectContext"),
        &[
            ("executeFetchRequest:error:", execute as usize),
            ("countForFetchRequest:error:", count as usize),
            ("executeRequest:error:", execute_any as usize),
        ],
    );
}

fn whole(request: Id, name: &str) -> usize {
    runtime::send(request, name, &[])
}

fn flag(request: Id, name: &str) -> bool {
    whole(request, name) & 0xFF != 0
}

fn list(request: Id, name: &str) -> Vec<Id> {
    match runtime::send(request, name, &[]) {
        0 => Vec::new(),
        array => collections::array_items(array),
    }
}

fn array(list: &[Id]) -> Id {
    counted::autorelease(collections::array_from(list))
}

/// The entity a request is about, found by its name in the context's model if need be.
pub(super) fn entity_of(request: Id, context: Id) -> Id {
    let entity = runtime::send(request, "entity", &[]);
    if entity != 0 {
        return entity;
    }
    let name = runtime::send(request, "entityName", &[]);
    let model = contexts::model_of(context);
    if name == 0 || model == 0 {
        return 0;
    }
    collections::dictionary_get(runtime::send(model, "entitiesByName", &[]), name)
}

/// The keys of an entity's objects as the context sees them: those saved, its parents' new ones, its own.
fn candidates(context: Id, kin: &[usize], root: usize, new_ones: bool) -> Vec<Key> {
    sharing::catch_up_for(context);
    let coordinator = contexts::coordinator_of(context);
    let state = state();
    let mut keys: Vec<Key> = Vec::new();
    let stores = state
        .coordinators
        .get(&coordinator)
        .map_or(&[][..], |known| &known.stores);
    for store in stores.iter().filter_map(|store| state.stores.get(store)) {
        let rows = store.rows.range((root, i64::MIN)..=(root, i64::MAX));
        keys.extend(
            rows.filter(|(_, (_, row))| kin.contains(&row.shape))
                .map(|(_, (key, _))| *key),
        );
    }
    let mut chain = Vec::new();
    let mut current = context;
    while let Some(known) = state.contexts.get(&current).filter(|_| current != 0) {
        chain.push(known);
        current = known.parent;
    }
    // From the topmost context down, each adds its new objects and takes away the deleted ones.
    let depth = chain.len();
    for (place, known) in chain.into_iter().rev().enumerate() {
        let own = place + 1 == depth;
        let mut gone = std::collections::HashSet::new();
        for held in known.touched.iter().filter_map(|object| state.objects.get(object)) {
            if held.deleted {
                gone.insert(held.key);
            } else if held.inserted && kin.contains(&held.shape) && (new_ones || !own) {
                keys.push(held.key);
            }
        }
        if !gone.is_empty() {
            keys.retain(|key| !gone.contains(key));
        }
    }
    keys
}

/// The objects a request finds, in order, before its limits.
fn found(context: Id, request: Id) -> Result<Vec<Id>, Id> {
    let entity = entity_of(request, context);
    if entity == 0 {
        let name = runtime::send(request, "entityName", &[]);
        let name = if name == 0 { "nil".into() } else { string::get(name) };
        complain(
            "NSInvalidArgumentException",
            format!("executeFetchRequest:error: A fetch request must have an entity. ({name})"),
        );
        return Err(failure(errors::FILE_CANNOT_BE_READ, "The request has no entity.", &[]));
    }
    let (model, place) = shape_of(entity);
    let shape = &model.shapes[place];
    let only_itself = [place];
    let kin = if flag(request, "includesSubentities") {
        &shape.kin[..]
    } else {
        &only_itself
    };
    let keys = candidates(context, kin, shape.root, flag(request, "includesPendingChanges"));
    let predicate = runtime::send(request, "predicate", &[]);
    let sorting = runtime::send(request, "sortDescriptors", &[]);
    let wanted = screening::passing(context, &model, predicate, keys);
    let was = SEARCHING.with(|searching| searching.replace(true));
    let mut objects = Vec::new();
    for (key, sure) in wanted {
        let object = object_for(context, key);
        if object != 0 && (sure || matches(predicate, object)) {
            objects.push(object);
        }
    }
    if sorting != 0 && objects.len() > 1 {
        objects = sorted_by(objects, sorting);
    }
    SEARCHING.with(|searching| searching.set(was));
    Ok(objects)
}

fn limited(mut objects: Vec<Id>, request: Id) -> Vec<Id> {
    let offset = whole(request, "fetchOffset").min(objects.len());
    objects.drain(..offset);
    let limit = whole(request, "fetchLimit");
    if limit > 0 {
        objects.truncate(limit);
    }
    objects
}

/// The managed objects a request finds.
pub(super) fn search(context: Id, request: Id) -> Result<Vec<Id>, Id> {
    let objects = limited(found(context, request)?, request);
    if flag(request, "shouldRefreshRefetchedObjects") {
        for &object in &objects {
            contexts::refresh(object, true);
        }
    }
    Ok(objects)
}

fn answer(context: Id, request: Id) -> Result<Id, Id> {
    match whole(request, "resultType") {
        NAMES => {
            let ids: Vec<Id> = search(context, request)?
                .into_iter()
                .map(|object| runtime::send(object, "objectID", &[]))
                .collect();
            Ok(array(&ids))
        }
        DICTIONARIES => dictionaries(context, request),
        COUNT => {
            let count = search(context, request)?.len();
            Ok(array(&[collections::number_int(count as i64)]))
        }
        OBJECTS => Ok(array(&search(context, request)?)),
        other => {
            crate::log!("Core Data: a request for kind {other} of results; objects are given");
            Ok(array(&search(context, request)?))
        }
    }
}

// ----- Dictionaries instead of objects -----

/// The name of a property that is named or described.
fn name_of(property: Id) -> String {
    if string::is_string(property) {
        string::get(property)
    } else {
        match runtime::send(property, "name", &[]) {
            0 => String::new(),
            name => string::get(name),
        }
    }
}

/// Apple's functions over a whole group, and what they are called in a key path.
const OVER_ALL: [(&str, &str); 5] = [
    ("sum:", "@sum"),
    ("max:", "@max"),
    ("min:", "@min"),
    ("average:", "@avg"),
    ("count:", "@count"),
];

/// What a wanted property is for a group of objects; one that isn't worked out over all is the first one's.
fn value_for(property: Id, group: &[Id]) -> Id {
    let first = group.first().copied().unwrap_or(0);
    if string::is_string(property) || !runtime::responds(property, "expression") {
        let path = counted::autorelease(string::make(&name_of(property)));
        return runtime::send(first, "valueForKeyPath:", &[path]);
    }
    let expression = runtime::send(property, "expression", &[]);
    let function = match runtime::send(expression, "expressionType", &[]) {
        // `NSFunctionExpressionType`
        4 => string::get(runtime::send(expression, "function", &[])),
        _ => String::new(),
    };
    let Some((_, operator)) = OVER_ALL.iter().find(|(name, _)| *name == function) else {
        return runtime::send(expression, "expressionValueWithObject:context:", &[first, 0]);
    };
    let argument = runtime::send(expression, "arguments", &[]);
    let argument = collections::array_items(argument).first().copied().unwrap_or(0);
    let path = match runtime::send(argument, "expressionType", &[]) {
        // `NSKeyPathExpressionType`
        3 => string::get(runtime::send(argument, "keyPath", &[])),
        _ => String::new(),
    };
    if *operator == "@count" {
        let there = group.iter().filter(|&&object| {
            let path = counted::autorelease(string::make(&path));
            path == 0 || string::get(path).is_empty() || runtime::send(object, "valueForKeyPath:", &[path]) != 0
        });
        return collections::number_int(there.count() as i64);
    }
    let path = counted::autorelease(string::make(&format!("{operator}.{path}")));
    runtime::send(array(group), "valueForKeyPath:", &[path])
}

fn dictionaries(context: Id, request: Id) -> Result<Id, Id> {
    let objects = found(context, request)?;
    let mut wanted = list(request, "propertiesToFetch");
    if wanted.is_empty() {
        let all = runtime::send(entity_of(request, context), "attributesByName", &[]);
        wanted = collections::dictionary_pairs(all)
            .into_iter()
            .map(|(name, _)| name)
            .collect();
    }
    let by = list(request, "propertiesToGroupBy");
    let over_all = |property: Id| {
        !string::is_string(property) && runtime::responds(property, "expression") && {
            let expression = runtime::send(property, "expression", &[]);
            runtime::send(expression, "expressionType", &[]) == 4 && {
                let function = string::get(runtime::send(expression, "function", &[]));
                OVER_ALL.iter().any(|(name, _)| *name == function)
            }
        }
    };
    let mut groups: Vec<(Vec<Id>, Vec<Id>)> = Vec::new();
    if !by.is_empty() {
        for object in objects {
            let values: Vec<Id> = by.iter().map(|&property| value_for(property, &[object])).collect();
            let same = |other: &[Id]| {
                let pairs = other.iter().zip(&values);
                pairs
                    .into_iter()
                    .all(|(&one, &two)| one == two || (one != 0 && runtime::send(one, "isEqual:", &[two]) & 0xFF != 0))
            };
            match groups.iter_mut().find(|(known, _)| same(known)) {
                Some((_, group)) => group.push(object),
                None => groups.push((values, vec![object])),
            }
        }
    } else if wanted.iter().any(|&property| over_all(property)) {
        groups.push((Vec::new(), objects));
    } else {
        groups.extend(objects.into_iter().map(|object| (Vec::new(), vec![object])));
    }
    let having = runtime::send(request, "havingPredicate", &[]);
    let mut made: Vec<Id> = Vec::new();
    for (_, group) in groups {
        let pairs: Vec<(Id, Id)> = wanted
            .iter()
            .map(|&property| (name_of(property), value_for(property, &group)))
            .filter(|(_, value)| *value != 0)
            .map(|(name, value)| (counted::autorelease(string::make(&name)), value))
            .collect();
        let dictionary = counted::autorelease(collections::dictionary_from(&pairs));
        let is_new = |known: &Id| runtime::send(*known, "isEqual:", &[dictionary]) & 0xFF == 0;
        if flag(request, "returnsDistinctResults") && !made.iter().all(is_new) {
            continue;
        }
        if having == 0 || matches(having, dictionary) {
            made.push(dictionary);
        }
    }
    Ok(array(&limited(made, request)))
}

// ----- Stored searches of an object -----

/// The value of an `NSFetchedPropertyDescription`: its search, with the object as `$FETCH_SOURCE`.
pub(super) fn stored_search(object: Id, context: Id, property: Id) -> Id {
    let request = runtime::send(property, "fetchRequest", &[]);
    if request == 0 || context == 0 {
        return array(&[]);
    }
    let request = counted::autorelease(runtime::send(request, "copy", &[]));
    let predicate = runtime::send(request, "predicate", &[]);
    if predicate != 0 {
        let text = |words: &str| counted::autorelease(string::make(words));
        let variables =
            collections::dictionary_from(&[(text("FETCH_SOURCE"), object), (text("FETCHED_PROPERTY"), property)]);
        let variables = counted::autorelease(variables);
        let filled = runtime::send(predicate, "predicateWithSubstitutionVariables:", &[variables]);
        runtime::send(request, "setPredicate:", &[filled]);
    }
    search(context, request).map_or_else(|_| array(&[]), |objects| array(&objects))
}

/// Reads what the named relationships of these objects lead to, so that it is there when asked for.
fn prefetch(objects: &[Id], paths: &[Id]) {
    for path in paths.iter().map(|&path| string::get(path)) {
        let first = path.split('.').next().unwrap_or(&path).to_string();
        for &object in objects {
            let place = state().objects.get(&object).and_then(|held| {
                let place = held.shape().place(&first)?;
                matches!(held.shape().fields[place].sort, Sort::Link(_)).then_some(place)
            });
            if let Some(place) = place {
                read(object, place);
                linked(object, place);
            }
        }
    }
}

// ----- Methods -----

extern "C" fn fetch_type(_: Id, _: Sel) -> usize {
    1
}

extern "C" fn with_entity_name(class: Class, _: Sel, name: Id) -> Id {
    let made = runtime::send(class, "alloc", &[]);
    counted::autorelease(runtime::send(made, "initWithEntityName:", &[name]))
}

extern "C" fn init_with_entity_name(this: Id, _: Sel, name: Id) -> Id {
    runtime::send(this, "setEntityName:", &[name]);
    this
}

extern "C" fn entity_name(this: Id, _: Sel) -> Id {
    match runtime::send(this, "entity", &[]) {
        0 => crate::apple::shared::properties::property_get(this, "entityName").unwrap_or(0) as Id,
        entity => runtime::send(entity, "name", &[]),
    }
}

extern "C" fn init_async(this: Id, _: Sel, request: Id, block: Id) -> Id {
    runtime::send(this, "setFetchRequest:", &[request]);
    if block != 0 {
        let copy = runtime::send(block, "copy", &[]);
        crate::apple::shared::properties::property_set_object(this, "completionBlock", copy);
        counted::release(copy);
    }
    this
}

/// `-[NSFetchRequest execute:]` searches in the context whose block is running.
extern "C" fn execute_here(this: Id, selector: Sel, error: *mut Id) -> Id {
    match super::queues::working_on() {
        0 => {
            complain(
                "NSInternalInconsistencyException",
                "execute: can only be used within a context's block.".into(),
            );
            0
        }
        context => execute(context, selector, this, error),
    }
}

pub(super) extern "C" fn execute(this: Id, _: Sel, request: Id, error: *mut Id) -> Id {
    if request == 0 {
        return 0;
    }
    match answer(this, request) {
        Ok(result) => {
            if whole(request, "resultType") == OBJECTS {
                let paths = list(request, "relationshipKeyPathsForPrefetching");
                if !paths.is_empty() {
                    prefetch(&collections::array_items(result), &paths);
                }
            }
            result
        }
        Err(problem) => {
            give(error, problem);
            0
        }
    }
}

pub(super) extern "C" fn count(this: Id, _: Sel, request: Id, error: *mut Id) -> usize {
    match search(this, request) {
        Ok(objects) => objects.len(),
        Err(problem) => {
            give(error, problem);
            // `NSNotFound`
            isize::MAX as usize
        }
    }
}

extern "C" fn execute_any(this: Id, selector: Sel, request: Id, error: *mut Id) -> Id {
    if request == 0 {
        return 0;
    }
    if runtime::is_kind_of(request, runtime::class_named("NSFetchRequest")) {
        return execute(this, selector, request, error);
    }
    if runtime::is_kind_of(request, runtime::class_named("NSAsynchronousFetchRequest")) {
        let result = runtime::send(runtime::class_named("NSAsynchronousFetchResult"), "alloc", &[]);
        let result = counted::autorelease(runtime::send(result, "init", &[]));
        let inner = runtime::send(request, "fetchRequest", &[]);
        let objects = execute(this, selector, inner, error);
        runtime::send(result, "setFinalResult:", &[objects]);
        runtime::send(result, "setFetchRequest:", &[request]);
        runtime::send(result, "setManagedObjectContext:", &[this]);
        let block = crate::apple::shared::properties::property_get(request, "completionBlock").unwrap_or(0) as usize;
        if block != 0 {
            crate::apple::screens::controls::call_block_later(block, [result, 0, 0]);
        }
        return result;
    }
    batches::execute(this, request, error)
}

/// The keys of the objects a request finds, for work on many at once.
pub(super) fn keys(context: Id, request: Id) -> Result<Vec<Key>, Id> {
    let objects = search(context, request)?;
    Ok(objects
        .into_iter()
        .map(|object| names::key_of(runtime::send(object, "objectID", &[])))
        .collect())
}
