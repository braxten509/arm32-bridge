//! User defaults of an app group: one file in the group's container, which other processes read and change too.
//!
//! Used by `defaults` for suites named as one of the app's groups. Uses `shared_folder` (where the container is,
//! and one writer at a time), `entitlements` and `core_data::plist`.
//!
//! A change is written at once, onto what the file holds now, so another process's keys stay. Before a read the
//! file is looked at again and reloaded when someone else wrote it.
//!
//! Main parts, in order: whether a suite is a group's and where its file is, `refresh`, and `write_through`.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};

use crate::apple::core_data::{collections, plist};
use crate::apple::shared::{entitlements, shared_folder};
use crate::apple_objects::runtime::{self, Id};

/// What a group identifier starts with on an iPhone.
const GROUP_START: &str = "group.";

/// Each suite file as it was when last read or written here.
static SEEN: LazyLock<Mutex<HashMap<String, (i64, i64, u64, u64)>>> = LazyLock::new(Mutex::default);

/// The container of a group the app belongs to. On the phone, an app whose signature can't be read is taken at
/// its word.
pub fn group_container(group: &str) -> Option<PathBuf> {
    let belongs = match entitlements::own() {
        Some(_) => entitlements::app_groups().iter().any(|known| known == group),
        None => shared_folder::on_phone() && group.starts_with(GROUP_START),
    };
    belongs.then(|| shared_folder::kept_path("groups", group))
}

/// Where the settings of a group suite are kept, `None` for a suite that is not a group of the app's.
pub(super) fn file_of(suite: &str) -> Option<PathBuf> {
    let container = group_container(suite)?;
    let name = format!("{}.plist", shared_folder::safe(suite));
    Some(container.join("Library/Preferences").join(name))
}

fn seen_as(file: &Path) -> bool {
    let now = shared_folder::stamp(file);
    let mut seen = SEEN.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    seen.insert(file.to_string_lossy().into_owned(), now) == Some(now)
}

fn read(file: &Path) -> Id {
    std::fs::read(file)
        .ok()
        .and_then(|bytes| plist::parse(&bytes))
        .map(|parsed| plist::to_immutable_object(&parsed))
        .filter(|&object| collections::is_dictionary(object))
        .unwrap_or_else(|| collections::dictionary_from(&[]))
}

/// Makes `values` what the file holds, when someone else wrote it since it was last seen.
pub(super) fn refresh(suite: &str, values: Id) {
    let Some(file) = file_of(suite) else { return };
    if seen_as(&file) {
        return;
    }
    let found = read(&file);
    runtime::send(values, "removeAllObjects", &[]);
    runtime::send(values, "addEntriesFromDictionary:", &[found]);
}

/// Writes one changed key (`value` 0: removed) onto the file, and takes over what else the file holds by now.
/// Gives `false` for a suite that is not a group's. A busy file is left as it is.
pub(super) fn write_through(suite: &str, values: Id, key: Id, value: Id) -> bool {
    let Some(file) = file_of(suite) else {
        return false;
    };
    // Busy: the value stays in this process only, and nothing is written over another's.
    let Some(_held) = shared_folder::lock(&file) else {
        return true;
    };
    let newest = runtime::send(read(&file), "mutableCopy", &[]);
    if value == 0 {
        runtime::send(newest, "removeObjectForKey:", &[key]);
    } else {
        runtime::send(newest, "setObject:forKey:", &[value, key]);
    }
    let written = plist::from_object(newest)
        .is_some_and(|list| shared_folder::write_atomically(&file, &plist::to_binary(&list), 0o600).is_ok());
    if written {
        runtime::send(values, "removeAllObjects", &[]);
        runtime::send(values, "addEntriesFromDictionary:", &[newest]);
        seen_as(&file);
    }
    runtime::send(newest, "release", &[]);
    written
}
