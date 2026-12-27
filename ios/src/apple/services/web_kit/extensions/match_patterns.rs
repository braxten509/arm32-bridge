//! `WKWebExtensionMatchPattern`: which addresses a permission or content script covers.
//!
//! Used by `super` and its extension and context classes. Uses `core_data::string` and
//! `apple_objects::runtime`.
//!
//! Main parts, in order: parsing, `register`, making patterns and matching.
//!
//! A pattern is `<all_urls>` or `scheme://host/path`, with `*` for any scheme (http and https), any
//! host or any run of the path, and `*.name` for a name and its subdomains.

use std::collections::HashSet;
use std::sync::Mutex;

use crate::apple::core_data::string;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::property_set_object;
use crate::apple_objects::runtime::{self, Class, Id, Sel};

use super::{give_error, keep_new, part, PATTERN_ERRORS};

/// `WKWebExtensionMatchPatternErrorInvalidScheme`, `...InvalidHost` and `...InvalidPath`.
const BAD_SCHEME: isize = 2;
const BAD_HOST: isize = 3;
const BAD_PATH: isize = 4;
/// `WKWebExtensionMatchPatternOptionsIgnoreSchemes`, `...IgnorePaths` and `...MatchBidirectionally`.
const IGNORE_SCHEMES: usize = 1;
const IGNORE_PATHS: usize = 2;
const BOTH_WAYS: usize = 4;
const ALL: &str = "<all_urls>";
const KNOWN_SCHEMES: [&str; 6] = ["*", "http", "https", "file", "ftp", "webkit-extension"];

/// Schemes an app added for its own pages.
static OWN_SCHEMES: Mutex<Option<HashSet<String>>> = Mutex::new(None);

/// A pattern's three parts; `scheme` is `<all_urls>` for the pattern that covers everything.
pub(super) struct Parts {
    pub scheme: String,
    pub host: String,
    pub path: String,
}

pub(super) fn parse(text: &str) -> Result<Parts, (isize, String)> {
    if text == ALL {
        return Ok(Parts {
            scheme: ALL.to_string(),
            host: "*".to_string(),
            path: "/*".to_string(),
        });
    }
    let (scheme, rest) = text
        .split_once("://")
        .ok_or((BAD_SCHEME, format!("\"{text}\" has no scheme")))?;
    let slash = rest.find('/').ok_or((BAD_PATH, format!("\"{text}\" has no path")))?;
    parts(scheme, &rest[..slash], &rest[slash..])
}

fn parts(scheme: &str, host: &str, path: &str) -> Result<Parts, (isize, String)> {
    let scheme = scheme.to_ascii_lowercase();
    let own = OWN_SCHEMES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .is_some_and(|own| own.contains(&scheme));
    if !KNOWN_SCHEMES.contains(&scheme.as_str()) && !own {
        return Err((BAD_SCHEME, format!("\"{scheme}\" is not a scheme a pattern can name")));
    }
    let star_well_placed = host == "*" || !host.strip_prefix("*.").unwrap_or(host).contains('*');
    if (host.is_empty() && scheme != "file") || !star_well_placed {
        return Err((BAD_HOST, format!("\"{host}\" is not a host pattern")));
    }
    if !path.starts_with('/') {
        return Err((BAD_PATH, format!("\"{path}\" does not begin with a slash")));
    }
    Ok(Parts {
        scheme,
        host: host.to_ascii_lowercase(),
        path: path.to_string(),
    })
}

/// Whether `path` fits a pattern where `*` stands for any run of characters.
fn glob(pattern: &str, path: &str) -> bool {
    let mut pieces = pattern.split('*');
    let first = pieces.next().unwrap_or("");
    let Some(mut rest) = path.strip_prefix(first) else {
        return false;
    };
    let mut pieces: Vec<&str> = pieces.collect();
    let Some(last) = pieces.pop() else {
        return rest.is_empty();
    };
    for piece in pieces {
        match rest.find(piece) {
            Some(at) => rest = &rest[at + piece.len()..],
            None => return false,
        }
    }
    rest.ends_with(last)
}

fn scheme_fits(pattern: &str, scheme: &str) -> bool {
    match pattern {
        ALL => true,
        "*" => scheme == "http" || scheme == "https" || scheme == "*",
        _ => pattern == scheme,
    }
}

fn host_fits(pattern: &str, host: &str) -> bool {
    pattern == "*"
        || pattern == host
        || pattern
            .strip_prefix("*.")
            .is_some_and(|parent| host == parent || host.ends_with(&format!(".{parent}")))
}

impl Parts {
    pub(super) fn text(&self) -> String {
        if self.scheme == ALL {
            ALL.to_string()
        } else {
            format!("{}://{}{}", self.scheme, self.host, self.path)
        }
    }

    pub(super) fn covers(&self, scheme: &str, host: &str, path: &str, options: usize) -> bool {
        (options & IGNORE_SCHEMES != 0 || scheme_fits(&self.scheme, scheme))
            && host_fits(&self.host, host)
            && (options & IGNORE_PATHS != 0 || glob(&self.path, path))
    }

    pub(super) fn every_host(&self) -> bool {
        self.host == "*"
    }

    pub(super) fn everything(&self) -> bool {
        self.scheme == ALL || (self.scheme == "*" && self.host == "*" && self.path == "/*")
    }
}

pub(super) fn parts_of(pattern: Id) -> Option<Parts> {
    parse(&string::get(part(pattern, "patternText"))).ok()
}

/// A new pattern object for text already known to parse, living until the end of this turn.
pub(super) fn pattern_object(text: &str) -> Id {
    let pattern = crate::apple::services::web_kit::autoreleased("WKWebExtensionMatchPattern");
    keep_new(pattern, "patternText", string::make(text));
    pattern
}

pub(super) fn register() {
    let class = define_class("WKWebExtensionMatchPattern", "NSObject", 8);
    class_methods(
        class,
        &[
            ("matchPatternWithString:error:", with_string as usize),
            ("matchPatternWithScheme:host:path:error:", with_parts as usize),
            ("allURLsMatchPattern", all_urls as usize),
            ("allHostsAndSchemesMatchPattern", all_hosts as usize),
            ("registerCustomURLScheme:", register_scheme as usize),
        ],
    );
    methods(
        class,
        &[
            ("initWithString:error:", init_with_string as usize),
            ("initWithScheme:host:path:error:", init_with_parts as usize),
            ("string", pattern_string as usize),
            ("scheme", scheme as usize),
            ("host", host as usize),
            ("path", path as usize),
            ("matchesAllURLs", matches_all_urls as usize),
            ("matchesAllHosts", matches_all_hosts as usize),
            ("matchesURL:", matches_url as usize),
            ("matchesURL:options:", matches_url_options as usize),
            ("matchesPattern:", matches_pattern as usize),
            ("matchesPattern:options:", matches_pattern_options as usize),
            ("isEqual:", is_equal as usize),
            ("hash", hash as usize),
            ("description", pattern_string as usize),
            ("copyWithZone:", copy as usize),
        ],
    );
}

/// Keeps the parsed pattern in `object`, or answers nothing with the reason.
fn fill(object: Id, parsed: Result<Parts, (isize, String)>, error: *mut Id) -> Id {
    match parsed {
        Ok(parts) => {
            keep_new(object, "patternText", string::make(&parts.text()));
            object
        }
        Err((code, text)) => {
            give_error(error, PATTERN_ERRORS, code, &text);
            0
        }
    }
}

fn new_pattern(parsed: Result<Parts, (isize, String)>, error: *mut Id) -> Id {
    match parsed {
        Ok(parts) => pattern_object(&parts.text()),
        Err((code, text)) => {
            give_error(error, PATTERN_ERRORS, code, &text);
            0
        }
    }
}

extern "C" fn with_string(_: Class, _: Sel, text: Id, error: *mut Id) -> Id {
    new_pattern(parse(&string::get(text)), error)
}

extern "C" fn with_parts(_: Class, _: Sel, scheme: Id, host: Id, path: Id, error: *mut Id) -> Id {
    new_pattern(
        parts(&string::get(scheme), &string::get(host), &string::get(path)),
        error,
    )
}

extern "C" fn init_with_string(this: Id, _: Sel, text: Id, error: *mut Id) -> Id {
    fill(this, parse(&string::get(text)), error)
}

extern "C" fn init_with_parts(this: Id, _: Sel, scheme: Id, host: Id, path: Id, error: *mut Id) -> Id {
    let parsed = parts(&string::get(scheme), &string::get(host), &string::get(path));
    fill(this, parsed, error)
}

extern "C" fn all_urls(_: Class, _: Sel) -> Id {
    pattern_object(ALL)
}

extern "C" fn all_hosts(_: Class, _: Sel) -> Id {
    pattern_object("*://*/*")
}

extern "C" fn register_scheme(_: Class, _: Sel, scheme: Id) {
    OWN_SCHEMES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_or_insert_with(HashSet::new)
        .insert(string::get(scheme).to_ascii_lowercase());
}

extern "C" fn pattern_string(this: Id, _: Sel) -> Id {
    part(this, "patternText")
}

fn part_text(this: Id, pick: impl FnOnce(Parts) -> String) -> Id {
    match parts_of(this) {
        Some(parts) if parts.scheme != ALL => string::hand_out(&pick(parts)),
        _ => 0,
    }
}

extern "C" fn scheme(this: Id, _: Sel) -> Id {
    part_text(this, |parts| parts.scheme)
}

extern "C" fn host(this: Id, _: Sel) -> Id {
    part_text(this, |parts| parts.host)
}

extern "C" fn path(this: Id, _: Sel) -> Id {
    part_text(this, |parts| parts.path)
}

extern "C" fn matches_all_urls(this: Id, _: Sel) -> bool {
    parts_of(this).is_some_and(|parts| parts.everything())
}

extern "C" fn matches_all_hosts(this: Id, _: Sel) -> bool {
    parts_of(this).is_some_and(|parts| parts.every_host())
}

pub(super) fn url_matches(pattern: Id, url: Id, options: usize) -> bool {
    let Some(parts) = parts_of(pattern) else {
        return false;
    };
    if url == 0 {
        return false;
    }
    let text = |name: &str| string::get(runtime::send(url, name, &[]));
    let scheme = text("scheme").to_ascii_lowercase();
    let mut path = text("path");
    if path.is_empty() {
        path.push('/');
    }
    let query = text("query");
    if !query.is_empty() {
        path = format!("{path}?{query}");
    }
    parts.covers(&scheme, &text("host").to_ascii_lowercase(), &path, options)
}

extern "C" fn matches_url(this: Id, _: Sel, url: Id) -> bool {
    url_matches(this, url, 0)
}

extern "C" fn matches_url_options(this: Id, _: Sel, url: Id, options: usize) -> bool {
    url_matches(this, url, options)
}

fn pattern_matches(this: Id, other: Id, options: usize) -> bool {
    let (Some(one), Some(two)) = (parts_of(this), parts_of(other)) else {
        return false;
    };
    let forward = one.covers(&two.scheme, &two.host, &two.path, options);
    forward || (options & BOTH_WAYS != 0 && two.covers(&one.scheme, &one.host, &one.path, options))
}

extern "C" fn matches_pattern(this: Id, _: Sel, other: Id) -> bool {
    pattern_matches(this, other, 0)
}

extern "C" fn matches_pattern_options(this: Id, _: Sel, other: Id, options: usize) -> bool {
    pattern_matches(this, other, options)
}

extern "C" fn is_equal(this: Id, _: Sel, other: Id) -> bool {
    let text = part(this, "patternText");
    let theirs = if other == 0 { 0 } else { part(other, "patternText") };
    theirs != 0 && string::get(text) == string::get(theirs)
}

extern "C" fn hash(this: Id, _: Sel) -> usize {
    string::cf_hash(part(this, "patternText")) as usize
}

extern "C" fn copy(this: Id, _: Sel, _zone: usize) -> Id {
    let class = runtime::lock().class_of(this);
    let copy = runtime::alloc_instance(class);
    property_set_object(copy, "patternText", part(this, "patternText"));
    copy
}
