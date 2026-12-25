//! Changing or deleting many saved objects at once, without making objects of them.
//!
//! Used by `super::{fetching, register}`. Uses `super::{cells, errors, fetching, names, objects, saving, shapes,
//! state, stores}`, `core_data::{collections, string}`, `shared::described` and `apple_objects::runtime`.
//!
//! Main parts, in order: `register`, `execute`, deleting, updating, inserting, and the results.

use std::collections::HashMap;
use std::sync::Arc;

use super::cells::{taken, to_plain};
use super::errors::{self, failure, give};
use super::shapes::{shape_of, Sort};
use super::state::{state, Cell, Identity, Key};
use super::stores::{self, Change, Refusal};
use super::{fetching, names};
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
    let (done, result) = if is("NSBatchDeleteRequest") {
        (delete(context, request), "NSBatchDeleteResult")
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

/// Commits changes store by store; objects that contexts have already stay as they are, as on Apple's phones.
fn commit(changes: Vec<Change>) -> Result<(), Id> {
    let mut by_store: HashMap<Id, Vec<Change>> = HashMap::new();
    for change in changes {
        let store = state().identity(change.key).store;
        by_store.entry(store).or_default().push(change);
    }
    for (store, changes) in by_store {
        match stores::commit(store, changes) {
            Ok(()) => {}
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

fn delete(context: Id, request: Id) -> Result<Vec<Key>, Id> {
    let named = crate::apple::shared::properties::property_get(request, "objectNames").unwrap_or(0) as Id;
    let keys = if named != 0 {
        collections::array_items(named).into_iter().map(names::key_of).collect()
    } else {
        fetching::keys(context, runtime::send(request, "fetchRequest", &[]))?
    };
    let keys = saved_only(keys);
    let gone: std::collections::HashSet<Key> = keys.iter().copied().collect();
    let mut changes: HashMap<Key, Change> = HashMap::new();
    {
        let state = state();
        for &key in &keys {
            let Some(row) = state.stored_row(key) else {
                continue;
            };
            // Others let go of it.
            for cell in &row.cells {
                let linked = match cell {
                    Cell::One(key) => std::slice::from_ref(key),
                    Cell::Many(list) => list.as_slice(),
                    _ => &[],
                };
                for &other in linked.iter().filter(|other| !gone.contains(other)) {
                    let Some(there) = state.stored_row(other) else {
                        continue;
                    };
                    let change = changes.entry(other).or_insert_with(|| Change {
                        key: other,
                        shape: there.shape,
                        cells: Some(there.cells.clone()),
                        seen: Some(there.version),
                    });
                    for cell in change.cells.iter_mut().flatten() {
                        match cell {
                            Cell::One(linked) if gone.contains(linked) => *cell = Cell::Nothing,
                            Cell::Many(list) if list.iter().any(|linked| gone.contains(linked)) => {
                                let rest = list.iter().copied().filter(|linked| !gone.contains(linked));
                                *cell = Cell::Many(Arc::new(rest.collect()));
                            }
                            _ => {}
                        }
                    }
                }
            }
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
    }
    commit(changes.into_values().collect())?;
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
        let object = super::objects::object_for(context, key);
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
    commit(changes)?;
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
    let mut changes = Vec::new();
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
        });
        keys.push(key);
        changes.push(Change {
            key,
            shape: place,
            cells: Some(cells),
            seen: None,
        });
    }
    super::saving::obtain_ids(context, &keys)?;
    commit(changes)?;
    Ok(keys)
}
