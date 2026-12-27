//! What a context may do: permissions and address patterns granted, denied or only asked for.
//!
//! Used by `super` for registration. Uses `super::super::{extension, match_patterns}` and
//! `NSNotificationCenter`.
//!
//! Main parts, in order: `register`, the lists, statuses, setting them, and access questions.

use crate::apple::core_data::{collections, string};
use crate::apple::shared::asking::ask;
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::{property_get, property_set};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

use super::super::extension::permission_list;
use super::super::match_patterns::{parts_of, pattern_object, url_matches};
use super::super::{part, set_of, set_of_texts};
use super::{keep, requested_patterns};

/// `WKWebExtensionContextPermissionStatus`.
const DENIED: isize = -3;
const UNKNOWN: isize = 0;
const REQUESTED: isize = 1;
const GRANTED: isize = 3;

const GRANTED_NAMES: &str = "grantedPermissions";
const DENIED_NAMES: &str = "deniedPermissions";
const GRANTED_PATTERNS: &str = "grantedPermissionMatchPatterns";
const DENIED_PATTERNS: &str = "deniedPermissionMatchPatterns";

pub(super) fn register(class: Class) {
    methods(
        class,
        &[
            ("grantedPermissions", granted_names as usize),
            ("setGrantedPermissions:", set_granted_names as usize),
            ("deniedPermissions", denied_names as usize),
            ("setDeniedPermissions:", set_denied_names as usize),
            ("grantedPermissionMatchPatterns", granted_patterns as usize),
            ("setGrantedPermissionMatchPatterns:", set_granted_patterns as usize),
            ("deniedPermissionMatchPatterns", denied_patterns as usize),
            ("setDeniedPermissionMatchPatterns:", set_denied_patterns as usize),
            ("hasRequestedOptionalAccessToAllHosts", optional_all as usize),
            ("setHasRequestedOptionalAccessToAllHosts:", set_optional_all as usize),
            ("hasAccessToPrivateData", private_data as usize),
            ("setHasAccessToPrivateData:", set_private_data as usize),
            ("currentPermissions", current_names as usize),
            ("currentPermissionMatchPatterns", current_patterns as usize),
            ("hasPermission:", has_permission as usize),
            ("hasPermission:inTab:", has_permission_in as usize),
            ("hasAccessToURL:", has_access as usize),
            ("hasAccessToURL:inTab:", has_access_in as usize),
            ("hasAccessToAllURLs", all_urls as usize),
            ("hasAccessToAllHosts", all_hosts as usize),
            ("permissionStatusForPermission:", name_status as usize),
            ("permissionStatusForPermission:inTab:", name_status_in as usize),
            ("permissionStatusForURL:", url_status as usize),
            ("permissionStatusForURL:inTab:", url_status_in as usize),
            ("permissionStatusForMatchPattern:", pattern_status as usize),
            ("permissionStatusForMatchPattern:inTab:", pattern_status_in as usize),
            ("setPermissionStatus:forPermission:", set_name_status as usize),
            (
                "setPermissionStatus:forPermission:expirationDate:",
                set_name_until as usize,
            ),
            ("setPermissionStatus:forURL:", set_url_status as usize),
            ("setPermissionStatus:forURL:expirationDate:", set_url_until as usize),
            ("setPermissionStatus:forMatchPattern:", set_pattern_status as usize),
            (
                "setPermissionStatus:forMatchPattern:expirationDate:",
                set_pattern_until as usize,
            ),
        ],
    );
}

// ----- The lists: each maps what is granted or denied to the date it ends -----

fn pairs(context: Id, key: &'static str) -> Vec<(Id, Id)> {
    let list = match part(context, key) {
        0 => Vec::new(),
        dictionary => collections::dictionary_pairs(dictionary),
    };
    list.into_iter()
        .filter(|&(_, date)| ask::<f64>(date, "timeIntervalSinceNow") > 0.0)
        .collect()
}

fn keep_pairs(context: Id, key: &'static str, list: &[(Id, Id)]) {
    keep(context, key, collections::dictionary_from(list));
}

fn dictionary(context: Id, key: &'static str) -> Id {
    crate::apple::shared::counted::autorelease(collections::dictionary_from(&pairs(context, key)))
}

macro_rules! list_property {
    ($get:ident, $set:ident, $key:ident, $news:literal) => {
        extern "C" fn $get(this: Id, _: Sel) -> Id {
            dictionary(this, $key)
        }
        extern "C" fn $set(this: Id, _: Sel, value: Id) {
            let list = if value == 0 {
                Vec::new()
            } else {
                collections::dictionary_pairs(value)
            };
            keep_pairs(this, $key, &list);
            announce(this, $news);
        }
    };
}
list_property!(
    granted_names,
    set_granted_names,
    GRANTED_NAMES,
    "WKWebExtensionContextPermissionsWereGranted"
);
list_property!(
    denied_names,
    set_denied_names,
    DENIED_NAMES,
    "WKWebExtensionContextPermissionsWereDenied"
);
list_property!(
    granted_patterns,
    set_granted_patterns,
    GRANTED_PATTERNS,
    "WKWebExtensionContextPermissionMatchPatternsWereGranted"
);
list_property!(
    denied_patterns,
    set_denied_patterns,
    DENIED_PATTERNS,
    "WKWebExtensionContextPermissionMatchPatternsWereDenied"
);

fn announce(context: Id, name: &str) {
    let center = runtime::send(runtime::class_named("NSNotificationCenter"), "defaultCenter", &[]);
    runtime::send(
        center,
        "postNotificationName:object:userInfo:",
        &[string::hand_out(name), context, 0],
    );
}

extern "C" fn optional_all(this: Id, _: Sel) -> bool {
    property_get(this, "optionalAll") == Some(1)
}

extern "C" fn set_optional_all(this: Id, _: Sel, value: u8) {
    property_set(this, "optionalAll", u64::from(value != 0));
}

extern "C" fn private_data(this: Id, _: Sel) -> bool {
    property_get(this, "privateData") == Some(1)
}

extern "C" fn set_private_data(this: Id, _: Sel, value: u8) {
    property_set(this, "privateData", u64::from(value != 0));
}

// ----- Statuses -----

fn status_of_name(context: Id, name: &str) -> isize {
    let listed = |key| pairs(context, key).iter().any(|&(known, _)| string::get(known) == name);
    let extension = part(context, "webExtension");
    if listed(DENIED_NAMES) {
        DENIED
    } else if listed(GRANTED_NAMES) {
        GRANTED
    } else if ["permissions", "optional_permissions"].iter().any(|list| {
        permission_list(extension, list, false)
            .iter()
            .any(|wanted| wanted == name)
    }) {
        REQUESTED
    } else {
        UNKNOWN
    }
}

fn status_of_url(context: Id, url: Id) -> isize {
    let listed = |key| {
        pairs(context, key)
            .iter()
            .any(|&(pattern, _)| url_matches(pattern, url, 0))
    };
    if listed(DENIED_PATTERNS) {
        DENIED
    } else if listed(GRANTED_PATTERNS) {
        GRANTED
    } else if requested_patterns(context)
        .iter()
        .any(|text| url_matches(pattern_object(text), url, 0))
    {
        REQUESTED
    } else {
        UNKNOWN
    }
}

fn status_of_pattern(context: Id, pattern: Id) -> isize {
    let Some(asked) = parts_of(pattern) else {
        return UNKNOWN;
    };
    let covered =
        |other: Id| parts_of(other).is_some_and(|parts| parts.covers(&asked.scheme, &asked.host, &asked.path, 0));
    let listed = |key| pairs(context, key).iter().any(|&(known, _)| covered(known));
    if listed(DENIED_PATTERNS) {
        DENIED
    } else if listed(GRANTED_PATTERNS) {
        GRANTED
    } else if requested_patterns(context)
        .iter()
        .any(|text| covered(pattern_object(text)))
    {
        REQUESTED
    } else {
        UNKNOWN
    }
}

extern "C" fn name_status(this: Id, _: Sel, name: Id) -> isize {
    status_of_name(this, &string::get(name))
}

extern "C" fn name_status_in(this: Id, selector: Sel, name: Id, _tab: Id) -> isize {
    name_status(this, selector, name)
}

extern "C" fn url_status(this: Id, _: Sel, url: Id) -> isize {
    status_of_url(this, url)
}

extern "C" fn url_status_in(this: Id, _: Sel, url: Id, _tab: Id) -> isize {
    status_of_url(this, url)
}

extern "C" fn pattern_status(this: Id, _: Sel, pattern: Id) -> isize {
    status_of_pattern(this, pattern)
}

extern "C" fn pattern_status_in(this: Id, _: Sel, pattern: Id, _tab: Id) -> isize {
    status_of_pattern(this, pattern)
}

// ----- Setting -----

/// Moves `what` into the granted or denied list, or out of both.
fn set_status(context: Id, keys: (&'static str, &'static str), status: isize, what: Id, until: Id) {
    let until = if until == 0 {
        runtime::send(runtime::class_named("NSDate"), "distantFuture", &[])
    } else {
        until
    };
    let same = |known: Id| runtime::send(known, "isEqual:", &[what]) & 0xFF != 0;
    for (key, wanted) in [(keys.0, status == GRANTED), (keys.1, status == DENIED)] {
        let mut list = pairs(context, key);
        let had = list.iter().any(|&(known, _)| same(known));
        list.retain(|&(known, _)| !same(known));
        if wanted {
            list.push((what, until));
        }
        if had || wanted {
            keep_pairs(context, key, &list);
        }
    }
    let news = match (keys.0 == GRANTED_NAMES, status) {
        (true, GRANTED) => "WKWebExtensionContextPermissionsWereGranted",
        (true, DENIED) => "WKWebExtensionContextPermissionsWereDenied",
        (true, _) => "WKWebExtensionContextGrantedPermissionsWereRemoved",
        (false, GRANTED) => "WKWebExtensionContextPermissionMatchPatternsWereGranted",
        (false, DENIED) => "WKWebExtensionContextPermissionMatchPatternsWereDenied",
        (false, _) => "WKWebExtensionContextGrantedPermissionMatchPatternsWereRemoved",
    };
    announce(context, news);
}

const NAME_KEYS: (&str, &str) = (GRANTED_NAMES, DENIED_NAMES);
const PATTERN_KEYS: (&str, &str) = (GRANTED_PATTERNS, DENIED_PATTERNS);

extern "C" fn set_name_status(this: Id, _: Sel, status: isize, name: Id) {
    set_status(this, NAME_KEYS, status, name, 0);
}

extern "C" fn set_name_until(this: Id, _: Sel, status: isize, name: Id, until: Id) {
    set_status(this, NAME_KEYS, status, name, until);
}

/// The pattern for exactly the address's scheme and host.
fn pattern_of_url(url: Id) -> Id {
    let text = |name: &str| string::get(runtime::send(url, name, &[]));
    pattern_object(&format!("{}://{}/*", text("scheme"), text("host")))
}

extern "C" fn set_url_status(this: Id, _: Sel, status: isize, url: Id) {
    set_status(this, PATTERN_KEYS, status, pattern_of_url(url), 0);
}

extern "C" fn set_url_until(this: Id, _: Sel, status: isize, url: Id, until: Id) {
    set_status(this, PATTERN_KEYS, status, pattern_of_url(url), until);
}

extern "C" fn set_pattern_status(this: Id, _: Sel, status: isize, pattern: Id) {
    set_status(this, PATTERN_KEYS, status, pattern, 0);
}

extern "C" fn set_pattern_until(this: Id, _: Sel, status: isize, pattern: Id, until: Id) {
    set_status(this, PATTERN_KEYS, status, pattern, until);
}

// ----- Questions -----

extern "C" fn current_names(this: Id, _: Sel) -> Id {
    let names: Vec<String> = pairs(this, GRANTED_NAMES)
        .into_iter()
        .map(|(name, _)| string::get(name))
        .collect();
    set_of_texts(&names)
}

extern "C" fn current_patterns(this: Id, _: Sel) -> Id {
    let patterns: Vec<Id> = pairs(this, GRANTED_PATTERNS)
        .into_iter()
        .map(|(pattern, _)| pattern)
        .collect();
    set_of(&patterns)
}

extern "C" fn has_permission(this: Id, _: Sel, name: Id) -> bool {
    status_of_name(this, &string::get(name)) == GRANTED
}

extern "C" fn has_permission_in(this: Id, selector: Sel, name: Id, _tab: Id) -> bool {
    has_permission(this, selector, name)
}

extern "C" fn has_access(this: Id, _: Sel, url: Id) -> bool {
    status_of_url(this, url) == GRANTED
}

extern "C" fn has_access_in(this: Id, _: Sel, url: Id, _tab: Id) -> bool {
    status_of_url(this, url) == GRANTED
}

fn granted_any(context: Id, wanted: impl Fn(&super::super::match_patterns::Parts) -> bool) -> bool {
    pairs(context, GRANTED_PATTERNS)
        .into_iter()
        .any(|(pattern, _)| parts_of(pattern).is_some_and(|parts| wanted(&parts)))
}

extern "C" fn all_urls(this: Id, _: Sel) -> bool {
    granted_any(this, |parts| parts.everything())
}

extern "C" fn all_hosts(this: Id, _: Sel) -> bool {
    granted_any(this, |parts| parts.every_host())
}
