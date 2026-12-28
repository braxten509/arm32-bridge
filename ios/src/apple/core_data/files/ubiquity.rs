//! iCloud Documents on this phone: the app's iCloud folders and `NSFileManager`'s calls about them.
//!
//! A container is a real folder under `Library/Mobile Documents`; a file in it counts as in iCloud,
//! and is always here and up to date. Without iCloud on this phone every call answers as before.
//!
//! Used by `super::register`, `super::file_facts` and `core_data::foundation`'s metadata search.
//! Uses `shared::cloud_switch`, `super::file_errors`, `crypto::digest` and `services::{extras, paths}`.
//!
//! Main parts, in order: where the folders are, what a file there is, `register` and the methods.

use std::path::Path;

use crate::apple::core_data::crypto::digest;
use crate::apple::core_data::{collections, data, foundation, string};
use crate::apple::services::{extras, paths};
use crate::apple::shared::object::methods;
use crate::apple::shared::{cloud_switch, counted};
use crate::apple_objects::runtime::{self, Id, Sel};

/// The folder, inside the app's own, that holds the containers.
const ROOT: &str = "Library/Mobile Documents";
/// What stands for this phone's iCloud user; there is only one.
const TOKEN: &[u8] = b"gamebridge-icloud";
const COCOA: &str = "NSCocoaErrorDomain";
/// `NSFileReadUnknownError`, `NSFileWriteUnknownError` and `NSFeatureUnsupportedError`.
const CANNOT_READ: isize = 256;
const CANNOT_WRITE: isize = 512;
const UNSUPPORTED: isize = 3328;
const OFFLINE: &str = "iCloud ubiquity storage is unavailable offline";

/// The folder that holds every container.
pub(crate) fn root() -> String {
    format!("{}/{ROOT}", foundation::home().trim_end_matches('/'))
}

/// A folder name for any name a game gives, short enough for the disk and different for every name:
/// its plain letters, then a mark made from all of it.
pub fn guarded_name(name: &str) -> String {
    let plain: String = name
        .chars()
        .take(64)
        .map(|letter| match letter {
            letter if letter.is_ascii_alphanumeric() || letter == '.' || letter == '-' => letter,
            _ => '_',
        })
        .collect();
    let mark: String = digest::sha256(name.as_bytes())[..16]
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    format!("{}_{mark}", plain.trim_start_matches('.'))
}

/// A container's folder name, as an iPhone writes it. A name no container can have gets a guarded one,
/// which the underscore keeps apart from the others.
fn folder_name(container: &str) -> String {
    let usual = !container.is_empty()
        && container.len() <= 200
        && container
            .bytes()
            .all(|letter| letter.is_ascii_alphanumeric() || letter == b'.' || letter == b'-');
    if usual {
        container.replace('.', "~")
    } else {
        guarded_name(container)
    }
}

/// The container's folder, made with its `Documents` folder when first asked for.
fn container_folder(container: &str) -> Option<String> {
    let folder = format!("{}/{}", root(), folder_name(container));
    let documents = format!("{folder}/Documents");
    std::fs::create_dir_all(paths::host_path_string(&documents)).ok()?;
    Some(folder)
}

/// The container a name stands for: the app's usual one for none, and none for a stranger's.
fn container_for(asked: &str) -> Option<String> {
    if asked.is_empty() {
        return Some(cloud_switch::default_document_container());
    }
    let allowed = cloud_switch::entitlements();
    let named = &allowed.document_containers;
    let others = &allowed.containers;
    let known = (named.is_empty() && others.is_empty())
        || named
            .iter()
            .chain(others)
            .any(|one| one == asked || asked.ends_with(&format!(".{one}")));
    known.then(|| asked.to_string())
}

/// Every container's folder the app has, as paths the app sees.
pub(crate) fn containers() -> Vec<String> {
    if !cloud_switch::documents() {
        return Vec::new();
    }
    // The usual container is there even before the app first asks for it.
    container_folder(&cloud_switch::default_document_container());
    let root = root();
    let Ok(entries) = std::fs::read_dir(paths::host_path_string(&root)) else {
        return Vec::new();
    };
    let mut found: Vec<String> = entries
        .filter_map(Result::ok)
        .filter(|entry| entry.path().is_dir())
        .map(|entry| format!("{root}/{}", entry.file_name().to_string_lossy()))
        .collect();
    found.sort();
    found
}

/// Whether a path lies in one of the app's iCloud containers and is there.
pub(crate) fn is_ubiquitous(path: &str) -> bool {
    if !cloud_switch::documents() {
        return false;
    }
    let real = |path: &str| {
        let host = paths::host_path_string(path);
        std::fs::canonicalize(&host).map_or(host, |real| real.to_string_lossy().into_owned())
    };
    Path::new(&paths::host_path_string(path)).exists() && real(path).starts_with(&format!("{}/", real(&root())))
}

/// What an address's iCloud resource keys say of a file; nothing for other keys, or without iCloud.
pub(crate) fn fact(path: &str, key: &str) -> Option<Id> {
    if !cloud_switch::on() {
        return None;
    }
    let flag = |value: bool| Some(counted::autorelease(collections::number_bool(value)));
    if key == "NSURLIsUbiquitousItemKey" {
        return flag(is_ubiquitous(path));
    }
    if !key.starts_with("NSURLUbiquitousItem") || !is_ubiquitous(path) {
        return None;
    }
    match key.trim_start_matches("NSURLUbiquitousItem") {
        "DownloadingStatusKey" => Some(string::hand_out("NSURLUbiquitousItemDownloadingStatusCurrent")),
        "IsDownloadedKey" | "IsUploadedKey" => flag(true),
        "IsDownloadingKey"
        | "IsUploadingKey"
        | "HasUnresolvedConflictsKey"
        | "DownloadRequestedKey"
        | "IsSharedKey"
        | "IsExcludedFromSyncKey" => flag(false),
        "PercentDownloadedKey" | "PercentUploadedKey" => Some(counted::autorelease(collections::number_float(100.0))),
        "ContainerDisplayNameKey" => Some(string::hand_out(&display_name())),
        _ => None,
    }
}

/// The app's name, which an iPhone gives its container.
pub(crate) fn display_name() -> String {
    let bundle = runtime::send(runtime::class_named("NSBundle"), "mainBundle", &[]);
    for key in ["CFBundleDisplayName", "CFBundleName"] {
        let key = string::hand_out(key);
        let name = runtime::send(bundle, "objectForInfoDictionaryKey:", &[key]);
        if name != 0 && string::is_string(name) {
            return string::get(name);
        }
    }
    String::new()
}

// ----- NSFileManager -----

pub(super) fn register() {
    methods(
        runtime::class_named("NSFileManager"),
        &[
            ("URLForUbiquityContainerIdentifier:", container_address as usize),
            ("ubiquityIdentityToken", identity_token as usize),
            ("isUbiquitousItemAtURL:", is_ubiquitous_item as usize),
            ("setUbiquitous:itemAtURL:destinationURL:error:", set_ubiquitous as usize),
            ("startDownloadingUbiquitousItemAtURL:error:", start_downloading as usize),
            ("evictUbiquitousItemAtURL:error:", evict as usize),
        ],
    );
}

fn path_of(address: Id) -> String {
    if address == 0 {
        return String::new();
    }
    let path = runtime::send(address, "path", &[]);
    if path == 0 {
        String::new()
    } else {
        string::get(path)
    }
}

fn fail(error: *mut Id, code: isize, words: &str) -> bool {
    super::file_errors::give(error, extras::error_autoreleased(COCOA, code, words));
    false
}

extern "C" fn container_address(_: Id, _: Sel, identifier: Id) -> Id {
    if !cloud_switch::documents() {
        return 0;
    }
    let asked = if identifier == 0 {
        String::new()
    } else {
        string::get(identifier)
    };
    let Some(folder) = container_for(&asked).and_then(|name| container_folder(&name)) else {
        return 0;
    };
    runtime::send(
        runtime::class_named("NSURL"),
        "fileURLWithPath:isDirectory:",
        &[string::hand_out(&folder), 1],
    )
}

/// The same for as long as the app lives, and from one start to the next.
extern "C" fn identity_token(_: Id, _: Sel) -> Id {
    let allowed = cloud_switch::documents() || (cloud_switch::on() && cloud_switch::entitlements().key_value);
    if allowed {
        counted::autorelease(data::make(TOKEN))
    } else {
        0
    }
}

extern "C" fn is_ubiquitous_item(_: Id, _: Sel, address: Id) -> bool {
    is_ubiquitous(&path_of(address))
}

/// Moving into or out of iCloud is moving the file.
extern "C" fn set_ubiquitous(this: Id, _: Sel, _flag: u8, from: Id, to: Id, error: *mut Id) -> bool {
    if !cloud_switch::on() {
        return fail(error, CANNOT_WRITE, OFFLINE);
    }
    let source = paths::host_path_string(&path_of(from));
    if to == 0 || !Path::new(&source).exists() {
        return fail(error, CANNOT_READ, "The file couldn't be opened.");
    }
    runtime::send(this, "moveItemAtURL:toURL:error:", &[from, to, error as usize]) & 0xFF != 0
}

/// A file in iCloud is already here, so there is nothing to fetch.
extern "C" fn start_downloading(_: Id, _: Sel, address: Id, error: *mut Id) -> bool {
    if !cloud_switch::on() {
        return fail(error, CANNOT_WRITE, OFFLINE);
    }
    is_ubiquitous(&path_of(address)) || fail(error, CANNOT_WRITE, "The item is not in iCloud.")
}

/// The only copy is this one, so it stays.
extern "C" fn evict(_: Id, _: Sel, address: Id, error: *mut Id) -> bool {
    if !cloud_switch::on() {
        return fail(error, CANNOT_WRITE, OFFLINE);
    }
    is_ubiquitous(&path_of(address)) || fail(error, UNSUPPORTED, "The item is not in iCloud.")
}
