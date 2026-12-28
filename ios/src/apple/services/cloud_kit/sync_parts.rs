//! The objects around `CKSyncEngine`: what is pending, a batch to send, the options and the events.
//!
//! Used by games and by `sync_engine`, which makes the events. Uses `shared::{described, object}` and
//! `names`.
//!
//! Main parts, in order: the classes, `register`, pending changes, the batch with its record provider,
//! the send scope, and the events' own names for themselves.

use std::cell::RefCell;

use super::{blank, held, hold, hold_copy, items, list, swept, MOST_ITEMS};
use crate::apple::shared::described::Answer::{Fill, Itself};
use crate::apple::shared::described::Kind::{self, Copied, Flag, Strong, Whole};
use crate::apple::shared::described::{add_coding, describe, Described, BARE};
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::{property_get, property_set};
use crate::apple_objects::runtime::{self, Id, Sel};
use crate::apple_system::mach::BlockHeader;

/// `CKSyncEnginePendingRecordZoneChangeType`: a save, and a deletion.
pub(super) const SAVE: u64 = 0;
pub(super) const DELETE: u64 = 1;

/// Each event's class, and the name an event answers itself by, in the order of `CKSyncEngineEventType`.
pub(super) const EVENTS: [(&str, &str); 12] = [
    ("CKSyncEngineStateUpdateEvent", "stateUpdateEvent"),
    ("CKSyncEngineAccountChangeEvent", "accountChangeEvent"),
    ("CKSyncEngineFetchedDatabaseChangesEvent", "fetchedDatabaseChangesEvent"),
    (
        "CKSyncEngineFetchedRecordZoneChangesEvent",
        "fetchedRecordZoneChangesEvent",
    ),
    ("CKSyncEngineSentDatabaseChangesEvent", "sentDatabaseChangesEvent"),
    ("CKSyncEngineSentRecordZoneChangesEvent", "sentRecordZoneChangesEvent"),
    ("CKSyncEngineWillFetchChangesEvent", "willFetchChangesEvent"),
    (
        "CKSyncEngineWillFetchRecordZoneChangesEvent",
        "willFetchRecordZoneChangesEvent",
    ),
    (
        "CKSyncEngineDidFetchRecordZoneChangesEvent",
        "didFetchRecordZoneChangesEvent",
    ),
    ("CKSyncEngineDidFetchChangesEvent", "didFetchChangesEvent"),
    ("CKSyncEngineWillSendChangesEvent", "willSendChangesEvent"),
    ("CKSyncEngineDidSendChangesEvent", "didSendChangesEvent"),
];

const fn event(name: &'static str, properties: &'static [(&'static str, Kind)]) -> Described {
    Described {
        name,
        parent: "CKSyncEngineEvent",
        properties,
        ..BARE
    }
}

const CLASSES: &[Described] = &[
    Described {
        name: "CKSyncEngineConfiguration",
        properties: &[
            ("database", Strong),
            ("stateSerialization", Strong),
            ("delegate", Strong),
            ("automaticallySync", Flag(true)),
            ("subscriptionID", Copied),
        ],
        ..BARE
    },
    Described {
        name: "CKSyncEngineStateSerialization",
        properties: &[("savedState", Strong)],
        ..BARE
    },
    Described {
        name: "CKSyncEnginePendingRecordZoneChange",
        properties: &[("recordID", Copied), ("type", Whole(0))],
        ..BARE
    },
    Described {
        name: "CKSyncEnginePendingDatabaseChange",
        properties: &[("zoneID", Copied), ("type", Whole(0))],
        ..BARE
    },
    Described {
        name: "CKSyncEnginePendingZoneSave",
        parent: "CKSyncEnginePendingDatabaseChange",
        properties: &[("zone", Strong)],
        ..BARE
    },
    Described {
        name: "CKSyncEnginePendingZoneDelete",
        parent: "CKSyncEnginePendingDatabaseChange",
        ..BARE
    },
    Described {
        name: "CKSyncEngineRecordZoneChangeBatch",
        properties: &[
            ("recordsToSave", Copied),
            ("recordIDsToDelete", Copied),
            ("atomicByZone", Flag(false)),
        ],
        of_object: &[(
            "initWithRecordsToSave:recordIDsToDelete:atomicByZone:",
            Fill(&["recordsToSave", "recordIDsToDelete", "atomicByZone"]),
        )],
        ..BARE
    },
    Described {
        name: "CKSyncEngineSendChangesScope",
        properties: &[("zoneIDs", Copied), ("excludedZoneIDs", Copied), ("recordIDs", Copied)],
        of_object: &[
            ("initWithZoneIDs:", Fill(&["zoneIDs"])),
            ("initWithExcludedZoneIDs:", Fill(&["excludedZoneIDs"])),
            ("initWithRecordIDs:", Fill(&["recordIDs"])),
        ],
        ..BARE
    },
    Described {
        name: "CKSyncEngineFetchChangesScope",
        properties: &[("zoneIDs", Copied), ("excludedZoneIDs", Copied)],
        of_object: &[
            ("initWithZoneIDs:", Fill(&["zoneIDs"])),
            ("initWithExcludedZoneIDs:", Fill(&["excludedZoneIDs"])),
        ],
        ..BARE
    },
    Described {
        name: "CKSyncEngineSendChangesOptions",
        properties: &[("scope", Strong), ("operationGroup", Strong)],
        of_object: &[("initWithScope:", Fill(&["scope"])), ("init", Itself)],
        ..BARE
    },
    Described {
        name: "CKSyncEngineFetchChangesOptions",
        properties: &[
            ("scope", Strong),
            ("operationGroup", Strong),
            ("prioritizedZoneIDs", Copied),
        ],
        of_object: &[("initWithScope:", Fill(&["scope"])), ("init", Itself)],
        ..BARE
    },
    Described {
        name: "CKSyncEngineSendChangesContext",
        properties: &[("reason", Whole(0)), ("options", Strong)],
        ..BARE
    },
    Described {
        name: "CKSyncEngineFetchChangesContext",
        properties: &[("reason", Whole(0)), ("options", Strong)],
        ..BARE
    },
    Described {
        name: "CKSyncEngineFetchedZoneDeletion",
        properties: &[("zoneID", Copied), ("reason", Whole(0))],
        ..BARE
    },
    Described {
        name: "CKSyncEngineFetchedRecordDeletion",
        properties: &[("recordID", Copied), ("recordType", Copied)],
        ..BARE
    },
    Described {
        name: "CKSyncEngineFailedZoneSave",
        properties: &[("recordZone", Strong), ("error", Strong)],
        ..BARE
    },
    Described {
        name: "CKSyncEngineFailedRecordSave",
        properties: &[("record", Strong), ("error", Strong)],
        ..BARE
    },
    Described {
        name: "CKSyncEngineEvent",
        properties: &[("type", Whole(0))],
        ..BARE
    },
    event("CKSyncEngineStateUpdateEvent", &[("stateSerialization", Strong)]),
    event(
        "CKSyncEngineAccountChangeEvent",
        &[
            ("changeType", Whole(0)),
            ("previousUser", Strong),
            ("currentUser", Strong),
        ],
    ),
    event(
        "CKSyncEngineFetchedDatabaseChangesEvent",
        &[("modifications", Strong), ("deletions", Strong)],
    ),
    event(
        "CKSyncEngineFetchedRecordZoneChangesEvent",
        &[("modifications", Strong), ("deletions", Strong)],
    ),
    event(
        "CKSyncEngineSentDatabaseChangesEvent",
        &[
            ("savedZones", Strong),
            ("failedZoneSaves", Strong),
            ("deletedZoneIDs", Strong),
            ("failedZoneDeletes", Strong),
        ],
    ),
    event(
        "CKSyncEngineSentRecordZoneChangesEvent",
        &[
            ("savedRecords", Strong),
            ("failedRecordSaves", Strong),
            ("deletedRecordIDs", Strong),
            ("failedRecordDeletes", Strong),
        ],
    ),
    event("CKSyncEngineWillFetchChangesEvent", &[("context", Strong)]),
    event("CKSyncEngineWillFetchRecordZoneChangesEvent", &[("zoneID", Strong)]),
    event(
        "CKSyncEngineDidFetchRecordZoneChangesEvent",
        &[("zoneID", Strong), ("error", Strong)],
    ),
    event("CKSyncEngineDidFetchChangesEvent", &[("context", Strong)]),
    event("CKSyncEngineWillSendChangesEvent", &[("context", Strong)]),
    event("CKSyncEngineDidSendChangesEvent", &[("context", Strong)]),
];

pub(super) fn register() {
    describe(CLASSES);
    for class in CLASSES {
        swept(runtime::class_named(class.name));
    }
    add_coding("CKSyncEngineStateSerialization");
    add_coding("CKSyncEnginePendingRecordZoneChange");
    let record_change = runtime::class_named("CKSyncEnginePendingRecordZoneChange");
    methods(
        record_change,
        &[
            ("initWithRecordID:type:", new_record_change as usize),
            ("isEqual:", record_change_equal as usize),
            ("hash", record_change_hash as usize),
        ],
    );
    methods(
        runtime::class_named("CKSyncEnginePendingZoneSave"),
        &[
            ("initWithZone:", new_zone_save as usize),
            ("initWithZoneID:", new_zone_save_by_id as usize),
        ],
    );
    methods(
        runtime::class_named("CKSyncEnginePendingZoneDelete"),
        &[("initWithZoneID:", new_zone_delete as usize)],
    );
    methods(
        runtime::class_named("CKSyncEngineRecordZoneChangeBatch"),
        &[("initWithPendingChanges:recordProvider:", new_batch as usize)],
    );
    methods(
        runtime::class_named("CKSyncEngineSendChangesScope"),
        &[("containsRecordID:", contains_record as usize)],
    );
    let names: Vec<(&str, usize)> = EVENTS.iter().map(|(_, own)| (*own, itself as usize)).collect();
    methods(runtime::class_named("CKSyncEngineEvent"), &names);
}

// ----- Pending changes -----

extern "C" fn new_record_change(this: Id, _: Sel, record_id: Id, kind: usize) -> Id {
    hold(this, "recordID", record_id);
    property_set(this, "type", kind as u64);
    this
}

pub(super) fn record_change(record_id: Id, kind: u64) -> Id {
    let made = blank("CKSyncEnginePendingRecordZoneChange");
    hold(made, "recordID", record_id);
    property_set(made, "type", kind);
    made
}

extern "C" fn record_change_equal(this: Id, _: Sel, other: Id) -> bool {
    this == other
        || super::is_kind(other, "CKSyncEnginePendingRecordZoneChange")
            && property_get(this, "type") == property_get(other, "type")
            && runtime::send(held(this, "recordID"), "isEqual:", &[held(other, "recordID")]) & 0xFF != 0
}

extern "C" fn record_change_hash(this: Id, _: Sel) -> usize {
    match held(this, "recordID") {
        0 => 0,
        record_id => runtime::send(record_id, "hash", &[]),
    }
}

extern "C" fn new_zone_save(this: Id, _: Sel, zone: Id) -> Id {
    hold(this, "zone", zone);
    hold_copy(this, "zoneID", held(zone, "zoneID"));
    property_set(this, "type", SAVE);
    this
}

extern "C" fn new_zone_save_by_id(this: Id, selector: Sel, zone_id: Id) -> Id {
    let zone = blank("CKRecordZone");
    let zone = runtime::send(zone, "initWithZoneID:", &[zone_id]);
    new_zone_save(this, selector, zone)
}

extern "C" fn new_zone_delete(this: Id, _: Sel, zone_id: Id) -> Id {
    hold_copy(this, "zoneID", zone_id);
    property_set(this, "type", DELETE);
    this
}

// ----- A batch -----

thread_local! {
    /// The records whose provider had nothing for them, for the engine to drop from what is pending.
    static SKIPPED: RefCell<Vec<Id>> = const { RefCell::new(Vec::new()) };
}

/// What the last batches made on this thread found nothing for.
pub(super) fn take_skipped() -> Vec<Id> {
    SKIPPED.with(|skipped| std::mem::take(&mut *skipped.borrow_mut()))
}

/// Asks the game for each record that waits to be saved. Nil without anything to send.
extern "C" fn new_batch(this: Id, _: Sel, pending: Id, provider: usize) -> Id {
    let mut saves = Vec::new();
    let mut deletions = Vec::new();
    for change in items(pending) {
        if saves.len() + deletions.len() >= MOST_ITEMS {
            break;
        }
        let record_id = held(change, "recordID");
        if property_get(change, "type") == Some(DELETE) {
            deletions.push(record_id);
            continue;
        }
        if provider == 0 {
            continue;
        }
        // SAFETY: the provider takes a record ID and answers a record or nil.
        let ask: extern "C" fn(usize, Id) -> Id =
            unsafe { std::mem::transmute((*(provider as *const BlockHeader)).invoke) };
        match ask(provider, record_id) {
            0 => SKIPPED.with(|skipped| skipped.borrow_mut().push(record_id)),
            record => saves.push(record),
        }
    }
    if saves.is_empty() && deletions.is_empty() {
        return 0;
    }
    hold(this, "recordsToSave", list(&saves));
    hold(this, "recordIDsToDelete", list(&deletions));
    this
}

extern "C" fn contains_record(this: Id, _: Sel, record_id: Id) -> bool {
    let among = |key: &'static str, value: Id| {
        items(held(this, key))
            .into_iter()
            .any(|one| runtime::send(one, "isEqual:", &[value]) & 0xFF != 0)
    };
    let zone = runtime::send(record_id, "zoneID", &[]);
    if held(this, "recordIDs") != 0 {
        among("recordIDs", record_id)
    } else if held(this, "zoneIDs") != 0 {
        among("zoneIDs", zone)
    } else {
        !among("excludedZoneIDs", zone)
    }
}

// ----- Events -----

extern "C" fn itself(this: Id, _: Sel) -> Id {
    this
}
