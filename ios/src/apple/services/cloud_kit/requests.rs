//! What can be asked of a database, with the game's objects going in and the answers' objects coming out.
//!
//! The one place where records, zones and subscriptions are saved, fetched and deleted.
//!
//! Used by `operations`, `zone_operations`, `convenience` and `sync_engine`. Uses `record`, `store`,
//! `database`, `subscriptions` and `errors`.
//!
//! Main parts, in order: records (save, fetch), zones, subscriptions, and what each database allows.

use super::database::{Incoming, Offered, SaveError, ALL_KEYS};
use super::errors::{self, error, CloudError, Conflict};
use super::fields::{self, Field, RecordKey};
use super::store::{self, Place, PUBLIC};
use super::{held, items, names, record, string_of, subscriptions};
use crate::apple_objects::runtime::{self, Id};

const SHARE_TYPE: &str = "cloudkit.share";
const USER_TYPE: &str = "Users";

/// One item's answer: the object asked about, what came of it, and its error object (0: it worked).
#[derive(Clone, Copy)]
pub(super) struct Item {
    pub id: Id,
    pub value: Id,
    pub error: Id,
}

impl Item {
    fn failed(id: Id, problem: &CloudError) -> Self {
        Self {
            id,
            value: 0,
            error: errors::object(Some(problem)),
        }
    }

    fn of(id: Id, answer: Result<Id, CloudError>) -> Self {
        match answer {
            Ok(value) => Self { id, value, error: 0 },
            Err(problem) => Self::failed(id, &problem),
        }
    }
}

/// The error of the whole request: some items failed.
pub(super) fn partial_of(answers: &[&[Item]]) -> Id {
    let failed: Vec<(Id, Id)> = answers
        .iter()
        .flat_map(|list| list.iter())
        .filter(|item| item.error != 0)
        .map(|item| (item.id, item.error))
        .collect();
    errors::partial(&failed)
}

fn usable() -> Result<(), CloudError> {
    errors::unusable().map_or(Ok(()), Err)
}

/// The shared database holds what others share, and there are no others.
fn writable(place: &Place) -> Result<(), CloudError> {
    if place.scope == 3 {
        Err(error(
            errors::PERMISSION_FAILURE,
            "Nothing has been shared with this account",
        ))
    } else {
        Ok(())
    }
}

fn zones_allowed(place: &Place) -> Result<(), CloudError> {
    writable(place)?;
    if place.scope == PUBLIC {
        Err(error(
            errors::SERVER_REJECTED,
            "The public database has only its default zone",
        ))
    } else {
        Ok(())
    }
}

// ----- Records -----

/// Saves `records` and deletes `deleted`; the saves' `value` and `id` are the record and its ID.
pub(super) struct Changed {
    pub saved: Vec<Item>,
    pub deleted: Vec<Item>,
}

/// The record's files are copied into the store before it is saved.
fn taken_in(place: &Place, record: Id, policy: usize) -> Result<Incoming, CloudError> {
    let mut incoming = record::snapshot(record)?;
    if incoming.kind == SHARE_TYPE {
        return Err(error(errors::PERMISSION_FAILURE, "Sharing is not available"));
    }
    let new = incoming.tag.is_none() || policy == ALL_KEYS;
    for (name, field, _) in &mut incoming.values {
        let needed = new || incoming.changed.contains(name);
        take_field(place, field, needed)?;
    }
    Ok(incoming)
}

/// The record with its zone, which an atomic save needs even when the record can't be read.
fn offered(place: &Place, record: Id, policy: usize) -> Offered {
    let key = fields::key_of(runtime::send(record, "recordID", &[]));
    Offered {
        zone: key.map_or_else(Default::default, |key| (key.zone, key.owner)),
        record: taken_in(place, record, policy),
    }
}

fn take_field(place: &Place, field: &mut Field, needed: bool) -> Result<(), CloudError> {
    match field {
        Field::NewAsset(path) => match store::take_in(place, path) {
            Ok(name) => *field = Field::Asset(name),
            Err(problem) if needed => return Err(problem),
            Err(_) => {}
        },
        Field::List(members) => {
            for member in members {
                take_field(place, member, needed)?;
            }
        }
        _ => {}
    }
    Ok(())
}

fn assets_of(field: &Field) -> Vec<&str> {
    match field {
        Field::Asset(name) => vec![name],
        Field::List(members) => members.iter().flat_map(assets_of).collect(),
        _ => Vec::new(),
    }
}

pub(super) fn change(
    place: &Place,
    records: &[Id],
    deleted: &[Id],
    policy: usize,
    atomic: bool,
) -> Result<Changed, CloudError> {
    usable()?;
    writable(place)?;
    let saves: Vec<Offered> = records.iter().map(|&record| offered(place, record, policy)).collect();
    let keys: Vec<RecordKey> = deleted
        .iter()
        .map(|&id| fields::key_of(id).unwrap_or_else(unnamed_key))
        .collect();
    let now = super::now();
    let answers =
        store::with(place, |database| database.modify(&saves, &keys, policy, atomic, now)).and_then(|all| all);
    let answers = match answers {
        Ok(answers) => answers,
        Err(problem) => {
            drop_taken(place, &saves);
            return Err(problem);
        }
    };
    let saved: Vec<Item> = records
        .iter()
        .zip(answers.saved)
        .map(|(&object, answer)| {
            let id = runtime::send(object, "recordID", &[]);
            let value = object;
            match answer {
                Ok(stored) => {
                    record::settle(object, &stored);
                    Item { id, value, error: 0 }
                }
                Err(SaveError::Plain(problem)) => Item::failed(id, &problem),
                Err(SaveError::Changed(server)) => Item {
                    id,
                    value: 0,
                    error: errors::conflict(Conflict {
                        server: record::from_stored(&server, Some(place), None),
                        client: object,
                        ancestor: ancestor_of(object),
                    }),
                },
            }
        })
        .collect();
    drop_taken(place, &saves);
    let deleted = deleted
        .iter()
        .zip(answers.deleted)
        .map(|(&id, answer)| Item::of(id, answer.map(|()| id)))
        .collect();
    Ok(Changed { saved, deleted })
}

/// Removes the files taken in for records that were not saved.
fn drop_taken(place: &Place, saves: &[Offered]) {
    for incoming in saves.iter().filter_map(|save| save.record.as_ref().ok()) {
        for name in incoming.values.iter().flat_map(|(_, field, _)| assets_of(field)) {
            store::drop_unused(place, name);
        }
    }
}

/// No record has an empty name, so deleting this one says it is not there.
fn unnamed_key() -> RecordKey {
    RecordKey {
        name: String::new(),
        zone: super::DEFAULT_ZONE.to_string(),
        owner: super::CURRENT_USER.to_string(),
    }
}

/// The record as it was before the game changed it, as far as the game's copy still tells.
fn ancestor_of(record: Id) -> Id {
    let copy = runtime::send(record, "copy", &[]);
    for key in items(runtime::send(copy, "changedKeys", &[])) {
        runtime::send(copy, "setObject:forKey:", &[0, key]);
    }
    crate::apple::shared::counted::autorelease(copy)
}

/// The `desiredKeys` array of a request; `None` for all of them.
pub(super) fn wanted_keys(keys: Id) -> Option<Vec<String>> {
    (keys != 0).then(|| items(keys).into_iter().map(string_of).collect())
}

pub(super) fn fetch(place: &Place, ids: &[Id], wanted: Option<&[String]>) -> Result<Vec<Item>, CloudError> {
    usable()?;
    if ids.len() > super::MOST_ITEMS {
        return Err(error(
            errors::LIMIT_EXCEEDED,
            "Your request contains too many items (the limit is 400)",
        ));
    }
    let keys: Vec<Option<RecordKey>> = ids.iter().map(|&id| fields::key_of(id)).collect();
    let found = store::with(place, |database| {
        keys.iter()
            .map(|key| match key {
                Some(key) => database.record(key).cloned(),
                None => Err(errors::unknown_item()),
            })
            .collect::<Vec<_>>()
    })?;
    Ok(ids
        .iter()
        .zip(keys.iter().zip(found))
        .map(|(&id, (key, answer))| {
            let user = key.as_ref().filter(|key| **key == super::account::user_key());
            match (answer, user) {
                (Ok(stored), _) => Item::of(id, Ok(record::from_stored(&stored, Some(place), wanted))),
                // The user's own record is always there.
                (Err(_), Some(key)) => Item::of(id, Ok(fields::record_shell(USER_TYPE, key))),
                (Err(problem), None) => Item::failed(id, &problem),
            }
        })
        .collect())
}

// ----- Zones -----

pub(super) fn save_zones(place: &Place, zones: &[Id]) -> Result<Vec<Item>, CloudError> {
    usable()?;
    Ok(zones
        .iter()
        .map(|&zone| {
            let id = runtime::send(zone, "zoneID", &[]);
            let (name, owner) = names::zone_of(id);
            let answer = if name == super::DEFAULT_ZONE {
                Ok(())
            } else if owner != super::CURRENT_USER {
                Err(errors::zone_not_found())
            } else {
                zones_allowed(place).and_then(|()| store::with(place, |database| database.save_zone(&name)))
            };
            let capabilities = if name == super::DEFAULT_ZONE { 0 } else { 7 };
            Item::of(id, answer.map(|()| fields::zone_object(&name, capabilities)))
        })
        .collect())
}

pub(super) fn delete_zones(place: &Place, ids: &[Id]) -> Result<Vec<Item>, CloudError> {
    usable()?;
    Ok(ids
        .iter()
        .map(|&id| {
            let (name, owner) = names::zone_of(id);
            let answer =
                zones_allowed(place).and_then(|()| store::with(place, |database| database.delete_zone(&name, &owner))?);
            Item::of(id, answer.map(|()| id))
        })
        .collect())
}

/// The zones asked for, or all of the database's for `None`.
pub(super) fn fetch_zones(place: &Place, ids: Option<&[Id]>) -> Result<Vec<Item>, CloudError> {
    usable()?;
    let capabilities = |name: &str| if name == super::DEFAULT_ZONE { 0 } else { 7 };
    let Some(ids) = ids else {
        let all: Vec<String> = store::with(place, |database| {
            database.zones.iter().map(|zone| zone.name.clone()).collect()
        })?;
        return Ok(all
            .iter()
            .map(|name| {
                let zone = fields::zone_object(name, capabilities(name));
                Item::of(runtime::send(zone, "zoneID", &[]), Ok(zone))
            })
            .collect());
    };
    Ok(ids
        .iter()
        .map(|&id| {
            let (name, owner) = names::zone_of(id);
            let found = store::with(place, |database| database.zone(&name, &owner).map(|_| ())).and_then(|one| one);
            Item::of(id, found.map(|()| fields::zone_object(&name, capabilities(&name))))
        })
        .collect())
}

// ----- Subscriptions -----

pub(super) fn save_subscriptions(place: &Place, given: &[Id]) -> Result<Vec<Item>, CloudError> {
    usable()?;
    Ok(given
        .iter()
        .map(|&subscription| {
            let id = held(subscription, "subscriptionID");
            let answer = writable(place).and_then(|()| {
                subscriptions::plain(subscription)
                    .ok_or_else(|| error(errors::INVALID_ARGUMENTS, "Invalid subscription"))
            });
            let answer = answer.and_then(|plain| {
                store::with(place, |database| database.save_subscription(plain))?;
                Ok(subscription)
            });
            Item::of(id, answer)
        })
        .collect())
}

pub(super) fn delete_subscriptions(place: &Place, ids: &[Id]) -> Result<Vec<Item>, CloudError> {
    usable()?;
    Ok(ids
        .iter()
        .map(|&id| {
            let name = string_of(id);
            let answer = store::with(place, |database| database.delete_subscription(&name)).and_then(|one| one);
            Item::of(id, answer.map(|()| id))
        })
        .collect())
}

/// The subscriptions asked for, or all for `None`.
pub(super) fn fetch_subscriptions(place: &Place, ids: Option<&[Id]>) -> Result<Vec<Item>, CloudError> {
    usable()?;
    let Some(ids) = ids else {
        let all = store::with(place, |database| database.subscriptions.clone())?;
        return Ok(all
            .iter()
            .map(|stored| {
                let object = subscriptions::object(stored);
                Item::of(held(object, "subscriptionID"), Ok(object))
            })
            .collect());
    };
    Ok(ids
        .iter()
        .map(|&id| {
            let name = string_of(id);
            let found = store::with(place, |database| database.subscription(&name).cloned()).and_then(|one| one);
            Item::of(id, found.map(|stored| subscriptions::object(&stored)))
        })
        .collect())
}
