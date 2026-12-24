//! What each `NSBundle` reports from its `Info.plist`, Apple's own frameworks included.
//!
//! A bundle opened by path reads its folder's `Info.plist` once, as on Apple. Apple's frameworks
//! (`/System/Library/Frameworks/<name>.framework`) have no folder here, so they report the
//! identifier and names a device's copy has, from the table below.
//!
//! Used by `super::{bundle, bundle_extras, bundle_loading, bundle_search}`. Uses `super::bundle`,
//! `crate::apple::core_data::{collections, plist, string}`, and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: the info cache and framework table, `info_for_bundle`, the `NSBundle`
//! info handlers, `framework_at`, and `framework_info`.

use std::collections::HashMap;
use std::sync::Mutex;

use super::bundle::{bundle_identifier, bundle_path_of, info_dictionary_object, is_main_bundle};
use crate::apple::core_data::{collections, plist, string};
use crate::apple_objects::runtime::{Id, Sel};

/// `Info.plist` contents of the bundles opened by path, read once per folder as on Apple.
static INFOS: Mutex<Option<HashMap<String, Id>>> = Mutex::new(None);

/// Where Apple's frameworks live on a device.
const FRAMEWORKS_FOLDER: &str = "/System/Library/Frameworks/";

/// One of Apple's frameworks: its name and its `CFBundleIdentifier`.
pub(super) type Framework = (&'static str, &'static str);

/// The iOS 6.1 frameworks that have an `Info.plist`. The identifiers are copied from Apple's own
/// files, which is why several do not follow the `com.apple.<name>` pattern. Frameworks Apple
/// added later are left out, so a program that looks for one by path is told it is missing.
const FRAMEWORKS: &[Framework] = &[
    ("Accelerate", "com.apple.Accelerate"),
    ("Accounts", "com.apple.Accounts"),
    ("AddressBook", "com.apple.AddressBook"),
    ("AddressBookUI", "com.apple.AddressBookUI"),
    ("AdSupport", "com.apple.AdSupport"),
    ("AssetsLibrary", "com.yourcompany.AssetsLibrary"),
    ("AudioToolbox", "com.apple.audio.toolbox.AudioToolbox"),
    ("AudioUnit", "com.apple.audio.units.AudioUnit"),
    ("AVFoundation", "com.apple.avfoundation"),
    ("CFNetwork", "com.apple.CFNetwork"),
    ("CoreAudio", "com.apple.audio.CoreAudio"),
    ("CoreBluetooth", "com.apple.CoreBluetooth"),
    ("CoreData", "com.apple.CoreData"),
    ("CoreFoundation", "com.apple.CoreFoundation"),
    ("CoreImage", "com.apple.CoreImage"),
    ("CoreLocation", "com.apple.corelocation"),
    ("CoreMedia", "com.apple.CoreMedia"),
    ("CoreMIDI", "com.apple.audio.midi.CoreMIDI"),
    ("CoreMotion", "com.apple.coremotion"),
    ("CoreTelephony", "com.apple.coretelephony"),
    ("CoreText", "com.apple.CoreText"),
    ("CoreVideo", "com.apple.CoreVideo"),
    ("EventKit", "com.apple.eventkit"),
    ("EventKitUI", "com.apple.eventkitui"),
    ("ExternalAccessory", "com.apple.ExternalAccessory"),
    ("Foundation", "com.apple.Foundation"),
    ("GameKit", "com.apple.GameKit"),
    ("GLKit", "com.apple.GLKit"),
    ("iAd", "com.apple.iAd"),
    ("ImageIO", "com.apple.ImageIO.framework"),
    ("MapKit", "com.apple.MapKit"),
    ("MediaPlayer", "com.apple.MediaPlayer"),
    ("MediaToolbox", "com.apple.MediaToolbox"),
    ("MessageUI", "com.apple.messageui"),
    ("MobileCoreServices", "com.apple.MobileCoreServices"),
    ("NewsstandKit", "com.apple.NewsstandKit"),
    ("OpenAL", "com.apple.audio.OpenAL"),
    ("OpenGLES", "com.apple.opengles"),
    ("PassKit", "com.apple.PassKit"),
    ("QuartzCore", "com.apple.QuartzCore"),
    ("QuickLook", "com.apple.QuickLook"),
    ("Security", "com.apple.Security"),
    ("Social", "com.apple.sociald.Social"),
    ("StoreKit", "com.apple.StoreKit"),
    ("SystemConfiguration", "com.apple.SystemConfiguration"),
    ("Twitter", "com.apple.Twitter"),
    ("UIKit", "com.apple.UIKit"),
    ("VideoToolbox", "com.apple.VideoToolbox"),
];

/// The `Info.plist` contents of bundle `this`, empty when its folder has none.
pub(super) fn info_for_bundle(this: Id) -> Id {
    if is_main_bundle(this) {
        return info_dictionary_object();
    }
    let path = bundle_path_of(this);
    if let Some(&info) = INFOS.lock().unwrap().as_ref().and_then(|table| table.get(&path)) {
        return info;
    }
    let info = match framework_at(&path) {
        Some(framework) => framework_info(framework),
        None => match std::fs::read(format!("{path}/Info.plist"))
            .ok()
            .and_then(|bytes| plist::parse(&bytes))
        {
            Some(value) => plist::to_object(&value),
            None => collections::dictionary_from(&[]),
        },
    };
    *INFOS
        .lock()
        .unwrap()
        .get_or_insert_with(Default::default)
        .entry(path)
        .or_insert(info)
}

/// `-[NSBundle bundleIdentifier]`: the bundle's own `CFBundleIdentifier`, nil when it has none.
pub(super) extern "C" fn bundle_identifier_method(this: Id, _: Sel) -> Id {
    if is_main_bundle(this) {
        return string::make(&bundle_identifier());
    }
    collections::dictionary_get(info_for_bundle(this), string::make("CFBundleIdentifier"))
}

/// `-[NSBundle infoDictionary]`, also used for `localizedInfoDictionary`.
pub(super) extern "C" fn info_dictionary(this: Id, _: Sel) -> Id {
    info_for_bundle(this)
}

/// `-[NSBundle objectForInfoDictionaryKey:]`.
pub(super) extern "C" fn object_for_info_key(this: Id, _: Sel, key: Id) -> Id {
    collections::dictionary_get(info_for_bundle(this), key)
}

/// The framework at `path` (`/System/Library/Frameworks/<name>.framework`) when a device has it.
/// It needs no folder here: `classNamed:` finds its classes in this layer (Unity opens
/// AdSupport this way to read the advertising identifier).
pub(super) fn framework_at(path: &str) -> Option<Framework> {
    let name = path.strip_prefix(FRAMEWORKS_FOLDER)?.strip_suffix(".framework")?;
    FRAMEWORKS.iter().find(|(known, _)| *known == name).copied()
}

/// The `Info.plist` contents of `framework`: its identifier, program name and bundle kind.
/// Version numbers are left out, since they change with every iOS release.
fn framework_info((name, identifier): Framework) -> Id {
    let pairs = [
        ("CFBundleIdentifier", identifier),
        ("CFBundleExecutable", name),
        ("CFBundleName", name),
        ("CFBundlePackageType", "FMWK"),
        ("CFBundleInfoDictionaryVersion", "6.0"),
    ];
    let list: Vec<(Id, Id)> = pairs
        .iter()
        .map(|(key, value)| (string::make(key), string::make(value)))
        .collect();
    collections::dictionary_from(&list)
}
