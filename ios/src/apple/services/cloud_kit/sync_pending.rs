//! What a `CKSyncEngine` has still to send, which the game reads and changes through the engine's state.
//!
//! Used by games. Uses `sync_engine` to send, `sync_state` to keep the changes and `sync_parts` to make
//! the change objects.
//!
//! Main parts, in order: `register`, what is pending, adding and removing it, and the untracked changes.

use super::fields::{self, RecordKey};
use super::sync_engine::{configuration, flush, on_queue, send, turn_of, SCHEDULED};
use super::sync_parts::{self, SAVE};
use super::sync_state::{alter, state_of};
use super::{blank, held, items, list, names};
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::property_get;
use crate::apple_objects::runtime::{self, Id, Sel};

pub(super) fn register() {
    methods(
        runtime::class_named("CKSyncEngineState"),
        &[
            ("pendingRecordZoneChanges", pending_records as usize),
            ("pendingDatabaseChanges", pending_zones as usize),
            ("addPendingRecordZoneChanges:", add_records as usize),
            ("removePendingRecordZoneChanges:", remove_records as usize),
            ("addPendingDatabaseChanges:", add_zones as usize),
            ("removePendingDatabaseChanges:", remove_zones as usize),
            ("hasPendingUntrackedChanges", untracked as usize),
            ("setHasPendingUntrackedChanges:", set_untracked as usize),
            ("zoneIDsWithUnfetchedServerChanges", unfetched as usize),
        ],
    );
}

fn engine_of(state: Id) -> Id {
    property_get(state, "engine").unwrap_or(0) as Id
}

/// After a change to what is pending: the game gets the state, and an engine on its own sends.
fn pending_changed(engine: Id) {
    let automatic = runtime::send(configuration(engine), "automaticallySync", &[]) & 0xFF != 0;
    let turn = turn_of(engine);
    on_queue(engine, move || {
        flush(engine);
        if automatic {
            let _ = send(engine, SCHEDULED, 0, turn);
        }
    });
}

extern "C" fn pending_records(this: Id, _: Sel) -> Id {
    let changes: Vec<Id> = state_of(engine_of(this))
        .records
        .iter()
        .map(|(key, kind)| sync_parts::record_change(fields::id_object(key), *kind))
        .collect();
    list(&changes)
}

extern "C" fn pending_zones(this: Id, _: Sel) -> Id {
    let changes: Vec<Id> = state_of(engine_of(this))
        .zones
        .iter()
        .map(|(name, kind)| {
            if *kind == SAVE {
                let change = blank("CKSyncEnginePendingZoneSave");
                runtime::send(change, "initWithZone:", &[fields::zone_object(name, 7)])
            } else {
                let change = blank("CKSyncEnginePendingZoneDelete");
                let zone = names::zone_id(name, super::CURRENT_USER);
                runtime::send(change, "initWithZoneID:", &[zone])
            }
        })
        .collect();
    list(&changes)
}

fn record_changes(changes: Id) -> Vec<(RecordKey, u64)> {
    items(changes)
        .into_iter()
        .filter_map(|change| {
            let key = fields::key_of(held(change, "recordID"))?;
            Some((key, property_get(change, "type").unwrap_or(SAVE)))
        })
        .collect()
}

fn zone_changes(changes: Id) -> Vec<(String, u64)> {
    items(changes)
        .into_iter()
        .map(|change| {
            let (name, _) = names::zone_of(held(change, "zoneID"));
            (name, property_get(change, "type").unwrap_or(SAVE))
        })
        .collect()
}

extern "C" fn add_records(this: Id, _: Sel, changes: Id) {
    let added = record_changes(changes);
    let engine = engine_of(this);
    if added.is_empty() {
        return;
    }
    alter(engine, |state| {
        for (key, kind) in added {
            // A later change of a record takes the place of an earlier one.
            state.records.retain(|(known, _)| *known != key);
            state.records.push((key, kind));
        }
    });
    pending_changed(engine);
}

extern "C" fn remove_records(this: Id, _: Sel, changes: Id) {
    let removed = record_changes(changes);
    let engine = engine_of(this);
    alter(engine, |state| state.records.retain(|change| !removed.contains(change)));
    on_queue(engine, move || flush(engine));
}

extern "C" fn add_zones(this: Id, _: Sel, changes: Id) {
    let added = zone_changes(changes);
    let engine = engine_of(this);
    if added.is_empty() {
        return;
    }
    alter(engine, |state| {
        for (name, kind) in added {
            state.zones.retain(|(known, _)| *known != name);
            state.zones.push((name, kind));
        }
    });
    pending_changed(engine);
}

extern "C" fn remove_zones(this: Id, _: Sel, changes: Id) {
    let removed = zone_changes(changes);
    let engine = engine_of(this);
    alter(engine, |state| state.zones.retain(|change| !removed.contains(change)));
    on_queue(engine, move || flush(engine));
}

extern "C" fn untracked(this: Id, _: Sel) -> bool {
    state_of(engine_of(this)).untracked
}

extern "C" fn set_untracked(this: Id, _: Sel, value: u8) {
    let engine = engine_of(this);
    alter(engine, |state| state.untracked = value != 0);
    pending_changed(engine);
}

extern "C" fn unfetched(_: Id, _: Sel) -> Id {
    list(&[])
}
