//! `WKWebsiteDataStore` and its `WKHTTPCookieStore`, whose lasting cookies are kept in a file.
//!
//! Used by `web_kit_settings`. Uses `super::helpers`, `core_data::{collections, string}`,
//! `services::extras`, `shared`, `loader`, and `apple_objects::runtime`.
//!
//! Main parts, in order: the data type names, `register`, the data stores, records, and the cookie store.
//!
//! Cookies are the only website data there is: no web engine keeps caches or page storage.

mod records;

use super::helpers::{call_block_later, get_id, text_of, OBJECT_INSTANCE_SIZE};
use crate::apple::core_data::{collections, foundation, string};
use crate::apple::screens::web_pages;
use crate::apple::services::extras;
use crate::apple::shared::asking::ask;
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_new, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::loader::symbols::{leak, Registry};
use std::sync::atomic::{AtomicU64, Ordering};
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
    records::register(store);
    methods(
        store,
        &[
            ("isPersistent", persistent as usize),
            ("httpCookieStore", cookie_store as usize),
        ],
    );
    let cookies = define_class("WKHTTPCookieStore", "NSObject", OBJECT_INSTANCE_SIZE);
    methods(
        cookies,
        &[
            ("getAllCookies:", all_cookies as usize),
            ("_allCookies", cookies_now as usize),
            ("getCookiesForURL:completionHandler:", cookies_for_url as usize),
            ("setCookies:completionHandler:", set_cookies as usize),
            ("setCookiePolicy:completionHandler:", set_cookie_policy as usize),
            ("getCookiePolicy:", cookie_policy as usize),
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
        keep_in_file(store, "WebKitCookies");
        store
    })
}

extern "C" fn default_data_store(_: Class, _: Sel) -> Id {
    default_store()
}

extern "C" fn temporary_store(_: Class, _: Sel) -> Id {
    static NEXT_EPHEMERAL: AtomicU64 = AtomicU64::new(1);
    let store = new_of("WKWebsiteDataStore");
    let number = NEXT_EPHEMERAL.fetch_add(1, Ordering::Relaxed);
    let profile = format!("ephemeral-{}-{number}", std::process::id());
    property_set_new(store, "storeProfile", string::make(&profile));
    counted::track(store, end_temporary_store);
    counted::autorelease(store)
}

fn end_temporary_store(store: Id) {
    let profile = text_of(get_id(store, "storeProfile"));
    if !profile.is_empty() {
        web_pages::delete_profile(&profile);
    }
    let storage = get_id(store, "isolatedCookieStorage");
    if storage != 0 {
        crate::apple::media::web::forget_cookie_storage(storage);
    }
    runtime::object_finished(store);
}

/// The isolated `NSHTTPCookieStorage` belonging to `store`, creating it lazily.
///
/// Keeps `nonPersistentDataStore` and named identifier stores strictly separate from the
/// process-wide `NSHTTPCookieStorage.sharedHTTPCookieStorage`.
pub fn cookie_storage_of_store(store: Id) -> Id {
    if store == 0 {
        return 0;
    }
    let existing = get_id(store, "isolatedCookieStorage");
    if existing != 0 {
        return existing;
    }
    let made = new_of("NSHTTPCookieStorage");
    property_set_new(store, "isolatedCookieStorage", made);
    made
}

/// The Android WebView profile name for `store`: `""` for default, `"id-<uuid>"` for named
/// persistent stores, and `"ephemeral-<pid>-<n>"` for each non-persistent store.
pub fn profile_of_store(store: Id) -> String {
    if store == 0 {
        return String::new();
    }
    let stored = text_of(get_id(store, "storeProfile"));
    if !stored.is_empty() {
        return stored;
    }
    let identifier = get_id(store, "storeIdentifier");
    if identifier != 0 {
        let uuid = text_of(runtime::send(identifier, "UUIDString", &[])).to_ascii_lowercase();
        if !uuid.is_empty() {
            return format!("id-{uuid}");
        }
    }
    String::new()
}

extern "C" fn all_types(_: Class, _: Sel) -> Id {
    let names: Vec<Id> = DATA_TYPES.iter().map(|name| string::hand_out(name)).collect();
    extras::set_autoreleased(&names)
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

/// Gives a lasting data store the file its cookies are kept in, and reads them from it.
fn keep_in_file(data_store: Id, name: &str) {
    let store = cookie_store(data_store, 0);
    let path = format!("{}/Library/Cookies/{name}.plist", foundation::home());
    let held = string::make(&path);
    property_set_object(store, "cookieFile", held);
    runtime::send(held, "release", &[]);
    let saved = runtime::send(
        runtime::class_named("NSArray"),
        "arrayWithContentsOfFile:",
        &[get_id(store, "cookieFile")],
    );
    let cookies: Vec<Id> = collections::array_items(saved)
        .into_iter()
        .map(|properties| {
            let class = runtime::class_named("NSHTTPCookie");
            runtime::send(class, "cookieWithProperties:", &[properties])
        })
        .filter(|&cookie| cookie != 0 && !has_ended(cookie))
        .collect();
    let list = collections::array_from(&cookies);
    property_set_object(store, "cookies", list);
    runtime::send(list, "release", &[]);
}

fn has_ended(cookie: Id) -> bool {
    let date = runtime::send(cookie, "expiresDate", &[]);
    date != 0 && ask::<f64>(date, "timeIntervalSinceNow") <= 0.0
}

/// Writes the cookies that outlast the app; ones without an end date go when it does.
fn save(store: Id) {
    let file = get_id(store, "cookieFile");
    if file == 0 {
        return;
    }
    let path = text_of(file);
    if let Some(folder) = std::path::Path::new(&path).parent() {
        if let Err(problem) = std::fs::create_dir_all(folder) {
            crate::log!("web cookies can't be kept: {problem}");
            return;
        }
    }
    let lasting: Vec<Id> = cookies_of(store)
        .into_iter()
        .filter(|&cookie| runtime::send(cookie, "expiresDate", &[]) != 0 && !has_ended(cookie))
        .map(|cookie| runtime::send(cookie, "properties", &[]))
        .collect();
    let list = collections::array_from(&lasting);
    if runtime::send(list, "writeToFile:atomically:", &[file, 1]) & 0xFF == 0 {
        crate::log!("web cookies can't be written to {path}");
    }
    runtime::send(list, "release", &[]);
}

fn cookies_of(this: Id) -> Vec<Id> {
    collections::array_items(get_id(this, "cookies"))
        .into_iter()
        .filter(|&cookie| cookie != 0 && !has_ended(cookie))
        .collect()
}

/// What makes two cookies the same one: name, domain, and path.
fn identity(cookie: Id) -> [String; 3] {
    ["name", "domain", "path"].map(|part| text_of(runtime::send(cookie, part, &[])))
}

/// Stores the cookies, then tells the observers and the completion handler later.
fn keep_cookies(this: Id, cookies: &[Id], handler: usize) {
    let list = collections::array_from(cookies);
    property_set_object(this, "cookies", list);
    runtime::send(list, "release", &[]);
    save(this);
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
    let active = cookies_of(this);
    call_block_later(handler, [collections::array_from(&active), 0, 0]);
}

extern "C" fn set_cookie(this: Id, _: Sel, cookie: Id, handler: usize) {
    store_cookies(this, &[cookie], handler);
}

/// Adds cookies, replacing same ones; one that has ended takes the old away.
fn store_cookies(this: Id, new: &[Id], handler: usize) {
    let mut cookies = cookies_of(this);
    for &cookie in new.iter().filter(|&&cookie| cookie != 0) {
        let same = identity(cookie);
        cookies.retain(|&kept| identity(kept) != same);
        if !has_ended(cookie) && get_id(this, "cookiesRefused") == 0 {
            cookies.push(cookie);
        }
    }
    keep_cookies(this, &cookies, handler);
}

extern "C" fn set_cookies(this: Id, _: Sel, cookies: Id, handler: usize) {
    store_cookies(this, &collections::array_items(cookies), handler);
}

extern "C" fn cookies_now(this: Id, _: Sel) -> Id {
    let fresh: Vec<Id> = cookies_of(this)
        .into_iter()
        .filter(|&cookie| !has_ended(cookie))
        .collect();
    collections::array_autoreleased(&fresh)
}

extern "C" fn cookies_for_url(this: Id, _: Sel, url: Id, handler: usize) {
    let matching = crate::doors::screens::matching_cookies(this, url);
    call_block_later(handler, [collections::array_autoreleased(&matching), 0, 0]);
}

/// `WKCookiePolicyDisallow` is 1.
extern "C" fn set_cookie_policy(this: Id, _: Sel, policy: isize, handler: usize) {
    let refused = if policy == 1 { this } else { 0 };
    property_set(this, "cookiesRefused", refused as u64);
    call_block_later(handler, [0, 0, 0]);
}

extern "C" fn cookie_policy(this: Id, _: Sel, handler: usize) {
    let policy = usize::from(get_id(this, "cookiesRefused") != 0);
    call_block_later(handler, [policy, 0, 0]);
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
    property_set_new(this, "observers", collections::array_from(&observers));
}

extern "C" fn remove_observer(this: Id, _: Sel, observer: Id) {
    let mut observers = collections::array_items(get_id(this, "observers"));
    observers.retain(|&other| other != observer);
    property_set_new(this, "observers", collections::array_from(&observers));
}
