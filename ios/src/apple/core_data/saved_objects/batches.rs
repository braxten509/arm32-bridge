//! Changing or deleting many saved objects at once, without making objects of them.
//!
//! Used by `super::{fetching, register}`. Uses `super::{cells, errors, fetching, names, objects, saving, shapes,
//! state, stores}`, `core_data::{collections, string}`, `shared::described` and `apple_objects::runtime`.
//!
//! Main parts, in order: `register`, `execute`, deleting, updating, inserting, and the results.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use super::cells::{taken, to_plain};
use super::errors::{self, failure, give};
use super::saving::Going;
use super::settling::Settled;
use super::shapes::{shape_of, Rule, Sort};
use super::state::{state, Cell, Identity, Key};
use super::stores::{self, Change, Refusal};
use super::{contexts, fetching, history, history_storage, merging, names, sharing, unique};
use crate::apple::core_data::{collections, string};
use crate::apple::shared::counted;
use crate::apple::shared::described::Answer::Fill;
use crate::apple::shared::described::Kind::{Copied, Flag, Strong, Whole};
use crate::apple::shared::described::{describe, Described, BARE};
use crate::apple::shared::object::{class_methods, methods};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

/// What a batch request is to answer: whether it worked, the objects' names, or how many there were.
const NAMES: usize = 1;
const COUNT: usize = 2;

const TABLE: &[Described] = &[
    Described {
        name: "NSBatchDeleteRequest",
        parent: "NSPersistentStoreRequest",
        properties: &[("fetchRequest", Copied), ("resultType", Whole(0))],
        of_object: &[("initWithFetchRequest:", Fill(&["fetchRequest"]))],
        ..BARE
    },
    Described {
        name: "NSBatchUpdateRequest",
        parent: "NSPersistentStoreRequest",
        properties: &[
            ("entityName", Copied),
            ("entity", Strong),
            ("predicate", Strong),
            ("propertiesToUpdate", Copied),
            ("includesSubentities", Flag(true)),
            ("resultType", Whole(0)),
        ],
        of_object: &[
            ("initWithEntityName:", Fill(&["entityName"])),
            ("initWithEntity:", Fill(&["entity"])),
        ],
        ..BARE
    },
    Described {
        name: "NSBatchInsertRequest",
        parent: "NSPersistentStoreRequest",
        properties: &[
            ("entityName", Copied),
            ("entity", Strong),
            ("objectsToInsert", Copied),
            ("resultType", Whole(0)),
        ],
        of_object: &[
            ("initWithEntityName:objects:", Fill(&["entityName", "objectsToInsert"])),
            ("initWithEntity:objects:", Fill(&["entity", "objectsToInsert"])),
        ],
        ..BARE
    },
    Described {
        name: "NSBatchDeleteResult",
        parent: "NSPersistentStoreResult",
        ..BARE
    },
    Described {
        name: "NSBatchUpdateResult",
        parent: "NSPersistentStoreResult",
        ..BARE
    },
    Described {
        name: "NSBatchInsertResult",
        parent: "NSPersistentStoreResult",
        ..BARE
    },
];

pub(super) fn register() {
    describe(TABLE);
    methods(
        runtime::class_named("NSBatchDeleteRequest"),
        &[("initWithObjectIDs:", with_names as usize)],
    );
    class_methods(
        runtime::class_named("NSBatchUpdateRequest"),
        &[("batchUpdateRequestWithEntityName:", update_named as usize)],
    );
    class_methods(
        runtime::class_named("NSBatchInsertRequest"),
        &[("batchInsertRequestWithEntityName:objects:", insert_named as usize)],
    );
}

extern "C" fn with_names(this: Id, _: Sel, ids: Id) -> Id {
    crate::apple::shared::properties::property_set_object(this, "objectNames", ids);
    this
}

extern "C" fn update_named(class: Class, _: Sel, name: Id) -> Id {
    let made = runtime::send(class, "alloc", &[]);
    counted::autorelease(runtime::send(made, "initWithEntityName:", &[name]))
}

extern "C" fn insert_named(class: Class, _: Sel, name: Id, objects: Id) -> Id {
    let made = runtime::send(class, "alloc", &[]);
    counted::autorelease(runtime::send(made, "initWithEntityName:objects:", &[name, objects]))
}

pub(super) fn execute(context: Id, request: Id, error: *mut Id) -> Id {
    let is = |class: &str| runtime::is_kind_of(request, runtime::class_named(class));
    if !only_databases(context) {
        let class = string::get(runtime::send(runtime::send(request, "class", &[]), "description", &[]));
        errors::complain(
            "NSInternalInconsistencyException",
            format!("Unknown command type <{class}>"),
        );
        return 0;
    }
    let (done, result) = if is("NSBatchDeleteRequest") {
        let done = match denying_link(context) {
            Some(link) => refuse_delete(request, link),
            None => delete(context, request),
        };
        (done, "NSBatchDeleteResult")
    } else if is("NSBatchUpdateRequest") {
        (update(context, request), "NSBatchUpdateResult")
    } else if is("NSBatchInsertRequest") {
        (insert(context, request), "NSBatchInsertResult")
    } else {
        crate::log!("Core Data: a request of an unknown class");
        return 0;
    };
    match done {
        Ok(keys) => {
            let made = runtime::send(runtime::class_named(result), "alloc", &[]);
            let made = counted::autorelease(runtime::send(made, "init", &[]));
            let kind = runtime::send(request, "resultType", &[]);
            let value = match kind {
                NAMES => {
                    let ids: Vec<Id> = keys.into_iter().map(names::name_of).collect();
                    counted::autorelease(collections::array_from(&ids))
                }
                COUNT => collections::number_int(keys.len() as i64),
                _ => collections::number_bool(true),
            };
            runtime::send(made, "setResult:", &[value]);
            runtime::send(made, "setResultType:", &[kind]);
            made
        }
        Err(problem) => {
            give(error, problem);
            0
        }
    }
}

/// Whether all stores of a context are databases, the only ones that know requests for many rows.
fn only_databases(context: Id) -> bool {
    let coordinator = contexts::coordinator_of(context);
    let state = state();
    let stores = state.coordinators.get(&coordinator).map(|known| &known.stores);
    let mut known = stores.into_iter().flatten().filter_map(|store| state.stores.get(store));
    known.all(|store| store.type_name == "SQLite")
}

/// A relationship of the context's models that refuses to lose its other side (the "deny" rule), if there is one.
///
/// One is enough, on any entity, for Apple's databases to refuse every batch delete.
fn denying_link(context: Id) -> Option<Id> {
    let coordinator = contexts::coordinator_of(context);
    let state = state();
    let stores = state.coordinators.get(&coordinator)?.stores.iter();
    let mut fields = stores
        .filter_map(|store| state.stores.get(store))
        .flat_map(|store| store.model.shapes.iter())
        .flat_map(|shape| shape.fields.iter());
    fields
        .find(|field| field.link().is_some_and(|link| link.rule == Rule::Deny))
        .map(|field| field.property)
}

/// The answer to a batch delete that a relationship forbids: an error, or no names when names were asked for.
fn refuse_delete(request: Id, link: Id) -> Result<Vec<Key>, Id> {
    if runtime::send(request, "resultType", &[]) == NAMES {
        return Ok(Vec::new());
    }
    let reason = counted::autorelease(string::make("Delete rule is not supported for batch deletes"));
    Err(failure(
        errors::UNSUPPORTED_FEATURE,
        "A Core Data error occurred.",
        &[("Reason", reason), ("Relationship", link)],
    ))
}

/// Commits changes store by store; objects that contexts have already stay as they are, as on Apple's phones.
fn commit(context: Id, changes: Vec<Change>) -> Result<(), Id> {
    let mut by_store: HashMap<Id, Vec<Change>> = HashMap::new();
    for change in changes {
        let store = state().identity(change.key).store;
        by_store.entry(store).or_default().push(change);
    }
    let mut metadata_cache: Option<(f64, String, String, String, String)> = None;
    for (store, changes) in by_store {
        let (track, notify) = {
            let table = state();
            table.stores.get(&store).map_or((false, false), |held| {
                (held.history_tracking, held.remote_notifications)
            })
        };
        let pending_history = if track && !changes.is_empty() {
            let (timestamp, bundle_identifier, process_identifier, context_name, author) = metadata_cache
                .get_or_insert_with(|| history_storage::capture_metadata(context))
                .clone();
            let recorded: Vec<history_storage::RecordedChange> = {
                let table = state();
                table
                    .stores
                    .get(&store)
                    .map(|held| {
                        changes
                            .iter()
                            .map(|change| {
                                let identity = table.identity(change.key);
                                let change_type = if change.cells.is_none() {
                                    history::CHANGE_DELETE
                                } else if change.seen.is_none() {
                                    history::CHANGE_INSERT
                                } else {
                                    history::CHANGE_UPDATE
                                };
                                history_storage::RecordedChange {
                                    key: change.key,
                                    entity_name: held.model.shapes[change.shape].name.clone(),
                                    primary_key: identity.number,
                                    change_type,
                                    updated_properties: Vec::new(),
                                    tombstone: Vec::new(),
                                }
                            })
                            .collect()
                    })
                    .unwrap_or_default()
            };
            Some(history_storage::PendingHistory {
                timestamp,
                bundle_identifier,
                process_identifier,
                context_name,
                author,
                changes: recorded,
            })
        } else {
            None
        };
        match stores::commit_with_history(store, changes, pending_history) {
            Ok(token_number) => {
                if notify {
                    history_storage::post_remote_change_notification(context, store, token_number);
                }
            }
            Err(Refusal::Failed(problem)) => return Err(problem),
            Err(Refusal::Conflicts(_)) => {
                return Err(failure(
                    errors::MERGE_CONFLICT,
                    "The objects were changed meanwhile.",
                    &[],
                ))
            }
        }
    }
    Ok(())
}

fn saved_only(keys: Vec<Key>) -> Vec<Key> {
    let state = state();
    keys.into_iter()
        .filter(|&key| key != 0 && state.stored_row(key).is_some())
        .collect()
}

/// The objects a value is linked to.
fn links_in(cell: &Cell) -> &[Key] {
    match cell {
        Cell::One(key) => std::slice::from_ref(key),
        Cell::Many(list) => list.as_slice(),
        _ => &[],
    }
}

fn delete(context: Id, request: Id) -> Result<Vec<Key>, Id> {
    let named = crate::apple::shared::properties::property_get(request, "objectNames").unwrap_or(0) as Id;
    let keys = if named != 0 {
        sharing::catch_up_for(context);
        let named = collections::array_items(named).into_iter();
        named
            .map(|name| sharing::own_key(context, names::key_of(name)))
            .collect()
    } else {
        fetching::keys(context, runtime::send(request, "fetchRequest", &[]))?
    };
    let keys = saved_only(keys);
    let gone: HashSet<Key> = keys.iter().copied().collect();
    let mut changes: HashMap<Key, Change> = HashMap::new();
    let mut linked: HashSet<Key> = HashSet::new();
    {
        let state = state();
        let mut stores: HashSet<Id> = HashSet::new();
        for &key in &keys {
            let Some(row) = state.stored_row(key) else {
                continue;
            };
            stores.insert(state.identity(key).store);
            linked.extend(
                row.cells
                    .iter()
                    .flat_map(links_in)
                    .filter(|other| !gone.contains(other)),
            );
            changes.insert(
                key,
                Change {
                    key,
                    shape: row.shape,
                    cells: None,
                    seen: Some(row.version),
                },
            );
        }
        // Relationships without a way back are only known from the other side.
        for store in stores.iter().filter_map(|store| state.stores.get(store)) {
            let has_one_way = |shape: &usize| {
                let fields = &store.model.shapes[*shape].fields;
                let mut links = fields.iter().filter_map(|field| field.link());
                links.any(|link| link.inverse.is_none())
            };
            let one_way: HashSet<usize> = (0..store.model.shapes.len()).filter(has_one_way).collect();
            for (key, row) in store.rows.values().filter(|(_, row)| one_way.contains(&row.shape)) {
                let names_one = || row.cells.iter().flat_map(links_in).any(|other| gone.contains(other));
                if !gone.contains(key) && names_one() {
                    linked.insert(*key);
                }
            }
        }
        // All these let go of the deleted ones.
        for other in linked {
            let Some(there) = state.stored_row(other) else {
                continue;
            };
            let mut cells = there.cells.clone();
            for cell in &mut cells {
                match cell {
                    Cell::One(linked) if gone.contains(linked) => *cell = Cell::Nothing,
                    Cell::Many(list) if list.iter().any(|linked| gone.contains(linked)) => {
                        let rest = list.iter().copied().filter(|linked| !gone.contains(linked));
                        *cell = Cell::Many(Arc::new(rest.collect()));
                    }
                    _ => {}
                }
            }
            changes.insert(
                other,
                Change {
                    key: other,
                    shape: there.shape,
                    cells: Some(cells),
                    seen: Some(there.version),
                },
            );
        }
    }
    commit(context, changes.into_values().collect())?;
    Ok(keys)
}

/// A search for what an update request is about.
fn as_search(request: Id) -> Id {
    let made = runtime::send(runtime::class_named("NSFetchRequest"), "alloc", &[]);
    let made = counted::autorelease(runtime::send(made, "init", &[]));
    for (get, set) in [
        ("entity", "setEntity:"),
        ("entityName", "setEntityName:"),
        ("predicate", "setPredicate:"),
        ("includesSubentities", "setIncludesSubentities:"),
    ] {
        runtime::send(made, set, &[runtime::send(request, get, &[])]);
    }
    made
}

fn text_of(name: Id) -> String {
    if string::is_string(name) {
        string::get(name)
    } else {
        string::get(runtime::send(name, "name", &[]))
    }
}

fn update(context: Id, request: Id) -> Result<Vec<Key>, Id> {
    let search = as_search(request);
    let keys = saved_only(fetching::keys(context, search)?);
    let values = collections::dictionary_pairs(runtime::send(request, "propertiesToUpdate", &[]));
    let expression = runtime::class_named("NSExpression");
    let mut changes = Vec::new();
    for &key in &keys {
        let Some((row, entity)) = ({
            let state = state();
            state.stored_row(key).map(|row| (row, state.identity(key).entity))
        }) else {
            continue;
        };
        let (model, _) = shape_of(entity);
        let mut cells = row.cells.clone();
        for &(name, value) in &values {
            let Some(place) = model.shapes[row.shape].place(&text_of(name)) else {
                continue;
            };
            let Sort::Attribute { kind, transformer, .. } = &model.shapes[row.shape].fields[place].sort else {
                continue;
            };
            let value = if runtime::is_kind_of(value, expression) {
                let object = super::objects::object_for(context, key);
                runtime::send(value, "expressionValueWithObject:context:", &[object, 0])
            } else {
                value
            };
            cells[place] = to_plain(&taken(value, *kind), *kind, transformer);
        }
        changes.push(Change {
            key,
            shape: row.shape,
            cells: Some(cells),
            seen: Some(row.version),
        });
    }
    commit(context, changes)?;
    Ok(keys)
}

fn insert(context: Id, request: Id) -> Result<Vec<Key>, Id> {
    let entity = fetching::entity_of(request, context);
    let objects = runtime::send(request, "objectsToInsert", &[]);
    if entity == 0 || objects == 0 {
        return Err(failure(errors::CANNOT_SAVE, "There is nothing to insert.", &[]));
    }
    let (model, place) = shape_of(entity);
    let shape = &model.shapes[place];
    let mut keys = Vec::new();
    let mut going = Vec::new();
    for values in collections::array_items(objects) {
        let cells = shape.fields.iter().map(|field| match &field.sort {
            Sort::Attribute {
                kind,
                transformer,
                default,
                ..
            } => {
                let name = counted::autorelease(string::make(&field.name));
                let value = match collections::dictionary_get(values, name) {
                    0 => *default,
                    value => value,
                };
                to_plain(&taken(value, *kind), *kind, transformer)
            }
            _ => Cell::Nothing,
        });
        let cells = cells.collect();
        let key = state().new_key(Identity {
            object: 0,
            entity,
            store: 0,
            root: shape.root,
            number: 0,
            reference: None,
        });
        keys.push(key);
        going.push(Going {
            object: 0,
            key,
            shape: place,
            cells: Some(cells),
            seen: None,
            changed: Vec::new(),
        });
    }
    super::saving::obtain_ids(context, &keys)?;
    let mut settled = Settled::default();
    unique::settle(context, &model, &mut going, merging::policy_of(context), &mut settled)?;
    let changes = going.into_iter().map(|one| Change {
        key: one.key,
        shape: one.shape,
        cells: one.cells,
        seen: one.seen.map(|row| row.version),
    });
    commit(context, changes.collect())?;
    keys.retain(|key| !settled.gone.contains(key));
    Ok(keys)
}
