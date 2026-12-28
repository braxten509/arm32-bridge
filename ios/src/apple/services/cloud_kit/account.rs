//! `CKContainer`, its three databases, the account and the classes about other users.
//!
//! The only user is this phone's own; nobody else can be found, and nothing can be shared.
//!
//! Used by games and by the other files of `cloud_kit`. Uses `shared::cloud_switch`, `errors` and
//! `store` for the user's name.
//!
//! Main parts, in order: the classes, `register`, the user's record, containers and databases, the
//! account's questions and the questions about others.

use std::sync::OnceLock;

use super::errors::{self, CloudError};
use super::fields::{self, RecordKey};
use super::{blank, complain, held, hold, hold_copy, later, list, store, string_of, swept, text};
use crate::apple::shared::described::Answer::{Fill, Make};
use crate::apple::shared::described::Kind::{Copied, Flag, Strong, Whole};
use crate::apple::shared::described::{describe, Described, BARE};
use crate::apple::shared::object::{class_methods, methods};
use crate::apple::shared::properties::{property_get, property_set};
use crate::apple::shared::{cloud_switch, counted};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

/// `CKAccountStatus`.
const AVAILABLE: usize = 1;
const NO_ACCOUNT: usize = 3;
/// `CKApplicationPermissionStatus`: not asked yet, and refused.
const NOT_ASKED: usize = 0;
const DENIED: usize = 2;

const CLASSES: &[Described] = &[
    Described {
        name: "CKContainer",
        properties: &[("containerIdentifier", Copied)],
        ..BARE
    },
    Described {
        name: "CKDatabase",
        properties: &[("databaseScope", Whole(2)), ("containerIdentifier", Copied)],
        ..BARE
    },
    Described {
        name: "CKUserIdentity",
        properties: &[
            ("userRecordID", Strong),
            ("lookupInfo", Strong),
            ("nameComponents", Strong),
            ("contactIdentifiers", Copied),
            ("hasiCloudAccount", Flag(false)),
        ],
        ..BARE
    },
    Described {
        name: "CKUserIdentityLookupInfo",
        properties: &[
            ("emailAddress", Copied),
            ("phoneNumber", Copied),
            ("userRecordID", Copied),
        ],
        of_class: &[
            ("lookupInfosWithEmails:", Make(&["emailAddress"])),
            ("lookupInfosWithPhoneNumbers:", Make(&["phoneNumber"])),
        ],
        of_object: &[
            ("initWithEmailAddress:", Fill(&["emailAddress"])),
            ("initWithPhoneNumber:", Fill(&["phoneNumber"])),
            ("initWithUserRecordID:", Fill(&["userRecordID"])),
        ],
        ..BARE
    },
    Described {
        name: "CKAllowedSharingOptions",
        properties: &[
            ("allowedParticipantPermissionOptions", Whole(0)),
            ("allowedParticipantAccessOptions", Whole(0)),
        ],
        of_object: &[(
            "initWithAllowedParticipantPermissionOptions:allowedParticipantAccessOptions:",
            Fill(&["allowedParticipantPermissionOptions", "allowedParticipantAccessOptions"]),
        )],
        ..BARE
    },
    // Kept, and never told: nothing is shared from here.
    Described {
        name: "CKSystemSharingUIObserver",
        properties: &[("container", Strong)],
        of_object: &[("initWithContainer:", Fill(&["container"]))],
        ..BARE
    },
    Described {
        name: "CKShareMetadata",
        properties: &[
            ("containerIdentifier", Copied),
            ("share", Strong),
            ("rootRecord", Strong),
            ("rootRecordID", Copied),
            ("ownerIdentity", Strong),
            ("participantRole", Whole(0)),
            ("participantStatus", Whole(0)),
            ("participantPermission", Whole(0)),
        ],
        ..BARE
    },
];

/// Read and write, for anyone or only those invited.
extern "C" fn standard_sharing(_: Class, _: Sel) -> Id {
    let options = blank("CKAllowedSharingOptions");
    property_set(options, "allowedParticipantPermissionOptions", 3);
    property_set(options, "allowedParticipantAccessOptions", 3);
    options
}

pub(super) fn register() {
    describe(CLASSES);
    swept(runtime::class_named("CKAllowedSharingOptions"));
    swept(runtime::class_named("CKSystemSharingUIObserver"));
    class_methods(
        runtime::class_named("CKAllowedSharingOptions"),
        &[("standardOptions", standard_sharing as usize)],
    );
    for name in ["CKContainer", "CKDatabase"] {
        swept(runtime::class_named(name));
    }
    let container = runtime::class_named("CKContainer");
    class_methods(
        container,
        &[
            ("defaultContainer", default_container as usize),
            ("containerWithIdentifier:", named_container as usize),
        ],
    );
    methods(
        container,
        &[
            ("privateCloudDatabase", private_database as usize),
            ("publicCloudDatabase", public_database as usize),
            ("sharedCloudDatabase", shared_database as usize),
            ("databaseWithDatabaseScope:", database_of_scope as usize),
            ("accountStatusWithCompletionHandler:", account_status as usize),
            ("fetchUserRecordIDWithCompletionHandler:", user_record_id as usize),
            (
                "requestApplicationPermission:completionHandler:",
                ask_permission as usize,
            ),
            ("statusForApplicationPermission:completionHandler:", permission as usize),
            ("discoverAllIdentitiesWithCompletionHandler:", everyone as usize),
            (
                "discoverUserIdentityWithUserRecordID:completionHandler:",
                someone as usize,
            ),
            (
                "discoverUserIdentityWithEmailAddress:completionHandler:",
                someone as usize,
            ),
            (
                "discoverUserIdentityWithPhoneNumber:completionHandler:",
                someone as usize,
            ),
            (
                "fetchShareParticipantWithEmailAddress:completionHandler:",
                nothing_shared as usize,
            ),
            (
                "fetchShareParticipantWithPhoneNumber:completionHandler:",
                nothing_shared as usize,
            ),
            (
                "fetchShareParticipantWithUserRecordID:completionHandler:",
                nothing_shared as usize,
            ),
            ("acceptShareMetadata:completionHandler:", nothing_shared as usize),
            ("fetchShareMetadataWithURL:completionHandler:", nothing_shared as usize),
            (
                "fetchAllLongLivedOperationIDsWithCompletionHandler:",
                long_lived as usize,
            ),
            (
                "fetchLongLivedOperationWithID:completionHandler:",
                long_lived_one as usize,
            ),
        ],
    );
}

/// The record that stands for this phone's user.
pub(super) fn user_key() -> RecordKey {
    RecordKey {
        name: store::user_name(),
        zone: super::DEFAULT_ZONE.to_string(),
        owner: super::CURRENT_USER.to_string(),
    }
}

/// The place of a database object in the store.
pub(super) fn place_of(database: Id) -> store::Place {
    store::Place {
        container: string_of(held(database, "containerIdentifier")),
        scope: property_get(database, "databaseScope").unwrap_or(store::PRIVATE as u64) as usize,
    }
}

fn container_named(identifier: Id) -> Id {
    let container = blank("CKContainer");
    hold_copy(container, "containerIdentifier", identifier);
    container
}

extern "C" fn default_container(_: Class, _: Sel) -> Id {
    static DEFAULT: OnceLock<Id> = OnceLock::new();
    if let Some(&known) = DEFAULT.get() {
        return known;
    }
    // An app that names no container at all has none to give.
    let allowed = cloud_switch::entitlements();
    if cloud_switch::on() && !allowed.cloud_kit && allowed.containers.is_empty() {
        complain("containerIdentifier can not be nil".to_string());
        return 0;
    }
    let made = container_named(text(&cloud_switch::default_container()));
    counted::keep(made);
    *DEFAULT.get_or_init(|| made)
}

extern "C" fn named_container(_: Class, _: Sel, identifier: Id) -> Id {
    if string_of(identifier).is_empty() {
        complain("containerIdentifier can not be nil".to_string());
        return 0;
    }
    container_named(identifier)
}

/// The container's database of one scope, the same each time.
pub(super) fn database(container: Id, scope: usize) -> Id {
    let key = match scope {
        1 => "cloud.public",
        2 => "cloud.private",
        _ => "cloud.shared",
    };
    match held(container, key) {
        0 => {
            let made = blank("CKDatabase");
            property_set(made, "databaseScope", scope as u64);
            hold(made, "containerIdentifier", held(container, "containerIdentifier"));
            hold(container, key, made);
            made
        }
        known => known,
    }
}

extern "C" fn private_database(this: Id, _: Sel) -> Id {
    database(this, store::PRIVATE)
}

extern "C" fn public_database(this: Id, _: Sel) -> Id {
    database(this, store::PUBLIC)
}

extern "C" fn shared_database(this: Id, _: Sel) -> Id {
    database(this, 3)
}

extern "C" fn database_of_scope(this: Id, _: Sel, scope: usize) -> Id {
    database(this, scope)
}

extern "C" fn account_status(_: Id, _: Sel, done: usize) {
    let status = if cloud_switch::cloud_kit() {
        AVAILABLE
    } else {
        NO_ACCOUNT
    };
    later(done, [status, 0, 0], &[]);
}

/// Tells a block `value` and no error, or nothing and why iCloud can't be used.
fn answer(done: usize, value: Id) {
    match errors::unusable() {
        Some(problem) => fail(done, &problem),
        None => later(done, [value, 0, 0], &[value]),
    }
}

fn fail(done: usize, problem: &CloudError) {
    let problem = errors::object(Some(problem));
    later(done, [0, problem, 0], &[problem]);
}

extern "C" fn user_record_id(_: Id, _: Sel, done: usize) {
    let id = if errors::unusable().is_none() {
        fields::id_object(&user_key())
    } else {
        0
    };
    answer(done, id);
}

fn tell_permission(done: usize, status: usize) {
    let problem = errors::object(errors::unusable().as_ref());
    later(done, [status, problem, 0], &[problem]);
}

extern "C" fn ask_permission(_: Id, _: Sel, _permission: usize, done: usize) {
    tell_permission(done, DENIED);
}

extern "C" fn permission(_: Id, _: Sel, _permission: usize, done: usize) {
    tell_permission(done, NOT_ASKED);
}

extern "C" fn everyone(_: Id, _: Sel, done: usize) {
    answer(done, list(&[]));
}

extern "C" fn someone(_: Id, _: Sel, _who: Id, done: usize) {
    answer(done, 0);
}

extern "C" fn nothing_shared(_: Id, _: Sel, _what: Id, done: usize) {
    fail(done, &errors::unusable().unwrap_or_else(errors::unknown_item));
}

extern "C" fn long_lived(_: Id, _: Sel, done: usize) {
    let none = list(&[]);
    later(done, [none, 0, 0], &[none]);
}

extern "C" fn long_lived_one(_: Id, _: Sel, _identifier: Id, done: usize) {
    answer(done, 0);
}
