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
use std::collections::HashMap;

use super::errors::{self, complain, failure, give};
use super::objects::{fill, key_of_either, object_for};
use super::shapes::shape_of;
use super::state::{state, Key};
use super::{batches, contexts, custom_store_work, generations, names, screening, sharing};
use crate::apple::core_data::predicate::{matches, sorted_by};
use crate::apple::core_data::{collections, string};
use crate::apple::shared::counted;
use crate::apple::shared::described::Kind::{self as Holds, Copied, Strong, Whole};
use crate::apple::shared::described::{describe, Described, BARE};
use crate::apple::shared::object::{class_methods, methods};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

/// `NSFetchRequestResultType`.
const OBJECTS: usize = 0;
pub(super) const NAMES: usize = 1;
pub(super) const DICTIONARIES: usize = 2;
pub(super) const COUNT: usize = 4;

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

pub(super) fn whole(request: Id, name: &str) -> usize {
    runtime::send(request, name, &[])
}

pub(super) fn flag(request: Id, name: &str) -> bool {
    whole(request, name) & 0xFF != 0
}

pub(super) fn list(request: Id, name: &str) -> Vec<Id> {
    match runtime::send(request, name, &[]) {
        0 => Vec::new(),
        array => collections::array_items(array),
    }
}

pub(super) fn array(list: &[Id]) -> Id {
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

/// The keys of an entity's objects as the context sees them: those saved, its parents' new ones, its own. Without
/// `pending` the context's own changes don't count. `only_in` are the stores to look in; none are all.
fn candidates(context: Id, kin: &[usize], root: usize, pending: bool, only_in: &[Id]) -> Vec<Key> {
    sharing::catch_up_for(context);
    generations::resolve_if_pending(context);
    contexts::spread_deleting(context);
    let coordinator = contexts::coordinator_of(context);
    let (mut keys, has_custom): (Vec<Key>, bool) = {
        let state = state();
        let pinned_id = state
            .contexts
            .get(&context)
            .and_then(|known| known.generation.pinned_id());
        let mut keys: Vec<Key> = Vec::new();
        let (stores, has_custom) = state.coordinators.get(&coordinator).map_or((&[][..], false), |known| {
            (&known.stores[..], known.custom_store_count > 0)
        });
        let wanted = stores
            .iter()
            .filter(|store| only_in.is_empty() || only_in.contains(store));
        for store_id in wanted {
            let Some(store) = state.stores.get(store_id) else {
                continue;
            };
            if store
                .only
                .as_ref()
                .is_some_and(|only| !kin.iter().any(|place| only.contains(place)))
            {
                continue;
            }
            let rows_source = pinned_id
                .and_then(|number| state.generations.get(&number))
                .and_then(|snapshot| snapshot.store_rows.get(store_id))
                .unwrap_or(&store.rows);
            let rows = rows_source.range((root, i64::MIN)..=(root, i64::MAX));
            keys.extend(
                rows.filter(|(_, (_, row))| kin.contains(&row.shape))
                    .map(|(_, (key, _))| *key),
            );
        }
        (keys, has_custom)
    };
    if has_custom {
        keys.extend(custom_store_work::atomic_candidates(coordinator, kin, only_in));
    }
    let state = state();
    let mut chain = Vec::new();
    let mut current = context;
    while let Some(known) = state.contexts.get(&current).filter(|_| current != 0) {
        chain.push(known);
        current = known.parent;
    }
    // From the topmost context down, each adds its new objects and takes away the deleted ones.
    let depth = chain.len();
    for (place, known) in chain.into_iter().rev().enumerate() {
        if place + 1 == depth && !pending {
            break;
        }
        let mut gone = std::collections::HashSet::new();
        for held in known.touched.iter().filter_map(|object| state.objects.get(object)) {
            if held.deleted {
                gone.insert(held.key);
            } else if held.inserted && kin.contains(&held.shape) {
                keys.push(held.key);
            }
        }
        if !gone.is_empty() {
            keys.retain(|key| !gone.contains(key));
        }
    }
    keys
}

/// Searches as long as it lives, also when the game's code stops the search with an exception.
pub(super) struct Search(bool);

impl Search {
    pub(super) fn begin() -> Search {
        Search(SEARCHING.with(|searching| searching.replace(true)))
    }
}

impl Drop for Search {
    fn drop(&mut self) {
        SEARCHING.with(|searching| searching.set(self.0));
    }
}

/// The keys of what a request finds, in no order and before its limits.
pub(super) fn matching(context: Id, request: Id) -> Result<Vec<Key>, Id> {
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
    let pending = flag(request, "includesPendingChanges");
    let keys = candidates(context, kin, shape.root, pending, &list(request, "affectedStores"));
    let predicate = runtime::send(request, "predicate", &[]);
    let wanted = screening::passing(context, &model, predicate, keys, pending);
    let _search = Search::begin();
    let fits = |&(key, sure): &(Key, bool)| {
        sure || {
            let object = object_for(context, key);
            object != 0 && matches(predicate, object)
        }
    };
    Ok(wanted.into_iter().filter(fits).map(|(key, _)| key).collect())
}

/// The part of a list a request's limits leave.
pub(super) fn limited<Item>(mut objects: Vec<Item>, request: Id) -> Vec<Item> {
    let offset = whole(request, "fetchOffset").min(objects.len());
    objects.drain(..offset);
    let limit = whole(request, "fetchLimit");
    if limit > 0 {
        objects.truncate(limit);
    }
    objects
}

/// The objects for these keys, in the order the request asks for.
fn in_order(context: Id, request: Id, keys: Vec<Key>) -> Vec<Id> {
    let objects = keys.into_iter().map(|key| object_for(context, key));
    let objects: Vec<Id> = objects.filter(|&object| object != 0).collect();
    let sorting = runtime::send(request, "sortDescriptors", &[]);
    if sorting == 0 || objects.len() < 2 {
        return objects;
    }
    let _search = Search::begin();
    sorted_by(objects, sorting)
}

/// The managed objects a request finds.
pub(super) fn search(context: Id, request: Id) -> Result<Vec<Id>, Id> {
    let keys = matching(context, request)?;
    let objects = if list(request, "sortDescriptors").is_empty() {
        in_order(context, request, limited(keys, request))
    } else {
        limited(in_order(context, request, keys), request)
    };
    if flag(request, "shouldRefreshRefetchedObjects") {
        for &object in &objects {
            contexts::refresh(object, true);
        }
    }
    Ok(objects)
}

/// The keys of the objects a request finds, for work on many at once.
pub(super) fn keys(context: Id, request: Id) -> Result<Vec<Key>, Id> {
    if list(request, "sortDescriptors").is_empty() {
        return Ok(limited(matching(context, request)?, request));
    }
    let objects = search(context, request)?;
    Ok(objects.into_iter().map(key_of_either).collect())
}

fn answer(context: Id, request: Id) -> Result<Id, Id> {
    if let Some(mixed) = super::mixed_fetching::answer_if_incremental(context, request)? {
        return Ok(mixed);
    }
    match whole(request, "resultType") {
        NAMES => {
            let ids: Vec<Id> = keys(context, request)?.into_iter().map(names::name_of).collect();
            Ok(array(&ids))
        }
        DICTIONARIES => dictionaries(context, request),
        COUNT => {
            let count = limited(matching(context, request)?, request).len();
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
    let keys = matching(context, request)?;
    let made = dictionaries_from_keys(context, request, keys);
    Ok(array(&limited(made, request)))
}

pub(super) fn dictionaries_from_keys(context: Id, request: Id, keys: Vec<Key>) -> Vec<Id> {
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
    // An order by what is only worked out for a group has to wait for the groups.
    let sorting = list(request, "sortDescriptors");
    let is_worked_out = |sort: &Id| {
        let key = runtime::send(*sort, "key", &[]);
        let property = wanted
            .iter()
            .find(|&&property| key != 0 && name_of(property) == string::get(key));
        property.is_some_and(|&property| !string::is_string(property) && runtime::responds(property, "expression"))
    };
    let sorts_groups = sorting.iter().any(is_worked_out);
    let objects = if sorts_groups {
        keys.into_iter().map(|key| object_for(context, key)).collect()
    } else {
        in_order(context, request, keys)
    };
    let mut groups: Vec<Vec<Id>> = Vec::new();
    if !by.is_empty() {
        let mut known = Alike::default();
        for object in objects {
            let values: Vec<Id> = by.iter().map(|&property| value_for(property, &[object])).collect();
            match known.place_of(values) {
                (place, true) => groups[place].push(object),
                (_, false) => groups.push(vec![object]),
            }
        }
    } else if wanted.iter().any(|&property| over_all(property)) {
        groups.push(objects);
    } else {
        groups.extend(objects.into_iter().map(|object| vec![object]));
    }
    let having = runtime::send(request, "havingPredicate", &[]);
    let is_distinct = flag(request, "returnsDistinctResults");
    let mut known = Alike::default();
    let mut made: Vec<Id> = Vec::new();
    for group in groups {
        let values: Vec<Id> = wanted.iter().map(|&property| value_for(property, &group)).collect();
        let pairs: Vec<(Id, Id)> = wanted
            .iter()
            .zip(&values)
            .filter(|(_, value)| **value != 0)
            .map(|(&property, &value)| (counted::autorelease(string::make(&name_of(property))), value))
            .collect();
        if is_distinct && known.place_of(values).1 {
            continue;
        }
        let dictionary = counted::autorelease(collections::dictionary_from(&pairs));
        if having == 0 || matches(having, dictionary) {
            made.push(dictionary);
        }
    }
    if sorts_groups {
        made = sorted_by(made, runtime::send(request, "sortDescriptors", &[]));
    }
    made
}

/// Lists of values that were seen before, found by their hashes.
#[derive(Default)]
struct Alike {
    lists: Vec<Vec<Id>>,
    by_hash: HashMap<usize, Vec<usize>>,
}

impl Alike {
    /// The place of an equal list, and whether there was one before.
    fn place_of(&mut self, values: Vec<Id>) -> (usize, bool) {
        let hashes = values.iter().map(|&value| runtime::send(value, "hash", &[]));
        let hash = hashes.fold(0usize, |all, hash| all.wrapping_mul(31).wrapping_add(hash));
        let is_same = |one: Id, two: Id| one == two || (one != 0 && runtime::send(one, "isEqual:", &[two]) & 0xFF != 0);
        let places = self.by_hash.entry(hash).or_default();
        let lists = &self.lists;
        let found = places.iter().copied().find(|&place| {
            let mut pairs = lists[place].iter().zip(&values);
            pairs.all(|(&one, &two)| is_same(one, two))
        });
        if let Some(place) = found {
            return (place, true);
        }
        places.push(self.lists.len());
        self.lists.push(values);
        (self.lists.len() - 1, false)
    }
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
                if !flag(request, "returnsObjectsAsFaults") {
                    collections::array_items(result).into_iter().for_each(|object| {
                        fill(object);
                    });
                }
                let paths = list(request, "relationshipKeyPathsForPrefetching");
                if !paths.is_empty() {
                    screening::prefetch(&collections::array_items(result), &paths);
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
    match super::mixed_fetching::count_if_incremental(this, request) {
        Ok(Some(total)) => return total,
        Ok(None) => {}
        Err(problem) => {
            give(error, problem);
            return isize::MAX as usize;
        }
    }
    match matching(this, request) {
        Ok(keys) => limited(keys, request).len(),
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
            crate::apple::core_data::run_loop::later::call_block_later(block, [result, 0, 0]);
        }
        return result;
    }
    if runtime::is_kind_of(request, runtime::class_named("NSPersistentHistoryChangeRequest")) {
        return super::history::execute(this, request, error);
    }
    if runtime::is_kind_of(
        request,
        runtime::class_named("NSPersistentCloudKitContainerEventRequest"),
    ) {
        return super::cloud_container::execute_event_request(this, request, error);
    }
    batches::execute(this, request, error)
}
