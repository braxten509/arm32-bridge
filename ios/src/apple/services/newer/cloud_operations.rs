//! iCloud work packed as operations: each one ends at once, saying that nobody is signed in.
//!
//! A game that keeps its saves in iCloud often waits for the block at an operation's end, so an operation
//! must run and tell that block, wherever it was added.
//!
//! Used by `super::register`, after `services::unavailable` made the databases. Uses
//! `crate::apple::shared::{described, done_blocks}`, the game's operation queues, and `services::extras`.
//!
//! Main parts, in order: `ENDS`, the tables, `register`, `add_operation`, and `run_operation`.

use std::sync::OnceLock;

use crate::apple::services::extras;
use crate::apple::shared::described::Answer::{Fill, Make};
use crate::apple::shared::described::Kind::{Copied, Flag, Strong, Whole};
use crate::apple::shared::described::{describe, Described, BARE};
use crate::apple::shared::done_blocks::DoneBlock;
use crate::apple::shared::object::methods;
use crate::apple_objects::runtime::{self, Id, Sel};

/// Each kind of operation, the block told at its end, and how many results that block gets before the error.
const ENDS: &[(&str, &str, usize)] = &[
    ("CKFetchRecordsOperation", "fetchRecordsCompletionBlock", 1),
    ("CKModifyRecordsOperation", "modifyRecordsCompletionBlock", 2),
    ("CKQueryOperation", "queryCompletionBlock", 1),
    ("CKFetchRecordZonesOperation", "fetchRecordZonesCompletionBlock", 1),
    ("CKModifyRecordZonesOperation", "modifyRecordZonesCompletionBlock", 2),
    ("CKFetchSubscriptionsOperation", "fetchSubscriptionCompletionBlock", 1),
    (
        "CKModifySubscriptionsOperation",
        "modifySubscriptionsCompletionBlock",
        2,
    ),
    (
        "CKFetchDatabaseChangesOperation",
        "fetchDatabaseChangesCompletionBlock",
        2,
    ),
    (
        "CKFetchRecordZoneChangesOperation",
        "fetchRecordZoneChangesCompletionBlock",
        0,
    ),
    ("CKFetchRecordChangesOperation", "fetchRecordChangesCompletionBlock", 2),
];

const KINDS: &[Described] = &[
    Described {
        name: "CKOperationConfiguration",
        properties: &[
            ("container", Strong),
            ("qualityOfService", Whole(-1)),
            ("allowsCellularAccess", Flag(true)),
            ("longLived", Flag(false)),
        ],
        ..BARE
    },
    Described {
        name: "CKQueryCursor",
        ..BARE
    },
    Described {
        name: "CKServerChangeToken",
        ..BARE
    },
    Described {
        name: "CKOperation",
        parent: "NSOperation",
        properties: &[
            ("configuration", Strong),
            ("group", Strong),
            ("container", Strong),
            ("allowsCellularAccess", Flag(true)),
            ("longLived", Flag(false)),
            ("operationID", Copied),
            ("longLivedOperationWasPersistedBlock", Copied),
        ],
        ..BARE
    },
    Described {
        name: "CKDatabaseOperation",
        parent: "CKOperation",
        properties: &[("database", Strong)],
        ..BARE
    },
    Described {
        name: "CKFetchRecordsOperation",
        parent: "CKDatabaseOperation",
        properties: &[
            ("recordIDs", Copied),
            ("desiredKeys", Copied),
            ("perRecordProgressBlock", Copied),
            ("perRecordCompletionBlock", Copied),
            ("fetchRecordsCompletionBlock", Copied),
        ],
        of_class: &[("fetchCurrentUserRecordOperation", Make(&[]))],
        of_object: &[("initWithRecordIDs:", Fill(&["recordIDs"]))],
    },
    Described {
        name: "CKModifyRecordsOperation",
        parent: "CKDatabaseOperation",
        properties: &[
            ("recordsToSave", Copied),
            ("recordIDsToDelete", Copied),
            ("savePolicy", Whole(0)),
            ("clientChangeTokenData", Copied),
            ("atomic", Flag(true)),
            ("perRecordProgressBlock", Copied),
            ("perRecordCompletionBlock", Copied),
            ("perRecordSaveBlock", Copied),
            ("perRecordDeleteBlock", Copied),
            ("modifyRecordsCompletionBlock", Copied),
        ],
        of_object: &[(
            "initWithRecordsToSave:recordIDsToDelete:",
            Fill(&["recordsToSave", "recordIDsToDelete"]),
        )],
        ..BARE
    },
    Described {
        name: "CKQueryOperation",
        parent: "CKDatabaseOperation",
        properties: &[
            ("query", Copied),
            ("cursor", Copied),
            ("zoneID", Copied),
            ("resultsLimit", Whole(0)),
            ("desiredKeys", Copied),
            ("recordFetchedBlock", Copied),
            ("recordMatchedBlock", Copied),
            ("queryCompletionBlock", Copied),
        ],
        of_object: &[
            ("initWithQuery:", Fill(&["query"])),
            ("initWithCursor:", Fill(&["cursor"])),
        ],
        ..BARE
    },
    Described {
        name: "CKFetchRecordZonesOperation",
        parent: "CKDatabaseOperation",
        properties: &[
            ("recordZoneIDs", Copied),
            ("perRecordZoneCompletionBlock", Copied),
            ("fetchRecordZonesCompletionBlock", Copied),
        ],
        of_class: &[("fetchAllRecordZonesOperation", Make(&[]))],
        of_object: &[("initWithRecordZoneIDs:", Fill(&["recordZoneIDs"]))],
    },
    Described {
        name: "CKModifyRecordZonesOperation",
        parent: "CKDatabaseOperation",
        properties: &[
            ("recordZonesToSave", Copied),
            ("recordZoneIDsToDelete", Copied),
            ("perRecordZoneSaveBlock", Copied),
            ("perRecordZoneDeleteBlock", Copied),
            ("modifyRecordZonesCompletionBlock", Copied),
        ],
        of_object: &[(
            "initWithRecordZonesToSave:recordZoneIDsToDelete:",
            Fill(&["recordZonesToSave", "recordZoneIDsToDelete"]),
        )],
        ..BARE
    },
    Described {
        name: "CKFetchSubscriptionsOperation",
        parent: "CKDatabaseOperation",
        properties: &[
            ("subscriptionIDs", Copied),
            ("perSubscriptionCompletionBlock", Copied),
            ("fetchSubscriptionCompletionBlock", Copied),
        ],
        of_class: &[("fetchAllSubscriptionsOperation", Make(&[]))],
        of_object: &[("initWithSubscriptionIDs:", Fill(&["subscriptionIDs"]))],
    },
    Described {
        name: "CKModifySubscriptionsOperation",
        parent: "CKDatabaseOperation",
        properties: &[
            ("subscriptionsToSave", Copied),
            ("subscriptionIDsToDelete", Copied),
            ("perSubscriptionSaveBlock", Copied),
            ("perSubscriptionDeleteBlock", Copied),
            ("modifySubscriptionsCompletionBlock", Copied),
        ],
        of_object: &[(
            "initWithSubscriptionsToSave:subscriptionIDsToDelete:",
            Fill(&["subscriptionsToSave", "subscriptionIDsToDelete"]),
        )],
        ..BARE
    },
    Described {
        name: "CKFetchDatabaseChangesOperation",
        parent: "CKDatabaseOperation",
        properties: &[
            ("previousServerChangeToken", Copied),
            ("resultsLimit", Whole(0)),
            ("fetchAllChanges", Flag(true)),
            ("recordZoneWithIDChangedBlock", Copied),
            ("recordZoneWithIDWasDeletedBlock", Copied),
            ("recordZoneWithIDWasPurgedBlock", Copied),
            ("changeTokenUpdatedBlock", Copied),
            ("fetchDatabaseChangesCompletionBlock", Copied),
        ],
        of_object: &[(
            "initWithPreviousServerChangeToken:",
            Fill(&["previousServerChangeToken"]),
        )],
        ..BARE
    },
    Described {
        name: "CKFetchRecordZoneChangesConfiguration",
        properties: &[
            ("previousServerChangeToken", Copied),
            ("resultsLimit", Whole(0)),
            ("desiredKeys", Copied),
        ],
        ..BARE
    },
    Described {
        name: "CKFetchRecordZoneChangesOptions",
        parent: "CKFetchRecordZoneChangesConfiguration",
        ..BARE
    },
    Described {
        name: "CKFetchRecordZoneChangesOperation",
        parent: "CKDatabaseOperation",
        properties: &[
            ("recordZoneIDs", Copied),
            ("configurationsByRecordZoneID", Copied),
            ("optionsByRecordZoneID", Copied),
            ("fetchAllChanges", Flag(true)),
            ("recordChangedBlock", Copied),
            ("recordWasChangedBlock", Copied),
            ("recordWithIDWasDeletedBlock", Copied),
            ("recordZoneChangeTokensUpdatedBlock", Copied),
            ("recordZoneFetchCompletionBlock", Copied),
            ("fetchRecordZoneChangesCompletionBlock", Copied),
        ],
        of_object: &[
            (
                "initWithRecordZoneIDs:configurationsByRecordZoneID:",
                Fill(&["recordZoneIDs", "configurationsByRecordZoneID"]),
            ),
            (
                "initWithRecordZoneIDs:optionsByRecordZoneID:",
                Fill(&["recordZoneIDs", "optionsByRecordZoneID"]),
            ),
        ],
        ..BARE
    },
    Described {
        name: "CKFetchRecordChangesOperation",
        parent: "CKDatabaseOperation",
        properties: &[
            ("recordZoneID", Copied),
            ("previousServerChangeToken", Copied),
            ("resultsLimit", Whole(0)),
            ("desiredKeys", Copied),
            ("recordChangedBlock", Copied),
            ("recordWithIDWasDeletedBlock", Copied),
            ("fetchRecordChangesCompletionBlock", Copied),
        ],
        of_object: &[(
            "initWithRecordZoneID:previousServerChangeToken:",
            Fill(&["recordZoneID", "previousServerChangeToken"]),
        )],
        ..BARE
    },
];

pub(super) fn register() {
    describe(KINDS);
    methods(runtime::class_named("CKOperation"), &[("main", run_operation as usize)]);
    for owner in ["CKDatabase", "CKContainer"] {
        methods(
            runtime::class_named(owner),
            &[("addOperation:", add_operation as usize)],
        );
    }
}

/// Puts the operation in a queue of our own, where its turn comes on another thread.
extern "C" fn add_operation(_this: Id, _: Sel, operation: Id) {
    static QUEUE: OnceLock<Id> = OnceLock::new();
    let queue = *QUEUE.get_or_init(|| runtime::send(runtime::class_named("NSOperationQueue"), "new", &[]));
    runtime::send(queue, "addOperation:", &[operation]);
}

extern "C" fn run_operation(this: Id, _: Sel) {
    let end = ENDS
        .iter()
        .find(|(name, _, _)| runtime::send(this, "isKindOfClass:", &[runtime::class_named(name)]) & 0xff != 0);
    let Some(&(_, block, results)) = end else { return };
    let mut given = [0; 3];
    given[results] = extras::error_autoreleased("CKErrorDomain", 9, "This request requires an authenticated account");
    if let Some(done) = DoneBlock::new(runtime::send(this, block, &[]), &given) {
        done.call();
    }
    runtime::send(given[results], "release", &[]);
}
