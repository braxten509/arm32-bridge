//! `NSPersistentCloudKitContainer` and `NSPersistentCloudKitContainerEvent` with honest offline errors.
//!
//! Works as a local Core Data container and posts CloudKit setup failure events with `CKErrorNotAuthenticated`.
//!
//! Used by `super::{containers, fetching, register}`. Uses `super::{coordinators, errors}`,
//! `core_data::{collections, foundation, string}`, `services::extras`, `shared::{counted,
//! described, done_blocks, object, properties}` and `apple_objects::runtime`.
//!
//! Main parts, in order: constants and tables, `register`, event recording and notifications,
//! event request execution, and `NSPersistentCloudKitContainer` method implementations.

use std::sync::{Mutex, PoisonError};

use super::errors::give;
use crate::apple::core_data::{collections, foundation, string};
use crate::apple::services::extras;
use crate::apple::shared::counted;
use crate::apple::shared::described::Answer::Fill;
use crate::apple::shared::described::Kind::{Copied, Flag, Strong, Whole};
use crate::apple::shared::described::{describe, Described, BARE};
use crate::apple::shared::done_blocks::DoneBlock;
use crate::apple::shared::object::{class_methods, methods};
use crate::apple::shared::properties::{property_get, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

/// `CKErrorNotAuthenticated` in `CKErrorDomain`.
const CLOUD_ERROR_DOMAIN: &str = "CKErrorDomain";
const CLOUD_NOT_AUTHENTICATED: isize = 9;
const CLOUD_ERROR_MESSAGE: &str = "This request requires an authenticated account";

/// `NSPersistentCloudKitContainerEventTypeSetup`.
const EVENT_TYPE_SETUP: usize = 0;
/// `NSPersistentCloudKitContainerEventResultTypeCount`.
const EVENT_RESULT_COUNT: usize = 1;
const EVENT_CHANGED_NOTIFICATION: &str = "NSPersistentCloudKitContainerEventChangedNotification";

const TABLE: &[Described] = &[
    Described {
        name: "NSPersistentCloudKitContainer",
        parent: "NSPersistentContainer",
        ..BARE
    },
    Described {
        name: "NSPersistentCloudKitContainerOptions",
        properties: &[("containerIdentifier", Copied), ("databaseScope", Whole(2))],
        of_object: &[("initWithContainerIdentifier:", Fill(&["containerIdentifier"]))],
        ..BARE
    },
    Described {
        name: "NSPersistentCloudKitContainerEvent",
        properties: &[
            ("identifier", Strong),
            ("storeIdentifier", Copied),
            ("type", Whole(0)),
            ("startDate", Strong),
            ("endDate", Strong),
            ("succeeded", Flag(false)),
            ("error", Strong),
        ],
        ..BARE
    },
    Described {
        name: "NSPersistentCloudKitContainerEventRequest",
        parent: "NSPersistentStoreRequest",
        properties: &[("resultType", Whole(0))],
        ..BARE
    },
    Described {
        name: "NSPersistentCloudKitContainerEventResult",
        parent: "NSPersistentStoreResult",
        ..BARE
    },
];

struct StoredEvent {
    store_identifier: String,
    start_timestamp: f64,
    event_object: Id,
}

static EVENTS: Mutex<Option<Vec<StoredEvent>>> = Mutex::new(None);

/// Registers `NSPersistentCloudKitContainer`, its options, events, and event requests.
pub(super) fn register() {
    describe(TABLE);
    methods(
        runtime::class_named("NSPersistentCloudKitContainerEvent"),
        &[("copyWithZone:", copy_self as usize)],
    );
    class_methods(
        runtime::class_named("NSPersistentCloudKitContainerEventRequest"),
        &[
            ("fetchEventsAfterDate:", fetch_events_after_date as usize),
            ("fetchEventsAfterEvent:", fetch_events_after_event as usize),
            ("fetchRequestForEvents", fetch_request_for_events as usize),
        ],
    );
    methods(
        runtime::class_named("NSPersistentCloudKitContainer"),
        &[
            ("loadPersistentStoresWithCompletionHandler:", cloud_load_all as usize),
            ("initializeCloudKitSchemaWithOptions:error:", initialize_schema as usize),
            ("recordForManagedObjectID:", return_nil as usize),
            ("recordIDForManagedObjectID:", return_nil as usize),
            ("recordsForManagedObjectIDs:", empty_dictionary as usize),
            ("recordIDsForManagedObjectIDs:", empty_dictionary as usize),
            ("canUpdateRecordForManagedObjectWithID:", return_yes as usize),
            ("canDeleteRecordForManagedObjectWithID:", return_yes as usize),
            ("canModifyManagedObjectsInStore:", return_yes as usize),
            (
                "acceptShareInvitationsFromMetadata:intoPersistentStore:completion:",
                fail_two_argument_completion as usize,
            ),
            (
                "purgeObjectsAndRecordsInZoneWithID:inPersistentStore:completion:",
                fail_two_argument_completion as usize,
            ),
            (
                "persistUpdatedShare:inPersistentStore:completion:",
                fail_two_argument_completion as usize,
            ),
            (
                "fetchParticipantsMatchingLookupInfos:intoPersistentStore:completion:",
                fail_two_argument_completion as usize,
            ),
            (
                "shareManagedObjects:toShare:completion:",
                fail_share_completion as usize,
            ),
        ],
    );
}

fn text(words: &str) -> Id {
    counted::autorelease(string::make(words))
}

fn cloud_unavailable_error() -> Id {
    counted::autorelease(extras::error(
        CLOUD_ERROR_DOMAIN,
        CLOUD_NOT_AUTHENTICATED,
        CLOUD_ERROR_MESSAGE,
    ))
}

extern "C" fn copy_self(this: Id, _: Sel, _zone: usize) -> Id {
    counted::keep(this);
    this
}

extern "C" fn return_nil(_: Id, _: Sel, _argument: Id) -> Id {
    0
}

extern "C" fn return_yes(_: Id, _: Sel, _argument: Id) -> bool {
    true
}

extern "C" fn empty_dictionary(_: Id, _: Sel, _argument: Id) -> Id {
    counted::autorelease(collections::dictionary_from(&[]))
}

extern "C" fn initialize_schema(_: Id, _: Sel, _options: usize, error: *mut Id) -> bool {
    give(error, cloud_unavailable_error());
    false
}

extern "C" fn fail_two_argument_completion(_: Id, _: Sel, _first: Id, _second: Id, completion: Id) {
    if completion == 0 {
        return;
    }
    let problem = cloud_unavailable_error();
    if let Some(done) = DoneBlock::new(completion, &[0, problem, 0]) {
        done.call();
    }
}

extern "C" fn fail_share_completion(_: Id, _: Sel, _objects: Id, _share: Id, completion: Id) {
    if completion == 0 {
        return;
    }
    let problem = cloud_unavailable_error();
    let header = completion as *const crate::apple_system::mach::BlockHeader;
    // SAFETY: Apple's `shareManagedObjects:toShare:completion:` block takes 4 arguments:
    // `(NSSet *, CKShare *, CKContainer *, NSError *)`.
    let invoke: extern "C" fn(usize, Id, Id, Id, Id) = unsafe { std::mem::transmute((*header).invoke) };
    invoke(completion, 0, 0, 0, problem);
}

// ----- Loading stores and posting honest CloudKit setup failure events -----

extern "C" fn cloud_load_all(this: Id, _: Sel, block: usize) {
    let coordinator = runtime::send(this, "persistentStoreCoordinator", &[]);
    let descriptions = runtime::send(this, "persistentStoreDescriptions", &[]);
    for description in collections::array_items(descriptions) {
        let url = runtime::send(description, "URL", &[]);
        super::containers::load(coordinator, description, block);
        let store = if url != 0 {
            runtime::send(coordinator, "persistentStoreForURL:", &[url])
        } else {
            0
        };
        let store_identifier = if store != 0 {
            let identifier = runtime::send(store, "identifier", &[]);
            if identifier != 0 {
                string::get(identifier)
            } else {
                String::new()
            }
        } else {
            String::new()
        };
        let has_cloud_options = runtime::send(description, "cloudKitContainerOptions", &[]) != 0;
        if has_cloud_options || store != 0 {
            emit_setup_failed_event(this, &store_identifier);
        }
    }
}

fn emit_setup_failed_event(container: Id, store_identifier: &str) {
    let allocated = runtime::send(runtime::class_named("NSPersistentCloudKitContainerEvent"), "alloc", &[]);
    let event = runtime::send(allocated, "init", &[]);
    let uuid = runtime::send(runtime::class_named("NSUUID"), "UUID", &[]);
    let now = runtime::send(runtime::class_named("NSDate"), "date", &[]);
    let start_timestamp = extras::date_value(now);
    let problem = cloud_unavailable_error();
    runtime::send(event, "setIdentifier:", &[uuid]);
    runtime::send(event, "setStoreIdentifier:", &[text(store_identifier)]);
    runtime::send(event, "setType:", &[EVENT_TYPE_SETUP]);
    runtime::send(event, "setStartDate:", &[now]);
    runtime::send(event, "setEndDate:", &[now]);
    runtime::send(event, "setSucceeded:", &[0]);
    runtime::send(event, "setError:", &[problem]);
    {
        let mut table = EVENTS.lock().unwrap_or_else(PoisonError::into_inner);
        table.get_or_insert_with(Vec::new).push(StoredEvent {
            store_identifier: store_identifier.to_string(),
            start_timestamp,
            event_object: event,
        });
    }
    let info = counted::autorelease(collections::dictionary_from(&[(text("event"), event)]));
    foundation::post(EVENT_CHANGED_NOTIFICATION, container, info);
}

// ----- Event requests -----

extern "C" fn fetch_events_after_date(class: Class, _: Sel, date: Id) -> Id {
    let allocated = runtime::send(class, "alloc", &[]);
    let request = counted::autorelease(runtime::send(allocated, "init", &[]));
    property_set_object(request, "cloudEventAfterDate", date);
    request
}

extern "C" fn fetch_events_after_event(class: Class, _: Sel, event: Id) -> Id {
    let allocated = runtime::send(class, "alloc", &[]);
    let request = counted::autorelease(runtime::send(allocated, "init", &[]));
    property_set_object(request, "cloudEventAfterEvent", event);
    request
}

extern "C" fn fetch_request_for_events(class: Class, _: Sel) -> Id {
    let allocated = runtime::send(class, "alloc", &[]);
    counted::autorelease(runtime::send(allocated, "init", &[]))
}

/// Executes an `NSPersistentCloudKitContainerEventRequest` on `context`.
pub(super) fn execute_event_request(_context: Id, request: Id, _error: *mut Id) -> Id {
    let after_date = property_get(request, "cloudEventAfterDate").unwrap_or(0) as Id;
    let after_event = property_get(request, "cloudEventAfterEvent").unwrap_or(0) as Id;
    let cutoff = if after_date != 0 {
        Some(extras::date_value(after_date))
    } else if after_event != 0 {
        let start = runtime::send(after_event, "startDate", &[]);
        (start != 0).then(|| extras::date_value(start))
    } else {
        None
    };
    let affected_stores = match runtime::send(request, "affectedStores", &[]) {
        0 => Vec::new(),
        list => collections::array_items(list),
    };
    let allowed_uuids: Vec<String> = affected_stores
        .into_iter()
        .filter_map(|store| {
            let identifier = runtime::send(store, "identifier", &[]);
            (identifier != 0).then(|| string::get(identifier))
        })
        .collect();
    let matched: Vec<Id> = {
        let table = EVENTS.lock().unwrap_or_else(PoisonError::into_inner);
        table
            .as_deref()
            .unwrap_or(&[])
            .iter()
            .filter(|entry| allowed_uuids.is_empty() || allowed_uuids.contains(&entry.store_identifier))
            .filter(|entry| cutoff.is_none_or(|time| entry.start_timestamp > time))
            .filter(|entry| after_event == 0 || entry.event_object != after_event)
            .map(|entry| entry.event_object)
            .collect()
    };
    let result_type = runtime::send(request, "resultType", &[]);
    let value = if result_type == EVENT_RESULT_COUNT {
        collections::number_int(matched.len() as i64)
    } else {
        counted::autorelease(collections::array_from(&matched))
    };
    let allocated = runtime::send(
        runtime::class_named("NSPersistentCloudKitContainerEventResult"),
        "alloc",
        &[],
    );
    let result = counted::autorelease(runtime::send(allocated, "init", &[]));
    runtime::send(result, "setResult:", &[value]);
    runtime::send(result, "setResultType:", &[result_type]);
    result
}
