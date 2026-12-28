//! The operations on zones, subscriptions and changes, and those about others, with change tokens.
//!
//! Used by `operations` (which runs them) and `sync_parts`. Uses `requests`, `store`, `errors` and
//! `shared::described`.
//!
//! Main parts, in order: the classes, change tokens, zones, subscriptions, what changed, and the
//! operations about other users.

use super::errors::{self, error};
use super::operations::{failed, found, worked, End};
use super::requests::{self, partial_of, Item};
use super::store::{self, Place};
use super::{blank, held, hold, items, record, string_of, swept, tell, text};
use crate::apple::core_data::data;
use crate::apple::shared::counted;
use crate::apple::shared::described::Answer::{Fill, Make};
use crate::apple::shared::described::Kind::{Copied, Flag, Strong, Whole};
use crate::apple::shared::described::{add_coding, describe, Described, BARE};
use crate::apple::shared::properties::{property_get, property_set};
use crate::apple_objects::runtime::{self, Id};

const CLASSES: &[Described] = &[
    Described {
        name: "CKServerChangeToken",
        properties: &[("tokenData", Strong)],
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
            ("moreComing", Flag(false)),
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
    Described {
        name: "CKDiscoverAllUserIdentitiesOperation",
        parent: "CKOperation",
        properties: &[
            ("userIdentityDiscoveredBlock", Copied),
            ("discoverAllUserIdentitiesCompletionBlock", Copied),
        ],
        ..BARE
    },
    Described {
        name: "CKDiscoverUserIdentitiesOperation",
        parent: "CKOperation",
        properties: &[
            ("userIdentityLookupInfos", Copied),
            ("userIdentityDiscoveredBlock", Copied),
            ("discoverUserIdentitiesCompletionBlock", Copied),
        ],
        of_object: &[("initWithUserIdentityLookupInfos:", Fill(&["userIdentityLookupInfos"]))],
        ..BARE
    },
    Described {
        name: "CKFetchShareMetadataOperation",
        parent: "CKOperation",
        properties: &[
            ("shareURLs", Copied),
            ("shouldFetchRootRecord", Flag(false)),
            ("rootRecordDesiredKeys", Copied),
            ("perShareMetadataBlock", Copied),
            ("fetchShareMetadataCompletionBlock", Copied),
        ],
        of_object: &[("initWithShareURLs:", Fill(&["shareURLs"]))],
        ..BARE
    },
    Described {
        name: "CKAcceptSharesOperation",
        parent: "CKOperation",
        properties: &[
            ("shareMetadatas", Copied),
            ("perShareCompletionBlock", Copied),
            ("acceptSharesCompletionBlock", Copied),
        ],
        of_object: &[("initWithShareMetadatas:", Fill(&["shareMetadatas"]))],
        ..BARE
    },
    Described {
        name: "CKFetchShareParticipantsOperation",
        parent: "CKOperation",
        properties: &[
            ("userIdentityLookupInfos", Copied),
            ("shareParticipantFetchedBlock", Copied),
            ("perShareParticipantCompletionBlock", Copied),
            ("fetchShareParticipantsCompletionBlock", Copied),
        ],
        of_object: &[("initWithUserIdentityLookupInfos:", Fill(&["userIdentityLookupInfos"]))],
        ..BARE
    },
    Described {
        name: "CKShareRequestAccessOperation",
        parent: "CKOperation",
        properties: &[
            ("shareURLs", Copied),
            ("perShareAccessRequestCompletionBlock", Copied),
            ("shareAccessRequestCompletionBlock", Copied),
        ],
        of_object: &[("initWithShareURLs:", Fill(&["shareURLs"]))],
        ..BARE
    },
    Described {
        name: "CKFetchWebAuthTokenOperation",
        parent: "CKDatabaseOperation",
        properties: &[("APIToken", Copied), ("fetchWebAuthTokenCompletionBlock", Copied)],
        of_object: &[("initWithAPIToken:", Fill(&["APIToken"]))],
        ..BARE
    },
    Described {
        name: "CKFetchNotificationChangesOperation",
        parent: "CKOperation",
        properties: &[
            ("previousServerChangeToken", Copied),
            ("resultsLimit", Whole(0)),
            ("moreComing", Flag(false)),
            ("notificationChangedBlock", Copied),
            ("fetchNotificationChangesCompletionBlock", Copied),
        ],
        of_object: &[(
            "initWithPreviousServerChangeToken:",
            Fill(&["previousServerChangeToken"]),
        )],
        ..BARE
    },
    Described {
        name: "CKMarkNotificationsReadOperation",
        parent: "CKOperation",
        properties: &[
            ("notificationIDs", Copied),
            ("markNotificationsReadCompletionBlock", Copied),
        ],
        of_object: &[("initWithNotificationIDsToMarkRead:", Fill(&["notificationIDs"]))],
        ..BARE
    },
    Described {
        name: "CKModifyBadgeOperation",
        parent: "CKOperation",
        properties: &[("badgeValue", Whole(0)), ("modifyBadgeCompletionBlock", Copied)],
        of_object: &[("initWithBadgeValue:", Fill(&["badgeValue"]))],
        ..BARE
    },
];

pub(super) fn describe_classes() {
    describe(CLASSES);
    for name in ["CKServerChangeToken", "CKFetchRecordZoneChangesConfiguration"] {
        swept(runtime::class_named(name));
    }
    swept(runtime::class_named("CKFetchRecordZoneChangesOptions"));
    add_coding("CKServerChangeToken");
}

// ----- Change tokens -----

/// What a token of a database's own changes is for; a token of a zone's changes is for that zone.
const DATABASE_FEED: &str = "database";

fn zone_feed(zone: Id) -> String {
    let (name, owner) = super::names::zone_of(zone);
    format!("zone:{owner}:{name}")
}

/// A `CKServerChangeToken` for a database's identity, a change's number and what was asked about.
fn token(identity: u64, number: u64, feed: &str) -> Id {
    let made = blank("CKServerChangeToken");
    let words = format!("{identity}:{number}:{feed}");
    let bytes = counted::autorelease(data::make(words.as_bytes()));
    hold(made, "tokenData", bytes);
    made
}

/// The identity and number a token stands for, zeros for none. One that was made for other changes, or
/// can't be read, counts as expired.
fn read_token(token: Id, feed: &str) -> Result<(u64, u64), errors::CloudError> {
    let bytes = if token == 0 { 0 } else { held(token, "tokenData") };
    if bytes == 0 {
        return Ok((0, 0));
    }
    let words = String::from_utf8_lossy(&data::bytes(bytes)).into_owned();
    let mut parts = words.splitn(3, ':');
    let identity = parts.next().and_then(|part| part.parse::<u64>().ok());
    let number = parts.next().and_then(|part| part.parse::<u64>().ok());
    identity
        .zip(number)
        .filter(|_| parts.next() == Some(feed))
        .ok_or_else(expired)
}

fn expired() -> errors::CloudError {
    error(errors::TOKEN_EXPIRED, "Change token expired; fetch all changes again")
}

// ----- Zones -----

pub(super) fn fetch_zones(this: Id, place: &Place) -> End {
    let asked = held(this, "recordZoneIDs");
    let ids = (asked != 0).then(|| items(asked));
    let answers = match requests::fetch_zones(place, ids.as_deref()) {
        Ok(answers) => answers,
        Err(problem) => return failed(problem),
    };
    for item in &answers {
        tell(this, "perRecordZoneCompletionBlock", &[item.value, item.id, item.error]);
    }
    End::of([found(&answers), 0], partial_of(&[&answers]))
}

/// Tells the blocks of one item's save and delete, then what worked of both.
fn modified(this: Id, saved: &[Item], deleted: &[Item], blocks: (&str, &str)) -> End {
    for item in saved {
        tell(this, blocks.0, &[item.id, item.value, item.error]);
    }
    for item in deleted {
        tell(this, blocks.1, &[item.id, item.error]);
    }
    End::of([worked(saved), worked(deleted)], partial_of(&[saved, deleted]))
}

pub(super) fn modify_zones(this: Id, place: &Place) -> End {
    let saved = requests::save_zones(place, &items(held(this, "recordZonesToSave")));
    let deleted = requests::delete_zones(place, &items(held(this, "recordZoneIDsToDelete")));
    match (saved, deleted) {
        (Ok(saved), Ok(deleted)) => modified(
            this,
            &saved,
            &deleted,
            ("perRecordZoneSaveBlock", "perRecordZoneDeleteBlock"),
        ),
        (Err(problem), _) | (_, Err(problem)) => failed(problem),
    }
}

// ----- Subscriptions -----

pub(super) fn fetch_subscriptions(this: Id, place: &Place) -> End {
    let asked = held(this, "subscriptionIDs");
    let ids = (asked != 0).then(|| items(asked));
    let answers = match requests::fetch_subscriptions(place, ids.as_deref()) {
        Ok(answers) => answers,
        Err(problem) => return failed(problem),
    };
    for item in &answers {
        tell(
            this,
            "perSubscriptionCompletionBlock",
            &[item.value, item.id, item.error],
        );
    }
    End::of([found(&answers), 0], partial_of(&[&answers]))
}

pub(super) fn modify_subscriptions(this: Id, place: &Place) -> End {
    let saved = requests::save_subscriptions(place, &items(held(this, "subscriptionsToSave")));
    let deleted = requests::delete_subscriptions(place, &items(held(this, "subscriptionIDsToDelete")));
    match (saved, deleted) {
        (Ok(saved), Ok(deleted)) => modified(
            this,
            &saved,
            &deleted,
            ("perSubscriptionSaveBlock", "perSubscriptionDeleteBlock"),
        ),
        (Err(problem), _) | (_, Err(problem)) => failed(problem),
    }
}

// ----- What changed -----

pub(super) fn database_changes(this: Id, place: &Place) -> End {
    let (identity, since) = match read_token(held(this, "previousServerChangeToken"), DATABASE_FEED) {
        Ok(mark) => mark,
        Err(problem) => return failed(problem),
    };
    let answer = store::with(place, |database| {
        if database.expired(identity, since) {
            return Err(expired());
        }
        let (changed, removed) = database.changed_zones(since);
        Ok((changed, removed, database.identity, database.counter))
    })
    .and_then(|answer| answer);
    let (changed, removed, identity, counter) = match answer {
        Ok(answer) => answer,
        Err(problem) => return failed(problem),
    };
    let zone_id = |name: &String| super::names::zone_id(name, super::CURRENT_USER);
    for name in &changed {
        tell(this, "recordZoneWithIDChangedBlock", &[zone_id(name)]);
    }
    for name in &removed {
        tell(this, "recordZoneWithIDWasDeletedBlock", &[zone_id(name)]);
    }
    // The block's middle value, "more coming", is no: everything is told at once.
    End::of([token(identity, counter, DATABASE_FEED), 0], 0)
}

/// What one zone's asking says, from its configuration or its older options.
fn asked_of(this: Id, zone: Id) -> Id {
    ["configurationsByRecordZoneID", "optionsByRecordZoneID"]
        .into_iter()
        .map(|key| match held(this, key) {
            0 => 0,
            by_zone => runtime::send(by_zone, "objectForKey:", &[zone]),
        })
        .find(|&found| found != 0)
        .unwrap_or(0)
}

/// The usual zone keeps no record of its changes.
fn zone_without_changes(name: &str) -> Option<errors::CloudError> {
    (name == super::DEFAULT_ZONE).then(|| {
        error(
            errors::SERVER_REJECTED,
            "AppDefaultZone does not support getChanges call",
        )
    })
}

/// One page of a zone's changes, with its database's identity.
fn page(
    place: &Place,
    zone: Id,
    token: (u64, u64),
    limit: usize,
) -> Result<(super::database::ZoneChanges, u64), errors::CloudError> {
    let (name, owner) = super::names::zone_of(zone);
    if let Some(problem) = zone_without_changes(&name) {
        return Err(problem);
    }
    store::with(place, |database| {
        if database.expired(token.0, token.1) {
            return Err(expired());
        }
        Ok((database.changes(&name, &owner, token.1, limit)?, database.identity))
    })
    .and_then(|page| page)
}

pub(super) fn zone_changes(this: Id, place: &Place) -> End {
    let everything = runtime::send(this, "fetchAllChanges", &[]) & 0xFF != 0;
    let mut failures = Vec::new();
    for zone in items(held(this, "recordZoneIDs")) {
        let asked = asked_of(this, zone);
        let read = |key| if asked == 0 { 0 } else { held(asked, key) };
        let feed = zone_feed(zone);
        let mut since = read_token(read("previousServerChangeToken"), &feed);
        let wanted = requests::wanted_keys(read("desiredKeys"));
        let limit = property_get(asked, "resultsLimit").unwrap_or(0) as usize;
        let mark = counted::pool_mark();
        let failure = loop {
            let asked = since.clone().and_then(|since| page(place, zone, since, limit));
            let (changes, identity) = match asked {
                Ok(page) => page,
                Err(problem) => break Some(errors::object(Some(&problem))),
            };
            for stored in &changes.records {
                let object = record::from_stored(stored, Some(place), wanted.as_deref());
                let id = runtime::send(object, "recordID", &[]);
                tell(this, "recordWasChangedBlock", &[id, object, 0]);
                tell(this, "recordChangedBlock", &[object]);
            }
            for gone in &changes.deletions {
                let id = super::names::record_id(&gone.name, zone);
                tell(this, "recordWithIDWasDeletedBlock", &[id, text(&gone.kind)]);
            }
            let next = token(identity, changes.token, &feed);
            if changes.more && everything {
                tell(this, "recordZoneChangeTokensUpdatedBlock", &[zone, next, 0]);
                since = Ok((identity, changes.token));
                continue;
            }
            let more = usize::from(changes.more);
            tell(this, "recordZoneFetchCompletionBlock", &[zone, next, 0, more, 0]);
            break None;
        };
        if let Some(problem) = failure {
            tell(this, "recordZoneFetchCompletionBlock", &[zone, 0, 0, 0, problem]);
            counted::keep(problem);
            failures.push(Item {
                id: zone,
                value: 0,
                error: problem,
            });
        }
        counted::pool_drain(mark);
    }
    let problem = partial_of(&[&failures]);
    failures.iter().for_each(|item| counted::release(item.error));
    End::of([0, 0], problem)
}

pub(super) fn record_changes(this: Id, place: &Place) -> End {
    let zone = held(this, "recordZoneID");
    let feed = zone_feed(zone);
    let since = read_token(held(this, "previousServerChangeToken"), &feed);
    let limit = property_get(this, "resultsLimit").unwrap_or(0) as usize;
    let (changes, identity) = match since.and_then(|since| page(place, zone, since, limit)) {
        Ok(page) => page,
        Err(problem) => return failed(problem),
    };
    let wanted = requests::wanted_keys(held(this, "desiredKeys"));
    for stored in &changes.records {
        let object = record::from_stored(stored, Some(place), wanted.as_deref());
        tell(this, "recordChangedBlock", &[object]);
    }
    for gone in &changes.deletions {
        let id = super::names::record_id(&gone.name, zone);
        tell(this, "recordWithIDWasDeletedBlock", &[id]);
    }
    property_set(this, "moreComing", u64::from(changes.more));
    End::of([token(identity, changes.token, &feed), 0], 0)
}

// ----- About others -----

/// Operations that find nobody and nothing end without an error.
pub(super) fn nobody(_: Id, _: &Place) -> End {
    End::of([0; 2], 0)
}

/// Tells `block` that each asked item is unknown, and gives the error of them all. `valued` is whether
/// the block has a place for what was found, between the item and its error.
fn all_unknown(this: Id, asked: &str, block: &str, valued: bool) -> End {
    let problem = errors::object(Some(&errors::unknown_item()));
    let answers: Vec<Item> = items(runtime::send(this, asked, &[]))
        .into_iter()
        .map(|id| Item {
            id,
            value: 0,
            error: problem,
        })
        .collect();
    for item in &answers {
        if valued {
            tell(this, block, &[item.id, 0, item.error]);
        } else {
            tell(this, block, &[item.id, item.error]);
        }
    }
    End::of([0; 2], partial_of(&[&answers]))
}

pub(super) fn share_metadata(this: Id, _: &Place) -> End {
    all_unknown(this, "shareURLs", "perShareMetadataBlock", true)
}

pub(super) fn accept_shares(this: Id, _: &Place) -> End {
    all_unknown(this, "shareMetadatas", "perShareCompletionBlock", true)
}

pub(super) fn share_participants(this: Id, _: &Place) -> End {
    let block = "perShareParticipantCompletionBlock";
    all_unknown(this, "userIdentityLookupInfos", block, true)
}

pub(super) fn request_access(this: Id, _: &Place) -> End {
    all_unknown(this, "shareURLs", "perShareAccessRequestCompletionBlock", false)
}

pub(super) fn web_token(this: Id, _: &Place) -> End {
    let words = string_of(held(this, "APIToken"));
    let problem = error(
        errors::SERVER_REJECTED,
        &format!("No web token can be given for '{words}'"),
    );
    failed(problem)
}
