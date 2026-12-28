//! `NSMetadataQuery` over the iCloud scopes: the files of the app's iCloud folders, and their changes.
//!
//! A query of the ubiquitous scopes gathers the folders' files as `NSMetadataItem`s, and while it runs
//! looks again every `notificationBatchingInterval` and tells what was added, changed and removed.
//! Without iCloud on this phone no query gets a file.
//!
//! Used by `super::cloud`'s query methods. Uses `core_data::files::ubiquity`, `super::notifications`
//! and `services::{extras, file_kinds, paths}`.
//!
//! Main parts, in order: `register`, `gather` and `stop`, the files there are, their items, and
//! looking again.

use std::time::{SystemTime, UNIX_EPOCH};

use super::notifications;
use crate::apple::core_data::{collections, files::ubiquity, string};
use crate::apple::services::{extras, file_kinds, paths};
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple::shared::{cloud_switch, counted, sweeper};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

/// From the start of 1970 to the start of 2001, which Apple counts from.
const APPLE_START: f64 = 978_307_200.0;
const DOCUMENTS_SCOPE: &str = "NSMetadataQueryUbiquitousDocumentsScope";
const DATA_SCOPE: &str = "NSMetadataQueryUbiquitousDataScope";
/// The quickest a running query looks again, in seconds.
const QUICKEST: f64 = 0.5;

const KNOWN: &str = "mq.known";
const TIMER: &str = "mq.timer";
const PAUSED: &str = "mq.paused";
const VALUES: &str = "mi.values";
const STAMP: &str = "mi.stamp";

pub(super) fn register() {
    methods(
        runtime::class_named("NSMetadataQuery"),
        &[
            ("disableUpdates", disable_updates as usize),
            ("enableUpdates", enable_updates as usize),
            ("gamebridgeLookAgain:", look_again as usize),
        ],
    );
    let item = runtime::class_named("NSMetadataItem");
    methods(item, &[("valueForKey:", item_value as usize)]);
    sweeper::sweep_releasing_class(item, |_| {});
}

/// Which of the two ubiquitous scopes the query asks for: documents, and other data.
fn scopes(query: Id) -> (bool, bool) {
    let asked = runtime::send(query, "searchScopes", &[]);
    if asked == 0 || !cloud_switch::documents() {
        return (false, false);
    }
    let names: Vec<String> = collections::array_items(asked)
        .into_iter()
        .filter(|&scope| string::is_string(scope))
        .map(string::get)
        .collect();
    let has = |scope: &str| names.iter().any(|name| name == scope);
    (has(DOCUMENTS_SCOPE), has(DATA_SCOPE))
}

/// Fills a starting query with the files there are now, and watches them until it is stopped.
pub(super) fn gather(query: Id) {
    if scopes(query) == (false, false) {
        return;
    }
    refresh(query);
    stop(query);
    let interval = f64::from_bits(property_get(query, "mq.interval").unwrap_or_else(|| 1.0f64.to_bits()));
    let class = runtime::class_named("NSTimer");
    let selector = runtime::sel("scheduledTimerWithTimeInterval:target:selector:userInfo:repeats:");
    let Some(found) = runtime::imp_for(class, selector) else {
        return;
    };
    // SAFETY: the method of this name takes a double, then an object, a selector, an object and a flag.
    let start: extern "C" fn(Class, Sel, f64, Id, Sel, Id, u8) -> Id = unsafe { std::mem::transmute(found) };
    let look = runtime::sel("gamebridgeLookAgain:");
    let timer = start(class, selector, interval.max(QUICKEST), query, look, 0, 1);
    property_set_object(query, TIMER, timer);
}

/// Ends the watching.
pub(super) fn stop(query: Id) {
    let timer = property_get(query, TIMER).unwrap_or(0) as Id;
    if timer != 0 {
        runtime::send(timer, "invalidate", &[]);
        property_set_object(query, TIMER, 0);
    }
}

// ----- The files there are -----

struct Found {
    path: String,
    name: String,
    folder: bool,
    size: u64,
    created: f64,
    modified: f64,
}

fn apple_seconds(time: std::io::Result<SystemTime>) -> Option<f64> {
    let since = time.ok()?.duration_since(UNIX_EPOCH).ok()?;
    Some(since.as_secs_f64() - APPLE_START)
}

/// Every file and folder under `folder`, hidden ones left out.
fn walk(folder: &str, skip: Option<&str>, found: &mut Vec<Found>) {
    let Ok(entries) = std::fs::read_dir(paths::host_path_string(folder)) else {
        return;
    };
    for entry in entries.filter_map(Result::ok) {
        let name = entry.file_name().to_string_lossy().into_owned();
        let Ok(facts) = entry.metadata() else {
            continue;
        };
        if name.starts_with('.') || skip == Some(name.as_str()) {
            continue;
        }
        let path = format!("{folder}/{name}");
        let modified = apple_seconds(facts.modified()).unwrap_or(0.0);
        found.push(Found {
            path: path.clone(),
            name,
            folder: facts.is_dir(),
            size: facts.len(),
            created: apple_seconds(facts.created()).unwrap_or(modified),
            modified,
        });
        if facts.is_dir() {
            walk(&path, None, found);
        }
    }
}

fn files_of(query: Id) -> Vec<Found> {
    let (documents, other_data) = scopes(query);
    let mut found = Vec::new();
    for container in ubiquity::containers() {
        if documents {
            walk(&format!("{container}/Documents"), None, &mut found);
        }
        if other_data {
            walk(&container, Some("Documents"), &mut found);
        }
    }
    found.sort_by(|first, second| first.path.cmp(&second.path));
    found
}

// ----- Their items -----

/// Changes whenever the file does.
fn stamp(file: &Found) -> u64 {
    file.modified.to_bits() ^ file.size.rotate_left(17)
}

/// What an item tells of its file.
fn values_of(file: &Found) -> Id {
    let text = |words: &str| string::hand_out(words);
    let flag = |value: bool| counted::autorelease(collections::number_bool(value));
    let date = |seconds: f64| counted::autorelease(extras::date(seconds));
    let address = runtime::send(
        runtime::class_named("NSURL"),
        "fileURLWithPath:isDirectory:",
        &[text(&file.path), usize::from(file.folder)],
    );
    let whole = counted::autorelease(collections::number_float(100.0));
    let pairs = [
        ("kMDItemFSName", text(&file.name)),
        ("kMDItemDisplayName", text(&file.name)),
        ("kMDItemPath", text(&file.path)),
        ("kMDItemURL", address),
        (
            "kMDItemFSSize",
            counted::autorelease(collections::number_int(file.size as i64)),
        ),
        ("kMDItemFSCreationDate", date(file.created)),
        ("kMDItemFSContentChangeDate", date(file.modified)),
        (
            "kMDItemContentType",
            text(&file_kinds::kind_of_file(&file.path, file.folder)),
        ),
        ("NSMetadataItemIsUbiquitousKey", flag(true)),
        (
            "NSMetadataUbiquitousItemDownloadingStatusKey",
            text("NSMetadataUbiquitousItemDownloadingStatusCurrent"),
        ),
        ("NSMetadataUbiquitousItemIsDownloadedKey", flag(true)),
        ("NSMetadataUbiquitousItemIsDownloadingKey", flag(false)),
        ("NSMetadataUbiquitousItemIsUploadedKey", flag(true)),
        ("NSMetadataUbiquitousItemIsUploadingKey", flag(false)),
        ("NSMetadataUbiquitousItemHasUnresolvedConflictsKey", flag(false)),
        ("NSMetadataUbiquitousItemDownloadRequestedKey", flag(false)),
        ("NSMetadataUbiquitousItemIsExternalDocumentKey", flag(false)),
        ("NSMetadataUbiquitousItemIsSharedKey", flag(false)),
        ("NSMetadataUbiquitousItemPercentDownloadedKey", whole),
        ("NSMetadataUbiquitousItemPercentUploadedKey", whole),
        (
            "NSMetadataUbiquitousItemContainerDisplayNameKey",
            text(&ubiquity::display_name()),
        ),
    ];
    let pairs: Vec<(Id, Id)> = pairs.into_iter().map(|(key, value)| (text(key), value)).collect();
    counted::autorelease(collections::dictionary_from(&pairs))
}

/// Brings the query's items up to the files there are; a file keeps its item.
fn refresh(query: Id) {
    let known = property_get(query, KNOWN).unwrap_or(0) as Id;
    let now = runtime::send(runtime::class_named("NSMutableDictionary"), "new", &[]);
    let mut items = Vec::new();
    for file in files_of(query) {
        let key = string::hand_out(&file.path);
        let mut item = if known == 0 {
            0
        } else {
            runtime::send(known, "objectForKey:", &[key])
        };
        if item == 0 {
            item = counted::autorelease(runtime::alloc_instance(runtime::class_named("NSMetadataItem")));
        }
        if property_get(item, STAMP) != Some(stamp(&file)) {
            property_set_object(item, VALUES, values_of(&file));
            property_set(item, STAMP, stamp(&file));
        }
        runtime::send(now, "setObject:forKey:", &[item, key]);
        items.push(item);
    }
    property_set_object(query, KNOWN, now);
    counted::release(now);
    let items = counted::autorelease(collections::array_from(&items));
    runtime::send(query, "setSearchItems:", &[items]);
}

extern "C" fn item_value(this: Id, _: Sel, key: Id) -> Id {
    runtime::send(this, "valueForAttribute:", &[key])
}

// ----- Looking again -----

extern "C" fn disable_updates(this: Id, _: Sel) {
    let paused = property_get(this, PAUSED).unwrap_or(0);
    property_set(this, PAUSED, paused + 1);
}

extern "C" fn enable_updates(this: Id, _: Sel) {
    let paused = property_get(this, PAUSED).unwrap_or(0);
    property_set(this, PAUSED, paused.saturating_sub(1));
}

/// The query's answers now, each with its stamp, kept alive until released.
fn answers(query: Id) -> Vec<(Id, u64)> {
    let results = runtime::send(query, "results", &[]);
    collections::array_items(results)
        .into_iter()
        .map(|item| {
            counted::keep(item);
            (item, property_get(item, STAMP).unwrap_or(0))
        })
        .collect()
}

/// The timer's turn: tells what is different, if anything is.
extern "C" fn look_again(this: Id, _: Sel, _timer: Id) {
    if property_get(this, PAUSED).unwrap_or(0) != 0 {
        return;
    }
    let before = answers(this);
    refresh(this);
    let after = answers(this);
    let missing_from = |list: &[(Id, u64)], item: Id| list.iter().all(|(other, _)| *other != item);
    let only = |list: &[(Id, u64)], other: &[(Id, u64)]| -> Vec<Id> {
        list.iter()
            .filter(|(item, _)| missing_from(other, *item))
            .map(|(item, _)| *item)
            .collect()
    };
    let added = only(&after, &before);
    let removed = only(&before, &after);
    let changed: Vec<Id> = after
        .iter()
        .filter(|(item, now)| before.iter().any(|(old, then)| old == item && then != now))
        .map(|(item, _)| *item)
        .collect();
    if !(added.is_empty() && changed.is_empty() && removed.is_empty()) {
        let pair = |key: &str, items: &[Id]| {
            let items = counted::autorelease(collections::array_from(items));
            (string::hand_out(key), items)
        };
        let info = collections::dictionary_from(&[
            pair("kMDQueryUpdateAddedItems", &added),
            pair("kMDQueryUpdateChangedItems", &changed),
            pair("kMDQueryUpdateRemovedItems", &removed),
        ]);
        notifications::post("NSMetadataQueryDidUpdateNotification", this, counted::autorelease(info));
    }
    for (item, _) in before.into_iter().chain(after) {
        counted::release(item);
    }
}
