//! What a web view sends with a request (its browser name and cookies) and keeps from the answer.
//!
//! Used by `super::{loading, downloads, pages}`. Uses the cookie store of the view's website data store and
//! `NSHTTPCookie`'s own parsing.
//!
//! Main parts, in order: preparing a request, matching cookies and keeping new ones.

use crate::apple::core_data::{collections, string};
use crate::apple_objects::runtime::{self, Id};

/// The cookie store behind a view's website data store.
fn store_of(view: Id) -> Id {
    let configuration = runtime::send(view, "configuration", &[]);
    let data = runtime::send(configuration, "websiteDataStore", &[]);
    runtime::send(data, "httpCookieStore", &[])
}

/// A copy of `request` with the view's browser name and the cookies its store has for the address.
pub(super) fn prepared_request(view: Id, request: Id) -> Id {
    let copy = runtime::send(request, "mutableCopy", &[]);
    let copy = crate::apple::shared::counted::autorelease(copy);
    let set = |name: &str, value: Id| {
        runtime::send(copy, "setValue:forHTTPHeaderField:", &[value, super::text(name)]);
    };
    let header = |name: &str| runtime::send(copy, "valueForHTTPHeaderField:", &[super::text(name)]);
    if header("User-Agent") == 0 {
        set("User-Agent", runtime::send(view, "_userAgent", &[]));
    }
    let url = runtime::send(copy, "URL", &[]);
    let refused = super::content_rules::judge(view, &super::address_of(url), "document").without_cookies;
    let handles = !refused && runtime::send(copy, "HTTPShouldHandleCookies", &[]) & 0xFF != 0;
    if handles && header("Cookie") == 0 {
        let matching = matching_cookies(store_of(view), url);
        if !matching.is_empty() {
            let list = collections::array_autoreleased(&matching);
            let fields = runtime::send(
                runtime::class_named("NSHTTPCookie"),
                "requestHeaderFieldsWithCookies:",
                &[list],
            );
            let value = collections::dictionary_get(fields, super::text("Cookie"));
            if value != 0 {
                set("Cookie", value);
            }
        }
    }
    copy
}

/// The store's cookies a request for `url` carries: the domain and path match and they have not ended.
pub(super) fn matching_cookies(store: Id, url: Id) -> Vec<Id> {
    let host = string::get(runtime::send(url, "host", &[])).to_ascii_lowercase();
    let path = string::get(runtime::send(url, "path", &[]));
    let path = if path.is_empty() { "/".to_string() } else { path };
    let secure = string::get(runtime::send(url, "scheme", &[])).eq_ignore_ascii_case("https");
    collections::array_items(runtime::send(store, "_allCookies", &[]))
        .into_iter()
        .filter(|&cookie| {
            let domain = string::get(runtime::send(cookie, "domain", &[])).to_ascii_lowercase();
            let domain_fits = match domain.strip_prefix('.') {
                Some(parent) => host == parent || host.ends_with(&domain),
                None => host == domain,
            };
            let under = string::get(runtime::send(cookie, "path", &[]));
            let path_fits = path == under
                || (path.starts_with(&under) && (under.ends_with('/') || path[under.len()..].starts_with('/')));
            let secure_fits = secure || runtime::send(cookie, "isSecure", &[]) & 0xFF == 0;
            domain_fits && path_fits && secure_fits
        })
        .collect()
}

/// Every cookie of the view's store.
pub(super) fn all(view: Id) -> Vec<Id> {
    collections::array_items(runtime::send(store_of(view), "_allCookies", &[]))
}

/// Puts cookies into the view's store, unless it has just these already.
pub(super) fn keep(view: Id, cookies: &[Id]) {
    let text = |cookie: Id, part: &str| string::get(runtime::send(cookie, part, &[]));
    let same = |one: Id, other: Id| {
        ["name", "domain", "path", "value"]
            .iter()
            .all(|part| text(one, part) == text(other, part))
    };
    let known = all(view);
    let store = store_of(view);
    for &cookie in cookies {
        if !known.iter().any(|&other| same(other, cookie)) {
            runtime::send(store, "setCookie:completionHandler:", &[cookie, 0]);
        }
    }
}

/// Puts the cookies a server set into the view's store.
pub(super) fn keep_from_response(view: Id, response: Id) {
    if !runtime::responds(response, "allHeaderFields") {
        return;
    }
    let cookies = runtime::send(
        runtime::class_named("NSHTTPCookie"),
        "cookiesWithResponseHeaderFields:forURL:",
        &[
            runtime::send(response, "allHeaderFields", &[]),
            runtime::send(response, "URL", &[]),
        ],
    );
    let store = store_of(view);
    for cookie in collections::array_items(cookies) {
        runtime::send(store, "setCookie:completionHandler:", &[cookie, 0]);
    }
}
