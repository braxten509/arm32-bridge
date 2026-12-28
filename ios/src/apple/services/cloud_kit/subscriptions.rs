//! Subscriptions and the notifications they ask for. They are kept, and no push ever comes of them.
//!
//! A push tells of another device's change, and here there is no other device.
//!
//! Used by games, `zone_operations` and `convenience`. Uses `database`'s plain form, `query` for
//! predicates and `shared::{described, object}`.
//!
//! Main parts, in order: the classes, `register`, to and from the store, and the methods.

use super::database::Subscription;
use super::{blank, held, hold, hold_copy, names, query, string_of, swept, text};
use crate::apple::core_data::plist::{self, Value};
use crate::apple::shared::described::Kind::{Copied, Flag, Whole};
use crate::apple::shared::described::{add_coding, describe, Described, BARE};
use crate::apple::shared::object::{class_methods, methods};
use crate::apple::shared::properties::{property_get, property_set};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

/// `CKSubscriptionType`.
const BY_QUERY: u64 = 1;
const BY_ZONE: u64 = 2;
const BY_DATABASE: u64 = 3;

/// The parts of a notification that are objects, and those that are switches.
const NOTIFICATION_WORDS: [&str; 12] = [
    "alertBody",
    "alertLocalizationKey",
    "alertLocalizationArgs",
    "title",
    "titleLocalizationKey",
    "subtitle",
    "alertActionLocalizationKey",
    "alertLaunchImage",
    "soundName",
    "desiredKeys",
    "category",
    "collapseIDKey",
];
const NOTIFICATION_SWITCHES: [&str; 3] = ["shouldBadge", "shouldSendContentAvailable", "shouldSendMutableContent"];

const CLASSES: &[Described] = &[
    Described {
        name: "CKNotificationInfo",
        properties: &[
            ("alertBody", Copied),
            ("alertLocalizationKey", Copied),
            ("alertLocalizationArgs", Copied),
            ("title", Copied),
            ("titleLocalizationKey", Copied),
            ("titleLocalizationArgs", Copied),
            ("subtitle", Copied),
            ("subtitleLocalizationKey", Copied),
            ("subtitleLocalizationArgs", Copied),
            ("alertActionLocalizationKey", Copied),
            ("alertLaunchImage", Copied),
            ("soundName", Copied),
            ("desiredKeys", Copied),
            ("category", Copied),
            ("collapseIDKey", Copied),
            ("shouldBadge", Flag(false)),
            ("shouldSendContentAvailable", Flag(false)),
            ("shouldSendMutableContent", Flag(false)),
        ],
        ..BARE
    },
    Described {
        name: "CKSubscription",
        properties: &[
            ("subscriptionID", Copied),
            ("notificationInfo", Copied),
            ("subscriptionType", Whole(0)),
        ],
        ..BARE
    },
    Described {
        name: "CKQuerySubscription",
        parent: "CKSubscription",
        properties: &[
            ("recordType", Copied),
            ("predicate", Copied),
            ("querySubscriptionOptions", Whole(0)),
            ("zoneID", Copied),
        ],
        ..BARE
    },
    Described {
        name: "CKRecordZoneSubscription",
        parent: "CKSubscription",
        properties: &[("zoneID", Copied), ("recordType", Copied)],
        ..BARE
    },
    Described {
        name: "CKDatabaseSubscription",
        parent: "CKSubscription",
        properties: &[("recordType", Copied)],
        ..BARE
    },
    Described {
        name: "CKNotification",
        properties: &[
            ("notificationType", Whole(0)),
            ("notificationID", Copied),
            ("containerIdentifier", Copied),
            ("subscriptionID", Copied),
            ("isPruned", Flag(false)),
        ],
        ..BARE
    },
    Described {
        name: "CKQueryNotification",
        parent: "CKNotification",
        properties: &[
            ("queryNotificationReason", Whole(0)),
            ("recordFields", Copied),
            ("recordID", Copied),
            ("databaseScope", Whole(0)),
        ],
        ..BARE
    },
    Described {
        name: "CKRecordZoneNotification",
        parent: "CKNotification",
        properties: &[("recordZoneID", Copied), ("databaseScope", Whole(0))],
        ..BARE
    },
    Described {
        name: "CKDatabaseNotification",
        parent: "CKNotification",
        properties: &[("databaseScope", Whole(0))],
        ..BARE
    },
];

pub(super) fn register() {
    describe(CLASSES);
    for name in [
        "CKNotificationInfo",
        "CKQuerySubscription",
        "CKRecordZoneSubscription",
        "CKDatabaseSubscription",
    ] {
        swept(runtime::class_named(name));
        add_coding(name);
    }
    methods(
        runtime::class_named("CKQuerySubscription"),
        &[
            ("initWithRecordType:predicate:options:", new_by_query as usize),
            (
                "initWithRecordType:predicate:subscriptionID:options:",
                new_by_named_query as usize,
            ),
        ],
    );
    methods(
        runtime::class_named("CKRecordZoneSubscription"),
        &[
            ("initWithZoneID:", new_by_zone as usize),
            ("initWithZoneID:subscriptionID:", new_by_named_zone as usize),
        ],
    );
    methods(
        runtime::class_named("CKDatabaseSubscription"),
        &[
            ("init", new_by_database as usize),
            ("initWithSubscriptionID:", new_by_named_database as usize),
        ],
    );
    // A push of CloudKit's can't come, so no dictionary is one.
    class_methods(
        runtime::class_named("CKNotification"),
        &[(
            "notificationFromRemoteNotificationDictionary:",
            no_notification as usize,
        )],
    );
}

extern "C" fn no_notification(_: Class, _: Sel, _dictionary: Id) -> Id {
    0
}

fn new_identifier() -> Id {
    let number = runtime::send(runtime::class_named("NSUUID"), "UUID", &[]);
    runtime::send(number, "UUIDString", &[])
}

fn begin(this: Id, identifier: Id, kind: u64) {
    let identifier = if identifier == 0 { new_identifier() } else { identifier };
    hold_copy(this, "subscriptionID", identifier);
    property_set(this, "subscriptionType", kind);
}

extern "C" fn new_by_query(this: Id, selector: Sel, kind: Id, predicate: Id, options: usize) -> Id {
    new_by_named_query(this, selector, kind, predicate, 0, options)
}

extern "C" fn new_by_named_query(this: Id, _: Sel, kind: Id, predicate: Id, id: Id, options: usize) -> Id {
    if options == 0 {
        super::refuse("Query subscriptions options must include at least one firing behavior".to_string());
    }
    begin(this, id, BY_QUERY);
    hold_copy(this, "recordType", kind);
    hold(this, "predicate", predicate);
    property_set(this, "querySubscriptionOptions", options as u64);
    this
}

extern "C" fn new_by_zone(this: Id, selector: Sel, zone: Id) -> Id {
    new_by_named_zone(this, selector, zone, 0)
}

extern "C" fn new_by_named_zone(this: Id, _: Sel, zone: Id, id: Id) -> Id {
    begin(this, id, BY_ZONE);
    hold(this, "zoneID", zone);
    this
}

extern "C" fn new_by_database(this: Id, selector: Sel) -> Id {
    new_by_named_database(this, selector, 0)
}

extern "C" fn new_by_named_database(this: Id, _: Sel, id: Id) -> Id {
    begin(this, id, BY_DATABASE);
    this
}

fn class_of_kind(kind: u64) -> &'static str {
    match kind {
        BY_QUERY => "CKQuerySubscription",
        BY_ZONE => "CKRecordZoneSubscription",
        _ => "CKDatabaseSubscription",
    }
}

/// A subscription object as plain data; `None` without an identifier or for a bare `CKSubscription`.
pub(super) fn plain(subscription: Id) -> Option<Subscription> {
    let identifier = held(subscription, "subscriptionID");
    let kind = property_get(subscription, "subscriptionType").unwrap_or(0);
    if identifier == 0 || !(BY_QUERY..=BY_DATABASE).contains(&kind) {
        return None;
    }
    let information = held(subscription, "notificationInfo");
    let mut notification = Vec::new();
    if information != 0 {
        for name in NOTIFICATION_WORDS {
            if let Some(value) = plist::from_object(held(information, name)) {
                notification.push((name.to_string(), value));
            }
        }
        for name in NOTIFICATION_SWITCHES {
            let on = property_get(information, name).unwrap_or(0) != 0;
            notification.push((name.to_string(), Value::Bool(on)));
        }
    }
    let predicate = held(subscription, "predicate");
    let zone = held(subscription, "zoneID");
    Some(Subscription {
        id: string_of(identifier),
        class: class_of_kind(kind).to_string(),
        record_type: string_of(held(subscription, "recordType")),
        predicate: if predicate == 0 {
            String::new()
        } else {
            query::format_of(predicate)
        },
        zone: if zone == 0 {
            String::new()
        } else {
            names::zone_of(zone).0
        },
        options: property_get(subscription, "querySubscriptionOptions").unwrap_or(0),
        notification,
    })
}

/// A new object for a kept subscription.
pub(super) fn object(stored: &Subscription) -> Id {
    let kind = [BY_QUERY, BY_ZONE, BY_DATABASE]
        .into_iter()
        .find(|&kind| class_of_kind(kind) == stored.class)
        .unwrap_or(BY_DATABASE);
    let made = blank(class_of_kind(kind));
    begin(made, text(&stored.id), kind);
    if !stored.record_type.is_empty() {
        hold(made, "recordType", text(&stored.record_type));
    }
    if !stored.predicate.is_empty() {
        hold(made, "predicate", query::predicate_from(&stored.predicate));
    }
    if !stored.zone.is_empty() {
        hold(made, "zoneID", names::zone_id(&stored.zone, super::CURRENT_USER));
    }
    if kind == BY_QUERY {
        property_set(made, "querySubscriptionOptions", stored.options);
    }
    if !stored.notification.is_empty() {
        let information = blank("CKNotificationInfo");
        for (name, value) in &stored.notification {
            if let Some(&known) = NOTIFICATION_WORDS.iter().find(|known| *known == name) {
                hold(information, known, plist::to_immutable_object(value));
            } else if let Some(&known) = NOTIFICATION_SWITCHES.iter().find(|known| *known == name) {
                property_set(information, known, u64::from(matches!(value, Value::Bool(true))));
            }
        }
        hold(made, "notificationInfo", information);
    }
    made
}
