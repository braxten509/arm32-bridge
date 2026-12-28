//! Persistent history SQLite storage, commit recording, and remote change notifications.
//!
//! Used by `super::{batches, history, saving, stores}`. Uses `super::{contexts, history,
//! sqlite_file, state}`, `core_data::{collections, foundation, plist, string}`,
//! `services::extras`, `shared::counted`, and `apple_objects::runtime`.
//!
//! Main parts, in order: `RecordedChange`, loading history from SQLite (`load_sqlite_history`),
//! recording commits and posting remote change notifications (`record_commit`), and SQLite
//! history deletion, with the numbers of hand-picked transactions and of those a request matches.

use std::collections::{BTreeMap, HashMap};

use super::contexts;
use super::database_writing;
use super::history::{make_token, CHANGE_DELETE, CHANGE_INSERT, CHANGE_UPDATE};
use super::sqlite_file::{Database, Trouble};
use super::state::{state, Cell, HistoryChangeRecord, HistoryTransactionRecord, Identity, Key, Store};
use crate::apple::core_data::plist::{self, Value};
use crate::apple::core_data::{collections, foundation, string};
use crate::apple::services::extras;
use crate::apple::shared::counted;
use crate::apple_objects::runtime::{self, Class, Id, Sel};

const REMOTE_CHANGE_NOTIFICATION: &str = "NSPersistentStoreRemoteChangeNotification";
const DID_SAVE_IDS_NOTIFICATION: &str = "NSManagedObjectContextDidSaveObjectIDsNotification";

/// Exact SQLite table names used for persistent history storage.
pub(super) const HISTORY_TABLES: [&str; 3] = ["ATRANSACTION", "ACHANGE", "ATRANSACTION_SEQ"];

/// One change to record in persistent history inside a store commit.
pub(super) struct RecordedChange {
    pub(super) key: Key,
    pub(super) entity_name: String,
    pub(super) primary_key: i64,
    pub(super) change_type: usize,
    pub(super) updated_properties: Vec<String>,
    pub(super) tombstone: Vec<(String, Value)>,
}

/// Context metadata and changes prepared before committing a transaction with history.
pub(super) struct PendingHistory {
    pub(super) timestamp: f64,
    pub(super) bundle_identifier: String,
    pub(super) process_identifier: String,
    pub(super) context_name: String,
    pub(super) author: String,
    pub(super) changes: Vec<RecordedChange>,
}

/// Builds persistent history records for a store's `Going` save list.
pub(super) fn collect_changes_for_store(store: Id, going: &[super::saving::Going]) -> Vec<RecordedChange> {
    let model = {
        let table = state();
        let Some(held) = table.stores.get(&store) else {
            return Vec::new();
        };
        if !held.history_tracking {
            return Vec::new();
        }
        held.model.clone()
    };
    let mut records = Vec::with_capacity(going.len());
    for one in going {
        let shape = &model.shapes[one.shape];
        let primary_key = state().identity(one.key).number;
        let (change_type, updated_properties, tombstone) = if one.cells.is_none() {
            let mut preserved = Vec::new();
            if let Some(previous) = &one.seen {
                for (place, field) in shape.fields.iter().enumerate() {
                    let preserve = runtime::send(field.property, "preservesValueInHistoryOnDeletion", &[]) & 0xFF != 0;
                    if preserve {
                        if let Some(value) = previous.cells.get(place).and_then(cell_to_plist_value) {
                            preserved.push((field.name.clone(), value));
                        }
                    }
                }
            }
            (CHANGE_DELETE, Vec::new(), preserved)
        } else if one.seen.is_none() {
            (CHANGE_INSERT, Vec::new(), Vec::new())
        } else {
            let updated: Vec<String> = one
                .changed
                .iter()
                .filter_map(|&place| shape.fields.get(place).map(|field| field.name.clone()))
                .collect();
            (CHANGE_UPDATE, updated, Vec::new())
        };
        records.push(RecordedChange {
            key: one.key,
            entity_name: shape.name.clone(),
            primary_key,
            change_type,
            updated_properties,
            tombstone,
        });
    }
    records
}

fn cell_to_plist_value(cell: &Cell) -> Option<Value> {
    match cell {
        Cell::Whole(number) => Some(Value::Integer(*number)),
        Cell::Real(number) => Some(Value::Real(*number)),
        Cell::Text(words) => Some(Value::String(words.to_string())),
        Cell::Bytes(bytes) => Some(Value::Data(bytes.to_vec())),
        _ => None,
    }
}

/// Captures context/process metadata once before a save writes persistent history.
pub(super) fn capture_metadata(context: Id) -> (f64, String, String, String, String) {
    let context_name = match runtime::send(context, "name", &[]) {
        0 => String::new(),
        value => string::get(value),
    };
    let author = match runtime::send(context, "transactionAuthor", &[]) {
        0 => String::new(),
        value => string::get(value),
    };
    let bundle = runtime::send(runtime::class_named("NSBundle"), "mainBundle", &[]);
    let bundle_identifier = match runtime::send(bundle, "bundleIdentifier", &[]) {
        0 => String::new(),
        value => string::get(value),
    };
    let process = runtime::send(runtime::class_named("NSProcessInfo"), "processInfo", &[]);
    let process_identifier = match runtime::send(process, "processName", &[]) {
        0 => String::new(),
        value => string::get(value),
    };
    let now = runtime::send(runtime::class_named("NSDate"), "date", &[]);
    let timestamp = extras::date_value(now);
    (timestamp, bundle_identifier, process_identifier, context_name, author)
}

fn text(words: &str) -> Id {
    counted::autorelease(string::make(words))
}

/// Ensures the SQLite history tables exist and loads any persisted transactions into memory.
pub(super) fn load_sqlite_history(database: &Database, store_id: Id) {
    let _ = ensure_history_tables(database);
    let Ok(transaction_rows) = database
        .rows("SELECT Z_PK, ZBUNDLEID, ZPROCESSID, ZCONTEXTNAME, ZAUTHOR, ZTIMESTAMP FROM ATRANSACTION ORDER BY Z_PK")
    else {
        return;
    };
    let change_rows = database
        .rows(
            "SELECT Z_PK, ZTRANSACTIONID, ZENTITY, ZOBJECTPK, ZCHANGETYPE, ZCOLUMNS, ZTOMBSTONE FROM ACHANGE ORDER BY Z_PK",
        )
        .unwrap_or_default();

    let mut table = state();
    let Some(store) = table.stores.get(&store_id) else {
        return;
    };
    let uuid = store.uuid.clone();
    let model = store.model.clone();
    let mut existing_keys: HashMap<(usize, i64), Key> = HashMap::new();
    for (&place, &(key, _)) in &store.rows {
        existing_keys.insert(place, key);
    }

    let mut changes_by_transaction: HashMap<i64, Vec<HistoryChangeRecord>> = HashMap::new();
    let mut max_change: i64 = 0;
    for row in change_rows {
        let change_identifier = cell_whole(row.first());
        let transaction_id = cell_whole(row.get(1));
        let entity_name = cell_text(row.get(2));
        let primary_key = cell_whole(row.get(3));
        let change_type = cell_whole(row.get(4)) as usize;
        let updated_properties: Vec<String> = cell_text(row.get(5))
            .split(',')
            .filter(|part| !part.is_empty())
            .map(str::to_string)
            .collect();
        let tombstone = match row.get(6) {
            Some(Cell::Bytes(bytes)) => match plist::parse(bytes) {
                Some(Value::Dict(entries)) => entries,
                _ => Vec::new(),
            },
            _ => Vec::new(),
        };
        let object_key = if let Some(shape_place) = model.named(&entity_name) {
            let root = model.shapes[shape_place].root;
            match existing_keys.get(&(root, primary_key)).copied() {
                Some(key) => key,
                None => {
                    let key = table.new_key(Identity {
                        object: 0,
                        entity: model.shapes[shape_place].entity,
                        store: store_id,
                        root,
                        number: primary_key,
                        reference: None,
                    });
                    existing_keys.insert((root, primary_key), key);
                    key
                }
            }
        } else {
            0
        };
        max_change = max_change.max(change_identifier);
        changes_by_transaction
            .entry(transaction_id)
            .or_default()
            .push(HistoryChangeRecord {
                change_identifier,
                entity_name,
                object_key,
                primary_key,
                change_type,
                updated_properties,
                tombstone,
            });
    }

    let sequence_row = database
        .rows("SELECT ZNEXT_TRANSACTION, ZNEXT_CHANGE FROM ATRANSACTION_SEQ WHERE Z_ID = 1")
        .ok()
        .and_then(|rows| rows.into_iter().next());
    let saved_next_transaction = sequence_row.as_ref().map_or(1, |row| cell_whole(row.first()));
    let saved_next_change = sequence_row.as_ref().map_or(1, |row| cell_whole(row.get(1)));

    let mut max_transaction: i64 = 0;
    let mut history = Vec::with_capacity(transaction_rows.len());
    for row in transaction_rows {
        let transaction_number = cell_whole(row.first());
        max_transaction = max_transaction.max(transaction_number);
        history.push(HistoryTransactionRecord {
            transaction_number,
            bundle_identifier: cell_text(row.get(1)),
            process_identifier: cell_text(row.get(2)),
            context_name: cell_text(row.get(3)),
            author: cell_text(row.get(4)),
            timestamp: cell_real(row.get(5)),
            store_identifier: uuid.clone(),
            changes: changes_by_transaction.remove(&transaction_number).unwrap_or_default(),
        });
    }
    if let Some(store) = table.stores.get_mut(&store_id) {
        store.history = history;
        store.next_transaction = (max_transaction + 1).max(saved_next_transaction).max(1);
        store.next_change = (max_change + 1).max(saved_next_change).max(1);
    }
}

/// Posts `NSPersistentStoreRemoteChangeNotification` after a store commit finishes.
pub(super) fn post_remote_change_notification(context: Id, store_id: Id, token_number: Option<i64>) {
    let store_uuid = {
        let table = state();
        let Some(store) = table.stores.get(&store_id).filter(|store| store.remote_notifications) else {
            return;
        };
        store.uuid.clone()
    };
    let coordinator = contexts::coordinator_of(context);
    let store_url = runtime::send(store_id, "URL", &[]);
    let mut pairs = vec![(text("NSStoreUUID"), text(&store_uuid))];
    if store_url != 0 {
        pairs.push((text("storeURL"), store_url));
    }
    if let Some(number) = token_number {
        let mut map = BTreeMap::new();
        map.insert(store_uuid, number);
        pairs.push((text("historyToken"), make_token(map)));
    }
    let info = counted::autorelease(collections::dictionary_from(&pairs));
    foundation::post(REMOTE_CHANGE_NOTIFICATION, coordinator, info);
}

/// The transaction numbers of each store that an array of transactions names.
pub(super) fn picked_numbers(transactions: Id) -> BTreeMap<String, Vec<i64>> {
    let mut picked: BTreeMap<String, Vec<i64>> = BTreeMap::new();
    for transaction in collections::array_items(transactions) {
        let store = runtime::send(transaction, "storeID", &[]);
        if store == 0 {
            continue;
        }
        let number = runtime::send(transaction, "transactionNumber", &[]) as i64;
        picked.entry(string::get(store)).or_default().push(number);
    }
    picked
}

/// The numbers of a store's transactions that a delete request takes away.
pub(super) fn matching_numbers(
    store: &Store,
    picked: Option<&BTreeMap<String, Vec<i64>>>,
    cutoff_date: Option<f64>,
    cutoff_tokens: Option<&BTreeMap<String, i64>>,
) -> Vec<i64> {
    let max_number = cutoff_tokens.and_then(|map| map.get(&store.uuid).copied());
    store
        .history
        .iter()
        .filter(|record| match (picked, cutoff_date, cutoff_tokens) {
            (Some(picked), _, _) => picked
                .get(&store.uuid)
                .is_some_and(|numbers| numbers.contains(&record.transaction_number)),
            (None, None, None) => true,
            (None, Some(before_time), _) => record.timestamp < before_time,
            (None, _, Some(_)) => max_number.is_some_and(|limit| record.transaction_number < limit),
        })
        .map(|record| record.transaction_number)
        .collect()
}

/// Removes deleted history transaction and change rows atomically inside one SQLite transaction.
pub(super) fn delete_sqlite_transactions(
    database: &Database,
    numbers: &[i64],
    next_transaction: i64,
    next_change: i64,
) -> Result<(), Trouble> {
    if numbers.is_empty() {
        return Ok(());
    }
    database_writing::in_one_go(database, || {
        ensure_history_tables(database)?;
        for &number in numbers {
            database.run("DELETE FROM ACHANGE WHERE ZTRANSACTIONID = ?", &[Cell::Whole(number)])?;
            database.run("DELETE FROM ATRANSACTION WHERE Z_PK = ?", &[Cell::Whole(number)])?;
        }
        persist_counters(database, next_transaction, next_change)
    })
}

fn ensure_history_tables(database: &Database) -> Result<(), Trouble> {
    database.run(
        "CREATE TABLE IF NOT EXISTS ATRANSACTION (Z_PK INTEGER PRIMARY KEY, ZBUNDLEID VARCHAR, ZPROCESSID VARCHAR, ZCONTEXTNAME VARCHAR, ZAUTHOR VARCHAR, ZTIMESTAMP TIMESTAMP)",
        &[],
    )?;
    database.run(
        "CREATE TABLE IF NOT EXISTS ACHANGE (Z_PK INTEGER PRIMARY KEY, ZTRANSACTIONID INTEGER, ZENTITY VARCHAR, ZOBJECTPK INTEGER, ZCHANGETYPE INTEGER, ZCOLUMNS VARCHAR, ZTOMBSTONE BLOB)",
        &[],
    )?;
    database.run(
        "CREATE TABLE IF NOT EXISTS ATRANSACTION_SEQ (Z_ID INTEGER PRIMARY KEY, ZNEXT_TRANSACTION INTEGER NOT NULL, ZNEXT_CHANGE INTEGER NOT NULL)",
        &[],
    )
}

fn persist_counters(database: &Database, next_transaction: i64, next_change: i64) -> Result<(), Trouble> {
    database.run(
        "INSERT OR REPLACE INTO ATRANSACTION_SEQ (Z_ID, ZNEXT_TRANSACTION, ZNEXT_CHANGE) VALUES (1, ?, ?)",
        &[Cell::Whole(next_transaction), Cell::Whole(next_change)],
    )
}

/// Writes one history transaction, its changes, and updated monotonic counters inside an active SQLite transaction.
pub(super) fn persist_transaction_in_open_database(
    database: &Database,
    record: &HistoryTransactionRecord,
    next_transaction: i64,
    next_change: i64,
) -> Result<(), Trouble> {
    ensure_history_tables(database)?;
    database.run(
        "INSERT OR REPLACE INTO ATRANSACTION (Z_PK, ZBUNDLEID, ZPROCESSID, ZCONTEXTNAME, ZAUTHOR, ZTIMESTAMP) VALUES (?, ?, ?, ?, ?, ?)",
        &[
            Cell::Whole(record.transaction_number),
            Cell::Text(record.bundle_identifier.as_str().into()),
            Cell::Text(record.process_identifier.as_str().into()),
            Cell::Text(record.context_name.as_str().into()),
            Cell::Text(record.author.as_str().into()),
            Cell::Real(record.timestamp),
        ],
    )?;
    for change in &record.changes {
        let columns = change.updated_properties.join(",");
        let tombstone_cell = if change.tombstone.is_empty() {
            Cell::Nothing
        } else {
            Cell::Bytes(plist::to_binary(&Value::Dict(change.tombstone.clone())).into())
        };
        database.run(
            "INSERT OR REPLACE INTO ACHANGE (Z_PK, ZTRANSACTIONID, ZENTITY, ZOBJECTPK, ZCHANGETYPE, ZCOLUMNS, ZTOMBSTONE) VALUES (?, ?, ?, ?, ?, ?, ?)",
            &[
                Cell::Whole(change.change_identifier),
                Cell::Whole(record.transaction_number),
                Cell::Text(change.entity_name.as_str().into()),
                Cell::Whole(change.primary_key),
                Cell::Whole(change.change_type as i64),
                Cell::Text(columns.as_str().into()),
                tombstone_cell,
            ],
        )?;
    }
    persist_counters(database, next_transaction, next_change)
}

fn cell_text(cell: Option<&Cell>) -> String {
    match cell {
        Some(Cell::Text(words)) => words.to_string(),
        _ => String::new(),
    }
}

fn cell_whole(cell: Option<&Cell>) -> i64 {
    match cell {
        Some(Cell::Whole(number)) => *number,
        Some(Cell::Real(number)) => *number as i64,
        _ => 0,
    }
}

fn cell_real(cell: Option<&Cell>) -> f64 {
    match cell {
        Some(Cell::Real(number)) => *number,
        Some(Cell::Whole(number)) => *number as f64,
        _ => 0.0,
    }
}

fn array(list: &[Id]) -> Id {
    counted::autorelease(collections::array_from(list))
}

/// Builds an `NSManagedObjectContextDidSaveObjectIDsNotification` from a transaction's changes.
pub(super) extern "C" fn transaction_object_id_notification(this: Id, _: Sel) -> Id {
    let mut inserted = Vec::new();
    let mut updated = Vec::new();
    let mut deleted = Vec::new();
    let changes = runtime::send(this, "changes", &[]);
    if changes != 0 {
        for change in collections::array_items(changes) {
            let object_id = runtime::send(change, "changedObjectID", &[]);
            if object_id == 0 {
                continue;
            }
            match runtime::send(change, "changeType", &[]) {
                CHANGE_INSERT => inserted.push(object_id),
                CHANGE_UPDATE => updated.push(object_id),
                CHANGE_DELETE => deleted.push(object_id),
                _ => {}
            }
        }
    }
    let to_set = |list: &[Id]| runtime::send(runtime::class_named("NSSet"), "setWithArray:", &[array(list)]);
    let pairs = [
        (text("inserted_objectIDs"), to_set(&inserted)),
        (text("updated_objectIDs"), to_set(&updated)),
        (text("deleted_objectIDs"), to_set(&deleted)),
    ];
    let info = counted::autorelease(collections::dictionary_from(&pairs));
    runtime::send(
        runtime::class_named("NSNotification"),
        "notificationWithName:object:userInfo:",
        &[text(DID_SAVE_IDS_NOTIFICATION), this, info],
    )
}

fn synthetic_entity(name: &str, attributes: &[(&str, usize)]) -> Id {
    let entity = runtime::send(runtime::class_named("NSEntityDescription"), "alloc", &[]);
    let entity = counted::autorelease(runtime::send(entity, "init", &[]));
    runtime::send(entity, "setName:", &[text(name)]);
    let mut list = Vec::with_capacity(attributes.len());
    for &(field_name, attribute_type) in attributes {
        let attribute = runtime::send(runtime::class_named("NSAttributeDescription"), "alloc", &[]);
        let attribute = counted::autorelease(runtime::send(attribute, "init", &[]));
        runtime::send(attribute, "setName:", &[text(field_name)]);
        runtime::send(attribute, "setAttributeType:", &[attribute_type]);
        list.push(attribute);
    }
    runtime::send(entity, "setProperties:", &[array(&list)]);
    entity
}

pub(super) extern "C" fn transaction_entity(_: Class, _: Sel) -> Id {
    synthetic_entity(
        "Transaction",
        &[
            ("transactionNumber", 300),
            ("timestamp", 900),
            ("bundleID", 700),
            ("processID", 700),
            ("contextName", 700),
            ("author", 700),
            ("storeID", 700),
        ],
    )
}

pub(super) extern "C" fn transaction_entity_with_context(class: Class, selector: Sel, _context: Id) -> Id {
    transaction_entity(class, selector)
}

pub(super) extern "C" fn transaction_fetch_request(class: Class, selector: Sel) -> Id {
    let request = runtime::send(runtime::class_named("NSFetchRequest"), "alloc", &[]);
    let request = counted::autorelease(runtime::send(request, "init", &[]));
    runtime::send(request, "setEntity:", &[transaction_entity(class, selector)]);
    request
}

pub(super) extern "C" fn change_entity(_: Class, _: Sel) -> Id {
    synthetic_entity("Change", &[("changeID", 300), ("changeType", 300)])
}

pub(super) extern "C" fn change_entity_with_context(class: Class, selector: Sel, _context: Id) -> Id {
    change_entity(class, selector)
}

pub(super) extern "C" fn change_fetch_request(class: Class, selector: Sel) -> Id {
    let request = runtime::send(runtime::class_named("NSFetchRequest"), "alloc", &[]);
    let request = counted::autorelease(runtime::send(request, "init", &[]));
    runtime::send(request, "setEntity:", &[change_entity(class, selector)]);
    request
}
