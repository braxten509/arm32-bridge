//! What one database holds and how it changes: zones, records, deletions and subscriptions.
//!
//! Plain Rust only, so it may be worked on under the store's lock. Every change gets the next number of
//! the database's counter; a change token is such a number.
//!
//! Used by `operations`, `zone_operations`, `convenience` and `sync_engine` through `store`. Uses
//! `fields` for values and `errors`.
//!
//! Main parts, in order: the types, zones, saving and deleting records, a whole change request, what
//! changed since a token, and subscriptions.

use std::collections::HashSet;

use super::errors::{self, error, CloudError};
use super::fields::{Field, Link, RecordKey};
use super::{CURRENT_USER, DEFAULT_ZONE, MOST_ITEMS};
use crate::apple::core_data::plist::Value;

/// The most bytes a record may hold besides its files.
const MOST_RECORD_BYTES: usize = 1 << 20;

/// `CKRecordSavePolicy`.
pub(super) const IF_UNCHANGED: usize = 0;
pub(super) const ALL_KEYS: usize = 2;

#[derive(Clone)]
pub(super) struct Record {
    pub key: RecordKey,
    pub kind: String,
    /// Name, value, and whether it is one of the encrypted ones.
    pub values: Vec<(String, Field, bool)>,
    pub parent: Option<Link>,
    pub created: f64,
    pub modified: f64,
    pub tag: String,
    pub change: u64,
}

/// A record as a game hands it over to be saved.
pub(super) struct Incoming {
    pub key: RecordKey,
    pub kind: String,
    pub tag: Option<String>,
    pub values: Vec<(String, Field, bool)>,
    pub changed: Vec<String>,
    pub parent: Option<Link>,
}

/// A record of a request: the zone and owner it names, and itself or why it could not be read.
pub(super) struct Offered {
    pub zone: (String, String),
    pub record: Result<Incoming, CloudError>,
}

#[derive(Clone)]
pub(super) struct Deletion {
    pub name: String,
    pub kind: String,
    pub change: u64,
}

#[derive(Clone)]
pub(super) struct Zone {
    pub name: String,
    pub records: Vec<Record>,
    pub deleted: Vec<Deletion>,
    /// The counter when the zone was made, and at its latest change.
    pub born: u64,
    pub changed: u64,
}

#[derive(Clone)]
pub(super) struct Subscription {
    pub id: String,
    /// The name of its class.
    pub class: String,
    pub record_type: String,
    pub predicate: String,
    pub zone: String,
    pub options: u64,
    /// The notification it asks for, by property.
    pub notification: Vec<(String, Value)>,
}

#[derive(Clone)]
pub(super) struct Database {
    /// Tells tokens of this database from those of one that was lost.
    pub identity: u64,
    pub counter: u64,
    /// The first one is the usual zone.
    pub zones: Vec<Zone>,
    pub removed_zones: Vec<(String, u64)>,
    pub subscriptions: Vec<Subscription>,
    /// Whether it differs from what is on the disk.
    pub dirty: bool,
}

/// Why a record was not saved; a conflict comes with the server's record.
pub(super) enum SaveError {
    Plain(CloudError),
    Changed(Box<Record>),
}

/// The answers of one request, in the order of what was asked.
pub(super) struct Modified {
    pub saved: Vec<Result<Record, SaveError>>,
    pub deleted: Vec<Result<(), CloudError>>,
}

/// What changed in a zone since a token.
pub(super) struct ZoneChanges {
    pub records: Vec<Record>,
    pub deletions: Vec<Deletion>,
    pub token: u64,
    pub more: bool,
}

impl Database {
    pub fn new(identity: u64) -> Self {
        Self {
            identity,
            counter: 0,
            zones: vec![Zone::new(DEFAULT_ZONE, 0)],
            removed_zones: Vec::new(),
            subscriptions: Vec::new(),
            dirty: false,
        }
    }

    fn next(&mut self) -> u64 {
        self.counter += 1;
        self.dirty = true;
        self.counter
    }

    /// Every stored file a record still has.
    pub fn assets(&self) -> HashSet<String> {
        fn add(field: &Field, names: &mut HashSet<String>) {
            match field {
                Field::Asset(name) => {
                    names.insert(name.clone());
                }
                Field::List(members) => members.iter().for_each(|member| add(member, names)),
                _ => {}
            }
        }
        let mut names = HashSet::new();
        for record in self.zones.iter().flat_map(|zone| &zone.records) {
            record.values.iter().for_each(|(_, field, _)| add(field, &mut names));
        }
        names
    }

    // ----- Zones -----

    pub fn zone(&self, name: &str, owner: &str) -> Result<&Zone, CloudError> {
        self.zones
            .iter()
            .find(|zone| zone.name == name && owner == CURRENT_USER)
            .ok_or_else(errors::zone_not_found)
    }

    fn zone_mut(&mut self, name: &str, owner: &str) -> Result<&mut Zone, CloudError> {
        self.zones
            .iter_mut()
            .find(|zone| zone.name == name && owner == CURRENT_USER)
            .ok_or_else(errors::zone_not_found)
    }

    pub fn save_zone(&mut self, name: &str) {
        if self.zones.iter().any(|zone| zone.name == name) {
            return;
        }
        let born = self.next();
        self.removed_zones.retain(|(gone, _)| gone != name);
        self.zones.push(Zone::new(name, born));
    }

    pub fn delete_zone(&mut self, name: &str, owner: &str) -> Result<(), CloudError> {
        if name == DEFAULT_ZONE {
            return Err(error(errors::SERVER_REJECTED, "The default zone can not be deleted"));
        }
        self.zone(name, owner)?;
        let change = self.next();
        self.zones.retain(|zone| zone.name != name);
        self.removed_zones.push((name.to_string(), change));
        Ok(())
    }

    // ----- Records -----

    pub fn record(&self, key: &RecordKey) -> Result<&Record, CloudError> {
        self.zone(&key.zone, &key.owner)?
            .records
            .iter()
            .find(|record| record.key == *key)
            .ok_or_else(errors::unknown_item)
    }

    pub fn save_record(&mut self, incoming: &Incoming, policy: usize, now: f64) -> Result<Record, SaveError> {
        check(incoming).map_err(SaveError::Plain)?;
        let zone = self
            .zone(&incoming.key.zone, &incoming.key.owner)
            .map_err(SaveError::Plain)?;
        let server = zone.records.iter().find(|record| record.key == incoming.key);
        if let Some(server) = server {
            if policy == IF_UNCHANGED && incoming.tag.as_deref() != Some(server.tag.as_str()) {
                return Err(SaveError::Changed(Box::new(server.clone())));
            }
            if server.kind != incoming.kind {
                let words = "Record type does not match that of the saved record";
                return Err(SaveError::Plain(error(errors::INVALID_ARGUMENTS, words)));
            }
        } else if policy == IF_UNCHANGED && incoming.tag.is_some() {
            return Err(SaveError::Plain(errors::unknown_item()));
        }
        let mut record = server.cloned().unwrap_or_else(|| Record {
            key: incoming.key.clone(),
            kind: incoming.kind.clone(),
            values: Vec::new(),
            parent: None,
            created: now,
            modified: now,
            tag: String::new(),
            change: 0,
        });
        let new = record.change == 0;
        let touched: Vec<&String> = if new || policy == ALL_KEYS {
            incoming
                .values
                .iter()
                .map(|(name, ..)| name)
                .chain(&incoming.changed)
                .collect()
        } else {
            incoming.changed.iter().collect()
        };
        for name in touched {
            let given = incoming.values.iter().find(|(known, ..)| known == name);
            let place = record.values.iter().position(|(known, ..)| known == name);
            // A file that could not be taken in can't be stored.
            if given.is_some_and(|(_, field, _)| unread(field)) {
                return Err(SaveError::Plain(error(errors::ASSET_NOT_FOUND, "Asset file not found")));
            }
            match (given, place) {
                (Some(value), Some(place)) => record.values[place] = value.clone(),
                (Some(value), None) => record.values.push(value.clone()),
                (None, Some(place)) => {
                    record.values.remove(place);
                }
                (None, None) => {}
            }
        }
        record.parent = incoming.parent.clone();
        record.modified = now;
        record.change = self.next();
        record.tag = format!("{:x}{:x}", self.identity & 0xfff_ffff, record.change);
        let change = record.change;
        let zone = self
            .zone_mut(&record.key.zone, &record.key.owner)
            .map_err(SaveError::Plain)?;
        zone.changed = change;
        zone.deleted.retain(|gone| gone.name != record.key.name);
        match zone.records.iter_mut().find(|known| known.key == record.key) {
            Some(known) => *known = record.clone(),
            None => zone.records.push(record.clone()),
        }
        Ok(record)
    }

    /// Deletes a record and every record whose reference to it says to go with it.
    pub fn delete_record(&mut self, key: &RecordKey) -> Result<(), CloudError> {
        self.record(key)?;
        let mut doomed = vec![key.clone()];
        while let Some(target) = doomed.pop() {
            let change = self.next();
            let Ok(zone) = self.zone_mut(&target.zone, &target.owner) else {
                continue;
            };
            let Some(place) = zone.records.iter().position(|record| record.key == target) else {
                continue;
            };
            let record = zone.records.remove(place);
            zone.changed = change;
            zone.deleted.push(Deletion {
                name: record.key.name,
                kind: record.kind,
                change,
            });
            doomed.extend(
                zone.records
                    .iter()
                    .filter(|record| points_at(record, &target))
                    .map(|record| record.key.clone()),
            );
        }
        Ok(())
    }

    // ----- A whole request -----

    /// Saves and deletes; with `atomic`, a zone of one's own takes all of its part or nothing.
    pub fn modify(
        &mut self,
        saves: &[Offered],
        deletes: &[RecordKey],
        policy: usize,
        atomic: bool,
        now: f64,
    ) -> Result<Modified, CloudError> {
        if saves.len() + deletes.len() > MOST_ITEMS {
            return Err(error(
                errors::LIMIT_EXCEEDED,
                "Your request contains too many items (the limit is 400)",
            ));
        }
        let before = self.clone();
        let mut answers = Modified {
            saved: saves
                .iter()
                .map(|offered| match &offered.record {
                    Ok(incoming) => self.save_record(incoming, policy, now),
                    Err(problem) => Err(SaveError::Plain(problem.clone())),
                })
                .collect(),
            deleted: deletes.iter().map(|key| self.delete_record(key)).collect(),
        };
        if !atomic {
            return Ok(answers);
        }
        let zone_of = |place: usize| (saves[place].zone.0.as_str(), saves[place].zone.1.as_str());
        let mut spoiled: HashSet<(&str, &str)> = HashSet::new();
        for (place, answer) in answers.saved.iter().enumerate() {
            if answer.is_err() {
                spoiled.insert(zone_of(place));
            }
        }
        for (key, answer) in deletes.iter().zip(&answers.deleted) {
            if answer.is_err() {
                spoiled.insert((&key.zone, &key.owner));
            }
        }
        spoiled.retain(|(name, _)| *name != DEFAULT_ZONE);
        let failed = || {
            error(
                errors::BATCH_FAILED,
                "Atomic failure: one record of the batch could not be saved",
            )
        };
        for &(name, _) in spoiled.iter().filter(|(_, owner)| *owner == CURRENT_USER) {
            if let Some(zone) = self.zones.iter_mut().find(|zone| zone.name == name) {
                if let Some(old) = before.zones.iter().find(|zone| zone.name == name) {
                    *zone = old.clone();
                }
            }
        }
        for (place, answer) in answers.saved.iter_mut().enumerate() {
            if answer.is_ok() && spoiled.contains(&zone_of(place)) {
                *answer = Err(SaveError::Plain(failed()));
            }
        }
        for (key, answer) in deletes.iter().zip(&mut answers.deleted) {
            if answer.is_ok() && spoiled.contains(&(key.zone.as_str(), key.owner.as_str())) {
                *answer = Err(failed());
            }
        }
        Ok(answers)
    }

    // ----- What changed -----

    /// Whether a token is from a database that was lost.
    pub fn expired(&self, identity: u64, since: u64) -> bool {
        since > 0 && (identity != self.identity || since > self.counter)
    }

    /// The zones of one's own changed and deleted since `since`.
    pub fn changed_zones(&self, since: u64) -> (Vec<String>, Vec<String>) {
        let changed = self
            .zones
            .iter()
            .filter(|zone| zone.name != DEFAULT_ZONE && zone.born.max(zone.changed) > since)
            .map(|zone| zone.name.clone())
            .collect();
        let removed = self
            .removed_zones
            .iter()
            .filter(|(_, change)| since > 0 && *change > since)
            .map(|(name, _)| name.clone())
            .collect();
        (changed, removed)
    }

    /// The records saved and deleted in a zone since `since`, at most `limit` of them (0: all).
    pub fn changes(&self, zone: &str, owner: &str, since: u64, limit: usize) -> Result<ZoneChanges, CloudError> {
        let zone = self.zone(zone, owner)?;
        if since > 0 && since < zone.born {
            return Err(error(errors::TOKEN_EXPIRED, "The zone was made anew since this token"));
        }
        let mut numbers: Vec<u64> = zone
            .records
            .iter()
            .map(|record| record.change)
            .chain(zone.deleted.iter().filter(|_| since > 0).map(|gone| gone.change))
            .filter(|&change| change > since)
            .collect();
        numbers.sort_unstable();
        let more = limit > 0 && numbers.len() > limit;
        let token = if more { numbers[limit - 1] } else { self.counter };
        let wanted = |change: u64| change > since && change <= token;
        let mut records: Vec<Record> = zone
            .records
            .iter()
            .filter(|record| wanted(record.change))
            .cloned()
            .collect();
        records.sort_by_key(|record| record.change);
        let deletions = zone
            .deleted
            .iter()
            .filter(|gone| since > 0 && wanted(gone.change))
            .cloned()
            .collect();
        Ok(ZoneChanges {
            records,
            deletions,
            token,
            more,
        })
    }

    // ----- Subscriptions -----

    pub fn subscription(&self, id: &str) -> Result<&Subscription, CloudError> {
        self.subscriptions
            .iter()
            .find(|subscription| subscription.id == id)
            .ok_or_else(errors::unknown_item)
    }

    pub fn save_subscription(&mut self, subscription: Subscription) {
        self.dirty = true;
        self.subscriptions.retain(|known| known.id != subscription.id);
        self.subscriptions.push(subscription);
    }

    pub fn delete_subscription(&mut self, id: &str) -> Result<(), CloudError> {
        self.subscription(id)?;
        self.dirty = true;
        self.subscriptions.retain(|known| known.id != id);
        Ok(())
    }
}

impl Zone {
    pub fn new(name: &str, born: u64) -> Self {
        Self {
            name: name.to_string(),
            records: Vec::new(),
            deleted: Vec::new(),
            born,
            changed: born,
        }
    }
}

fn links(field: &Field) -> Vec<&Link> {
    match field {
        Field::Reference(link) => vec![link],
        Field::List(members) => members.iter().flat_map(links).collect(),
        _ => Vec::new(),
    }
}

/// Whether a record goes when `target` goes.
fn points_at(record: &Record, target: &RecordKey) -> bool {
    record
        .values
        .iter()
        .flat_map(|(_, field, _)| links(field))
        .chain(&record.parent)
        .any(|link| link.cascades && link.target == *target)
}

/// Whether a value still names a game's file rather than a stored one.
fn unread(field: &Field) -> bool {
    match field {
        Field::NewAsset(_) => true,
        Field::List(members) => members.iter().any(unread),
        _ => false,
    }
}

fn size(field: &Field) -> usize {
    match field {
        Field::Text(words) => words.len(),
        Field::Data(bytes) => bytes.len(),
        Field::List(members) => members.iter().map(size).sum(),
        _ => std::mem::size_of::<u64>(),
    }
}

/// What the server checks of a record before it looks at its own.
fn check(incoming: &Incoming) -> Result<(), CloudError> {
    let bad_type = incoming.kind.is_empty() || incoming.kind.contains(char::is_whitespace);
    if bad_type {
        return Err(error(errors::INVALID_ARGUMENTS, "Invalid record type"));
    }
    let outside = |link: &Link| link.target.zone != incoming.key.zone;
    if incoming
        .values
        .iter()
        .flat_map(|(_, field, _)| links(field))
        .chain(&incoming.parent)
        .any(outside)
    {
        let words = "A reference must point into the record's own zone";
        return Err(error(errors::INVALID_ARGUMENTS, words));
    }
    let bytes: usize = incoming
        .values
        .iter()
        .map(|(name, field, _)| name.len() + size(field))
        .sum();
    if bytes > MOST_RECORD_BYTES {
        return Err(error(errors::LIMIT_EXCEEDED, "record to insert is larger than 1 MB"));
    }
    Ok(())
}
