//! `WKWebsiteDataStore` and its `WKHTTPCookieStore`.
//!
//! Used by `web_kit_settings`. Uses `super::helpers`, `core_data::{collections, string}`,
//! `services::extras`, `shared`, `loader`, and `apple_objects::runtime`.
//!
//! Main parts, in order: the data type names, `register`, the data stores, and the cookie store.
//!
//! No web engine stores anything, so there are never data records. Cookies the game puts into a
//! cookie store are kept until the app closes.

use super::helpers::{call_block_later, get_id, text_of, OBJECT_INSTANCE_SIZE};
use crate::apple::core_data::{collections, string};
use crate::apple::services::extras;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::loader::symbols::{leak, Registry};
use std::sync::OnceLock;

/// The website data types; each constant's value is its own name.
const DATA_TYPES: [&str; 10] = [
    "WKWebsiteDataTypeDiskCache",
    "WKWebsiteDataTypeMemoryCache",
    "WKWebsiteDataTypeFetchCache",
    "WKWebsiteDataTypeCookies",
    "WKWebsiteDataTypeSessionStorage",
    "WKWebsiteDataTypeLocalStorage",
    "WKWebsiteDataTypeWebSQLDatabases",
    "WKWebsiteDataTypeIndexedDBDatabases",
    "WKWebsiteDataTypeOfflineWebApplicationCache",
    "WKWebsiteDataTypeServiceWorkerRegistrations",
];

/// Registers the data type constants and both store classes.
pub(super) fn register(registry: &mut Registry) {
    for name in DATA_TYPES {
        registry.data(name, leak(string::make(name)) as *const Id as usize);
    }
    let store = define_class("WKWebsiteDataStore", "NSObject", OBJECT_INSTANCE_SIZE);
    class_methods(
        store,
        &[
            ("defaultDataStore", default_data_store as usize),
            ("nonPersistentDataStore", temporary_store as usize),
            ("allWebsiteDataTypes", all_types as usize),
        ],
    );
    methods(
        store,
        &[
            ("isPersistent", persistent as usize),
            ("httpCookieStore", cookie_store as usize),
            ("fetchDataRecordsOfTypes:completionHandler:", fetch_records as usize),
            (
                "removeDataOfTypes:modifiedSince:completionHandler:",
                remove_since as usize,
            ),
            (
                "removeDataOfTypes:forDataRecords:completionHandler:",
                remove_records as usize,
            ),
        ],
    );
    let cookies = define_class("WKHTTPCookieStore", "NSObject", OBJECT_INSTANCE_SIZE);
    methods(
        cookies,
        &[
            ("getAllCookies:", all_cookies as usize),
            ("setCookie:completionHandler:", set_cookie as usize),
            ("deleteCookie:completionHandler:", delete_cookie as usize),
            ("addObserver:", add_observer as usize),
            ("removeObserver:", remove_observer as usize),
        ],
    );
}

fn new_of(class: &str) -> Id {
    runtime::send(runtime::send(runtime::class_named(class), "alloc", &[]), "init", &[])
}

/// The one persistent store.
pub(super) fn default_store() -> Id {
    static STORE: OnceLock<Id> = OnceLock::new();
    *STORE.get_or_init(|| {
        let store = new_of("WKWebsiteDataStore");
        property_set(store, "persistent", 1);
        store
    })
}

extern "C" fn default_data_store(_: Class, _: Sel) -> Id {
    default_store()
}

extern "C" fn temporary_store(_: Class, _: Sel) -> Id {
    runtime::send(new_of("WKWebsiteDataStore"), "autorelease", &[])
}

extern "C" fn all_types(_: Class, _: Sel) -> Id {
    let names: Vec<Id> = DATA_TYPES.iter().map(|name| string::make(name)).collect();
    extras::set_from(&names)
}

extern "C" fn persistent(this: Id, _: Sel) -> bool {
    property_get(this, "persistent").unwrap_or(0) != 0
}

extern "C" fn cookie_store(this: Id, _: Sel) -> Id {
    match get_id(this, "cookieStore") {
        0 => {
            let made = new_of("WKHTTPCookieStore");
            property_set_object(this, "cookieStore", made);
            made
        }
        store => store,
    }
}

/// Answers later with an empty list: `void (^)(NSArray<WKWebsiteDataRecord *> *)`.
extern "C" fn fetch_records(_this: Id, _: Sel, _types: Id, handler: usize) {
    call_block_later(handler, [collections::array_from(&[]), 0, 0]);
}

/// Removing cookies empties the cookie store; `void (^)(void)` is called later.
fn remove(this: Id, types: Id, handler: usize) {
    let cookies = string::make("WKWebsiteDataTypeCookies");
    if types != 0 && runtime::send(types, "containsObject:", &[cookies]) & 0xFF != 0 {
        let store = cookie_store(this, runtime::sel("httpCookieStore"));
        property_set_object(store, "cookies", 0);
    }
    call_block_later(handler, [0, 0, 0]);
}

extern "C" fn remove_since(this: Id, _: Sel, types: Id, _since: Id, handler: usize) {
    remove(this, types, handler);
}

/// No records exist, so removing the given ones removes nothing.
extern "C" fn remove_records(_this: Id, _: Sel, _types: Id, _records: Id, handler: usize) {
    call_block_later(handler, [0, 0, 0]);
}

fn cookies_of(this: Id) -> Vec<Id> {
    collections::array_items(get_id(this, "cookies"))
}

/// What makes two cookies the same one: name, domain, and path.
fn identity(cookie: Id) -> [String; 3] {
    ["name", "domain", "path"].map(|part| text_of(runtime::send(cookie, part, &[])))
}

/// Stores the cookies, then tells the observers and the completion handler later.
fn keep_cookies(this: Id, cookies: &[Id], handler: usize) {
    property_set_object(this, "cookies", collections::array_from(cookies));
    for observer in collections::array_items(get_id(this, "observers")) {
        runtime::send(observer, "retain", &[]);
        super::helpers::later(move || {
            super::helpers::tell(observer, "cookiesDidChangeInCookieStore:", &[this]);
            runtime::send(observer, "release", &[]);
        });
    }
    call_block_later(handler, [0, 0, 0]);
}

extern "C" fn all_cookies(this: Id, _: Sel, handler: usize) {
    call_block_later(handler, [collections::array_from(&cookies_of(this)), 0, 0]);
}

extern "C" fn set_cookie(this: Id, _: Sel, cookie: Id, handler: usize) {
    let mut cookies = cookies_of(this);
    if cookie != 0 {
        let new = identity(cookie);
        cookies.retain(|&kept| identity(kept) != new);
        cookies.push(cookie);
    }
    keep_cookies(this, &cookies, handler);
}

extern "C" fn delete_cookie(this: Id, _: Sel, cookie: Id, handler: usize) {
    let gone = identity(cookie);
    let mut cookies = cookies_of(this);
    cookies.retain(|&kept| identity(kept) != gone);
    keep_cookies(this, &cookies, handler);
}

/// Observers stay listed (and held) until removed.
extern "C" fn add_observer(this: Id, _: Sel, observer: Id) {
    if observer == 0 {
        return;
    }
    let mut observers = collections::array_items(get_id(this, "observers"));
    observers.push(observer);
    property_set_object(this, "observers", collections::array_from(&observers));
}

extern "C" fn remove_observer(this: Id, _: Sel, observer: Id) {
    let mut observers = collections::array_items(get_id(this, "observers"));
    observers.retain(|&other| other != observer);
    property_set_object(this, "observers", collections::array_from(&observers));
}
