//! The app's age, the iOS version it is told, and the system version dictionary, plist document, and CoreFoundation version keys.
//!
//! Used by `crate::apple::register`, `crate::apple::services::paths` (to serve virtual
//! `/System/Library/CoreServices/SystemVersion.plist` files), and
//! `crate::apple::core_data::foundation` (`NSProcessInfo` version queries).
//!
//! Uses `crate::apple::core_data::{collections, plist, string}`, and
//! `crate::apple::shared::counted`, and `crate::loader::symbols`.
//!
//! Main parts, in order: iOS version constants, the app's SDK and the version it is told, the two switches for
//! what changed with iOS 26, public version/plist/dictionary builders, `register`, and CoreFoundation
//! `_CFCopy*VersionDictionary*` C entry points.

use std::sync::OnceLock;

use crate::apple::core_data::{collections, plist, string};
use crate::apple::shared::counted;
use crate::apple_objects::runtime::Id;
use crate::loader::symbols::{leak, Registry};
use crate::loader::try_app_folder;

const PRODUCT_NAME: &str = "iPhone OS";
const PRODUCT_COPYRIGHT: &str = "1983-2023 Apple Inc.";
const IOS6_MAX_SDK_MAJOR: u32 = 6;
const IOS6_VERSION: &str = "6.1";
/// What newer apps are told, unless they need a later one (Infinity Blade II checks for iOS 8).
const USUAL_VERSION: &str = "8.2";
const SCENES_VERSION: &str = "13.0";
/// The first iOS with Apple's new rules and looks ("Liquid Glass").
const FIRST_NEWER_MAJOR: isize = 26;
/// The Info.plist key with which an app keeps the looks from before iOS 26.
const OLD_LOOKS_KEY: &str = "UIDesignRequiresCompatibility";
const IOS6_BUILD_VERSION: &str = "10B141";
const DEFAULT_BUILD_VERSION: &str = "12D508";
/// The build of the first release of each later iOS. Apple went from iOS 18 to iOS 26.
const LATER_BUILD_VERSIONS: &[(isize, &str)] = &[
    (9, "13A344"),
    (10, "14A403"),
    (11, "15A372"),
    (12, "16A366"),
    (13, "17A577"),
    (14, "18A373"),
    (15, "19A346"),
    (16, "20A362"),
    (17, "21A329"),
    (18, "22A3354"),
    (26, "23A341"),
    (27, "24A437"),
];
/// Up to iOS 18, a Darwin release is this much ahead of its iOS (iOS 8 is Darwin 14).
const DARWIN_AHEAD: isize = 6;
/// iOS 26 is Darwin 25; from iOS 27 on the two have the same number.
const FIRST_SAME_AS_DARWIN: isize = 27;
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

/// Reports whether the app was built with the iOS 6 SDK or older.
///
/// Used by UIKit controls (alerts and action sheets) that switch between iOS 6 and iOS 7+ styling.
pub fn built_for_ios6() -> bool {
    reported_system_version() == IOS6_VERSION
}

/// The iOS version this app is told it runs on; `IOS_VERSION` names another one.
pub fn reported_system_version() -> &'static str {
    static VERSION: OnceLock<String> = OnceLock::new();
    VERSION.get_or_init(|| std::env::var("IOS_VERSION").unwrap_or_else(|_| system_version_for(app_info())))
}

/// Whether the app follows the rules iOS 26 changed (values, errors, order of calls).
pub fn newer_rules() -> bool {
    parsed_version().0 >= FIRST_NEWER_MAJOR
}

/// Whether the app gets the looks and sizes of iOS 26 and later.
pub fn newer_looks() -> bool {
    static NEWER: OnceLock<bool> = OnceLock::new();
    *NEWER.get_or_init(|| newer_rules() && !keeps_old_looks(app_info()))
}

/// Whether `Info.plist` asks for the looks from before iOS 26.
fn keeps_old_looks(info: Option<&plist::Value>) -> bool {
    match info.and_then(|value| value.get(OLD_LOOKS_KEY)) {
        Some(plist::Value::Bool(keeps)) => *keeps,
        Some(plist::Value::String(text)) => text.eq_ignore_ascii_case("yes") || text == "1",
        _ => false,
    }
}

/// Returns the iOS version reported to the app based on its build SDK.
///
/// Apps built with the iOS 6 SDK or older get `"6.1"` so they follow their iOS 6 code paths;
/// newer apps get `"8.2"`, or the oldest iOS they say they run on when that is later.
///
/// An app with a scene manifest gets at least iOS 13, which brought scenes: on an older one it
/// would start itself from its app delegate too, and so twice. (One without a manifest starts with
/// scenes only if this answer is already 13 or later; see `crate::apple::screens::views::scenes`.)
pub fn system_version_for(info: Option<&plist::Value>) -> String {
    let sdk = plist_text(info, "DTSDKName")
        .and_then(sdk_major)
        .or_else(|| plist_text(info, "DTPlatformVersion").and_then(sdk_major));
    if sdk.is_some_and(|major| major <= IOS6_MAX_SDK_MAJOR) {
        return IOS6_VERSION.to_string();
    }
    let numbers = |version: &str| -> Vec<u32> { version.split('.').map_while(|part| part.parse().ok()).collect() };
    let has_scenes = info.is_some_and(|info| info.get("UIApplicationSceneManifest").is_some());
    let usual = if has_scenes { SCENES_VERSION } else { USUAL_VERSION };
    plist_text(info, "MinimumOSVersion")
        .filter(|oldest| numbers(oldest) > numbers(usual))
        .unwrap_or(usual)
        .to_string()
}

/// The app's Info.plist, read once.
pub fn app_info() -> Option<&'static plist::Value> {
    static INFO: OnceLock<Option<plist::Value>> = OnceLock::new();
    INFO.get_or_init(|| {
        let folder = try_app_folder()?;
        std::fs::read(format!("{folder}/Info.plist"))
            .ok()
            .and_then(|bytes| plist::parse(&bytes))
    })
    .as_ref()
}

/// The text an Info.plist holds under `key`.
pub fn plist_text<'a>(info: Option<&'a plist::Value>, key: &str) -> Option<&'a str> {
    match info.and_then(|value| value.get(key)) {
        Some(plist::Value::String(text)) => Some(text),
        _ => None,
    }
}

/// The main version in an SDK name such as `iphoneos17.2`.
pub fn sdk_major(text: &str) -> Option<u32> {
    text.strip_prefix("iphoneos")
        .unwrap_or(text)
        .split('.')
        .next()?
        .parse()
        .ok()
}

/// The iOS SDK the running app was built with, such as 17.
pub fn sdk_of_app() -> Option<u32> {
    let info = app_info();
    plist_text(info, "DTSDKName")
        .and_then(sdk_major)
        .or_else(|| plist_text(info, "DTPlatformVersion").and_then(sdk_major))
}

/// Returns the iOS version string reported consistently across `UIDevice` and availability checks.
pub fn version_string() -> &'static str {
    reported_system_version()
}

/// Returns the iOS build identifier matching [`version_string`] and `kern.osversion`.
pub fn build_version() -> &'static str {
    if version_string() == IOS6_VERSION {
        return IOS6_BUILD_VERSION;
    }
    let major = parsed_version().0;
    LATER_BUILD_VERSIONS
        .iter()
        .rev()
        .find(|(first, _)| *first <= major)
        .map_or(DEFAULT_BUILD_VERSION, |(_, build)| build)
}

/// Returns the release of Darwin, the system under iOS, that goes with [`version_string`].
pub fn darwin_release() -> String {
    let major = parsed_version().0;
    let darwin = match major {
        FIRST_SAME_AS_DARWIN.. => major,
        FIRST_NEWER_MAJOR => major - 1,
        _ => (major + DARWIN_AHEAD).max(OLDEST_DARWIN),
    };
    format!("{darwin}.0.0")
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
