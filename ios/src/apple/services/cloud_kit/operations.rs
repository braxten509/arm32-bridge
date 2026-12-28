//! `CKOperation` and the operations on records: how they are made, queued and run, and their blocks.
//!
//! An operation runs on a queue of ours, tells its blocks in Apple's order (each item's, then the whole
//! request's) and ends, so a game that waits for the end block always gets it.
//!
//! Used by games. Uses `requests`, `query`, `account` for a database's place and `zone_operations` for
//! the other kinds.
//!
//! Main parts, in order: `ENDS`, the classes, `register`, queueing, running, and the record operations.

use std::sync::OnceLock;

use super::errors::{self, error};
use super::requests::{self, partial_of, Item};
use super::store::Place;
use super::{account, blank, dictionary, fields, held, hold, list, query, record, swept, tell, zone_operations};
use crate::apple::shared::counted;
use crate::apple::shared::described::Answer::{Fill, Make};
use crate::apple::shared::described::Kind::{Copied, Flag, Real, Strong, Whole};
use crate::apple::shared::described::{describe, Described, BARE};
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::property_get;
use crate::apple_objects::runtime::{self, Id, Sel};
use crate::apple_system::mach::BlockHeader;

/// What an operation's run hands to its end block, before the error.
pub(super) struct End {
    pub values: [usize; 2],
    pub error: Id,
}

impl End {
    pub fn of(values: [usize; 2], error: Id) -> Self {
        Self { values, error }
    }
}

type Run = fn(Id, &Place) -> End;

/// Each kind of operation: the block told at its end, how many values it gets before the error, and what
/// it does.
const ENDS: &[(&str, &str, usize, Run)] = &[
    (
        "CKFetchRecordsOperation",
        "fetchRecordsCompletionBlock",
        1,
        fetch_records,
    ),
    (
        "CKModifyRecordsOperation",
        "modifyRecordsCompletionBlock",
        2,
        modify_records,
    ),
    ("CKQueryOperation", "queryCompletionBlock", 1, run_query),
    (
        "CKFetchRecordZonesOperation",
        "fetchRecordZonesCompletionBlock",
        1,
        zone_operations::fetch_zones,
    ),
    (
        "CKModifyRecordZonesOperation",
        "modifyRecordZonesCompletionBlock",
        2,
        zone_operations::modify_zones,
    ),
    (
        "CKFetchSubscriptionsOperation",
        "fetchSubscriptionCompletionBlock",
        1,
        zone_operations::fetch_subscriptions,
    ),
    (
        "CKModifySubscriptionsOperation",
        "modifySubscriptionsCompletionBlock",
        2,
        zone_operations::modify_subscriptions,
    ),
    (
        "CKFetchDatabaseChangesOperation",
        "fetchDatabaseChangesCompletionBlock",
        2,
        zone_operations::database_changes,
    ),
    (
        "CKFetchRecordZoneChangesOperation",
        "fetchRecordZoneChangesCompletionBlock",
        0,
        zone_operations::zone_changes,
    ),
    (
        "CKFetchRecordChangesOperation",
        "fetchRecordChangesCompletionBlock",
        2,
        zone_operations::record_changes,
    ),
    (
        "CKDiscoverAllUserIdentitiesOperation",
        "discoverAllUserIdentitiesCompletionBlock",
        0,
        zone_operations::nobody,
    ),
    (
        "CKDiscoverUserIdentitiesOperation",
        "discoverUserIdentitiesCompletionBlock",
        0,
        zone_operations::nobody,
    ),
    (
        "CKFetchShareMetadataOperation",
        "fetchShareMetadataCompletionBlock",
        0,
        zone_operations::share_metadata,
    ),
    (
        "CKAcceptSharesOperation",
        "acceptSharesCompletionBlock",
        0,
        zone_operations::accept_shares,
    ),
    (
        "CKFetchShareParticipantsOperation",
        "fetchShareParticipantsCompletionBlock",
        0,
        zone_operations::share_participants,
    ),
    (
        "CKShareRequestAccessOperation",
        "shareAccessRequestCompletionBlock",
        0,
        zone_operations::request_access,
    ),
    (
        "CKFetchWebAuthTokenOperation",
        "fetchWebAuthTokenCompletionBlock",
        1,
        zone_operations::web_token,
    ),
    (
        "CKFetchNotificationChangesOperation",
        "fetchNotificationChangesCompletionBlock",
        1,
        zone_operations::nobody,
    ),
    (
        "CKMarkNotificationsReadOperation",
        "markNotificationsReadCompletionBlock",
        1,
        zone_operations::nobody,
    ),
    (
        "CKModifyBadgeOperation",
        "modifyBadgeCompletionBlock",
        0,
        zone_operations::nobody,
    ),
];

const CLASSES: &[Described] = &[
    Described {
        name: "CKOperationConfiguration",
        properties: &[
            ("container", Strong),
            ("qualityOfService", Whole(-1)),
            ("allowsCellularAccess", Flag(true)),
            ("longLived", Flag(false)),
            ("timeoutIntervalForRequest", Real(60.0)),
            ("timeoutIntervalForResource", Real(-1.0)),
        ],
        ..BARE
    },
    Described {
        name: "CKOperationGroup",
        properties: &[
            ("operationGroupID", Copied),
            ("defaultConfiguration", Strong),
            ("name", Copied),
            ("quantity", Whole(0)),
            ("expectedSendSize", Whole(0)),
            ("expectedReceiveSize", Whole(0)),
        ],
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
            ("cursor", Strong),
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
];

pub(super) fn register() {
    describe(CLASSES);
    zone_operations::describe_classes();
    for (name, ..) in ENDS {
        swept(runtime::class_named(name));
    }
    swept(runtime::class_named("CKOperationConfiguration"));
    let operation = runtime::class_named("CKOperation");
    methods(
        operation,
        &[
            ("main", run_operation as usize),
            ("isAsynchronous", super::yes as usize),
            ("configuration", configuration as usize),
            ("operationID", operation_id as usize),
        ],
    );
    for owner in ["CKDatabase", "CKContainer"] {
        methods(
            runtime::class_named(owner),
            &[("addOperation:", add_operation as usize)],
        );
    }
}

extern "C" fn configuration(this: Id, _: Sel) -> Id {
    match held(this, "configuration") {
        0 => {
            let made = blank("CKOperationConfiguration");
            hold(this, "configuration", made);
            made
        }
        known => known,
    }
}

extern "C" fn operation_id(this: Id, _: Sel) -> Id {
    if held(this, "operationID") == 0 {
        let number = runtime::send(runtime::class_named("NSUUID"), "UUID", &[]);
        let long = super::string_of(runtime::send(number, "UUIDString", &[]));
        // An iPhone's operation IDs are sixteen hexadecimal digits.
        let short: String = long.chars().filter(char::is_ascii_hexdigit).take(16).collect();
        runtime::send(this, "setOperationID:", &[super::text(&short)]);
    }
    held(this, "operationID")
}

/// Puts the operation in a queue of our own, where its turn comes on another thread.
extern "C" fn add_operation(this: Id, _: Sel, operation: Id) {
    static QUEUE: OnceLock<Id> = OnceLock::new();
    let queue = *QUEUE.get_or_init(|| runtime::send(runtime::class_named("NSOperationQueue"), "new", &[]));
    if super::is_kind(this, "CKDatabase") {
        if super::is_kind(operation, "CKDatabaseOperation") && held(operation, "database") == 0 {
            hold(operation, "database", this);
        }
    } else if super::is_kind(operation, "CKOperation") {
        hold(operation, "container", this);
    }
    runtime::send(queue, "addOperation:", &[operation]);
}

/// The database an operation works on: its own, else its container's private one.
fn database_of(operation: Id) -> Id {
    if super::is_kind(operation, "CKDatabaseOperation") {
        let own = held(operation, "database");
        if own != 0 {
            return own;
        }
    }
    let mut container = held(operation, "container");
    if container == 0 {
        container = held(held(operation, "configuration"), "container");
    }
    if container == 0 {
        container = runtime::send(runtime::class_named("CKContainer"), "defaultContainer", &[]);
    }
    account::database(container, super::store::PRIVATE)
}

extern "C" fn run_operation(this: Id, _: Sel) {
    let found = ENDS
        .iter()
        .find(|(name, ..)| runtime::send(this, "isKindOfClass:", &[runtime::class_named(name)]) & 0xFF != 0);
    let Some(&(_, block, values, run)) = found else {
        return;
    };
    let mark = counted::pool_mark();
    let end = match errors::unusable() {
        Some(problem) => End::of([0; 2], errors::object(Some(&problem))),
        None => run(this, &account::place_of(database_of(this))),
    };
    let mut given = [0usize; 3];
    given[..values].copy_from_slice(&end.values[..values]);
    given[values] = end.error;
    tell(this, block, &given[..=values]);
    counted::pool_drain(mark);
}

/// The error object of a request that failed as a whole.
pub(super) fn failed(problem: errors::CloudError) -> End {
    End::of([0; 2], errors::object(Some(&problem)))
}

/// Tells a progress block of one item that it is wholly done.
fn progress(operation: Id, block: &str, item: Id) {
    let block = runtime::send(operation, block, &[]);
    if block == 0 {
        return;
    }
    // SAFETY: the block takes an object and a double.
    let invoke: extern "C" fn(usize, Id, f64) = unsafe { std::mem::transmute((*(block as *const BlockHeader)).invoke) };
    invoke(block, item, 1.0);
}

/// The items that worked, as a dictionary from what was asked to what came.
pub(super) fn found(items: &[Item]) -> Id {
    let pairs: Vec<(Id, Id)> = items
        .iter()
        .filter(|item| item.error == 0)
        .map(|item| (item.id, item.value))
        .collect();
    dictionary(&pairs)
}

/// The values of the items that worked.
pub(super) fn worked(items: &[Item]) -> Id {
    let values: Vec<Id> = items
        .iter()
        .filter(|item| item.error == 0)
        .map(|item| item.value)
        .collect();
    list(&values)
}

fn fetch_records(this: Id, place: &Place) -> End {
    let asked = held(this, "recordIDs");
    let ids = if asked == 0 {
        vec![fields::id_object(&account::user_key())]
    } else {
        super::items(asked)
    };
    let wanted = requests::wanted_keys(held(this, "desiredKeys"));
    let answers = match requests::fetch(place, &ids, wanted.as_deref()) {
        Ok(answers) => answers,
        Err(problem) => return failed(problem),
    };
    for item in &answers {
        if item.error == 0 {
            progress(this, "perRecordProgressBlock", item.id);
        }
        tell(this, "perRecordCompletionBlock", &[item.value, item.id, item.error]);
    }
    End::of([found(&answers), 0], partial_of(&[&answers]))
}

fn modify_records(this: Id, place: &Place) -> End {
    let records = super::items(held(this, "recordsToSave"));
    let doomed = super::items(held(this, "recordIDsToDelete"));
    let policy = property_get(this, "savePolicy").unwrap_or(0) as usize;
    let atomic = runtime::send(this, "atomic", &[]) & 0xFF != 0;
    let changed = match requests::change(place, &records, &doomed, policy, atomic) {
        Ok(changed) => changed,
        Err(problem) => return failed(problem),
    };
    for (item, &record) in changed.saved.iter().zip(&records) {
        if item.error == 0 {
            progress(this, "perRecordProgressBlock", record);
        }
        tell(this, "perRecordSaveBlock", &[item.id, item.value, item.error]);
        tell(this, "perRecordCompletionBlock", &[record, item.error]);
    }
    for item in &changed.deleted {
        tell(this, "perRecordDeleteBlock", &[item.id, item.error]);
    }
    let error = partial_of(&[&changed.saved, &changed.deleted]);
    End::of([worked(&changed.saved), worked(&changed.deleted)], error)
}

fn run_query(this: Id, place: &Place) -> End {
    let cursor = held(this, "cursor");
    let (asked, zone, offset) = if cursor == 0 {
        (held(this, "query"), held(this, "zoneID"), 0)
    } else {
        query::continued(cursor)
    };
    if asked == 0 {
        return failed(error(errors::INVALID_ARGUMENTS, "A query operation needs a query"));
    }
    let limit = property_get(this, "resultsLimit").unwrap_or(0) as usize;
    let page = match query::search(place, asked, zone, offset, limit) {
        Ok(page) => page,
        Err(problem) => return failed(problem),
    };
    let wanted = requests::wanted_keys(held(this, "desiredKeys"));
    for stored in &page.records {
        let object = record::from_stored(stored, Some(place), wanted.as_deref());
        let id = runtime::send(object, "recordID", &[]);
        tell(this, "recordMatchedBlock", &[id, object, 0]);
        tell(this, "recordFetchedBlock", &[object]);
    }
    End::of([page.cursor, 0], 0)
}
