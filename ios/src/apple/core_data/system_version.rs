//! Virtual iOS system version dictionary, plist document, and CoreFoundation version keys.
//!
//! Used by `crate::apple::register`, `crate::apple::services::paths` (to serve virtual
//! `/System/Library/CoreServices/SystemVersion.plist` files), and
//! `crate::apple::core_data::foundation` (`NSProcessInfo` version queries).
//!
//! Uses `crate::apple::core_data::{collections, plist, string}`, `crate::apple::screens::views`,
//! `crate::apple::shared::counted`, and `crate::loader::symbols`.
//!
//! Main parts, in order: iOS version constants, public version/plist/dictionary builders,
//! `register`, and CoreFoundation `_CFCopy*VersionDictionary*` C entry points.

use crate::apple::core_data::{collections, plist, string};
use crate::apple::screens::views;
use crate::apple::shared::counted;
use crate::apple_objects::runtime::Id;
use crate::loader::symbols::{leak, Registry};

const PRODUCT_NAME: &str = "iPhone OS";
const PRODUCT_COPYRIGHT: &str = "1983-2023 Apple Inc.";
const IOS6_VERSION: &str = "6.1";
const IOS6_BUILD_VERSION: &str = "10B141";
const DEFAULT_BUILD_VERSION: &str = "12D508";
/// The build of the first release of each later iOS, from iOS 9 on.
const LATER_BUILD_VERSIONS: &[&str] = &[
    "13A344", "14A403", "15A372", "16A366", "17A577", "18A373", "19A346", "20A362", "21A329", "22A3354",
];
const FIRST_LATER_MAJOR: isize = 9;
/// A Darwin release is this much ahead of its iOS (iOS 8 is Darwin 14).
const DARWIN_AHEAD: isize = 6;
const OLDEST_DARWIN: isize = 14;

const VERSION_KEY_CONSTANTS: &[(&str, &str, &str)] = &[
    (
        "kCFSystemVersionProductNameKey",
        "_kCFSystemVersionProductNameKey",
        "ProductName",
    ),
    (
        "kCFSystemVersionProductVersionKey",
        "_kCFSystemVersionProductVersionKey",
        "ProductVersion",
    ),
    (
        "kCFSystemVersionProductUserVisibleVersionKey",
        "_kCFSystemVersionProductUserVisibleVersionKey",
        "ProductUserVisibleVersion",
    ),
    (
        "kCFSystemVersionBuildVersionKey",
        "_kCFSystemVersionBuildVersionKey",
        "ProductBuildVersion",
    ),
    (
        "kCFSystemVersionProductCopyrightKey",
        "_kCFSystemVersionProductCopyrightKey",
        "ProductCopyright",
    ),
    (
        "kCFSystemVersionProductVersionExtraKey",
        "_kCFSystemVersionProductVersionExtraKey",
        "ProductVersionExtra",
    ),
];

/// Returns the iOS version string reported consistently across `UIDevice` and availability checks.
pub fn version_string() -> &'static str {
    views::reported_system_version()
}

/// Returns the iOS build identifier matching [`version_string`] and `kern.osversion`.
pub fn build_version() -> &'static str {
    if version_string() == IOS6_VERSION {
        return IOS6_BUILD_VERSION;
    }
    match usize::try_from(parsed_version().0 - FIRST_LATER_MAJOR) {
        Ok(later) => LATER_BUILD_VERSIONS[later.min(LATER_BUILD_VERSIONS.len() - 1)],
        Err(_) => DEFAULT_BUILD_VERSION,
    }
}

/// Returns the release of Darwin, the system under iOS, that goes with [`version_string`].
pub fn darwin_release() -> String {
    format!("{}.0.0", (parsed_version().0 + DARWIN_AHEAD).max(OLDEST_DARWIN))
}

/// Parses [`version_string`] into `(major, minor, patch)` version numbers.
pub fn parsed_version() -> (isize, isize, isize) {
    let mut parts = version_string()
        .split('.')
        .map(|segment| segment.parse::<isize>().unwrap_or(0));
    let major = parts.next().unwrap_or(0);
    let minor = parts.next().unwrap_or(0);
    let patch = parts.next().unwrap_or(0);
    (major, minor, patch)
}

/// Serializes the virtual `SystemVersion.plist` entries as an Apple XML 1.0 property list.
pub fn plist_xml_bytes() -> Vec<u8> {
    let entries = version_entries()
        .into_iter()
        .map(|(key, value)| (key.to_string(), plist::Value::String(value.to_string())))
        .collect();
    plist::to_xml(&plist::Value::Dict(entries)).into_bytes()
}

/// Creates a fresh immutable `CFDictionary`/`NSDictionary` holding the virtual iOS version entries.
pub fn dictionary_object() -> Id {
    let pairs: Vec<(Id, Id)> = version_entries()
        .into_iter()
        .map(|(key, value)| (string::hand_out(key), string::hand_out(value)))
        .collect();
    collections::dictionary_from(&pairs)
}

/// Registers private CoreFoundation system-version dictionary functions and key constants.
pub fn register(registry: &mut Registry) {
    registry.function(
        "_CFCopySystemVersionDictionary",
        cf_copy_system_version_dictionary as usize,
    );
    registry.function(
        "_CFCopyProductVersionDictionary",
        cf_copy_system_version_dictionary as usize,
    );
    registry.function(
        "_CFCopyServerVersionDictionary",
        cf_copy_server_version_dictionary as usize,
    );
    registry.function(
        "_CFCopySystemVersionDictionaryValue",
        cf_copy_system_version_dictionary_value as usize,
    );

    for &(public_name, private_name, value) in VERSION_KEY_CONSTANTS {
        let constant = leak(string::make(value));
        registry.data(public_name, constant);
        registry.data(private_name, constant);
    }
}

fn version_entries() -> [(&'static str, &'static str); 5] {
    let version = version_string();
    [
        ("ProductBuildVersion", build_version()),
        ("ProductCopyright", PRODUCT_COPYRIGHT),
        ("ProductName", PRODUCT_NAME),
        ("ProductUserVisibleVersion", version),
        ("ProductVersion", version),
    ]
}

extern "C" fn cf_copy_system_version_dictionary() -> Id {
    dictionary_object()
}

extern "C" fn cf_copy_server_version_dictionary() -> Id {
    0
}

extern "C" fn cf_copy_system_version_dictionary_value(key: Id) -> Id {
    if key == 0 {
        return 0;
    }
    let dictionary = dictionary_object();
    let value = collections::dictionary_get(dictionary, key);
    if value != 0 {
        counted::retain(value);
    }
    value
}
