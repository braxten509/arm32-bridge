//! Foundation `NSHTTPCookie` and in-memory `NSHTTPCookieStorage` backing.
//!
//! Registered by `super::register` at startup so games and embedded SDKs can store cookies in
//! memory, parse `Set-Cookie` headers, and format outgoing `Cookie` headers offline.
//!
//! Uses `crate::apple::core_data::{collections, string}`, `crate::apple::services::extras`,
//! `crate::apple::shared::{counted, object, properties}`, and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: policy constants and global cookie list, `register`, matching
//! helpers, `NSHTTPCookie` methods, and `NSHTTPCookieStorage` methods.

use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, MutexGuard};

use super::cookie_lines::{domain_allows_origin, folder_of, parse_date, parse_set_cookie_line, separate_cookies};
use crate::apple::core_data::{collections, string};
use crate::apple::services::extras;
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{property_get, property_set_new};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

/// `NSHTTPCookieAcceptPolicyAlways`.
const ACCEPT_POLICY_ALWAYS: usize = 0;
/// `NSHTTPCookieAcceptPolicyNever`.
const ACCEPT_POLICY_NEVER: usize = 1;
/// `NSHTTPCookieAcceptPolicyOnlyFromMainDocumentDomain`.
const ACCEPT_POLICY_MAIN_DOMAIN: usize = 2;

type Jars = Option<HashMap<Id, Vec<Id>>>;

/// The cookies of every storage: the shared one's, and those private sessions keep to themselves.
static COOKIES: Mutex<Jars> = Mutex::new(None);
static COOKIE_POLICY: AtomicUsize = AtomicUsize::new(ACCEPT_POLICY_ALWAYS);

/// Registers `NSHTTPCookie`, `NSCachedURLResponse`, `NSURLProtocol`, and storage/cache methods.
pub(super) fn register() {
    register_cookie();
    register_cookie_storage_methods();
}

fn register_cookie() {
    let cookie = define_class("NSHTTPCookie", "NSObject", 8);
    class_methods(
        cookie,
        &[
            ("cookieWithProperties:", cookie_with_properties as usize),
            ("cookiesWithResponseHeaderFields:forURL:", cookies_from_headers as usize),
            ("requestHeaderFieldsWithCookies:", request_headers_for_cookies as usize),
        ],
    );
    methods(
        cookie,
        &[
            ("initWithProperties:", cookie_init_properties as usize),
            ("properties", cookie_properties as usize),
            ("version", cookie_version as usize),
            ("name", cookie_name as usize),
            ("value", cookie_value as usize),
            ("expiresDate", cookie_expires_date as usize),
            ("isSessionOnly", cookie_is_session_only as usize),
            ("domain", cookie_domain as usize),
            ("path", cookie_path as usize),
            ("isSecure", cookie_is_secure as usize),
            ("isHTTPOnly", cookie_is_http_only as usize),
            ("comment", cookie_comment as usize),
            ("commentURL", cookie_comment_url as usize),
            ("portList", cookie_port_list as usize),
            ("isEqual:", cookie_is_equal as usize),
            ("hash", cookie_hash as usize),
            ("description", cookie_description as usize),
        ],
    );
}

fn register_cookie_storage_methods() {
    let storage = runtime::class_named("NSHTTPCookieStorage");
    if storage == 0 {
        return;
    }
    methods(
        storage,
        &[
            ("cookies", storage_cookies as usize),
            ("cookiesForURL:", storage_cookies_for_url as usize),
            ("setCookie:", storage_set_cookie as usize),
            ("deleteCookie:", storage_delete_cookie as usize),
            (
                "setCookies:forURL:mainDocumentURL:",
                storage_set_cookies_for_url as usize,
            ),
            ("cookieAcceptPolicy", storage_accept_policy as usize),
            ("setCookieAcceptPolicy:", storage_set_accept_policy as usize),
            ("sortedCookiesUsingDescriptors:", storage_sorted_cookies as usize),
        ],
    );
}

fn cookie_property(this: Id, key: &str) -> Id {
    let map = property_get(this, "properties").unwrap_or(0) as Id;
    if map == 0 {
        0
    } else {
        collections::dictionary_named(map, key)
    }
}

fn cookie_identity(cookie: Id) -> (String, String, String) {
    (
        string::get(cookie_name(cookie, 0)),
        string::get(cookie_domain(cookie, 0)).to_ascii_lowercase(),
        string::get(cookie_path(cookie, 0)),
    )
}

fn cookie_is_host_only(cookie: Id) -> bool {
    let flag = cookie_property(cookie, "HostOnly");
    if flag != 0 {
        return string::get(flag).eq_ignore_ascii_case("true");
    }
    let raw = string::get(cookie_domain(cookie, 0));
    !raw.is_empty() && !raw.starts_with('.')
}

fn domain_matches(cookie: Id, request_host: &str) -> bool {
    let raw = string::get(cookie_domain(cookie, 0));
    let domain = raw.trim_start_matches('.').to_ascii_lowercase();
    let host = request_host.to_ascii_lowercase();
    if domain.is_empty() || host.is_empty() {
        return domain.is_empty() && host.is_empty();
    }
    if cookie_is_host_only(cookie) {
        host == domain
    } else {
        host == domain || (host.ends_with(&domain) && host.as_bytes()[host.len() - domain.len() - 1] == b'.')
    }
}

fn cookie_is_expired(cookie: Id, now: f64) -> bool {
    let expires = cookie_expires_date(cookie, 0);
    if expires == 0 {
        return false;
    }
    let selector = runtime::sel("timeIntervalSinceReferenceDate");
    let Some(imp) = runtime::imp_for(expires, selector) else {
        return false;
    };
    let function: extern "C" fn(Id, Sel) -> f64 = unsafe { std::mem::transmute(imp) };
    function(expires, selector) <= now
}

fn jars() -> MutexGuard<'static, Jars> {
    COOKIES.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn snapshot_cookies(storage: Id) -> Vec<Id> {
    let guard = jars();
    let list = guard
        .as_ref()
        .and_then(|jars| jars.get(&storage))
        .cloned()
        .unwrap_or_default();
    for &cookie in &list {
        if cookie != 0 {
            counted::keep(cookie);
        }
    }
    list
}

fn release_all(cookies: Vec<Id>) {
    for cookie in cookies {
        if cookie != 0 {
            counted::release(cookie);
        }
    }
}

fn path_matches(cookie_path: &str, request_path: &str) -> bool {
    if cookie_path.is_empty() || cookie_path == "/" {
        return true;
    }
    let path = if request_path.is_empty() { "/" } else { request_path };
    path == cookie_path
        || (path.starts_with(cookie_path) && (cookie_path.ends_with('/') || path.as_bytes()[cookie_path.len()] == b'/'))
}

pub(super) extern "C" fn cookie_with_properties(class: Class, selector: Sel, properties: Id) -> Id {
    let instance = cookie_init_properties(runtime::alloc_instance(class), selector, properties);
    if instance == 0 {
        0
    } else {
        counted::autorelease(instance)
    }
}

extern "C" fn cookie_init_properties(this: Id, _: Sel, properties: Id) -> Id {
    if properties == 0 {
        counted::release(this);
        return 0;
    }
    let name = collections::dictionary_named(properties, "Name");
    let value = collections::dictionary_named(properties, "Value");
    if name == 0 || value == 0 {
        counted::release(this);
        return 0;
    }
    let copied = runtime::send(properties, "mutableCopy", &[]);
    if collections::dictionary_named(copied, "Domain") == 0 {
        let origin = collections::dictionary_named(copied, "OriginURL");
        if origin != 0 {
            let host = if runtime::responds(origin, "host") {
                runtime::send(origin, "host", &[])
            } else {
                let parsed = runtime::send(runtime::class_named("NSURL"), "URLWithString:", &[origin]);
                if parsed == 0 {
                    0
                } else {
                    runtime::send(parsed, "host", &[])
                }
            };
            if host != 0 {
                runtime::send(copied, "setObject:forKey:", &[host, string::make("Domain")]);
            }
        }
    }
    if collections::dictionary_named(copied, "Path") == 0 {
        runtime::send(copied, "setObject:forKey:", &[string::make("/"), string::make("Path")]);
    }
    let raw_expires = collections::dictionary_named(copied, "Expires");
    if raw_expires != 0 && string::is_string(raw_expires) {
        if let Some(seconds) = parse_date(&string::get(raw_expires)) {
            runtime::send(
                copied,
                "setObject:forKey:",
                &[extras::date(seconds), string::hand_out("Expires")],
            );
        }
    } else if raw_expires == 0 {
        let max_age = collections::dictionary_named(copied, "Max-Age");
        if max_age != 0 {
            let parsed = if collections::is_number(max_age) {
                Some(collections::number_as_f64(max_age))
            } else if string::is_string(max_age) {
                string::get(max_age).trim().parse::<f64>().ok()
            } else {
                None
            };
            if let Some(seconds) = parsed {
                let end = extras::date(extras::now_since_2001() + seconds);
                runtime::send(copied, "setObject:forKey:", &[end, string::hand_out("Expires")]);
            }
        }
    }
    property_set_new(this, "properties", copied);
    this
}

extern "C" fn cookies_from_headers(_: Class, _: Sel, headers: Id, url: Id) -> Id {
    if headers == 0 {
        return collections::array_from(&[]);
    }
    let (host, path) = match url {
        0 => (String::new(), String::new()),
        url => (
            string::get(runtime::send(url, "host", &[])),
            string::get(runtime::send(url, "path", &[])),
        ),
    };
    let mut found = Vec::new();
    for (key, value) in collections::dictionary_pairs(headers) {
        if string::get(key).eq_ignore_ascii_case("set-cookie") {
            let header_text = string::get(value);
            let lines = separate_cookies(&header_text).into_iter();
            found.extend(lines.filter_map(|line| parse_set_cookie_line(line, &host, folder_of(&path))));
        }
    }
    collections::array_from(&found)
}

pub(super) extern "C" fn request_headers_for_cookies(_: Class, _: Sel, cookies: Id) -> Id {
    let parts: Vec<String> = collections::array_items(cookies)
        .into_iter()
        .map(|cookie| {
            format!(
                "{}={}",
                string::get(cookie_name(cookie, 0)),
                string::get(cookie_value(cookie, 0))
            )
        })
        .collect();
    if parts.is_empty() {
        collections::dictionary_from(&[])
    } else {
        collections::dictionary_from(&[(string::hand_out("Cookie"), string::hand_out(&parts.join("; ")))])
    }
}

extern "C" fn cookie_properties(this: Id, _: Sel) -> Id {
    property_get(this, "properties").unwrap_or(0) as Id
}

extern "C" fn cookie_version(this: Id, _: Sel) -> usize {
    let value = cookie_property(this, "Version");
    if value == 0 {
        0
    } else if collections::is_number(value) {
        collections::number_as_i64(value).max(0) as usize
    } else {
        string::get(value).parse::<usize>().unwrap_or(0)
    }
}

extern "C" fn cookie_name(this: Id, _: Sel) -> Id {
    cookie_property(this, "Name")
}

extern "C" fn cookie_value(this: Id, _: Sel) -> Id {
    cookie_property(this, "Value")
}

extern "C" fn cookie_expires_date(this: Id, _: Sel) -> Id {
    let explicit = cookie_property(this, "Expires");
    if explicit != 0 {
        return explicit;
    }
    let max_age = cookie_property(this, "Max-Age");
    if max_age != 0 {
        if let Ok(seconds) = string::get(max_age).parse::<f64>() {
            return extras::date(extras::now_since_2001() + seconds);
        }
    }
    0
}

extern "C" fn cookie_is_session_only(this: Id, selector: Sel) -> bool {
    let discard = cookie_property(this, "Discard");
    if discard != 0 && string::get(discard).eq_ignore_ascii_case("true") {
        return true;
    }
    cookie_expires_date(this, selector) == 0
}

extern "C" fn cookie_domain(this: Id, _: Sel) -> Id {
    let domain = cookie_property(this, "Domain");
    if domain == 0 {
        string::make("")
    } else {
        domain
    }
}

extern "C" fn cookie_path(this: Id, _: Sel) -> Id {
    let path = cookie_property(this, "Path");
    if path == 0 {
        string::make("/")
    } else {
        path
    }
}

extern "C" fn cookie_is_secure(this: Id, _: Sel) -> bool {
    let flag = cookie_property(this, "Secure");
    flag != 0 && !string::get(flag).eq_ignore_ascii_case("false")
}

extern "C" fn cookie_is_http_only(this: Id, _: Sel) -> bool {
    let flag = cookie_property(this, "HttpOnly");
    flag != 0 && !string::get(flag).eq_ignore_ascii_case("false")
}

extern "C" fn cookie_comment(this: Id, _: Sel) -> Id {
    cookie_property(this, "Comment")
}

extern "C" fn cookie_comment_url(this: Id, _: Sel) -> Id {
    cookie_property(this, "CommentURL")
}

extern "C" fn cookie_port_list(this: Id, _: Sel) -> Id {
    let ports = cookie_property(this, "Port");
    if ports == 0 {
        return 0;
    }
    let items: Vec<Id> = string::get(ports)
        .split(',')
        .filter_map(|token| token.trim().parse::<i64>().ok())
        .map(collections::number_int)
        .collect();
    if items.is_empty() {
        0
    } else {
        collections::array_from(&items)
    }
}

extern "C" fn cookie_is_equal(this: Id, _: Sel, other: Id) -> bool {
    if this == other {
        return true;
    }
    if other == 0 || !runtime::responds(other, "domain") || !runtime::responds(other, "name") {
        return false;
    }
    cookie_identity(this) == cookie_identity(other)
        && string::get(cookie_value(this, 0)) == string::get(cookie_value(other, 0))
}

extern "C" fn cookie_hash(this: Id, _: Sel) -> usize {
    string::cf_hash(cookie_value(this, 0)) as usize
}

extern "C" fn cookie_description(this: Id, _: Sel) -> Id {
    string::make(&format!(
        "<NSHTTPCookie name:\"{}\" value:\"{}\" domain:\"{}\" path:\"{}\">",
        string::get(cookie_name(this, 0)),
        string::get(cookie_value(this, 0)),
        string::get(cookie_domain(this, 0)),
        string::get(cookie_path(this, 0)),
    ))
}

extern "C" fn storage_cookies(this: Id, _: Sel) -> Id {
    let now = extras::now_since_2001();
    let list = snapshot_cookies(this);
    let live: Vec<Id> = list
        .iter()
        .copied()
        .filter(|&cookie| !cookie_is_expired(cookie, now))
        .collect();
    let result = collections::array_from(&live);
    release_all(list);
    result
}

pub(super) extern "C" fn storage_cookies_for_url(this: Id, _: Sel, url: Id) -> Id {
    if url == 0 {
        return collections::array_from(&[]);
    }
    let host = string::get(runtime::send(url, "host", &[]));
    let path = string::get(runtime::send(url, "path", &[]));
    let secure = string::get(runtime::send(url, "scheme", &[])).eq_ignore_ascii_case("https");
    let now = extras::now_since_2001();
    let list = snapshot_cookies(this);
    let matched: Vec<Id> = list
        .iter()
        .copied()
        .filter(|&cookie| {
            !cookie_is_expired(cookie, now)
                && domain_matches(cookie, &host)
                && path_matches(&string::get(cookie_path(cookie, 0)), &path)
                && (!cookie_is_secure(cookie, 0) || secure)
        })
        .collect();
    let result = collections::array_from(&matched);
    release_all(list);
    result
}

pub(super) extern "C" fn storage_set_cookie(this: Id, _: Sel, cookie: Id) {
    if cookie == 0 || COOKIE_POLICY.load(Ordering::Relaxed) == ACCEPT_POLICY_NEVER {
        return;
    }
    let expired = cookie_is_expired(cookie, extras::now_since_2001());
    let target = cookie_identity(cookie);
    let mut guard = jars();
    let jar = guard.get_or_insert_with(HashMap::new).entry(this).or_default();
    let mut removed = Vec::new();
    jar.retain(|&existing| {
        if cookie_identity(existing) == target {
            removed.push(existing);
            false
        } else {
            true
        }
    });
    if !expired {
        counted::keep(cookie);
        jar.push(cookie);
    }
    drop(guard);
    release_all(removed);
}

extern "C" fn storage_delete_cookie(this: Id, _: Sel, cookie: Id) {
    if cookie == 0 {
        return;
    }
    let target = cookie_identity(cookie);
    let mut guard = jars();
    let jar = guard.get_or_insert_with(HashMap::new).entry(this).or_default();
    let mut removed = Vec::new();
    jar.retain(|&existing| {
        if cookie_identity(existing) == target {
            removed.push(existing);
            false
        } else {
            true
        }
    });
    drop(guard);
    for old in removed {
        counted::release(old);
    }
}

extern "C" fn storage_set_cookies_for_url(this: Id, _: Sel, cookies: Id, url: Id, main_url: Id) {
    let policy = COOKIE_POLICY.load(Ordering::Relaxed);
    if policy == ACCEPT_POLICY_NEVER {
        return;
    }
    let origin_host = if url == 0 {
        String::new()
    } else {
        string::get(runtime::send(url, "host", &[]))
    };
    let main_host = if main_url == 0 {
        String::new()
    } else {
        string::get(runtime::send(main_url, "host", &[]))
    };
    if policy == ACCEPT_POLICY_MAIN_DOMAIN
        && !origin_host.is_empty()
        && !main_host.is_empty()
        && !domain_allows_origin(&main_host, &origin_host)
        && !domain_allows_origin(&origin_host, &main_host)
    {
        return;
    }
    for cookie in collections::array_items(cookies) {
        if cookie == 0 {
            continue;
        }
        let raw_domain = string::get(cookie_domain(cookie, 0));
        if !origin_host.is_empty() && !raw_domain.is_empty() && !domain_allows_origin(&raw_domain, &origin_host) {
            continue;
        }
        storage_set_cookie(this, 0, cookie);
    }
}

extern "C" fn storage_accept_policy(_this: Id, _: Sel) -> usize {
    COOKIE_POLICY.load(Ordering::Relaxed)
}

extern "C" fn storage_set_accept_policy(_this: Id, _: Sel, policy: usize) {
    COOKIE_POLICY.store(policy, Ordering::Relaxed);
}

extern "C" fn storage_sorted_cookies(this: Id, _: Sel, descriptors: Id) -> Id {
    let array = storage_cookies(this, 0);
    if descriptors == 0 {
        array
    } else {
        runtime::send(array, "sortedArrayUsingDescriptors:", &[descriptors])
    }
}

/// Drops every cookie kept for a private `NSHTTPCookieStorage` when its data store ends.
pub(super) fn forget_storage(storage: Id) {
    if storage == 0 {
        return;
    }
    let removed = jars().as_mut().and_then(|map| map.remove(&storage));
    if let Some(removed) = removed {
        release_all(removed);
    }
}
