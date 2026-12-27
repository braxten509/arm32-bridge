//! WebKit's web extension classes: reading extensions, match patterns, permissions and tab news.
//!
//! Used by `super` for registration. Uses `core_data` objects and `crate::apple::shared`.
//!
//! Main parts, in order: the error domains and messages, `register` and shared helpers.
//!
//! No web engine runs here, so an extension can be read, inspected and given permissions but not
//! loaded into a page: loading answers with the documented error.

mod context;
mod controller;
mod extension;
mod extras;
mod match_patterns;

use crate::apple::core_data::{collections, string};
use crate::apple::services::extras as service_extras;
use crate::apple::shared::counted;
use crate::apple::shared::properties::{property_get, property_set_object};
use crate::apple_objects::runtime::{self, Id};
use crate::loader::symbols::{leak, Registry};

/// `WKWebExtensionErrorUnknown`, `...ResourceNotFound`, `...InvalidManifest` and
/// `...UnsupportedManifestVersion`.
pub(super) const UNKNOWN: isize = 1;
pub(super) const RESOURCE_NOT_FOUND: isize = 2;
pub(super) const INVALID_MANIFEST: isize = 6;
pub(super) const UNSUPPORTED_VERSION: isize = 7;

pub(super) const EXTENSION_ERRORS: &str = "WKWebExtensionErrorDomain";
pub(super) const CONTEXT_ERRORS: &str = "WKWebExtensionContextErrorDomain";
pub(super) const PATTERN_ERRORS: &str = "WKWebExtensionMatchPatternErrorDomain";

/// The framework's string constants; each one's text is its own name.
const NAMES: &[&str] = &[
    "WKWebExtensionErrorDomain",
    "WKWebExtensionContextErrorDomain",
    "WKWebExtensionMatchPatternErrorDomain",
    "WKWebExtensionMessagePortErrorDomain",
    "WKWebExtensionDataRecordErrorDomain",
    "WKWebExtensionContextErrorsDidUpdate",
    "WKWebExtensionContextPermissionsWereGranted",
    "WKWebExtensionContextPermissionsWereDenied",
    "WKWebExtensionContextGrantedPermissionsWereRemoved",
    "WKWebExtensionContextDeniedPermissionsWereRemoved",
    "WKWebExtensionContextPermissionMatchPatternsWereGranted",
    "WKWebExtensionContextPermissionMatchPatternsWereDenied",
    "WKWebExtensionContextGrantedPermissionMatchPatternsWereRemoved",
    "WKWebExtensionContextDeniedPermissionMatchPatternsWereRemoved",
    "WKWebExtensionContextNotificationUserInfoKeyPermissions",
    "WKWebExtensionContextNotificationUserInfoKeyMatchPatterns",
    "WKWebExtensionDataTypeLocal",
    "WKWebExtensionDataTypeSession",
    "WKWebExtensionDataTypeSynchronized",
    "WKWebExtensionPermissionActiveTab",
    "WKWebExtensionPermissionAlarms",
    "WKWebExtensionPermissionClipboardWrite",
    "WKWebExtensionPermissionContextMenus",
    "WKWebExtensionPermissionCookies",
    "WKWebExtensionPermissionDeclarativeNetRequest",
    "WKWebExtensionPermissionDeclarativeNetRequestFeedback",
    "WKWebExtensionPermissionDeclarativeNetRequestWithHostAccess",
    "WKWebExtensionPermissionMenus",
    "WKWebExtensionPermissionNativeMessaging",
    "WKWebExtensionPermissionScripting",
    "WKWebExtensionPermissionStorage",
    "WKWebExtensionPermissionTabs",
    "WKWebExtensionPermissionUnlimitedStorage",
    "WKWebExtensionPermissionWebNavigation",
    "WKWebExtensionPermissionWebRequest",
];

pub(super) fn register(registry: &mut Registry) {
    for &name in NAMES {
        registry.data(name, leak(string::make(name)) as *const Id as usize);
    }
    match_patterns::register();
    extension::register();
    context::register();
    controller::register();
    extras::register();
}

pub(super) fn part(object: Id, key: &'static str) -> Id {
    property_get(object, key).unwrap_or(0) as Id
}

/// Keeps a new object (+1) in a property, which then holds the only reference.
pub(super) fn keep_new(object: Id, key: &'static str, value: Id) {
    property_set_object(object, key, value);
    counted::release(value);
}

pub(super) fn items_of(object: Id, key: &'static str) -> Vec<Id> {
    match part(object, key) {
        0 => Vec::new(),
        list => collections::array_items(list),
    }
}

pub(super) fn keep_items(object: Id, key: &'static str, items: &[Id]) {
    keep_new(object, key, collections::array_from(items));
}

/// An `NSSet` of texts, living until the end of this turn.
pub(super) fn set_of_texts(texts: &[String]) -> Id {
    let items: Vec<Id> = texts.iter().map(|text| string::hand_out(text)).collect();
    counted::autorelease(service_extras::set_from(&items))
}

pub(super) fn set_of(items: &[Id]) -> Id {
    counted::autorelease(service_extras::set_from(items))
}

/// Puts an error where the caller asked for it.
pub(super) fn give_error(place: *mut Id, domain: &str, code: isize, text: &str) {
    if !place.is_null() {
        // SAFETY: the caller's place for an error object.
        unsafe { *place = super::error(domain, code, text) };
    }
}

pub(super) fn is_kind(object: Id, class: &str) -> bool {
    runtime::send(object, "isKindOfClass:", &[runtime::class_named(class)]) & 0xFF != 0
}
