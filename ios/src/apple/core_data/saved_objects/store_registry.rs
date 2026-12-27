//! `NSPersistentStoreCoordinator` class-level store registration and offline metadata updates.
//!
//! Used by `super::coordinators`. Uses `super::{database, database_writing, errors, sqlite_file,
//! state, stores}`, `core_data::{collections, plist, string}`, `shared::{counted, object}`, and `runtime`.
//!
//! Main parts, in order: `register`, custom store class registration (`registeredStoreTypes` and
//! `registerStoreClass:forStoreType:`), and offline store metadata writing.

use super::coordinators::{kind_of, path_of};
use super::errors::{self, failure, give};
use super::sqlite_file::Database;
use super::state::{state, StoreKind};
use super::stores::put_in_place;
use super::{database, database_writing};
use crate::apple::core_data::plist::{self, Value};
use crate::apple::core_data::{collections, string};
use crate::apple::shared::counted;
use crate::apple::shared::object::class_methods;
use crate::apple_objects::runtime::{self, Class, Id, Sel};

const COORDINATOR_CLASS: &str = "NSPersistentStoreCoordinator";
const WHOLE_FILE_FORMAT: &str = "gamebridge-objects-1";

/// Installs custom store class registration and offline metadata-writing class methods.
pub(super) fn register() {
    let class = runtime::class_named(COORDINATOR_CLASS);
    class_methods(
        class,
        &[
            ("registeredStoreTypes", registered_store_types as usize),
            ("registerStoreClass:forStoreType:", register_store_class as usize),
            (
                "setMetadata:forPersistentStoreOfType:URL:options:error:",
                set_metadata_with_options as usize,
            ),
            (
                "setMetadata:forPersistentStoreOfType:URL:error:",
                set_metadata_without_options as usize,
            ),
        ],
    );
}

fn text(words: &str) -> Id {
    counted::autorelease(string::make(words))
}

extern "C" fn register_store_class(_: Class, _: Sel, store_class: Class, store_type: Id) {
    if store_type == 0 {
        return;
    }
    let name = string::get(store_type);
    if name.is_empty() {
        return;
    }
    let mut table = state();
    if store_class == 0 {
        table.custom_store_classes.remove(&name);
    } else {
        table.custom_store_classes.insert(name, store_class);
    }
}

extern "C" fn registered_store_types(_: Class, _: Sel) -> Id {
    let default_class = runtime::class_named("NSPersistentStore");
    let value_class = runtime::class_named("NSValue");
    let wrap = |class: Class| runtime::send(value_class, "valueWithNonretainedObject:", &[class]);
    let custom: Vec<(String, Class)> = state()
        .custom_store_classes
        .iter()
        .map(|(name, class)| (name.clone(), *class))
        .collect();
    let mut pairs: Vec<(Id, Id)> = ["SQLite", "Binary", "InMemory"]
        .into_iter()
        .filter(|built_in| !custom.iter().any(|(name, _)| name == built_in))
        .map(|name| (text(name), wrap(default_class)))
        .collect();
    for (name, class) in custom {
        pairs.push((text(&name), wrap(class)));
    }
    counted::autorelease(collections::dictionary_from(&pairs))
}

fn write_metadata_at(metadata: Id, type_name: &str, path: &str) -> Result<(), Id> {
    if path.is_empty() || !std::path::Path::new(path).exists() {
        return Err(failure(
            errors::NO_SUCH_FILE,
            "The file couldn't be opened because there is no such file.",
            &[("NSFilePath", text(path))],
        ));
    }
    let entries = if metadata == 0 {
        Vec::new()
    } else if let Some(Value::Dict(list)) = plist::from_object(metadata) {
        list
    } else {
        return Err(failure(
            errors::CANNOT_SAVE,
            "Metadata must be a property list dictionary.",
            &[],
        ));
    };
    match kind_of(type_name) {
        Some(StoreKind::Database) => write_sqlite_metadata(path, entries),
        Some(StoreKind::Whole) => write_whole_file_metadata(path, entries),
        Some(StoreKind::Memory) | None => Err(failure(
            errors::UNKNOWN_STORE_TYPE,
            &format!("Cannot write metadata for store type \"{type_name}\"."),
            &[],
        )),
    }
}

fn write_sqlite_metadata(path: &str, mut entries: Vec<(String, Value)>) -> Result<(), Id> {
    let database = Database::open(path, false).map_err(|trouble| errors::database_failure(&trouble, path))?;
    let unreadable = || failure(errors::FILE_CANNOT_BE_READ, "The file isn't a Core Data store.", &[]);
    let existing = database::metadata(&database).map_err(|_| unreadable())?;
    let uuid = entries
        .iter()
        .find_map(|(key, value)| match value {
            Value::String(text_value) if key == "NSStoreUUID" => Some(text_value.clone()),
            _ => None,
        })
        .unwrap_or(existing.uuid);
    entries.retain(|(key, _)| key != "NSStoreType" && key != "NSStoreUUID");
    database_writing::in_one_go(&database, || {
        database_writing::write_metadata(&database, &uuid, &entries)
    })
    .map_err(|trouble| errors::database_failure(&trouble, path))
}

fn write_whole_file_metadata(path: &str, mut entries: Vec<(String, Value)>) -> Result<(), Id> {
    let unreadable = || failure(errors::FILE_CANNOT_BE_READ, "The file isn't a Core Data store.", &[]);
    let bytes = std::fs::read(path).map_err(|_| unreadable())?;
    let Some(Value::Dict(mut root)) = plist::parse(&bytes) else {
        return Err(unreadable());
    };
    let is_ours = root
        .iter()
        .any(|(key, value)| key == "format" && matches!(value, Value::String(format) if format == WHOLE_FILE_FORMAT));
    if !is_ours {
        return Err(unreadable());
    }
    if let Some(new_uuid) = entries.iter().find_map(|(key, value)| match value {
        Value::String(text_value) if key == "NSStoreUUID" => Some(text_value.clone()),
        _ => None,
    }) {
        if let Some((_, slot)) = root.iter_mut().find(|(key, _)| key == "uuid") {
            *slot = Value::String(new_uuid);
        }
    }
    entries.retain(|(key, _)| key != "NSStoreType" && key != "NSStoreUUID");
    if let Some((_, slot)) = root.iter_mut().find(|(key, _)| key == "metadata") {
        *slot = Value::Dict(entries);
    } else {
        root.push(("metadata".to_string(), Value::Dict(entries)));
    }
    let encoded = plist::to_binary(&Value::Dict(root));
    put_in_place(path, &encoded).map_err(|problem| {
        failure(
            errors::CANNOT_SAVE,
            &format!("The store metadata could not be written: {problem}"),
            &[],
        )
    })
}

extern "C" fn set_metadata_with_options(
    _: Class,
    _: Sel,
    metadata: Id,
    type_name: Id,
    url: Id,
    _options: Id,
    error: *mut Id,
) -> bool {
    let store_type = if type_name == 0 {
        "SQLite".to_string()
    } else {
        string::get(type_name)
    };
    if let Some(store_class) = super::custom_store_work::custom_class_for(&store_type) {
        return runtime::send(
            store_class,
            "setMetadata:forPersistentStoreWithURL:error:",
            &[metadata, url, error as usize],
        ) & 0xFF
            != 0;
    }
    match write_metadata_at(metadata, &store_type, &path_of(url)) {
        Ok(()) => true,
        Err(problem) => {
            give(error, problem);
            false
        }
    }
}

extern "C" fn set_metadata_without_options(
    class: Class,
    selector: Sel,
    metadata: Id,
    type_name: Id,
    url: Id,
    error: *mut Id,
) -> bool {
    set_metadata_with_options(class, selector, metadata, type_name, url, 0, error)
}
