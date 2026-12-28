//! `CKSyncEngine`: sends what is pending, fetches what is stored, and tells its delegate each step.
//!
//! The events come in Apple's order.
//!
//! All its work for one engine runs on that engine's own queue, one step after another. There is no other
//! device, so a fetch finds only what the engine has not seen or sent itself.
//!
//! Used by games. Uses `requests`, `store`, `sync_state`, `sync_parts`, `sync_pending` and `fields`.
//!
//! Main parts, in order: `register`, events, sending, fetching and the methods of the engine. Those of
//! its state are in `sync_pending`.

use super::database::Database;
use super::errors::{self, CloudError};
use super::fields::{self, RecordKey};
use super::requests::{self, Item};
use super::sync_parts::{self, DELETE, EVENTS, SAVE};
use super::sync_state::{alter, read_state, saved_form, state_of, State, STATES};
use super::{account, blank, held, hold, items, list, names, record, store, string_of, sync_pending};
use crate::apple::core_data::plist;
use crate::apple::core_data::{data, run_loop};
use crate::apple::shared::counted;
use crate::apple::shared::described::{describe, Described, BARE};
use crate::apple::shared::done_blocks;
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::{property_get, property_set};
use crate::apple_objects::runtime::{self, Id, Sel};
use crate::apple_system::mach::{dispatch_queue_create, BlockHeader};

/// The most batches asked for in one send, for a delegate that would answer for ever.
const MOST_BATCHES: usize = 1000;
/// `CKSyncEngineSyncReason`: of the engine's own accord, and asked by the game.
pub(super) const SCHEDULED: u64 = 0;
const MANUAL: u64 = 1;

/// The places of the events in `EVENTS`, which are `CKSyncEngineEventType`.
const STATE_UPDATE: usize = 0;
const ACCOUNT_CHANGE: usize = 1;
const FETCHED_DATABASE: usize = 2;
const FETCHED_ZONE: usize = 3;
const SENT_DATABASE: usize = 4;
const SENT_RECORDS: usize = 5;
const WILL_FETCH: usize = 6;
const WILL_FETCH_ZONE: usize = 7;
const DID_FETCH_ZONE: usize = 8;
const DID_FETCH: usize = 9;
const WILL_SEND: usize = 10;
const DID_SEND: usize = 11;

const CLASSES: &[Described] = &[
    Described {
        name: "CKSyncEngine",
        ..BARE
    },
    Described {
        name: "CKSyncEngineState",
        ..BARE
    },
];

pub(super) fn register() {
    describe(CLASSES);
    super::swept(runtime::class_named("CKSyncEngineState"));
    methods(
        runtime::class_named("CKSyncEngine"),
        &[
            ("initWithConfiguration:", new_engine as usize),
            ("database", database as usize),
            ("state", state_object as usize),
            ("fetchChangesWithCompletionHandler:", fetch_changes as usize),
            (
                "fetchChangesWithOptions:completionHandler:",
                fetch_changes_with as usize,
            ),
            ("sendChangesWithCompletionHandler:", send_changes as usize),
            ("sendChangesWithOptions:completionHandler:", send_changes_with as usize),
            ("cancelOperationsWithCompletionHandler:", cancel_operations as usize),
        ],
    );
    sync_pending::register();
}

// ----- Events -----

pub(super) fn configuration(engine: Id) -> Id {
    held(engine, "configuration")
}

fn delegate(engine: Id) -> Id {
    runtime::send(configuration(engine), "delegate", &[])
}

fn place(engine: Id) -> store::Place {
    account::place_of(runtime::send(configuration(engine), "database", &[]))
}

/// Sends the delegate a message, noting that the queue waits for it meanwhile.
fn to_delegate(engine: Id, listener: Id, selector: &str, arguments: [Id; 2]) -> Id {
    STATES.with(engine, |state| state.delivering = true);
    let answer = runtime::send(listener, selector, &arguments);
    STATES.with(engine, |state| state.delivering = false);
    answer
}

/// Makes an event of one kind, fills it and hands it to the delegate; false where none takes it.
fn emit(engine: Id, kind: usize, fill: impl FnOnce(Id)) -> bool {
    let listener = delegate(engine);
    if listener == 0 || !runtime::responds(listener, "syncEngine:handleEvent:") {
        return false;
    }
    let mark = counted::pool_mark();
    let event = blank(EVENTS[kind].0);
    property_set(event, "type", kind as u64);
    fill(event);
    to_delegate(engine, listener, "syncEngine:handleEvent:", [engine, event]);
    counted::pool_drain(mark);
    true
}

// ----- Cancelling -----

/// The cancellations so far; work queued before one of them stops.
pub(super) fn turn_of(engine: Id) -> u64 {
    STATES.read(engine, |state| state.turn).unwrap_or(0)
}

fn going_on(engine: Id, turn: u64) -> Result<(), CloudError> {
    if turn_of(engine) == turn {
        Ok(())
    } else {
        Err(errors::error(errors::CANCELLED, "Operation was cancelled"))
    }
}

fn serialization(state: &State) -> Id {
    let bytes = plist::to_binary(&saved_form(state));
    let made = blank("CKSyncEngineStateSerialization");
    hold(made, "savedState", counted::autorelease(data::make(&bytes)));
    made
}

/// Hands the game the state if it changed since it last got it.
pub(super) fn flush(engine: Id) {
    let state = STATES.with(engine, |state| {
        std::mem::take(&mut state.changed).then(|| state.clone())
    });
    if let Some(state) = state {
        emit(engine, STATE_UPDATE, |event| {
            hold(event, "stateSerialization", serialization(&state));
        });
    }
}

/// Runs `work` on the engine's queue.
pub(super) fn on_queue(engine: Id, work: impl FnOnce() + Send + 'static) {
    let queue = property_get(engine, "queue").unwrap_or(0) as usize;
    done_blocks::run(queue, work);
}

/// The first time an engine finds an account, it says so.
fn greet(engine: Id) {
    if errors::unusable().is_some() || state_of(engine).signed_in {
        return;
    }
    alter(engine, |state| state.signed_in = true);
    emit(engine, ACCOUNT_CHANGE, |event| {
        hold(event, "currentUser", fields::id_object(&account::user_key()));
    });
    flush(engine);
}

fn context(class: &str, reason: u64, options: Id) -> Id {
    let made = blank(class);
    property_set(made, "reason", reason);
    hold(made, "options", options);
    made
}

// ----- Sending -----

fn failures(class: &str, key: &'static str, items: &[Item]) -> Id {
    let failed: Vec<Id> = items
        .iter()
        .filter(|item| item.error != 0)
        .map(|item| {
            let failure = blank(class);
            hold(failure, key, item.value);
            hold(failure, "error", item.error);
            failure
        })
        .collect();
    list(&failed)
}

fn errors_by_item(items: &[Item]) -> Id {
    let pairs: Vec<(Id, Id)> = items
        .iter()
        .filter(|item| item.error != 0)
        .map(|item| (item.id, item.error))
        .collect();
    super::dictionary(&pairs)
}

fn send_zones(engine: Id, place: &store::Place) -> Result<(), CloudError> {
    let pending = state_of(engine).zones;
    if pending.is_empty() {
        return Ok(());
    }
    let zones: Vec<Id> = pending
        .iter()
        .filter(|(_, kind)| *kind == SAVE)
        .map(|(name, _)| fields::zone_object(name, 7))
        .collect();
    let doomed: Vec<Id> = pending
        .iter()
        .filter(|(_, kind)| *kind == DELETE)
        .map(|(name, _)| names::zone_id(name, super::CURRENT_USER))
        .collect();
    let mut saved = requests::save_zones(place, &zones)?;
    let deleted = requests::delete_zones(place, &doomed)?;
    // A save that failed is told with the zone that was to be saved.
    for (item, &zone) in saved.iter_mut().zip(&zones) {
        if item.error != 0 {
            item.value = zone;
        }
    }
    let removed: Vec<String> = deleted
        .iter()
        .filter(|item| item.error == 0)
        .map(|item| names::zone_of(item.id).0)
        .collect();
    alter(engine, |state| {
        state.zones.retain(|change| !pending.contains(change));
        state.own_removed.extend(removed);
    });
    emit(engine, SENT_DATABASE, |event| {
        hold(event, "savedZones", super::operations::worked(&saved));
        hold(
            event,
            "failedZoneSaves",
            failures("CKSyncEngineFailedZoneSave", "recordZone", &saved),
        );
        hold(event, "deletedZoneIDs", super::operations::worked(&deleted));
        hold(event, "failedZoneDeletes", errors_by_item(&deleted));
    });
    Ok(())
}

/// Takes from what is pending the changes of these record IDs and this kind; gives how many went.
fn done_with(engine: Id, ids: &[Id], kind: u64) -> usize {
    let keys: Vec<RecordKey> = ids.iter().filter_map(|&id| fields::key_of(id)).collect();
    if keys.is_empty() {
        return 0;
    }
    let mut removed = 0;
    alter(engine, |state| {
        let before = state.records.len();
        state
            .records
            .retain(|(key, pending)| *pending != kind || !keys.contains(key));
        removed = before - state.records.len();
    });
    removed
}

fn send_records(engine: Id, place: &store::Place, context: Id, turn: u64) -> Result<(), CloudError> {
    let listener = delegate(engine);
    let asks = "syncEngine:nextRecordZoneChangeBatchForContext:";
    if listener == 0 || !runtime::responds(listener, asks) {
        return Ok(());
    }
    for _ in 0..MOST_BATCHES {
        going_on(engine, turn)?;
        let state = state_of(engine);
        if state.records.is_empty() && !state.untracked {
            break;
        }
        let mark = counted::pool_mark();
        sync_parts::take_skipped();
        let batch = to_delegate(engine, listener, asks, [engine, context]);
        if turn_of(engine) != turn {
            counted::pool_drain(mark);
            break;
        }
        let skipped = done_with(engine, &sync_parts::take_skipped(), SAVE);
        if batch == 0 {
            alter(engine, |state| state.untracked = false);
            counted::pool_drain(mark);
            if skipped > 0 {
                continue;
            }
            break;
        }
        let records = items(runtime::send(batch, "recordsToSave", &[]));
        let doomed = items(runtime::send(batch, "recordIDsToDelete", &[]));
        let atomic = runtime::send(batch, "atomicByZone", &[]) & 0xFF != 0;
        let changed = requests::change(place, &records, &doomed, super::database::IF_UNCHANGED, atomic)?;
        let ids: Vec<Id> = changed.saved.iter().map(|item| item.id).collect();
        let went = done_with(engine, &ids, SAVE) + done_with(engine, &doomed, DELETE);
        let tags: Vec<String> = changed
            .saved
            .iter()
            .filter(|item| item.error == 0)
            .map(|item| string_of(runtime::send(item.value, "recordChangeTag", &[])))
            .collect();
        let gone: Vec<(String, String)> = changed
            .deleted
            .iter()
            .filter(|item| item.error == 0)
            .filter_map(|item| fields::key_of(item.id))
            .map(|key| (key.zone, key.name))
            .collect();
        alter(engine, |state| {
            state.own_tags.extend(tags);
            state.own_gone.extend(gone);
        });
        let failed: Vec<Item> = changed
            .saved
            .iter()
            .zip(&records)
            .map(|(item, &record)| Item { value: record, ..*item })
            .collect();
        emit(engine, SENT_RECORDS, |event| {
            hold(event, "savedRecords", super::operations::worked(&changed.saved));
            hold(
                event,
                "failedRecordSaves",
                failures("CKSyncEngineFailedRecordSave", "record", &failed),
            );
            hold(event, "deletedRecordIDs", super::operations::worked(&changed.deleted));
            hold(event, "failedRecordDeletes", errors_by_item(&changed.deleted));
        });
        counted::pool_drain(mark);
        // A batch of nothing that was pending would only be asked for again.
        if went == 0 {
            break;
        }
    }
    going_on(engine, turn)
}

/// Sends what is pending; on the engine's queue.
pub(super) fn send(engine: Id, reason: u64, options: Id, turn: u64) -> Result<(), CloudError> {
    if let Some(problem) = errors::unusable() {
        return Err(problem);
    }
    going_on(engine, turn)?;
    greet(engine);
    let state = state_of(engine);
    if reason == SCHEDULED && state.records.is_empty() && state.zones.is_empty() && !state.untracked {
        flush(engine);
        return Ok(());
    }
    let context = context("CKSyncEngineSendChangesContext", reason, options);
    counted::keep(context);
    emit(engine, WILL_SEND, |event| hold(event, "context", context));
    let place = place(engine);
    let sent = going_on(engine, turn)
        .and_then(|()| send_zones(engine, &place))
        .and_then(|()| send_records(engine, &place, context, turn));
    emit(engine, DID_SEND, |event| hold(event, "context", context));
    counted::release(context);
    flush(engine);
    sent
}

// ----- Fetching -----

/// One zone's changes that the engine did not make itself.
struct Fetched {
    zone: String,
    records: Vec<super::database::Record>,
    deletions: Vec<super::database::Deletion>,
}

/// What a fetch found, and how far it went.
struct Found {
    zones: Vec<Fetched>,
    removed: Vec<String>,
    identity: u64,
    counter: u64,
}

/// What changed since the engine last fetched, without what it changed itself.
fn find(database: &mut Database, state: &State) -> Result<Found, CloudError> {
    let lost = database.expired(state.identity, state.seen);
    let since = if lost { 0 } else { state.seen };
    let (changed, removed) = database.changed_zones(since);
    let mut zones = Vec::new();
    for zone in changed {
        // A zone made anew since then is fetched whole: the old number means nothing to it.
        let born = database.zone(&zone, super::CURRENT_USER)?.born;
        let from = if since < born { 0 } else { since };
        let changes = database.changes(&zone, super::CURRENT_USER, from, 0)?;
        let records: Vec<_> = changes
            .records
            .into_iter()
            .filter(|record| !state.own_tags.contains(&record.tag))
            .collect();
        let deletions: Vec<_> = changes
            .deletions
            .into_iter()
            .filter(|gone| !state.own_gone.contains(&(zone.clone(), gone.name.clone())))
            .collect();
        if !records.is_empty() || !deletions.is_empty() {
            zones.push(Fetched {
                zone,
                records,
                deletions,
            });
        }
    }
    let removed = removed
        .into_iter()
        .filter(|zone| !state.own_removed.contains(zone))
        .collect();
    Ok(Found {
        zones,
        removed,
        identity: database.identity,
        counter: database.counter,
    })
}

/// Hands the delegate what was found; true only if it was given all of it.
fn deliver(engine: Id, place: &store::Place, found: &Found, turn: u64) -> bool {
    let mut taken = true;
    if !found.zones.is_empty() || !found.removed.is_empty() {
        taken &= emit(engine, FETCHED_DATABASE, |event| {
            let changed: Vec<Id> = found
                .zones
                .iter()
                .map(|one| fields::zone_object(&one.zone, 7))
                .collect();
            let deleted: Vec<Id> = found
                .removed
                .iter()
                .map(|name| {
                    let deletion = blank("CKSyncEngineFetchedZoneDeletion");
                    hold(deletion, "zoneID", names::zone_id(name, super::CURRENT_USER));
                    deletion
                })
                .collect();
            hold(event, "modifications", list(&changed));
            hold(event, "deletions", list(&deleted));
        });
    }
    for one in &found.zones {
        if turn_of(engine) != turn {
            return false;
        }
        let zone = names::zone_id(&one.zone, super::CURRENT_USER);
        counted::keep(zone);
        emit(engine, WILL_FETCH_ZONE, |event| hold(event, "zoneID", zone));
        taken &= emit(engine, FETCHED_ZONE, |event| {
            let records: Vec<Id> = one
                .records
                .iter()
                .map(|stored| record::from_stored(stored, Some(place), None))
                .collect();
            let gone: Vec<Id> = one
                .deletions
                .iter()
                .map(|gone| {
                    let deletion = blank("CKSyncEngineFetchedRecordDeletion");
                    hold(deletion, "recordID", names::record_id(&gone.name, zone));
                    hold(deletion, "recordType", super::text(&gone.kind));
                    deletion
                })
                .collect();
            hold(event, "modifications", list(&records));
            hold(event, "deletions", list(&gone));
        });
        emit(engine, DID_FETCH_ZONE, |event| hold(event, "zoneID", zone));
        counted::release(zone);
    }
    taken
}

fn fetch(engine: Id, reason: u64, options: Id, turn: u64) -> Result<(), CloudError> {
    if let Some(problem) = errors::unusable() {
        return Err(problem);
    }
    going_on(engine, turn)?;
    greet(engine);
    let context = context("CKSyncEngineFetchChangesContext", reason, options);
    counted::keep(context);
    emit(engine, WILL_FETCH, |event| hold(event, "context", context));
    let place = place(engine);
    let state = state_of(engine);
    let found = store::with(&place, |database| find(database, &state)).and_then(|found| found);
    let fetched = found.and_then(|found| {
        going_on(engine, turn)?;
        // The engine's place in the changes moves only past what the delegate was given.
        let taken = deliver(engine, &place, &found, turn);
        if taken && (state.seen != found.counter || state.identity != found.identity) {
            alter(engine, |state| {
                state.identity = found.identity;
                state.seen = found.counter;
                state.own_tags.clear();
                state.own_gone.clear();
                state.own_removed.clear();
            });
        }
        going_on(engine, turn)
    });
    emit(engine, DID_FETCH, |event| hold(event, "context", context));
    counted::release(context);
    flush(engine);
    fetched
}

// ----- The engine -----

extern "C" fn new_engine(this: Id, _: Sel, given: Id) -> Id {
    hold(this, "configuration", given);
    let saved = runtime::send(given, "stateSerialization", &[]);
    let bytes = if saved == 0 { 0 } else { held(saved, "savedState") };
    let mut state = if bytes == 0 {
        State::default()
    } else {
        plist::parse(&data::bytes(bytes)).map_or_else(State::default, |value| read_state(&value))
    };
    state.changed = false;
    STATES.set(this, state);
    property_set(this, "queue", dispatch_queue_create(0, 0) as u64);
    // An engine works until the program ends: its queue holds nothing but its address.
    counted::keep(this);
    let engine = this;
    let automatic = runtime::send(given, "automaticallySync", &[]) & 0xFF != 0;
    // Its own work begins after the turn in which the game made it, so the game has it in hand.
    run_loop::post(run_loop::Work::Native(Box::new(move || {
        on_queue(engine, move || {
            greet(engine);
            if automatic {
                // Without an account there is nothing to do, and no one to tell. A cancellation before
                // this turn stops it: the engine began with none.
                let _ = fetch(engine, SCHEDULED, 0, 0).and_then(|()| send(engine, SCHEDULED, 0, 0));
            }
        });
    })));
    this
}

extern "C" fn database(this: Id, _: Sel) -> Id {
    runtime::send(configuration(this), "database", &[])
}

extern "C" fn state_object(this: Id, _: Sel) -> Id {
    match held(this, "stateObject") {
        0 => {
            let made = blank("CKSyncEngineState");
            property_set(made, "engine", this as u64);
            hold(this, "stateObject", made);
            made
        }
        known => known,
    }
}

/// Runs a fetch or a send the game asked for and tells its block how it went.
fn asked(engine: Id, done: usize, work: fn(Id, u64, Id, u64) -> Result<(), CloudError>, options: Id) {
    let turn = turn_of(engine);
    let done = crate::apple_system::mach::block_copy(done as *mut BlockHeader) as usize;
    counted::keep(options);
    on_queue(engine, move || {
        let problem = errors::object(work(engine, MANUAL, options, turn).err().as_ref());
        super::call(done, &[problem]);
        crate::apple_system::mach::block_release(done as *mut BlockHeader);
        counted::release(options);
    });
}

extern "C" fn fetch_changes(this: Id, _: Sel, done: usize) {
    asked(this, done, fetch, 0);
}

extern "C" fn fetch_changes_with(this: Id, _: Sel, options: Id, done: usize) {
    asked(this, done, fetch, options);
}

extern "C" fn send_changes(this: Id, _: Sel, done: usize) {
    asked(this, done, send, 0);
}

extern "C" fn send_changes_with(this: Id, _: Sel, options: Id, done: usize) {
    asked(this, done, send, options);
}

/// What is queued or running stops at its next step.
extern "C" fn cancel_operations(this: Id, _: Sel, done: usize) {
    let delivering = STATES.with(this, |state| {
        state.turn += 1;
        state.delivering
    });
    if delivering {
        // The queue waits for the delegate, which may itself be waiting for this answer; nothing more
        // is written after the delegate returns.
        super::call(done, &[0]);
    } else {
        // After the step in hand, so that nothing more is written once the game is told.
        asked(this, done, |_, _, _, _| Ok(()), 0);
    }
}
