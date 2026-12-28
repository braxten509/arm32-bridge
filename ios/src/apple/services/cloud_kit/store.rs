//! The databases on the disk: one folder for each container, in the app's own folder.
//!
//! A database is read when first used and written whole after each change, aside and then renamed over,
//! so a game that is stopped keeps the old or the new one. A change that can't be written is undone and
//! answered with an error. A file that can't be read is set aside and the database starts empty. Stored
//! files (assets) lie beside it, taken only from the app's own folders.
//!
//! Used by the other files of `cloud_kit`. Uses `database`, `fields` for the values' stored form,
//! `core_data::{plist, files}`, `services::paths` and the app's home and program folders.
//!
//! Main parts, in order: `Place` and `with`, stored files, the user's name, then writing a database down
//! and reading it back.

use std::collections::hash_map::{Entry, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock, PoisonError};

use super::database::{Database, Deletion, Record, Subscription, Zone};
use super::errors::{self, CloudError};
use super::fields::{field_from, key_from, key_value, link_from, link_value, value_of};
use crate::apple::core_data::files::{guarded_name, save_atomically, save_synced};
use crate::apple::core_data::foundation;
use crate::apple::core_data::plist::{self, Value};
use crate::apple::services::{extras, paths};

/// Where the databases lie, and the copies of stored files handed to the game.
const FOLDER: &str = "Library/gamebridge-cloud";
const HANDED_OUT: &str = "Library/Caches/gamebridge-cloud";

/// `CKDatabaseScope`.
pub(super) const PUBLIC: usize = 1;
pub(super) const PRIVATE: usize = 2;

/// Which database of which container.
#[derive(Clone, PartialEq, Eq, Hash)]
pub(super) struct Place {
    pub container: String,
    pub scope: usize,
}

static OPEN: Mutex<Option<HashMap<Place, Database>>> = Mutex::new(None);

/// Works on a database and writes it down if that changed it. When that fails the database stays as it
/// was, and the failure is the answer. `work` must send no message.
pub(super) fn with<Answer>(place: &Place, work: impl FnOnce(&mut Database) -> Answer) -> Result<Answer, CloudError> {
    // Asked for before the lock: the first time it may send messages.
    let _ = foundation::home();
    let mut open = OPEN.lock().unwrap_or_else(PoisonError::into_inner);
    let open = open.get_or_insert_with(HashMap::new);
    let database = match open.entry(place.clone()) {
        Entry::Occupied(known) => known.into_mut(),
        Entry::Vacant(new) => new.insert(read(place)?),
    };
    let before = database.assets();
    let answer = work(database);
    if database.dirty {
        let file = file_of(place);
        let written = std::fs::create_dir_all(folder(&place.container))
            .and_then(|()| save_synced(&file, &plist::to_binary(&written(&place.container, database))));
        if let Err(problem) = written {
            crate::log!("iCloud: can't save {}: {problem}", file.display());
            // The disk still holds the earlier state, which is read again when next asked for.
            open.remove(place);
            return Err(disk_error(&problem));
        }
        database.dirty = false;
        let now = database.assets();
        for gone in before.difference(&now) {
            let _ = std::fs::remove_file(asset_folder(&place.container).join(gone));
        }
    }
    Ok(answer)
}

fn disk_error(problem: &std::io::Error) -> CloudError {
    match problem.raw_os_error() {
        Some(libc::ENOSPC | libc::EDQUOT) => errors::error(errors::QUOTA_EXCEEDED, "The storage is full"),
        _ => errors::error(errors::INTERNAL_ERROR, "The database could not be saved or read"),
    }
}

fn home() -> PathBuf {
    PathBuf::from(foundation::home())
}

fn folder(container: &str) -> PathBuf {
    home().join(FOLDER).join(guarded_name(container))
}

fn file_of(place: &Place) -> PathBuf {
    let name = match place.scope {
        PUBLIC => "public.plist",
        PRIVATE => "private.plist",
        _ => "shared.plist",
    };
    folder(&place.container).join(name)
}

// ----- Stored files -----

fn asset_folder(container: &str) -> PathBuf {
    folder(container).join("assets")
}

fn random_name() -> String {
    extras::random_uuid_bytes()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// Whether a name is one `random_name` can have made, and so can't lead out of its folder.
pub(super) fn made_name(name: &str) -> bool {
    name.len() == 32 && name.bytes().all(|letter| matches!(letter, b'0'..=b'9' | b'a'..=b'f'))
}

/// The file a game's path really leads to, if it is a plain file in the app's home or program folder.
fn own_file(path: &str) -> Option<PathBuf> {
    let real = std::fs::canonicalize(paths::host_path_string(path)).ok()?;
    let inside = [Some(home()), crate::loader::try_app_folder().map(PathBuf::from)]
        .into_iter()
        .flatten()
        .filter_map(|own| std::fs::canonicalize(own).ok())
        .any(|own| real.starts_with(own));
    (inside && real.metadata().ok()?.is_file()).then_some(real)
}

/// Copies a game's file into the container and gives the name it is stored under.
pub(super) fn take_in(place: &Place, path: &str) -> Result<String, CloudError> {
    let missing = |words: &str| errors::error(errors::ASSET_NOT_FOUND, words);
    let source = own_file(path).ok_or_else(|| missing("Asset file not found"))?;
    let name = random_name();
    let assets = asset_folder(&place.container);
    let target = assets.join(&name);
    let copied = std::fs::create_dir_all(&assets)
        .and_then(|()| std::fs::copy(source, &target))
        .and_then(|_| std::fs::File::open(&target)?.sync_all());
    match copied {
        Ok(()) => Ok(name),
        Err(problem) => {
            let _ = std::fs::remove_file(&target);
            Err(disk_error(&problem))
        }
    }
}

/// Removes a file taken in for a record that was then not saved.
pub(super) fn drop_unused(place: &Place, name: &str) {
    // Kept when the database can't be asked.
    if !with(place, |database| database.assets().contains(name)).unwrap_or(true) {
        let _ = std::fs::remove_file(asset_folder(&place.container).join(name));
    }
}

/// A copy of a stored file for the game, which may move or remove it. The copies of earlier runs go.
pub(super) fn staged(place: &Place, name: &str) -> String {
    static CLEARED: OnceLock<()> = OnceLock::new();
    let handed = home().join(HANDED_OUT);
    CLEARED.get_or_init(|| {
        let _ = std::fs::remove_dir_all(&handed);
    });
    let target = handed.join(random_name());
    let stored = asset_folder(&place.container).join(name);
    let plain = made_name(name) && std::fs::symlink_metadata(&stored).is_ok_and(|facts| facts.is_file());
    let copied = plain && std::fs::create_dir_all(&handed).is_ok() && std::fs::copy(&stored, &target).is_ok();
    if !copied {
        crate::log!("iCloud: a stored file is missing");
    }
    target.to_string_lossy().into_owned()
}

// ----- The user -----

/// The record name this phone's user goes by, made once.
pub(super) fn user_name() -> String {
    static NAME: OnceLock<String> = OnceLock::new();
    NAME.get_or_init(|| {
        let file = home().join(FOLDER).join("user");
        match std::fs::read_to_string(&file) {
            Ok(name) if name.starts_with('_') => name,
            _ => {
                let name = format!("_{}", random_name());
                let _ =
                    std::fs::create_dir_all(home().join(FOLDER)).and_then(|()| save_atomically(&file, name.as_bytes()));
                name
            }
        }
    })
    .clone()
}

// ----- Writing and reading a database -----

fn identity() -> u64 {
    let mut bytes = [0; 8];
    bytes.copy_from_slice(&extras::random_uuid_bytes()[..8]);
    u64::from_le_bytes(bytes) | 1
}

/// The database on the disk, or a new one where there is none or a damaged one, which is set aside. A
/// file that is there but can't be read now is left alone and is an error.
fn read(place: &Place) -> Result<Database, CloudError> {
    let file = file_of(place);
    let bytes = match std::fs::read(&file) {
        Ok(bytes) => bytes,
        Err(problem) if problem.kind() == std::io::ErrorKind::NotFound => return Ok(Database::new(identity())),
        Err(problem) => return Err(disk_error(&problem)),
    };
    let ours = |value: &&Value| string(value.get("container")).is_some_and(|name| name == place.container);
    if let Some(database) = plist::parse(&bytes).as_ref().filter(ours).and_then(read_database) {
        return Ok(database);
    }
    let aside = file.with_extension(format!("damaged-{}", extras::now_since_2001() as u64));
    crate::log!("iCloud: {} can't be read; set aside", file.display());
    std::fs::rename(&file, Path::new(&aside)).map_err(|problem| disk_error(&problem))?;
    Ok(Database::new(identity()))
}

fn words(value: &str) -> Value {
    Value::String(value.to_string())
}

fn named(pairs: Vec<(&str, Value)>) -> Value {
    Value::Dict(
        pairs
            .into_iter()
            .map(|(name, value)| (name.to_string(), value))
            .collect(),
    )
}

fn written(container: &str, database: &Database) -> Value {
    let zones = database.zones.iter().map(written_zone).collect();
    let removed = database
        .removed_zones
        .iter()
        .map(|(name, change)| Value::Array(vec![words(name), Value::Unsigned(*change)]))
        .collect();
    let subscriptions = database
        .subscriptions
        .iter()
        .map(|subscription| {
            named(vec![
                ("id", words(&subscription.id)),
                ("class", words(&subscription.class)),
                ("type", words(&subscription.record_type)),
                ("predicate", words(&subscription.predicate)),
                ("zone", words(&subscription.zone)),
                ("options", Value::Unsigned(subscription.options)),
                ("notification", Value::Dict(subscription.notification.clone())),
            ])
        })
        .collect();
    named(vec![
        ("container", words(container)),
        ("identity", Value::Unsigned(database.identity)),
        ("counter", Value::Unsigned(database.counter)),
        ("zones", Value::Array(zones)),
        ("removed", Value::Array(removed)),
        ("subscriptions", Value::Array(subscriptions)),
    ])
}

fn written_zone(zone: &Zone) -> Value {
    let records = zone.records.iter().map(written_record).collect();
    let deleted = zone
        .deleted
        .iter()
        .map(|gone| Value::Array(vec![words(&gone.name), words(&gone.kind), Value::Unsigned(gone.change)]))
        .collect();
    named(vec![
        ("name", words(&zone.name)),
        ("born", Value::Unsigned(zone.born)),
        ("changed", Value::Unsigned(zone.changed)),
        ("records", Value::Array(records)),
        ("deleted", Value::Array(deleted)),
    ])
}

fn written_record(record: &Record) -> Value {
    let values = record
        .values
        .iter()
        .map(|(name, field, hidden)| Value::Array(vec![words(name), value_of(field), Value::Bool(*hidden)]))
        .collect();
    let mut pairs = vec![
        ("key", key_value(&record.key)),
        ("type", words(&record.kind)),
        ("values", Value::Array(values)),
        ("created", Value::Date(record.created)),
        ("modified", Value::Date(record.modified)),
        ("tag", words(&record.tag)),
        ("change", Value::Unsigned(record.change)),
    ];
    if let Some(parent) = &record.parent {
        pairs.push(("parent", link_value(parent)));
    }
    named(pairs)
}

fn number(value: Option<&Value>) -> Option<u64> {
    match value? {
        Value::Unsigned(number) => Some(*number),
        Value::Integer(number) => u64::try_from(*number).ok(),
        _ => None,
    }
}

fn string(value: Option<&Value>) -> Option<String> {
    match value? {
        Value::String(words) => Some(words.clone()),
        _ => None,
    }
}

fn members(value: Option<&Value>) -> Option<&[Value]> {
    match value? {
        Value::Array(members) => Some(members),
        _ => None,
    }
}

/// `None` if any part is missing or of the wrong kind: then the whole file counts as damaged.
fn read_database(value: &Value) -> Option<Database> {
    let mut database = Database::new(number(value.get("identity"))?);
    database.counter = number(value.get("counter"))?;
    database.zones = members(value.get("zones"))?
        .iter()
        .map(read_zone)
        .collect::<Option<_>>()?;
    database.removed_zones = members(value.get("removed"))?
        .iter()
        .map(|gone| match gone {
            Value::Array(parts) => Some((string(parts.first())?, number(parts.get(1))?)),
            _ => None,
        })
        .collect::<Option<_>>()?;
    database.subscriptions = members(value.get("subscriptions"))?
        .iter()
        .map(|saved| {
            Some(Subscription {
                id: string(saved.get("id"))?,
                class: string(saved.get("class"))?,
                record_type: string(saved.get("type"))?,
                predicate: string(saved.get("predicate"))?,
                zone: string(saved.get("zone"))?,
                options: number(saved.get("options"))?,
                notification: match saved.get("notification")? {
                    Value::Dict(entries) => entries.clone(),
                    _ => return None,
                },
            })
        })
        .collect::<Option<_>>()?;
    Some(database)
}

fn read_zone(value: &Value) -> Option<Zone> {
    Some(Zone {
        name: string(value.get("name"))?,
        born: number(value.get("born"))?,
        changed: number(value.get("changed"))?,
        records: members(value.get("records"))?
            .iter()
            .map(read_record)
            .collect::<Option<_>>()?,
        deleted: members(value.get("deleted"))?
            .iter()
            .map(|gone| match gone {
                Value::Array(parts) => Some(Deletion {
                    name: string(parts.first())?,
                    kind: string(parts.get(1))?,
                    change: number(parts.get(2))?,
                }),
                _ => None,
            })
            .collect::<Option<_>>()?,
    })
}

fn read_record(value: &Value) -> Option<Record> {
    let date = |name| match value.get(name) {
        Some(Value::Date(seconds)) => Some(*seconds),
        _ => None,
    };
    Some(Record {
        key: key_from(value.get("key")?)?,
        kind: string(value.get("type"))?,
        values: members(value.get("values"))?
            .iter()
            .map(|entry| match entry {
                Value::Array(parts) => Some((
                    string(parts.first())?,
                    field_from(parts.get(1)?)?,
                    matches!(parts.get(2), Some(Value::Bool(true))),
                )),
                _ => None,
            })
            .collect::<Option<_>>()?,
        parent: value.get("parent").and_then(link_from),
        created: date("created")?,
        modified: date("modified")?,
        tag: string(value.get("tag"))?,
        change: number(value.get("change"))?,
    })
}
