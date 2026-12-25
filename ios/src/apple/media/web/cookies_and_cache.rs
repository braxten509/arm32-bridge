//! Foundation `NSHTTPCookie` and in-memory `NSHTTPCookieStorage` backing.
//!
//! Registered by `super::register` at startup so games and embedded SDKs can store cookies in
//! memory, parse `Set-Cookie` headers, and format outgoing `Cookie` headers offline.
//!
//! Uses `crate::apple::core_data::{collections, string}`, `crate::apple::services::extras`,
//! `crate::apple::shared::{counted, object, properties}`, and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: policy constants and global cookie list, `register`, cookie parsing
//! helpers, `NSHTTPCookie` methods, and `NSHTTPCookieStorage` methods.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;

use crate::apple::core_data::{collections, string};
use crate::apple::services::extras;
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{property_get, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

/// `NSHTTPCookieAcceptPolicyAlways`.
const ACCEPT_POLICY_ALWAYS: usize = 0;
/// `NSHTTPCookieAcceptPolicyNever`.
const ACCEPT_POLICY_NEVER: usize = 1;
/// `NSHTTPCookieAcceptPolicyOnlyFromMainDocumentDomain`.
const ACCEPT_POLICY_MAIN_DOMAIN: usize = 2;

static COOKIES: Mutex<Vec<Id>> = Mutex::new(Vec::new());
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
        collections::dictionary_get(map, string::make(key))
    }
}

fn cookie_identity(cookie: Id) -> (String, String, String) {
    (
        string::get(cookie_name(cookie, 0)),
        string::get(cookie_domain(cookie, 0)).to_ascii_lowercase(),
        string::get(cookie_path(cookie, 0)),
    )
}

fn domain_allows_origin(cookie_domain: &str, origin_host: &str) -> bool {
    let domain = cookie_domain.trim_start_matches('.').to_ascii_lowercase();
    let host = origin_host.to_ascii_lowercase();
    if domain.is_empty() || host.is_empty() {
        return false;
    }
    if host == domain {
        return true;
    }
    if !domain.contains('.') {
        return false;
    }
    host.ends_with(&domain) && host.as_bytes()[host.len() - domain.len() - 1] == b'.'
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

fn snapshot_cookies() -> Vec<Id> {
    let guard = COOKIES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let list = guard.clone();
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

fn parse_set_cookie_line(line: &str, default_domain: &str, default_path: &str) -> Option<Id> {
    let mut parts = line.split(';');
    let first = parts.next()?.trim();
    let (raw_name, raw_value) = first.split_once('=')?;
    let name = raw_name.trim();
    if name.is_empty() {
        return None;
    }
    let value = raw_value.trim();
    let mut domain = default_domain.to_ascii_lowercase();
    let mut explicit_domain = false;
    let mut path = default_path.to_string();
    let mut secure = false;
    let mut http_only = false;
    let mut max_age: Option<f64> = None;
    for attribute in parts {
        let trimmed = attribute.trim();
        if trimmed.is_empty() {
            continue;
        }
        match trimmed.split_once('=') {
            Some((key, entry_value)) => match key.trim().to_ascii_lowercase().as_str() {
                "domain" if !entry_value.trim().is_empty() => {
                    let candidate = entry_value.trim().to_ascii_lowercase();
                    if !default_domain.is_empty() && !domain_allows_origin(&candidate, default_domain) {
                        return None;
                    }
                    domain = if candidate.starts_with('.') {
                        candidate
                    } else {
                        format!(".{candidate}")
                    };
                    explicit_domain = true;
                }
                "path" if !entry_value.trim().is_empty() => path = entry_value.trim().to_string(),
                "max-age" => max_age = entry_value.trim().parse::<f64>().ok(),
                _ => {}
            },
            None => match trimmed.to_ascii_lowercase().as_str() {
                "secure" => secure = true,
                "httponly" => http_only = true,
                _ => {}
            },
        }
    }
    let mut pairs = vec![
        (string::make("Name"), string::make(name)),
        (string::make("Value"), string::make(value)),
        (string::make("Domain"), string::make(&domain)),
        (string::make("Path"), string::make(&path)),
        (
            string::make("HostOnly"),
            string::make(if explicit_domain { "FALSE" } else { "TRUE" }),
        ),
    ];
    if secure {
        pairs.push((string::make("Secure"), string::make("TRUE")));
    }
    if http_only {
        pairs.push((string::make("HttpOnly"), string::make("TRUE")));
    }
    if let Some(seconds) = max_age {
        pairs.push((
            string::make("Expires"),
            extras::date(extras::now_since_2001() + seconds),
        ));
    }
    let map = collections::dictionary_from(&pairs);
    Some(cookie_with_properties(runtime::class_named("NSHTTPCookie"), 0, map))
}

extern "C" fn cookie_with_properties(class: Class, selector: Sel, properties: Id) -> Id {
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
    let name = collections::dictionary_get(properties, string::make("Name"));
    let value = collections::dictionary_get(properties, string::make("Value"));
    if name == 0 || value == 0 {
        counted::release(this);
        return 0;
    }
    let copied = runtime::send(properties, "mutableCopy", &[]);
    if collections::dictionary_get(copied, string::make("Domain")) == 0 {
        let origin = collections::dictionary_get(copied, string::make("OriginURL"));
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
    if collections::dictionary_get(copied, string::make("Path")) == 0 {
        runtime::send(copied, "setObject:forKey:", &[string::make("/"), string::make("Path")]);
    }
    property_set_object(this, "properties", copied);
    this
}

extern "C" fn cookies_from_headers(_: Class, _: Sel, headers: Id, url: Id) -> Id {
    if headers == 0 {
        return collections::array_from(&[]);
    }
    let default_domain = if url == 0 {
        String::new()
    } else {
        string::get(runtime::send(url, "host", &[]))
    };
    let default_path = if url == 0 {
        "/".to_string()
    } else {
        let raw = string::get(runtime::send(url, "path", &[]));
        if raw.is_empty() {
            "/".to_string()
        } else {
            raw
        }
    };
    let mut found = Vec::new();
    for (key, value) in collections::dictionary_pairs(headers) {
        if string::get(key).eq_ignore_ascii_case("set-cookie") {
            let header_text = string::get(value);
            if let Some(cookie) = parse_set_cookie_line(&header_text, &default_domain, &default_path) {
                found.push(cookie);
            }
        }
    }
    collections::array_from(&found)
}

extern "C" fn request_headers_for_cookies(_: Class, _: Sel, cookies: Id) -> Id {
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
        collections::dictionary_from(&[(string::make("Cookie"), string::make(&parts.join("; ")))])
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

extern "C" fn storage_cookies(_this: Id, _: Sel) -> Id {
    let now = extras::now_since_2001();
    let list = snapshot_cookies();
    let live: Vec<Id> = list
        .iter()
        .copied()
        .filter(|&cookie| !cookie_is_expired(cookie, now))
        .collect();
    let result = collections::array_from(&live);
    release_all(list);
    result
}

extern "C" fn storage_cookies_for_url(_this: Id, _: Sel, url: Id) -> Id {
    if url == 0 {
        return collections::array_from(&[]);
    }
    let host = string::get(runtime::send(url, "host", &[]));
    let path = string::get(runtime::send(url, "path", &[]));
    let secure = string::get(runtime::send(url, "scheme", &[])).eq_ignore_ascii_case("https");
    let now = extras::now_since_2001();
    let list = snapshot_cookies();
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

extern "C" fn storage_set_cookie(_this: Id, _: Sel, cookie: Id) {
    if cookie == 0 || COOKIE_POLICY.load(Ordering::Relaxed) == ACCEPT_POLICY_NEVER {
        return;
    }
    let expired = cookie_is_expired(cookie, extras::now_since_2001());
    let target = cookie_identity(cookie);
    let mut guard = COOKIES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let mut removed = Vec::new();
    guard.retain(|&existing| {
        if cookie_identity(existing) == target {
            removed.push(existing);
            false
        } else {
            true
        }
    });
    if !expired {
        counted::keep(cookie);
        guard.push(cookie);
    }
    drop(guard);
    release_all(removed);
}

extern "C" fn storage_delete_cookie(_this: Id, _: Sel, cookie: Id) {
    if cookie == 0 {
        return;
    }
    let target = cookie_identity(cookie);
    let mut guard = COOKIES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let mut removed = Vec::new();
    guard.retain(|&existing| {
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
