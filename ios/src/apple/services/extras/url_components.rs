//! Foundation `NSURLComponents`, `NSURLQueryItem`, and CoreFoundation's URL character sets.
//!
//! Used by `super::register`. Uses `super::url_grammar` for splitting, checking, and encoding the
//! parts, `crate::apple::core_data::{collections, string}`,
//! `crate::apple::shared::{object, properties}`, and the `NSURL` and `NSCharacterSet` classes.
//!
//! Each component is kept percent-encoded as an `NSString` property; a missing one is nil.
//!
//! Main parts, in order: property keys and registration tables, `register`, construction and
//! string building, component accessors, ranges, query items, `NSURLQueryItem`, and the
//! character-set functions.

use std::sync::OnceLock;

use super::url_grammar::{decode, encode, split, valid, Link, Part};
use super::url_host_names::encoded_host as sendable_host;
use super::url_text::cleaned;
use crate::apple::core_data::collections;
use crate::apple::core_data::string::{self, Range};
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{property_get, property_set_new, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::loader::symbols::Registry;

const INSTANCE_SIZE: usize = 8;
const BOOL_MASK: usize = 0xFF;
const NOT_FOUND: usize = isize::MAX as usize;
const INVALID_ARGUMENT: &str = "NSInvalidArgumentException";

const SCHEME: &str = "linkScheme";
const USER: &str = "linkUser";
const PASSWORD: &str = "linkPassword";
const HOST: &str = "linkHost";
const PORT: &str = "linkPort";
const PATH: &str = "linkPath";
const QUERY: &str = "linkQuery";
const FRAGMENT: &str = "linkFragment";
const NAME: &str = "queryItemName";
const VALUE: &str = "queryItemValue";

/// Registers both classes and the six `_CFURLComponentsGet…AllowedCharacterSet` functions.
pub(super) fn register(registry: &mut Registry) {
    register_components();
    register_query_item();
    for (name, function) in [
        ("Fragment", fragment_set as usize),
        ("Host", host_set as usize),
        ("Password", password_set as usize),
        ("Path", path_set as usize),
        ("Query", query_set as usize),
        ("User", user_set as usize),
    ] {
        registry.function(&format!("_CFURLComponentsGetURL{name}AllowedCharacterSet"), function);
    }
}

fn register_components() {
    let class = define_class("NSURLComponents", "NSObject", INSTANCE_SIZE);
    class_methods(
        class,
        &[
            ("componentsWithString:", components_with_string as usize),
            (
                "componentsWithString:encodingInvalidCharacters:",
                components_with_encoding as usize,
            ),
            (
                "componentsWithURL:resolvingAgainstBaseURL:",
                components_with_url as usize,
            ),
        ],
    );
    methods(
        class,
        &[
            ("init", components_init as usize),
            ("initWithString:", init_with_string as usize),
            ("initWithString:encodingInvalidCharacters:", init_with_encoding as usize),
            ("initWithURL:resolvingAgainstBaseURL:", init_with_url as usize),
            ("URL", url as usize),
            ("URLRelativeToURL:", url_relative as usize),
            ("string", full_string as usize),
            ("description", describe as usize),
            ("copyWithZone:", copy as usize),
            ("isEqual:", is_equal as usize),
            ("hash", hash as usize),
            ("scheme", scheme as usize),
            ("setScheme:", set_scheme as usize),
            ("user", user as usize),
            ("setUser:", set_user as usize),
            ("password", password as usize),
            ("setPassword:", set_password as usize),
            ("host", host as usize),
            ("setHost:", set_host as usize),
            ("port", port as usize),
            ("setPort:", set_port as usize),
            ("path", path as usize),
            ("setPath:", set_path as usize),
            ("query", query as usize),
            ("setQuery:", set_query as usize),
            ("fragment", fragment as usize),
            ("setFragment:", set_fragment as usize),
            ("percentEncodedUser", encoded_user as usize),
            ("setPercentEncodedUser:", set_encoded_user as usize),
            ("percentEncodedPassword", encoded_password as usize),
            ("setPercentEncodedPassword:", set_encoded_password as usize),
            ("percentEncodedHost", encoded_host as usize),
            ("setPercentEncodedHost:", set_encoded_host as usize),
            ("percentEncodedPath", encoded_path as usize),
            ("setPercentEncodedPath:", set_encoded_path as usize),
            ("percentEncodedQuery", encoded_query as usize),
            ("setPercentEncodedQuery:", set_encoded_query as usize),
            ("percentEncodedFragment", encoded_fragment as usize),
            ("setPercentEncodedFragment:", set_encoded_fragment as usize),
            ("rangeOfScheme", range_of_scheme as usize),
            ("rangeOfUser", range_of_user as usize),
            ("rangeOfPassword", range_of_password as usize),
            ("rangeOfHost", range_of_host as usize),
            ("rangeOfPort", range_of_port as usize),
            ("rangeOfPath", range_of_path as usize),
            ("rangeOfQuery", range_of_query as usize),
            ("rangeOfFragment", range_of_fragment as usize),
            ("queryItems", query_items as usize),
            ("setQueryItems:", set_query_items as usize),
            ("percentEncodedQueryItems", encoded_query_items as usize),
            ("setPercentEncodedQueryItems:", set_encoded_query_items as usize),
        ],
    );
}

// ----- Construction and the whole string -----

fn stored(this: Id, key: &'static str) -> Option<String> {
    match property_get(this, key).unwrap_or(0) as Id {
        0 => None,
        text => Some(string::get(text)),
    }
}

fn keep(this: Id, key: &'static str, value: Option<&str>) {
    property_set_new(this, key, value.map_or(0, string::make));
}

fn fill(this: Id, link: &Link) {
    keep(this, SCHEME, link.scheme.as_deref());
    keep(this, USER, link.user.as_deref());
    keep(this, PASSWORD, link.password.as_deref());
    keep(this, HOST, link.host.as_deref());
    keep(this, PATH, Some(&link.path));
    keep(this, QUERY, link.query.as_deref());
    keep(this, FRAGMENT, link.fragment.as_deref());
    let port = link.port.map_or(0, collections::number_int);
    property_set_object(this, PORT, port);
}

fn link_of(this: Id) -> Link {
    Link {
        scheme: stored(this, SCHEME),
        user: stored(this, USER),
        password: stored(this, PASSWORD),
        host: stored(this, HOST),
        port: match property_get(this, PORT).unwrap_or(0) as Id {
            0 => None,
            number => Some(collections::number_as_i64(number)),
        },
        path: stored(this, PATH).unwrap_or_default(),
        query: stored(this, QUERY),
        fragment: stored(this, FRAGMENT),
    }
}

extern "C" fn components_init(this: Id, _: Sel) -> Id {
    fill(this, &Link::default());
    this
}

extern "C" fn init_with_string(this: Id, selector: Sel, text: Id) -> Id {
    init_with_encoding(this, selector, text, 1)
}

/// `encodes` 0 refuses a text with characters a link may not hold instead of encoding them.
extern "C" fn init_with_encoding(this: Id, _: Sel, text: Id, encodes: u8) -> Id {
    if text == 0 {
        return 0;
    }
    let text = string::get(text);
    let cleaned = cleaned(&text).filter(|cleaned| encodes != 0 || *cleaned == text);
    match cleaned.as_deref().and_then(split) {
        Some(link) => {
            fill(this, &link);
            this
        }
        None => 0,
    }
}

/// Our `NSURL`s are resolved when made, so both values of the resolving flag read the same text.
extern "C" fn init_with_url(this: Id, selector: Sel, url: Id, _resolving: u8) -> Id {
    if url == 0 {
        return 0;
    }
    init_with_string(this, selector, runtime::send(url, "absoluteString", &[]))
}

extern "C" fn components_with_string(class: Class, selector: Sel, text: Id) -> Id {
    init_with_string(runtime::alloc_instance(class), selector, text)
}

extern "C" fn components_with_encoding(class: Class, selector: Sel, text: Id, encodes: u8) -> Id {
    init_with_encoding(runtime::alloc_instance(class), selector, text, encodes)
}

extern "C" fn components_with_url(class: Class, selector: Sel, url: Id, resolving: u8) -> Id {
    init_with_url(runtime::alloc_instance(class), selector, url, resolving)
}

extern "C" fn full_string(this: Id, _: Sel) -> Id {
    link_of(this).joined().map_or(0, |(text, _)| string::make(&text))
}

fn url_from(text: Id, base: Id) -> Id {
    runtime::send(
        runtime::class_named("NSURL"),
        "URLWithString:relativeToURL:",
        &[text, base],
    )
}

extern "C" fn url_relative(this: Id, selector: Sel, base: Id) -> Id {
    match full_string(this, selector) {
        0 => 0,
        text => url_from(text, base),
    }
}

extern "C" fn url(this: Id, selector: Sel) -> Id {
    url_relative(this, selector, 0)
}

extern "C" fn copy(this: Id, _: Sel, _zone: usize) -> Id {
    let copied = runtime::alloc_instance(runtime::class_named("NSURLComponents"));
    fill(copied, &link_of(this));
    copied
}

extern "C" fn is_equal(this: Id, _: Sel, other: Id) -> bool {
    let class = runtime::class_named("NSURLComponents");
    other != 0 && runtime::send(other, "isKindOfClass:", &[class]) & BOOL_MASK != 0 && link_of(this) == link_of(other)
}

extern "C" fn hash(this: Id, selector: Sel) -> usize {
    match full_string(this, selector) {
        0 => 0,
        text => string::cf_hash(text) as usize,
    }
}

extern "C" fn describe(this: Id, _: Sel) -> Id {
    let link = link_of(this);
    let shown = |part: &Option<String>| part.clone().unwrap_or_else(|| "(null)".into());
    string::make(&format!(
        "<NSURLComponents {this:#x}> {{scheme = {}, user = {}, password = {}, host = {}, port = {}, path = {}, \
         query = {}, fragment = {}}}",
        shown(&link.scheme),
        shown(&link.user),
        shown(&link.password),
        shown(&link.host),
        shown(&link.port.map(|port| port.to_string())),
        link.path,
        shown(&link.query),
        shown(&link.fragment),
    ))
}

// ----- Component accessors -----

fn answer(value: Option<String>) -> Id {
    value.map_or(0, |text| string::make(&text))
}

/// The decoded form of a stored part, nil when missing or when its bytes are not UTF-8.
fn decoded(this: Id, key: &'static str) -> Id {
    answer(stored(this, key).and_then(|text| decode(&text)))
}

fn set_decoded(this: Id, key: &'static str, part: Part, value: Id) {
    let encoded = (value != 0).then(|| {
        let text = string::get(value);
        match part {
            Part::Host => encode(part, &sendable_host(&text).unwrap_or(text)),
            _ => encode(part, &text),
        }
    });
    keep(this, key, encoded.as_deref());
}

fn set_encoded(this: Id, key: &'static str, part: Part, value: Id) {
    if value == 0 {
        return property_set_object(this, key, 0);
    }
    let text = string::get(value);
    if valid(part, &text) {
        keep(this, key, Some(&text));
    } else {
        collections::raise_named(
            INVALID_ARGUMENT,
            format!("invalid characters in percent-encoded URL component: {text}"),
        );
    }
}

macro_rules! component {
    ($get:ident, $set:ident, $get_encoded:ident, $set_encoded:ident, $key:expr, $part:expr) => {
        extern "C" fn $get(this: Id, _: Sel) -> Id {
            decoded(this, $key)
        }
        extern "C" fn $set(this: Id, _: Sel, value: Id) {
            set_decoded(this, $key, $part, value);
        }
        extern "C" fn $get_encoded(this: Id, _: Sel) -> Id {
            answer(stored(this, $key))
        }
        extern "C" fn $set_encoded(this: Id, _: Sel, value: Id) {
            set_encoded(this, $key, $part, value);
        }
    };
}

component!(user, set_user, encoded_user, set_encoded_user, USER, Part::User);
component!(
    password,
    set_password,
    encoded_password,
    set_encoded_password,
    PASSWORD,
    Part::Password
);
component!(host, set_host, encoded_host, set_encoded_host, HOST, Part::Host);
component!(query, set_query, encoded_query, set_encoded_query, QUERY, Part::Query);
component!(
    fragment,
    set_fragment,
    encoded_fragment,
    set_encoded_fragment,
    FRAGMENT,
    Part::Fragment
);

/// The path is never nil: an absent one reads as the empty string.
extern "C" fn path(this: Id, _: Sel) -> Id {
    answer(decode(&stored(this, PATH).unwrap_or_default()))
}

extern "C" fn set_path(this: Id, _: Sel, value: Id) {
    set_decoded(this, PATH, Part::Path, value);
}

extern "C" fn encoded_path(this: Id, _: Sel) -> Id {
    string::make(&stored(this, PATH).unwrap_or_default())
}

extern "C" fn set_encoded_path(this: Id, _: Sel, value: Id) {
    set_encoded(this, PATH, Part::Path, value);
}

extern "C" fn scheme(this: Id, _: Sel) -> Id {
    answer(stored(this, SCHEME))
}

extern "C" fn set_scheme(this: Id, _: Sel, value: Id) {
    set_encoded(this, SCHEME, Part::Scheme, value);
}

extern "C" fn port(this: Id, _: Sel) -> Id {
    property_get(this, PORT).unwrap_or(0) as Id
}

extern "C" fn set_port(this: Id, _: Sel, number: Id) {
    if number != 0 && collections::number_as_i64(number) < 0 {
        collections::raise_named(INVALID_ARGUMENT, "a URL port can't be negative".into());
        return;
    }
    property_set_object(this, PORT, number);
}

// ----- Ranges in `string` -----

fn range_of(this: Id, part: Part) -> Range {
    let found = link_of(this)
        .joined()
        .and_then(|(_, spans)| spans.into_iter().find(|span| span.0 == part));
    match found {
        Some((_, location, length)) => Range { location, length },
        None => Range {
            location: NOT_FOUND,
            length: 0,
        },
    }
}

macro_rules! range {
    ($name:ident, $part:expr) => {
        extern "C" fn $name(this: Id, _: Sel) -> Range {
            range_of(this, $part)
        }
    };
}

range!(range_of_scheme, Part::Scheme);
range!(range_of_user, Part::User);
range!(range_of_password, Part::Password);
range!(range_of_host, Part::Host);
range!(range_of_port, Part::Port);
range!(range_of_path, Part::Path);
range!(range_of_query, Part::Query);
range!(range_of_fragment, Part::Fragment);

// ----- Query items -----

fn query_item(name: Id, value: Id) -> Id {
    let item = runtime::alloc_instance(runtime::class_named("NSURLQueryItem"));
    item_init(item, 0, name, value)
}

/// Nil without a query; an empty array for an empty one.
fn items_of(this: Id, make_text: fn(&str) -> Id) -> Id {
    let Some(query) = stored(this, QUERY) else {
        return 0;
    };
    let items: Vec<Id> = query
        .split('&')
        .filter(|_| !query.is_empty())
        .map(|pair| match pair.split_once('=') {
            Some((name, value)) => query_item(make_text(name), make_text(value)),
            None => query_item(make_text(pair), 0),
        })
        .collect();
    collections::array_from(&items)
}

extern "C" fn query_items(this: Id, _: Sel) -> Id {
    items_of(this, |text| string::make(&decode(text).unwrap_or_default()))
}

extern "C" fn encoded_query_items(this: Id, _: Sel) -> Id {
    items_of(this, string::make)
}

/// Joins `items` as a query, passing every name and value through `write`.
fn joined_items(items: Id, write: impl Fn(Id) -> String) -> String {
    collections::array_items(items)
        .into_iter()
        .map(|item| {
            let name = write(runtime::send(item, "name", &[]));
            match runtime::send(item, "value", &[]) {
                0 => name,
                value => format!("{name}={}", write(value)),
            }
        })
        .collect::<Vec<_>>()
        .join("&")
}

extern "C" fn set_query_items(this: Id, _: Sel, items: Id) {
    let query = (items != 0).then(|| joined_items(items, |text| encode(Part::QueryItem, &string::get(text))));
    keep(this, QUERY, query.as_deref());
}

extern "C" fn set_encoded_query_items(this: Id, _: Sel, items: Id) {
    if items == 0 {
        return keep(this, QUERY, None);
    }
    let query = joined_items(items, string::get);
    if valid(Part::Query, &query) {
        keep(this, QUERY, Some(&query));
    } else {
        collections::raise_named(
            INVALID_ARGUMENT,
            "invalid characters in percent-encoded query items".into(),
        );
    }
}

// ----- NSURLQueryItem -----

fn register_query_item() {
    let class = define_class("NSURLQueryItem", "NSObject", INSTANCE_SIZE);
    class_methods(
        class,
        &[
            ("queryItemWithName:value:", item_with_name as usize),
            ("supportsSecureCoding", item_supports_coding as usize),
        ],
    );
    methods(
        class,
        &[
            ("init", item_empty as usize),
            ("initWithName:value:", item_init as usize),
            ("name", item_name as usize),
            ("value", item_value as usize),
            ("copyWithZone:", item_copy as usize),
            ("isEqual:", item_is_equal as usize),
            ("hash", item_hash as usize),
            ("description", item_description as usize),
            ("encodeWithCoder:", item_encode as usize),
            ("initWithCoder:", item_decode as usize),
        ],
    );
}

fn copied(value: Id) -> Id {
    match value {
        0 => 0,
        value => runtime::send(value, "copy", &[]),
    }
}

extern "C" fn item_init(this: Id, _: Sel, name: Id, value: Id) -> Id {
    let name = match name {
        0 => string::make(""),
        name => copied(name),
    };
    property_set_new(this, NAME, name);
    property_set_new(this, VALUE, copied(value));
    this
}

extern "C" fn item_empty(this: Id, selector: Sel) -> Id {
    item_init(this, selector, 0, 0)
}

extern "C" fn item_with_name(class: Class, selector: Sel, name: Id, value: Id) -> Id {
    item_init(runtime::alloc_instance(class), selector, name, value)
}

extern "C" fn item_supports_coding(_: Class, _: Sel) -> bool {
    true
}

extern "C" fn item_name(this: Id, _: Sel) -> Id {
    property_get(this, NAME).unwrap_or(0) as Id
}

extern "C" fn item_value(this: Id, _: Sel) -> Id {
    property_get(this, VALUE).unwrap_or(0) as Id
}

/// Query items are immutable, so a copy is the same object.
extern "C" fn item_copy(this: Id, _: Sel, _zone: usize) -> Id {
    crate::apple::shared::counted::retain(this)
}

fn item_texts(item: Id) -> (Option<String>, Option<String>) {
    let text = |value: Id| (value != 0).then(|| string::get(value));
    (text(item_name(item, 0)), text(item_value(item, 0)))
}

extern "C" fn item_is_equal(this: Id, _: Sel, other: Id) -> bool {
    let class = runtime::class_named("NSURLQueryItem");
    other != 0
        && runtime::send(other, "isKindOfClass:", &[class]) & BOOL_MASK != 0
        && item_texts(this) == item_texts(other)
}

extern "C" fn item_hash(this: Id, _: Sel) -> usize {
    match item_name(this, 0) {
        0 => 0,
        name => string::cf_hash(name) as usize,
    }
}

extern "C" fn item_description(this: Id, _: Sel) -> Id {
    let (name, value) = item_texts(this);
    string::make(&format!(
        "<NSURLQueryItem {this:#x}> {{name = {}, value = {}}}",
        name.unwrap_or_default(),
        value.unwrap_or_else(|| "(null)".into())
    ))
}

extern "C" fn item_encode(this: Id, _: Sel, coder: Id) {
    for (key, value) in [("NS.name", item_name(this, 0)), ("NS.value", item_value(this, 0))] {
        runtime::send(coder, "encodeObject:forKey:", &[value, string::make(key)]);
    }
}

extern "C" fn item_decode(this: Id, selector: Sel, coder: Id) -> Id {
    let read = |key: &str| runtime::send(coder, "decodeObjectForKey:", &[string::make(key)]);
    item_init(this, selector, read("NS.name"), read("NS.value"))
}

// ----- CoreFoundation's character sets -----

/// `NSCharacterSet`'s set of that name, made once: the C functions do not hand over ownership.
fn character_set(cache: &OnceLock<Id>, selector: &str) -> Id {
    *cache.get_or_init(|| runtime::send(runtime::class_named("NSCharacterSet"), selector, &[]))
}

macro_rules! allowed_set {
    ($name:ident, $selector:literal) => {
        extern "C" fn $name() -> Id {
            static SET: OnceLock<Id> = OnceLock::new();
            character_set(&SET, $selector)
        }
    };
}

allowed_set!(fragment_set, "URLFragmentAllowedCharacterSet");
allowed_set!(host_set, "URLHostAllowedCharacterSet");
allowed_set!(password_set, "URLPasswordAllowedCharacterSet");
allowed_set!(path_set, "URLPathAllowedCharacterSet");
allowed_set!(query_set, "URLQueryAllowedCharacterSet");
allowed_set!(user_set, "URLUserAllowedCharacterSet");
