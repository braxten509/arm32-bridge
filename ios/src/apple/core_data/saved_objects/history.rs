//! Persistent history API classes, tokens, requests, and transaction/change builders.
//!
//! Used by `super::{coordinators, fetching, history_storage, register}`. Uses `super::{contexts,
//! errors, history_storage, names, state}`, `core_data::{collections, plist, predicate, string}`,
//! `services::extras`, `shared::{counted, described, object, properties}` and
//! `apple_objects::runtime`.
//!
//! Main parts, in order: constants and tables, `register`, token storage and coding, history
//! request factory and execution methods, and transaction/change builders.

use std::collections::{BTreeMap, HashMap};
use std::sync::{Mutex, PoisonError};

use super::errors::{self, failure, give};
use super::state::{state, HistoryChangeRecord, HistoryTransactionRecord, Store, Writer};
use super::{contexts, history_storage, names};
use crate::apple::core_data::plist::{self, Value};
use crate::apple::core_data::{collections, predicate, string};
use crate::apple::services::extras;
use crate::apple::shared::counted;
use crate::apple::shared::described::Kind::{Copied, Strong, Weak, Whole};
use crate::apple::shared::described::{describe, Described, BARE};
use crate::apple::shared::object::{class_methods, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

/// `NSPersistentHistoryChangeType`.
pub(super) const CHANGE_INSERT: usize = 0;
pub(super) const CHANGE_UPDATE: usize = 1;
pub(super) const CHANGE_DELETE: usize = 2;

/// `NSPersistentHistoryResultType`.
const RESULT_STATUS_ONLY: usize = 0;
const RESULT_OBJECT_IDS: usize = 1;
const RESULT_COUNT: usize = 2;
const RESULT_TRANSACTIONS_ONLY: usize = 3;
const RESULT_CHANGES_ONLY: usize = 4;
const RESULT_TRANSACTIONS_AND_CHANGES: usize = 5;

const TABLE: &[Described] = &[
    Described {
        name: "NSPersistentHistoryToken",
        ..BARE
    },
    Described {
        name: "NSPersistentHistoryTransaction",
        properties: &[
            ("transactionNumber", Whole(0)),
            ("timestamp", Strong),
            ("bundleID", Copied),
            ("processID", Copied),
            ("contextName", Copied),
            ("author", Copied),
            ("storeID", Copied),
            ("token", Strong),
            ("changes", Copied),
        ],
        ..BARE
    },
    Described {
        name: "NSPersistentHistoryChange",
        properties: &[
            ("changeID", Whole(0)),
            ("changedObjectID", Strong),
            ("changeType", Whole(0)),
            ("tombstone", Copied),
            ("transaction", Weak),
            ("updatedProperties", Copied),
        ],
        ..BARE
    },
    Described {
        name: "NSPersistentHistoryChangeRequest",
        parent: "NSPersistentStoreRequest",
        properties: &[
            ("resultType", Whole(RESULT_TRANSACTIONS_AND_CHANGES as isize)),
            ("token", Strong),
            ("fetchRequest", Strong),
        ],
        ..BARE
    },
    Described {
        name: "NSPersistentHistoryResult",
        parent: "NSPersistentStoreResult",
        ..BARE
    },
];

static TOKENS: Mutex<Option<HashMap<Id, BTreeMap<String, i64>>>> = Mutex::new(None);

/// Registers persistent history classes and their factory methods.
pub(super) fn register() {
    describe(TABLE);
    let token_class = runtime::class_named("NSPersistentHistoryToken");
    class_methods(token_class, &[("supportsSecureCoding", yes_class as usize)]);
    methods(
        token_class,
        &[
            ("copyWithZone:", copy_self as usize),
            ("isEqual:", token_is_equal as usize),
            ("hash", token_hash as usize),
            ("encodeWithCoder:", token_encode as usize),
            ("initWithCoder:", token_decode as usize),
            ("description", token_description as usize),
        ],
    );

    let transaction_class = runtime::class_named("NSPersistentHistoryTransaction");
    class_methods(
        transaction_class,
        &[
            ("entityDescription", history_storage::transaction_entity as usize),
            (
                "entityDescriptionWithContext:",
                history_storage::transaction_entity_with_context as usize,
            ),
            ("fetchRequest", history_storage::transaction_fetch_request as usize),
        ],
    );
    methods(
        transaction_class,
        &[
            ("copyWithZone:", copy_self as usize),
            (
                "objectIDNotification",
                history_storage::transaction_object_id_notification as usize,
            ),
        ],
    );

    let change_class = runtime::class_named("NSPersistentHistoryChange");
    class_methods(
        change_class,
        &[
            ("entityDescription", history_storage::change_entity as usize),
            (
                "entityDescriptionWithContext:",
                history_storage::change_entity_with_context as usize,
            ),
            ("fetchRequest", history_storage::change_fetch_request as usize),
        ],
    );
    methods(change_class, &[("copyWithZone:", copy_self as usize)]);

    class_methods(
        runtime::class_named("NSPersistentHistoryChangeRequest"),
        &[
            ("fetchHistoryAfterDate:", fetch_after_date as usize),
            ("fetchHistoryAfterToken:", fetch_after_token as usize),
            ("fetchHistoryAfterTransaction:", fetch_after_transaction as usize),
            ("fetchHistoryWithFetchRequest:", fetch_with_request as usize),
            ("deleteHistoryBeforeDate:", delete_before_date as usize),
            ("deleteHistoryBeforeToken:", delete_before_token as usize),
            ("deleteHistoryBeforeTransaction:", delete_before_transaction as usize),
            // Ours, not Apple's: SwiftData forgets exactly the transactions its search finds.
            ("gamebridgeDeleteHistoryTransactions:", delete_picked as usize),
        ],
    );

    runtime::on_object_finished(|object| {
        let mut table = TOKENS.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(map) = table.as_mut() {
            map.remove(&object);
        }
    });
}

fn text(words: &str) -> Id {
    counted::autorelease(string::make(words))
}

fn array(list: &[Id]) -> Id {
    counted::autorelease(collections::array_from(list))
}

extern "C" fn yes_class(_: Class, _: Sel) -> bool {
    true
}

extern "C" fn copy_self(this: Id, _: Sel, _zone: usize) -> Id {
    counted::keep(this);
    this
}

// ----- Tokens -----

/// Creates an autoreleased `NSPersistentHistoryToken` for per-store transaction positions.
pub(super) fn make_token(positions: BTreeMap<String, i64>) -> Id {
    let allocated = runtime::send(runtime::class_named("NSPersistentHistoryToken"), "alloc", &[]);
    let token = counted::autorelease(runtime::send(allocated, "init", &[]));
    TOKENS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get_or_insert_with(HashMap::new)
        .insert(token, positions);
    token
}

fn token_positions(token: Id) -> Option<BTreeMap<String, i64>> {
    if token == 0 {
        return None;
    }
    TOKENS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .as_ref()?
        .get(&token)
        .cloned()
}

extern "C" fn token_is_equal(this: Id, _: Sel, other: Id) -> bool {
    if this == other {
        return true;
    }
    if other == 0 || !runtime::is_kind_of(other, runtime::class_named("NSPersistentHistoryToken")) {
        return false;
    }
    token_positions(this) == token_positions(other)
}

extern "C" fn token_hash(this: Id, _: Sel) -> usize {
    let Some(positions) = token_positions(this) else {
        return this;
    };
    let mut combined: usize = 17;
    for (store_uuid, number) in positions {
        for byte in store_uuid.as_bytes() {
            combined = combined.wrapping_mul(31).wrapping_add(usize::from(*byte));
        }
        combined = combined.wrapping_mul(31).wrapping_add(number as usize);
    }
    combined
}

extern "C" fn token_encode(this: Id, _: Sel, coder: Id) {
    let positions = token_positions(this).unwrap_or_default();
    let pairs: Vec<(Id, Id)> = positions
        .into_iter()
        .map(|(uuid, number)| (text(&uuid), collections::number_int(number)))
        .collect();
    let dictionary = counted::autorelease(collections::dictionary_from(&pairs));
    runtime::send(coder, "encodeObject:forKey:", &[dictionary, text("storeTokens")]);
}

extern "C" fn token_decode(this: Id, _: Sel, coder: Id) -> Id {
    let dictionary = runtime::send(coder, "decodeObjectForKey:", &[text("storeTokens")]);
    let mut positions = BTreeMap::new();
    if dictionary != 0 && collections::is_dictionary(dictionary) {
        for (key, value) in collections::dictionary_pairs(dictionary) {
            if string::is_string(key) && collections::is_number(value) {
                positions.insert(string::get(key), collections::number_as_i64(value));
            }
        }
    }
    TOKENS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get_or_insert_with(HashMap::new)
        .insert(this, positions);
    this
}

extern "C" fn token_description(this: Id, _: Sel) -> Id {
    let positions = token_positions(this).unwrap_or_default();
    text(&format!("<NSPersistentHistoryToken: {this:#x} {positions:?}>"))
}

/// Returns the current `NSPersistentHistoryToken` for `stores` (or all coordinator stores if nil/empty).
pub(super) fn current_token_for_stores(coordinator: Id, stores_list: Id) -> Id {
    let requested: Vec<Id> = if stores_list == 0 {
        Vec::new()
    } else {
        collections::array_items(stores_list)
    };
    let positions: BTreeMap<String, i64> = {
        let table = state();
        let all = table
            .coordinators
            .get(&coordinator)
            .map_or(&[][..], |known| &known.stores);
        let mut map = BTreeMap::new();
        for &store_id in all {
            if !requested.is_empty() && !requested.contains(&store_id) {
                continue;
            }
            if let Some(store) = table.stores.get(&store_id) {
                if store.history_tracking {
                    if let Some(last) = store.history.last() {
                        map.insert(store.uuid.clone(), last.transaction_number);
                    }
                }
            }
        }
        map
    };
    if positions.is_empty() {
        0
    } else {
        make_token(positions)
    }
}

// ----- Request factory methods and execution -----

fn make_request(is_delete: bool, result_type: usize, date: Id, token: Id, transaction: Id, fetch: Id) -> Id {
    let allocated = runtime::send(runtime::class_named("NSPersistentHistoryChangeRequest"), "alloc", &[]);
    let request = counted::autorelease(runtime::send(allocated, "init", &[]));
    runtime::send(request, "setResultType:", &[result_type]);
    property_set(request, "historyIsDelete", u64::from(is_delete));
    property_set_object(request, "historyDate", date);
    if token != 0 {
        runtime::send(request, "setToken:", &[token]);
    }
    if transaction != 0 {
        property_set_object(request, "historyTransaction", transaction);
        let transaction_token = runtime::send(transaction, "token", &[]);
        if transaction_token != 0 {
            runtime::send(request, "setToken:", &[transaction_token]);
        }
    }
    if fetch != 0 {
        runtime::send(request, "setFetchRequest:", &[fetch]);
    }
    request
}

extern "C" fn fetch_after_date(_: Class, _: Sel, date: Id) -> Id {
    make_request(false, RESULT_TRANSACTIONS_AND_CHANGES, date, 0, 0, 0)
}

extern "C" fn fetch_after_token(_: Class, _: Sel, token: Id) -> Id {
    make_request(false, RESULT_TRANSACTIONS_AND_CHANGES, 0, token, 0, 0)
}

extern "C" fn fetch_after_transaction(_: Class, _: Sel, transaction: Id) -> Id {
    make_request(false, RESULT_TRANSACTIONS_AND_CHANGES, 0, 0, transaction, 0)
}

extern "C" fn fetch_with_request(_: Class, _: Sel, fetch: Id) -> Id {
    make_request(false, RESULT_TRANSACTIONS_AND_CHANGES, 0, 0, 0, fetch)
}

extern "C" fn delete_before_date(_: Class, _: Sel, date: Id) -> Id {
    make_request(true, RESULT_STATUS_ONLY, date, 0, 0, 0)
}

extern "C" fn delete_before_token(_: Class, _: Sel, token: Id) -> Id {
    make_request(true, RESULT_STATUS_ONLY, 0, token, 0, 0)
}

extern "C" fn delete_before_transaction(_: Class, _: Sel, transaction: Id) -> Id {
    make_request(true, RESULT_STATUS_ONLY, 0, 0, transaction, 0)
}

extern "C" fn delete_picked(_: Class, _: Sel, transactions: Id) -> Id {
    let request = make_request(true, RESULT_STATUS_ONLY, 0, 0, 0, 0);
    property_set_object(request, "historyPicked", transactions);
    request
}

/// Executes an `NSPersistentHistoryChangeRequest` on `context`.
pub(super) fn execute(context: Id, request: Id, error: *mut Id) -> Id {
    let coordinator = contexts::coordinator_of(context);
    if coordinator == 0 {
        give(
            error,
            failure(errors::CANNOT_SAVE, "Context has no persistent store coordinator.", &[]),
        );
        return 0;
    }
    let is_delete = property_get(request, "historyIsDelete").unwrap_or(0) != 0;
    let date_object = property_get(request, "historyDate").unwrap_or(0) as Id;
    let cutoff_date = (date_object != 0).then(|| extras::date_value(date_object));
    let token_object = runtime::send(request, "token", &[]);
    let cutoff_tokens = token_positions(token_object);
    let affected = match runtime::send(request, "affectedStores", &[]) {
        0 => Vec::new(),
        list => collections::array_items(list),
    };
    let result_type = runtime::send(request, "resultType", &[]);
    let fetch_filter = runtime::send(request, "fetchRequest", &[]);

    let target_stores: Vec<Id> = {
        let table = state();
        let all = table
            .coordinators
            .get(&coordinator)
            .map_or(&[][..], |known| &known.stores);
        all.iter()
            .copied()
            .filter(|store_id| affected.is_empty() || affected.contains(store_id))
            .filter(|store_id| table.stores.get(store_id).is_some_and(|store| store.history_tracking))
            .collect()
    };

    if is_delete {
        let picked_object = property_get(request, "historyPicked").unwrap_or(0) as Id;
        let picked = (picked_object != 0).then(|| history_storage::picked_numbers(picked_object));
        match execute_delete(
            &target_stores,
            cutoff_date,
            cutoff_tokens.as_ref(),
            picked.as_ref(),
            result_type,
        ) {
            Ok(result) => result,
            Err(problem) => {
                give(error, problem);
                0
            }
        }
    } else {
        execute_fetch(
            &target_stores,
            cutoff_date,
            cutoff_tokens.as_ref(),
            fetch_filter,
            result_type,
        )
    }
}

fn execute_fetch(
    target_stores: &[Id],
    cutoff_date: Option<f64>,
    cutoff_tokens: Option<&BTreeMap<String, i64>>,
    fetch_filter: Id,
    result_type: usize,
) -> Id {
    let mut records: Vec<(Id, HistoryTransactionRecord)> = Vec::new();
    {
        let table = state();
        for &store_id in target_stores {
            let Some(store) = table.stores.get(&store_id) else {
                continue;
            };
            let min_number = cutoff_tokens.and_then(|map| map.get(&store.uuid).copied()).unwrap_or(0);
            for record in &store.history {
                if cutoff_tokens.is_some() && record.transaction_number <= min_number {
                    continue;
                }
                if cutoff_date.is_some_and(|after_time| record.timestamp <= after_time) {
                    continue;
                }
                records.push((store_id, record.clone()));
            }
        }
    }
    records.sort_by(|left, right| {
        left.1
            .timestamp
            .total_cmp(&right.1.timestamp)
            .then_with(|| left.1.transaction_number.cmp(&right.1.transaction_number))
    });
    let include_changes = result_type != RESULT_TRANSACTIONS_ONLY;
    let mut transactions: Vec<Id> = records
        .iter()
        .map(|(store_id, record)| build_transaction_object(*store_id, record, include_changes))
        .collect();
    if fetch_filter != 0 {
        let filter_predicate = runtime::send(fetch_filter, "predicate", &[]);
        if filter_predicate != 0 {
            transactions.retain(|&transaction| predicate::matches(filter_predicate, transaction));
        }
        let sort_descriptors = runtime::send(fetch_filter, "sortDescriptors", &[]);
        if sort_descriptors != 0 {
            transactions = predicate::sorted_by(transactions, sort_descriptors);
        }
        let offset = runtime::send(fetch_filter, "fetchOffset", &[]).min(transactions.len());
        transactions.drain(..offset);
        let limit = runtime::send(fetch_filter, "fetchLimit", &[]);
        if limit > 0 {
            transactions.truncate(limit);
        }
    }
    wrap_history_result(result_type, transactions)
}

fn execute_delete(
    target_stores: &[Id],
    cutoff_date: Option<f64>,
    cutoff_tokens: Option<&BTreeMap<String, i64>>,
    picked: Option<&BTreeMap<String, Vec<i64>>>,
    result_type: usize,
) -> Result<Id, Id> {
    let matching = |store: &Store| history_storage::matching_numbers(store, picked, cutoff_date, cutoff_tokens);
    // Every store that has something to lose is checked first, so that a refusal changes none of them.
    for store_id in target_stores {
        let table = state();
        let refused = table
            .stores
            .get(store_id)
            .is_some_and(|store| store.read_only && !matching(store).is_empty());
        if refused {
            return Err(failure(errors::CANNOT_SAVE, "The store can only be read.", &[]));
        }
    }
    let mut removed_records: Vec<(Id, HistoryTransactionRecord)> = Vec::new();
    for &store_id in target_stores {
        let turn = super::sharing::turn_of(store_id);
        let _turn = turn.lock().unwrap_or_else(PoisonError::into_inner);
        let plan = {
            let table = state();
            let Some(store) = table.stores.get(&store_id) else {
                continue;
            };
            let deleted_numbers = matching(store);
            (
                store.writer.clone(),
                store.path.clone(),
                deleted_numbers,
                store.next_transaction,
                store.next_change,
            )
        };
        let (writer, path, deleted_numbers, next_transaction, next_change) = plan;
        if deleted_numbers.is_empty() {
            continue;
        }
        {
            let guard = writer.lock().unwrap_or_else(PoisonError::into_inner);
            if let Writer::Database(database) = &*guard {
                if let Err(trouble) = history_storage::delete_sqlite_transactions(
                    database,
                    &deleted_numbers,
                    next_transaction,
                    next_change,
                ) {
                    return Err(errors::database_failure(&trouble, &path));
                }
            }
        }
        let mut table = state();
        if let Some(store) = table.stores.get_mut(&store_id) {
            let mut kept = Vec::with_capacity(store.history.len());
            for record in std::mem::take(&mut store.history) {
                if deleted_numbers.contains(&record.transaction_number) {
                    removed_records.push((store_id, record));
                } else {
                    kept.push(record);
                }
            }
            store.history = kept;
        }
    }
    let include_changes = matches!(
        result_type,
        RESULT_TRANSACTIONS_AND_CHANGES | RESULT_CHANGES_ONLY | RESULT_OBJECT_IDS
    );
    let transactions: Vec<Id> = removed_records
        .iter()
        .map(|(store_id, record)| build_transaction_object(*store_id, record, include_changes))
        .collect();
    Ok(wrap_history_result(result_type, transactions))
}

fn wrap_history_result(result_type: usize, transactions: Vec<Id>) -> Id {
    let value = match result_type {
        RESULT_STATUS_ONLY => collections::number_bool(true),
        RESULT_COUNT => collections::number_int(transactions.len() as i64),
        RESULT_TRANSACTIONS_ONLY | RESULT_TRANSACTIONS_AND_CHANGES => array(&transactions),
        RESULT_CHANGES_ONLY => {
            let mut all_changes = Vec::new();
            for transaction in transactions {
                let changes = runtime::send(transaction, "changes", &[]);
                if changes != 0 {
                    all_changes.extend(collections::array_items(changes));
                }
            }
            array(&all_changes)
        }
        RESULT_OBJECT_IDS => {
            let mut all_ids = Vec::new();
            for transaction in transactions {
                let changes = runtime::send(transaction, "changes", &[]);
                if changes != 0 {
                    for change in collections::array_items(changes) {
                        let object_id = runtime::send(change, "changedObjectID", &[]);
                        if object_id != 0 {
                            all_ids.push(object_id);
                        }
                    }
                }
            }
            array(&all_ids)
        }
        _ => array(&transactions),
    };
    let allocated = runtime::send(runtime::class_named("NSPersistentHistoryResult"), "alloc", &[]);
    let result = counted::autorelease(runtime::send(allocated, "init", &[]));
    runtime::send(result, "setResult:", &[value]);
    runtime::send(result, "setResultType:", &[result_type]);
    result
}

// ----- Transaction and change builders -----

fn build_transaction_object(store_id: Id, record: &HistoryTransactionRecord, include_changes: bool) -> Id {
    let allocated = runtime::send(runtime::class_named("NSPersistentHistoryTransaction"), "alloc", &[]);
    let transaction = counted::autorelease(runtime::send(allocated, "init", &[]));
    runtime::send(
        transaction,
        "setTransactionNumber:",
        &[record.transaction_number as usize],
    );
    runtime::send(transaction, "setTimestamp:", &[extras::date(record.timestamp)]);
    runtime::send(transaction, "setBundleID:", &[text(&record.bundle_identifier)]);
    runtime::send(transaction, "setProcessID:", &[text(&record.process_identifier)]);
    if !record.context_name.is_empty() {
        runtime::send(transaction, "setContextName:", &[text(&record.context_name)]);
    }
    if !record.author.is_empty() {
        runtime::send(transaction, "setAuthor:", &[text(&record.author)]);
    }
    runtime::send(transaction, "setStoreID:", &[text(&record.store_identifier)]);
    let mut positions = BTreeMap::new();
    positions.insert(record.store_identifier.clone(), record.transaction_number);
    runtime::send(transaction, "setToken:", &[make_token(positions)]);

    if include_changes {
        let model = state().stores.get(&store_id).map(|store| store.model.clone());
        let built_changes: Vec<Id> = record
            .changes
            .iter()
            .map(|change| build_change_object(transaction, change, model.as_deref()))
            .collect();
        runtime::send(transaction, "setChanges:", &[array(&built_changes)]);
    }
    transaction
}

fn build_change_object(transaction: Id, record: &HistoryChangeRecord, model: Option<&super::shapes::Model>) -> Id {
    let allocated = runtime::send(runtime::class_named("NSPersistentHistoryChange"), "alloc", &[]);
    let change = counted::autorelease(runtime::send(allocated, "init", &[]));
    runtime::send(change, "setChangeID:", &[record.change_identifier as usize]);
    if record.object_key != 0 {
        runtime::send(change, "setChangedObjectID:", &[names::name_of(record.object_key)]);
    }
    runtime::send(change, "setChangeType:", &[record.change_type]);
    runtime::send(change, "setTransaction:", &[transaction]);
    if !record.tombstone.is_empty() {
        let dictionary = counted::autorelease(plist::to_immutable_object(&Value::Dict(record.tombstone.clone())));
        runtime::send(change, "setTombstone:", &[dictionary]);
    }
    if !record.updated_properties.is_empty() {
        if let Some(model) = model {
            if let Some(shape_place) = model.named(&record.entity_name) {
                let shape = &model.shapes[shape_place];
                let properties: Vec<Id> = record
                    .updated_properties
                    .iter()
                    .filter_map(|name| Some(shape.fields[shape.place(name)?].property))
                    .collect();
                let list = array(&properties);
                let set = runtime::send(runtime::class_named("NSSet"), "setWithArray:", &[list]);
                runtime::send(change, "setUpdatedProperties:", &[set]);
            }
        }
    }
    change
}
