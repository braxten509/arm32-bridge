//! `NSURLRequest` and `NSMutableURLRequest` stand-in implementations.
//!
//! Used by `super::register` and `super::connection` (which reads the request URL when logging
//! refused offline calls). Uses `crate::apple::shared::{object, properties, stubs}`,
//! `crate::apple_objects::runtime`, and `crate::fw::{collections, string}`.
//!
//! Main parts, in order: default timeout constant, `register`, `request_url`, macro-defined
//! properties, and private request initializer, copy, and HTTP header handlers.

use crate::apple::core_data::collections;
use crate::apple::core_data::string;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{define_property, property_get, property_set};
use crate::apple::shared::stubs::ignore_bool;
use crate::apple_objects::runtime::{self, Class, Id, Sel};

const DEFAULT_TIMEOUT_SECONDS: f64 = 60.0;

/// Registers `NSURLRequest` and `NSMutableURLRequest` and their accessors and mutators.
pub(super) fn register() {
    let request = define_class("NSURLRequest", "NSObject", 8);
    let mutable = define_class("NSMutableURLRequest", "NSURLRequest", 8);
    class_methods(
        request,
        &[
            ("requestWithURL:", request_with_url as usize),
            (
                "requestWithURL:cachePolicy:timeoutInterval:",
                request_with_url_policy as usize,
            ),
        ],
    );
    methods(
        request,
        &[
            ("initWithURL:", request_init_with_url as usize),
            (
                "initWithURL:cachePolicy:timeoutInterval:",
                request_init_with_url_policy as usize,
            ),
            ("URL", request_url as usize),
            ("HTTPMethod", request_method as usize),
            ("HTTPBody", request_body as usize),
            ("allHTTPHeaderFields", request_all_headers as usize),
            ("valueForHTTPHeaderField:", request_header as usize),
            ("timeoutInterval", request_timeout as usize),
            ("cachePolicy", request_cache_policy as usize),
            ("mainDocumentURL", request_main_document_url as usize),
            ("mutableCopyWithZone:", request_mutable_copy as usize),
            ("HTTPShouldUsePipelining", request_pipelining as usize),
        ],
    );
    methods(
        mutable,
        &[
            ("copyWithZone:", request_copy as usize),
            ("setURL:", request_set_url as usize),
            ("setHTTPMethod:", request_set_method as usize),
            ("setHTTPBody:", request_set_body as usize),
            ("setValue:forHTTPHeaderField:", request_set_header as usize),
            ("addValue:forHTTPHeaderField:", request_add_header as usize),
            ("setAllHTTPHeaderFields:", request_set_all_headers as usize),
            ("setCachePolicy:", request_set_cache_policy as usize),
            ("setTimeoutInterval:", request_set_timeout as usize),
            ("setMainDocumentURL:", request_set_main_document_url as usize),
            ("setHTTPShouldHandleCookies:", ignore_bool as usize),
            ("setHTTPShouldUsePipelining:", request_set_pipelining as usize),
        ],
    );
}

pub(super) extern "C" fn request_url(this: Id, _selector: Sel) -> Id {
    property_get(this, "url").unwrap_or(0) as Id
}

define_property!(request_body, request_set_body, "body", copy, 0);
define_property!(
    request_main_document_url,
    request_set_main_document_url,
    "mainDocumentURL",
    copy,
    0
);
define_property!(
    request_timeout,
    request_set_timeout,
    "timeout",
    f64,
    DEFAULT_TIMEOUT_SECONDS
);
define_property!(request_pipelining, request_set_pipelining, "pipelining", bool, false);

extern "C" fn request_with_url(class: Class, _selector: Sel, url: Id) -> Id {
    let object = runtime::alloc_instance(class);
    property_set(object, "url", url as u64);
    object
}

extern "C" fn request_with_url_policy(class: Class, selector: Sel, url: Id, _policy: usize, _timeout: f64) -> Id {
    request_with_url(class, selector, url)
}

extern "C" fn request_init_with_url(this: Id, _selector: Sel, url: Id) -> Id {
    property_set(this, "url", url as u64);
    this
}

extern "C" fn request_init_with_url_policy(this: Id, selector: Sel, url: Id, _policy: usize, _timeout: f64) -> Id {
    request_init_with_url(this, selector, url)
}

extern "C" fn request_set_url(this: Id, _selector: Sel, url: Id) {
    property_set(this, "url", url as u64);
}

/// Copies a request into a separate instance so later mutations do not alter the copy.
fn copy_request(this: Id, class_name: &str) -> Id {
    let object = runtime::alloc_instance(runtime::class_named(class_name));
    for key in [
        "url",
        "method",
        "body",
        "headers",
        "timeout",
        "cachePolicy",
        "mainDocumentURL",
    ] {
        if let Some(value) = property_get(this, key) {
            property_set(object, key, value);
        }
    }
    object
}

extern "C" fn request_copy(this: Id, _selector: Sel, _zone: usize) -> Id {
    copy_request(this, "NSURLRequest")
}

extern "C" fn request_mutable_copy(this: Id, _selector: Sel, _zone: usize) -> Id {
    copy_request(this, "NSMutableURLRequest")
}

extern "C" fn request_cache_policy(this: Id, _selector: Sel) -> usize {
    property_get(this, "cachePolicy").unwrap_or(0) as usize
}

extern "C" fn request_set_cache_policy(this: Id, _selector: Sel, policy: usize) {
    property_set(this, "cachePolicy", policy as u64);
}

/// Reads stored HTTP headers; header names are matched without regard to case.
fn headers(this: Id) -> Vec<(String, Id)> {
    let dictionary = property_get(this, "headers").unwrap_or(0) as Id;
    collections::dictionary_pairs(dictionary)
        .into_iter()
        .map(|(key, value)| (string::get(key), value))
        .collect()
}

fn set_headers(this: Id, list: &[(String, Id)]) {
    let pairs: Vec<(Id, Id)> = list.iter().map(|(key, value)| (string::make(key), *value)).collect();
    property_set(this, "headers", collections::dictionary_from(&pairs) as u64);
}

extern "C" fn request_all_headers(this: Id, _selector: Sel) -> Id {
    property_get(this, "headers").unwrap_or(0) as Id
}

extern "C" fn request_set_all_headers(this: Id, _selector: Sel, fields: Id) {
    let list: Vec<(String, Id)> = collections::dictionary_pairs(fields)
        .into_iter()
        .map(|(key, value)| (string::get(key), value))
        .collect();
    set_headers(this, &list);
}

extern "C" fn request_header(this: Id, _selector: Sel, name: Id) -> Id {
    let name = string::get(name);
    headers(this)
        .into_iter()
        .find(|(key, _)| key.eq_ignore_ascii_case(&name))
        .map(|(_, value)| value)
        .unwrap_or(0)
}

extern "C" fn request_set_header(this: Id, _selector: Sel, value: Id, name: Id) {
    let name = string::get(name);
    let mut list = headers(this);
    list.retain(|(key, _)| !key.eq_ignore_ascii_case(&name));
    if value != 0 {
        list.push((name, value));
    }
    set_headers(this, &list);
}

extern "C" fn request_add_header(this: Id, _selector: Sel, value: Id, name: Id) {
    let name = string::get(name);
    let mut list = headers(this);
    match list.iter_mut().find(|(key, _)| key.eq_ignore_ascii_case(&name)) {
        Some(entry) => entry.1 = string::make(&format!("{},{}", string::get(entry.1), string::get(value))),
        None => list.push((name, value)),
    }
    set_headers(this, &list);
}

extern "C" fn request_method(this: Id, _selector: Sel) -> Id {
    let method = property_get(this, "method").unwrap_or(0) as Id;
    if method == 0 {
        string::make("GET")
    } else {
        method
    }
}

extern "C" fn request_set_method(this: Id, _selector: Sel, method: Id) {
    property_set(this, "method", method as u64);
}
