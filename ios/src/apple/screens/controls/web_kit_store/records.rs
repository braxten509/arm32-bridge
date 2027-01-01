//! Website data records (one for each site with cookies), removing them, and data stores by identifier.
//!
//! Used by `super` for registration. Uses the cookie store, `core_data::{collections, string}` and
//! `services::extras`.
//!
//! Main parts, in order: `register`, records, removing, and named stores.

use std::collections::BTreeMap;
use std::sync::Mutex;

use super::{cookie_store, cookies_of, keep_cookies, keep_in_file, new_of, DATA_TYPES};
use crate::apple::core_data::{collections, foundation, string};
use crate::apple::screens::controls::helpers::{
    call_block_later, call_block_later_releasing, get_id, text_of, OBJECT_INSTANCE_SIZE,
};
use crate::apple::screens::web_pages;
use crate::apple::services::extras;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{property_set, property_set_new, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::apple_system::mach::{block_copy, block_release, BlockHeader};

const COOKIES: &str = "WKWebsiteDataTypeCookies";
/// The data stores made for an identifier, by its text.
static NAMED: Mutex<BTreeMap<String, Id>> = Mutex::new(BTreeMap::new());

pub(super) fn register(store: Class) {
    methods(
        store,
        &[
            ("fetchDataRecordsOfTypes:completionHandler:", fetch_records as usize),
            (
                "removeDataOfTypes:modifiedSince:completionHandler:",
                remove_since as usize,
            ),
            (
                "removeDataOfTypes:forDataRecords:completionHandler:",
                remove_records as usize,
            ),
            ("identifier", identifier as usize),
        ],
    );
    class_methods(
        store,
        &[
            ("dataStoreForIdentifier:", for_identifier as usize),
            ("removeDataStoreForIdentifier:completionHandler:", remove_store as usize),
            ("fetchAllDataStoreIdentifiers:", all_identifiers as usize),
        ],
    );
    let record = define_class("WKWebsiteDataRecord", "NSObject", OBJECT_INSTANCE_SIZE);
    methods(
        record,
        &[
            ("displayName", record_name as usize),
            ("dataTypes", record_types as usize),
        ],
    );
}

/// The site a cookie belongs to: its domain without the leading dot.
fn site_of(cookie: Id) -> String {
    let domain = text_of(runtime::send(cookie, "domain", &[]));
    domain.trim_start_matches('.').to_ascii_lowercase()
}

fn wants_cookies(types: Id) -> bool {
    types != 0 && runtime::send(types, "containsObject:", &[string::hand_out(COOKIES)]) & 0xFF != 0
}

extern "C" fn fetch_records(this: Id, _: Sel, types: Id, handler: usize) {
    let mut records = Vec::new();
    if wants_cookies(types) {
        let store = cookie_store(this, 0);
        let mut sites: Vec<String> = cookies_of(store).into_iter().map(site_of).collect();
        sites.sort();
        sites.dedup();
        for site in sites {
            let record = crate::apple::shared::counted::autorelease(new_of("WKWebsiteDataRecord"));
            let held = string::make(&site);
            property_set_object(record, "displayName", held);
            runtime::send(held, "release", &[]);
            records.push(record);
        }
    }
    call_block_later(handler, [collections::array_autoreleased(&records), 0, 0]);
}

/// Takes away the cookies of the sites `gone` picks, then answers.
fn remove_where(this: Id, types: Id, handler: usize, gone: impl Fn(Id) -> bool) {
    if wants_cookies(types) {
        let store = cookie_store(this, 0);
        let kept: Vec<Id> = cookies_of(store).into_iter().filter(|&cookie| !gone(cookie)).collect();
        keep_cookies(store, &kept, handler);
    } else {
        call_block_later(handler, [0, 0, 0]);
    }
}

/// Cookies keep no time they were written, so all of them count as changed since any date.
extern "C" fn remove_since(this: Id, _: Sel, types: Id, _since: Id, handler: usize) {
    remove_where(this, types, handler, |_| true);
}

extern "C" fn remove_records(this: Id, _: Sel, types: Id, records: Id, handler: usize) {
    let sites: Vec<String> = collections::array_items(records)
        .into_iter()
        .map(|record| text_of(get_id(record, "displayName")))
        .collect();
    remove_where(this, types, handler, |cookie| sites.contains(&site_of(cookie)));
}

extern "C" fn record_name(this: Id, _: Sel) -> Id {
    get_id(this, "displayName")
}

extern "C" fn record_types(_: Id, _: Sel) -> Id {
    debug_assert!(DATA_TYPES.contains(&COOKIES));
    extras::set_autoreleased(&[string::hand_out(COOKIES)])
}

extern "C" fn identifier(this: Id, _: Sel) -> Id {
    get_id(this, "storeIdentifier")
}

fn name_of(identifier: Id) -> String {
    text_of(runtime::send(identifier, "UUIDString", &[]))
}

extern "C" fn for_identifier(_: Class, _: Sel, identifier: Id) -> Id {
    let name = name_of(identifier);
    if let Some(&known) = NAMED.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).get(&name) {
        return known;
    }
    let store = new_of("WKWebsiteDataStore");
    property_set(store, "persistent", 1);
    property_set_object(store, "storeIdentifier", identifier);
    property_set_new(
        store,
        "storeProfile",
        string::make(&format!("id-{}", name.to_ascii_lowercase())),
    );
    keep_in_file(store, &format!("WebKitCookies-{name}"));
    *NAMED
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .entry(name)
        .or_insert(store)
}

fn folder() -> String {
    format!("{}/Library/Cookies", foundation::home())
}

extern "C" fn remove_store(_: Class, _: Sel, identifier: Id, handler: usize) {
    let name = name_of(identifier);
    let removed = NAMED
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .remove(&name);
    if let Some(store) = removed {
        let storage = get_id(store, "isolatedCookieStorage");
        if storage != 0 {
            crate::apple::media::web::forget_cookie_storage(storage);
        }
    }
    let path = format!("{}/WebKitCookies-{name}.plist", folder());
    if let Err(problem) = std::fs::remove_file(path) {
        if problem.kind() != std::io::ErrorKind::NotFound {
            crate::log!("a web data store can't be removed: {problem}");
        }
    }
    let block = if handler == 0 {
        0
    } else {
        block_copy(handler as *mut BlockHeader) as usize
    };
    let profile = format!("id-{}", name.to_ascii_lowercase());
    web_pages::delete_profile_with_result(&profile, move |outcome| {
        if block == 0 {
            return;
        }
        match outcome {
            Ok(()) => call_block_later(block, [0, 0, 0]),
            Err(reason) => {
                let text = if reason.is_empty() {
                    "The website data store profile is currently in use and will be removed on next launch."
                } else {
                    reason.as_str()
                };
                let error = extras::error("WKErrorDomain", 1, text);
                call_block_later_releasing(block, [error, 0, 0], vec![error]);
            }
        }
        block_release(block as *mut BlockHeader);
    });
}

/// Every identifier that has a store open or a cookie file.
extern "C" fn all_identifiers(_: Class, _: Sel, handler: usize) {
    let mut names: Vec<String> = NAMED
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .keys()
        .cloned()
        .collect();
    for entry in std::fs::read_dir(folder()).into_iter().flatten().flatten() {
        let file = entry.file_name().to_string_lossy().into_owned();
        if let Some(name) = file
            .strip_prefix("WebKitCookies-")
            .and_then(|rest| rest.strip_suffix(".plist"))
        {
            names.push(name.to_string());
        }
    }
    names.sort();
    names.dedup();
    let uuids: Vec<Id> = names
        .into_iter()
        .map(|name| {
            let uuid = runtime::send(runtime::class_named("NSUUID"), "alloc", &[]);
            let uuid = runtime::send(uuid, "initWithUUIDString:", &[string::hand_out(&name)]);
            crate::apple::shared::counted::autorelease(uuid)
        })
        .collect();
    call_block_later(handler, [collections::array_autoreleased(&uuids), 0, 0]);
}
