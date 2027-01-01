//! Cookies between the app's stores and the phone's web viewer.
//!
//! Used by both kinds of web view: `lines_for` before a page loads and `cookies_from` after it has.
//! Uses `NSHTTPCookie` through `apple_objects::runtime` and `super::schemes` for own-scheme cookies.
//!
//! Main parts, in order: a cookie as the viewer takes it, cookies that are gone, and those of a page.

use std::collections::BTreeMap;
use std::sync::Mutex;

use super::schemes;
use crate::apple::core_data::{collections, string};
use crate::apple::shared::asking::ask;
use crate::apple_objects::runtime::{self, Id};

/// What the viewer has per profile: `(profile, address, name) -> attribute tail`.
static KNOWN: Mutex<BTreeMap<(String, String, String), String>> = Mutex::new(BTreeMap::new());

fn part(cookie: Id, name: &str) -> String {
    string::get(runtime::send(cookie, name, &[]))
}

fn flag(cookie: Id, name: &str) -> bool {
    runtime::send(cookie, name, &[]) & 0xFF != 0
}

/// The address a cookie is kept under, and the end of its line: domain, path and flags.
fn place(cookie: Id) -> (String, String) {
    let domain = part(cookie, "domain");
    let host = domain.trim_start_matches('.');
    let secure = flag(cookie, "isSecure");
    let path = match part(cookie, "path") {
        path if path.is_empty() => "/".to_string(),
        path => path,
    };
    let scheme = if secure { "https" } else { "http" };
    let mut end = format!("; Path={path}");
    if domain.starts_with('.') {
        end.push_str(&format!("; Domain={domain}"));
    }
    if secure {
        end.push_str("; Secure");
    }
    if flag(cookie, "isHTTPOnly") {
        end.push_str("; HttpOnly");
    }
    (format!("{scheme}://{host}{path}"), end)
}

/// Seconds from now until a cookie ends; nothing for one that lasts as long as the app runs.
fn seconds_left(cookie: Id) -> Option<i64> {
    match runtime::send(cookie, "expiresDate", &[]) {
        0 => None,
        ends => Some(ask::<f64>(ends, "timeIntervalSinceNow") as i64),
    }
}

/// The lines that give the viewer exactly these cookies of a store: address and `Set-Cookie` line.
///
/// Tracks per-profile cookies so separate `WKWebsiteDataStore` profiles do not overwrite each other.
pub fn lines_for(cookies: &[Id], profile: &str, private: bool) -> Vec<(String, String)> {
    let mut lasting = KNOWN.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let profile_key = profile.to_string();
    let mut left: BTreeMap<(String, String), String> = if private {
        BTreeMap::new()
    } else {
        let mut extracted = BTreeMap::new();
        lasting.retain(|(stored_profile, address, name), end| {
            if stored_profile == &profile_key {
                extracted.insert((address.clone(), name.clone()), end.clone());
                false
            } else {
                true
            }
        });
        extracted
    };
    let mut lines = Vec::new();
    for &cookie in cookies {
        let (address, end) = place(cookie);
        let name = part(cookie, "name");
        let lasts = seconds_left(cookie).map_or(String::new(), |seconds| format!("; Max-Age={seconds}"));
        let line = format!("{name}={}{end}{lasts}", part(cookie, "value"));
        lines.push((address.clone(), line));
        left.remove(&(address.clone(), name.clone()));
        if !private {
            lasting.insert((profile_key.clone(), address, name), end);
        }
    }
    let gone = left
        .into_iter()
        .map(|((address, name), end)| (address, format!("{name}={end}; Max-Age=0")));
    // First, so that a cookie that only moved stays.
    gone.chain(lines).collect()
}

/// Drops remembered cookie state when a website data store profile is deleted.
pub fn forget_profile(profile: &str) {
    let mut known = KNOWN.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    known.retain(|(stored_profile, _, _), _| stored_profile != profile);
}

/// The `NSHTTPCookie`s of `Set-Cookie` lines the viewer has for an address.
///
/// Translates virtual `.gamebridge.invalid` addresses and `Domain=` attributes back to own schemes.
pub fn cookies_from(profile: &str, raw_address: &str, lines: &[&str]) -> Vec<Id> {
    let address = schemes::from_virtual(raw_address);
    let class = runtime::class_named("NSHTTPCookie");
    let url = runtime::send(
        runtime::class_named("NSURL"),
        "URLWithString:",
        &[string::hand_out(&address)],
    );
    let mut found = Vec::new();
    for line in lines {
        let translated = schemes::translate_cookie_inbound(raw_address, line);
        let fields = collections::dictionary_from(&[(string::hand_out("Set-Cookie"), string::hand_out(&translated))]);
        let made = runtime::send(class, "cookiesWithResponseHeaderFields:forURL:", &[fields, url]);
        found.extend(collections::array_items(made));
        crate::apple::shared::counted::release(fields);
    }
    let mut known = KNOWN.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    for &cookie in &found {
        let (cookie_address, end) = place(cookie);
        known.insert((profile.to_string(), cookie_address, part(cookie, "name")), end);
    }
    found
}
