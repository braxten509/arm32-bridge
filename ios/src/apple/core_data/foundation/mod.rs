//! Apple Foundation core services: `NSBundle`, `NSUserDefaults`, `NSNotificationCenter`, and `NSProcessInfo`.
//!
//! Used by `crate::apple::register`, `crate::loader::android`, `crate::apple_system::extra`,
//! `crate::apple::core_data::keychain`, and UIKit modules (`typing`, `uikit`).
//!
//! Uses `crate::apple::core_data::{collections, plist, run_loop, string}`, `crate::apple::shared::object`,
//! `crate::apple_objects::runtime`, `crate::apple_system::{io, libc, mach}`, `crate::apple::screens::typing`,
//! and `crate::loader`.
//!
//! Main parts, in order: submodule declarations (`bundle`, `defaults`, `notifications`, `process`,
//! and tests), public re-exports, Foundation string constant tables, and `register`.

pub mod bundle;
mod bundle_extras;
mod bundle_frameworks;
mod bundle_info;
mod bundle_languages;
pub(crate) mod bundle_loading;
mod bundle_plurals;
mod bundle_search;
mod cloud;
pub mod defaults;
pub mod defaults_shared;
mod functions;
mod key_value_store;
mod metadata_groups;
mod notification_queue;
pub mod notifications;
mod old_memory;
mod old_tables;
mod person_name;
mod process;
mod shared_observers;
mod task_progress;
mod ubiquity_search;

#[cfg(feature = "own_tests")]
mod cloud_tests;
#[cfg(feature = "own_tests")]
mod defaults_shared_tests;
#[cfg(feature = "own_tests")]
mod foundation_tests;

use crate::apple::core_data::string;
use crate::loader::symbols::{leak, Registry};

pub use bundle::{bundle_identifier, home, search_paths_for_directory};
pub use bundle_languages::clear_strings_cache;
pub use defaults::{global_setting, save_changed_defaults, save_changed_defaults_final};
pub use key_value_store::save_changed_key_value_store;
pub use notifications::{forget_notification_observer, has_observer, notification_registrations_naming, post};
pub use process::UNCAUGHT_EXCEPTION_HANDLER;

const SELF_NAMED_CONSTANTS: &[&str] = &[
    "UIApplicationDidBecomeActiveNotification",
    "UIApplicationDidEnterBackgroundNotification",
    "UIApplicationDidFinishLaunchingNotification",
    "UIApplicationWillEnterForegroundNotification",
    "UIApplicationWillResignActiveNotification",
    "UIApplicationWillTerminateNotification",
    "UIApplicationDidReceiveMemoryWarningNotification",
    "UIApplicationWillChangeStatusBarOrientationNotification",
    "UIApplicationDidChangeStatusBarOrientationNotification",
    "UIApplicationDidChangeStatusBarFrameNotification",
    "UIApplicationStatusBarOrientationUserInfoKey",
    "UILocalNotificationDefaultSoundName",
    "UITrackingRunLoopMode",
    "UIApplicationLaunchOptionsLocalNotificationKey",
    "UIApplicationLaunchOptionsRemoteNotificationKey",
    "UIApplicationLaunchOptionsSourceApplicationKey",
    "UIApplicationLaunchOptionsURLKey",
    "UIDeviceOrientationDidChangeNotification",
    "UIScreenDidConnectNotification",
    "UIScreenDidDisconnectNotification",
    "NSInternalInconsistencyException",
    "NSInvalidArgumentException",
    "NSCocoaErrorDomain",
    "NSPOSIXErrorDomain",
    "NSMachErrorDomain",
    "NSURLErrorDomain",
    "NSFilePosixPermissions",
    "NSFileSystemFreeSize",
    "NSFileSystemSize",
    "UIKeyboardWillShowNotification",
    "UIKeyboardDidShowNotification",
    "UIKeyboardWillHideNotification",
    "UIKeyboardDidHideNotification",
    "UIKeyboardWillChangeFrameNotification",
    "UIKeyboardDidChangeFrameNotification",
    "UIKeyboardFrameBeginUserInfoKey",
    "UIKeyboardFrameEndUserInfoKey",
    "UIKeyboardAnimationDurationUserInfoKey",
    "UIKeyboardAnimationCurveUserInfoKey",
    "NSMetadataQueryDidFinishGatheringNotification",
    "NSMetadataQueryDidUpdateNotification",
    "NSMetadataQueryUbiquitousDocumentsScope",
    "NSMetadataQueryUbiquitousDataScope",
    "NSURLUbiquitousItemIsDownloadedKey",
    "NSURLUbiquitousItemIsSyncPausedKey",
    "NSURLUbiquitousItemSupportedSyncControlsKey",
];

const MAPPED_CONSTANTS: &[(&str, &str)] = &[
    ("NSMetadataItemFSNameKey", "kMDItemFSName"),
    ("NSMetadataItemFSCreationDateKey", "kMDItemFSCreationDate"),
    ("NSMetadataItemURLKey", "kMDItemURL"),
    ("NSMetadataItemPathKey", "kMDItemPath"),
    ("ACAccountTypeIdentifierTwitter", "com.apple.twitter"),
    ("ACAccountTypeIdentifierFacebook", "com.apple.facebook"),
    ("ACFacebookAppIdKey", "ACFacebookAppIdKey"),
    ("ACFacebookPermissionsKey", "ACFacebookPermissionsKey"),
    ("ACFacebookAudienceKey", "ACFacebookAudienceKey"),
    ("ACFacebookAudienceEveryone", "everyone"),
    ("ACFacebookAudienceFriends", "friends"),
    ("ACFacebookAudienceOnlyMe", "me"),
    ("NSLocalizedDescriptionKey", "NSLocalizedDescription"),
    (
        "NSStringEncodingDetectionSuggestedEncodingsKey",
        "NSStringEncodingDetectionSuggestedEncodingsKey",
    ),
    (
        "NSStringEncodingDetectionDisallowedEncodingsKey",
        "NSStringEncodingDetectionDisallowedEncodingsKey",
    ),
    (
        "NSStringEncodingDetectionUseOnlySuggestedEncodingsKey",
        "NSStringEncodingDetectionUseOnlySuggestedEncodingsKey",
    ),
    (
        "NSStringEncodingDetectionAllowLossyKey",
        "NSStringEncodingDetectionAllowLossyKey",
    ),
    (
        "NSStringEncodingDetectionFromWindowsKey",
        "NSStringEncodingDetectionFromWindowsKey",
    ),
    (
        "NSStringEncodingDetectionLossySubstitutionKey",
        "NSStringEncodingDetectionLossySubstitutionKey",
    ),
    (
        "NSStringEncodingDetectionLikelyLanguageKey",
        "NSStringEncodingDetectionLikelyLanguageKey",
    ),
    ("NSLocalizedFailureReasonErrorKey", "NSLocalizedFailureReason"),
    ("NSUnderlyingErrorKey", "NSUnderlyingError"),
    ("NSURLErrorFailingURLErrorKey", "NSErrorFailingURLKey"),
    ("NSURLErrorFailingURLStringErrorKey", "NSErrorFailingURLStringKey"),
    ("NSKeyValueChangeKindKey", "kind"),
    ("NSKeyValueChangeNewKey", "new"),
    ("NSKeyValueChangeOldKey", "old"),
    ("NSKeyValueChangeIndexesKey", "indexes"),
    ("NSKeyValueChangeNotificationIsPriorKey", "notificationIsPrior"),
    ("NSDefaultRunLoopMode", "kCFRunLoopDefaultMode"),
    ("kCFRunLoopDefaultMode", "kCFRunLoopDefaultMode"),
    ("kCFBundleIdentifierKey", "CFBundleIdentifier"),
    ("kCFBundleVersionKey", "CFBundleVersion"),
    ("NSLocaleCountryCode", "kCFLocaleCountryCodeKey"),
    ("NSLocaleLanguageCode", "kCFLocaleLanguageCodeKey"),
    ("NSLocaleCurrencyCode", "currency"),
    ("NSLocaleVariantCode", "kCFLocaleVariantCodeKey"),
    ("NSLocaleIdentifier", "kCFLocaleIdentifierKey"),
    ("NSLocaleScriptCode", "kCFLocaleScriptCodeKey"),
];

/// Registers Foundation folders, bundles, defaults, notifications, process info, and constants.
pub fn register(registry: &mut Registry) {
    bundle::register(registry);
    cloud::register();
    metadata_groups::register();
    // After the two before: the iCloud search's part of `NSMetadataQuery`.
    ubiquity_search::register();
    defaults::register();
    notifications::register();
    process::register(registry);
    functions::register(registry);
    old_memory::register(registry);
    old_tables::register(registry);
    person_name::register();
    notification_queue::register();
    shared_observers::register();
    task_progress::register(registry);

    for &name in SELF_NAMED_CONSTANTS {
        named_constant(registry, name);
    }
    for &(name, value) in MAPPED_CONSTANTS {
        registry.data(name, leak(string::make(value)));
    }
}

/// Registers an `NSString` constant whose text is its own symbol name.
fn named_constant(registry: &mut Registry, name: &str) {
    registry.data(name, leak(string::make(name)));
}
