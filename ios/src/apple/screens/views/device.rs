//! `UIDevice` stand-in, live physical orientation notifications, iOS version reporting, and device ID.
//!
//! Used by `views::mod` (`register`, `built_for_ios6`, and `update_orientation_from_gravity`),
//! `screens::controls` (choosing iOS 6 vs iOS 7+ alert appearance), and `services::system::motion`
//! (feeding gravity vectors from Android hardware sensors).
//!
//! Uses `super::screen`, `crate::apple::core_data::{foundation, plist, string}`,
//! `crate::apple::services::extras`, `crate::apple::shared::{object, properties, stubs}`,
//! `crate::apple_objects::runtime`, and `crate::apple_system::system_information`.
//!
//! Main parts, in order: orientation/device constants and shared statics, `built_for_ios6`,
//! `update_orientation_from_gravity`, `register`, orientation/version/UUID helpers, and `UIDevice`
//! Objective-C methods.

use std::sync::atomic::{AtomicIsize, AtomicUsize, Ordering};
use std::sync::OnceLock;

use super::screen::{app_info, current_interface, plist_text, sdk_major};
use crate::apple::core_data::{foundation, plist, string};
use crate::apple::services::extras;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::define_property;
use crate::apple::shared::stubs::{return_false, return_nothing, return_true};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::apple_system::system_information;

const OBJECT_INSTANCE_SIZE: usize = 8;
const IOS6_MAX_SDK_MAJOR: u32 = 6;
const IOS6_VERSION: &str = "6.1";
/// What newer apps are told, unless they need a later one (Infinity Blade II checks for iOS 8).
const USUAL_VERSION: &str = "8.2";
const SCENES_VERSION: &str = "13.0";
const IDIOM_PHONE: isize = 0;
const IDIOM_PAD: isize = 1;
const BATTERY_STATE_FULL: isize = 3;
const UUID_STRING_LENGTH: usize = 36;
const UUID_BYTE_COUNT: usize = 16;

/// `UIDeviceOrientationUnknown`.
const ORIENTATION_UNKNOWN: isize = 0;
/// `UIDeviceOrientationPortrait`.
const ORIENTATION_PORTRAIT: isize = 1;
/// `UIDeviceOrientationPortraitUpsideDown`.
const ORIENTATION_PORTRAIT_UPSIDE_DOWN: isize = 2;
/// `UIDeviceOrientationLandscapeLeft` (home button on right, top edge on left).
const ORIENTATION_LANDSCAPE_LEFT: isize = 3;
/// `UIDeviceOrientationLandscapeRight` (home button on left, top edge on right).
const ORIENTATION_LANDSCAPE_RIGHT: isize = 4;
/// `UIDeviceOrientationFaceUp`.
const ORIENTATION_FACE_UP: isize = 5;
/// `UIDeviceOrientationFaceDown`.
const ORIENTATION_FACE_DOWN: isize = 6;

/// Lower acceleration magnitude (in g) below which freefall samples do not flip orientation.
const MINIMUM_GRAVITY_MAGNITUDE: f64 = 0.5;
/// Upper acceleration magnitude (in g) above which shake spikes do not flip orientation.
const MAXIMUM_GRAVITY_MAGNITUDE: f64 = 1.8;
/// Normalized `|z|` threshold required to enter `FaceUp` or `FaceDown`.
const FLAT_ENTER_THRESHOLD: f64 = 0.82;
/// Normalized `|z|` threshold below which the device leaves `FaceUp` or `FaceDown`.
const FLAT_EXIT_THRESHOLD: f64 = 0.72;
/// Axis dominance multiplier preventing flicker near 45-degree portrait/landscape diagonals.
const AXIS_HYSTERESIS_RATIO: f64 = 1.15;
const ORIENTATION_NOTIFICATION: &str = "UIDeviceOrientationDidChangeNotification";

static CURRENT_DEVICE: OnceLock<Id> = OnceLock::new();
/// Latest physical orientation derived from hardware gravity (`0` until a sensor reading arrives).
static PHYSICAL_ORIENTATION: AtomicIsize = AtomicIsize::new(ORIENTATION_UNKNOWN);
/// Active nesting depth of `-beginGeneratingDeviceOrientationNotifications`.
static ORIENTATION_GENERATING_COUNT: AtomicUsize = AtomicUsize::new(0);

/// Reports whether the app was built with the iOS 6 SDK or older.
///
/// Used by UIKit controls (alerts and action sheets) that switch between iOS 6 and iOS 7+ styling.
pub(crate) fn built_for_ios6() -> bool {
    reported_system_version() == IOS6_VERSION
}

/// The iOS version this app is told it runs on.
pub(crate) fn reported_system_version() -> &'static str {
    static VERSION: OnceLock<String> = OnceLock::new();
    VERSION.get_or_init(|| system_version_for(app_info()))
}

/// Updates physical `UIDevice.orientation` from an iOS-signed gravity vector and notifies observers.
///
/// Must be called on the main thread. Ignores freefall and violent shake magnitudes so orientation
/// stays steady during shake gestures, and applies hysteresis near flat and 45-degree boundaries.
pub(crate) fn update_orientation_from_gravity(x: f64, y: f64, z: f64) {
    let previous = PHYSICAL_ORIENTATION.load(Ordering::Acquire);
    let Some(next) = classify_orientation(x, y, z, previous) else {
        return;
    };
    if next == previous {
        return;
    }
    PHYSICAL_ORIENTATION.store(next, Ordering::Release);
    if ORIENTATION_GENERATING_COUNT.load(Ordering::Acquire) > 0 {
        let center = runtime::send(runtime::class_named("NSNotificationCenter"), "defaultCenter", &[]);
        let device = current_device(runtime::class_named("UIDevice"), 0);
        runtime::send(
            center,
            "postNotificationName:object:",
            &[string::make(ORIENTATION_NOTIFICATION), device],
        );
    }
}

/// Resets physical orientation and notification-generation nesting between unit tests.
#[cfg(feature = "own_tests")]
pub(crate) fn reset_orientation_for_tests() {
    PHYSICAL_ORIENTATION.store(ORIENTATION_UNKNOWN, Ordering::Release);
    ORIENTATION_GENERATING_COUNT.store(0, Ordering::Release);
}

/// Registers `UIDevice` and its Objective-C methods.
pub(super) fn register() {
    let device = define_class("UIDevice", "NSObject", OBJECT_INSTANCE_SIZE);
    class_methods(device, &[("currentDevice", current_device as usize)]);
    methods(
        device,
        &[
            ("model", device_model as usize),
            ("localizedModel", device_model as usize),
            ("systemName", device_system_name as usize),
            ("systemVersion", device_system_version as usize),
            ("name", device_name as usize),
            ("userInterfaceIdiom", device_idiom as usize),
            ("orientation", device_orientation as usize),
            ("isMultitaskingSupported", return_true as usize),
            (
                "isGeneratingDeviceOrientationNotifications",
                device_generating_orientation as usize,
            ),
            (
                "beginGeneratingDeviceOrientationNotifications",
                device_begin_orientation as usize,
            ),
            (
                "endGeneratingDeviceOrientationNotifications",
                device_end_orientation as usize,
            ),
            ("setBatteryMonitoringEnabled:", device_set_battery_monitoring as usize),
            ("isBatteryMonitoringEnabled", device_battery_monitoring as usize),
            ("batteryLevel", device_battery_level as usize),
            ("batteryState", device_battery_state as usize),
            (
                "setProximityMonitoringEnabled:",
                device_set_proximity_monitoring as usize,
            ),
            ("isProximityMonitoringEnabled", device_proximity_monitoring as usize),
            ("proximityState", return_false as usize),
            ("playInputClick", return_nothing as usize),
            ("uniqueIdentifier", device_unique_identifier as usize),
            ("identifierForVendor", device_identifier_for_vendor as usize),
        ],
    );
}

/// Returns the iOS version reported to the app based on its build SDK.
///
/// Apps built with the iOS 6 SDK or older get `"6.1"` so they follow their iOS 6 code paths;
/// newer apps get `"8.2"`, or the oldest iOS they say they run on when that is later. An app that
/// starts with scenes gets at least iOS 13, which brought them: on an older one it would start itself
/// from its app delegate too, and so twice.
pub(super) fn system_version_for(info: Option<&plist::Value>) -> String {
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

/// Maps an iOS-signed gravity vector `(x, y, z)` to a `UIDeviceOrientation` constant.
fn classify_orientation(x: f64, y: f64, z: f64, current: isize) -> Option<isize> {
    let magnitude = (x * x + y * y + z * z).sqrt();
    if !(MINIMUM_GRAVITY_MAGNITUDE..=MAXIMUM_GRAVITY_MAGNITUDE).contains(&magnitude) {
        return None;
    }
    let normalized_x = x / magnitude;
    let normalized_y = y / magnitude;
    let normalized_z = z / magnitude;
    let was_flat = matches!(current, ORIENTATION_FACE_UP | ORIENTATION_FACE_DOWN);

    if normalized_z <= -FLAT_ENTER_THRESHOLD {
        return Some(ORIENTATION_FACE_UP);
    }
    if normalized_z >= FLAT_ENTER_THRESHOLD {
        return Some(ORIENTATION_FACE_DOWN);
    }
    if was_flat && normalized_z.abs() >= FLAT_EXIT_THRESHOLD {
        return Some(current);
    }

    let absolute_x = normalized_x.abs();
    let absolute_y = normalized_y.abs();
    if absolute_y > absolute_x * AXIS_HYSTERESIS_RATIO {
        Some(if normalized_y < 0.0 {
            ORIENTATION_PORTRAIT
        } else {
            ORIENTATION_PORTRAIT_UPSIDE_DOWN
        })
    } else if absolute_x > absolute_y * AXIS_HYSTERESIS_RATIO {
        Some(if normalized_x < 0.0 {
            ORIENTATION_LANDSCAPE_LEFT
        } else {
            ORIENTATION_LANDSCAPE_RIGHT
        })
    } else if !was_flat && current != ORIENTATION_UNKNOWN {
        Some(current)
    } else if absolute_y >= absolute_x {
        Some(if normalized_y <= 0.0 {
            ORIENTATION_PORTRAIT
        } else {
            ORIENTATION_PORTRAIT_UPSIDE_DOWN
        })
    } else {
        Some(if normalized_x < 0.0 {
            ORIENTATION_LANDSCAPE_LEFT
        } else {
            ORIENTATION_LANDSCAPE_RIGHT
        })
    }
}

fn stable_id() -> String {
    let path = format!("{}/Library/device-id", foundation::home());
    if let Ok(text) = std::fs::read_to_string(&path) {
        if text.trim().len() == UUID_STRING_LENGTH {
            return text.trim().to_string();
        }
    }
    let mut bytes = [0u8; UUID_BYTE_COUNT];
    unsafe { libc::getrandom(bytes.as_mut_ptr() as *mut _, UUID_BYTE_COUNT, 0) };
    bytes[6] = (bytes[6] & 0x0F) | 0x40;
    bytes[8] = (bytes[8] & 0x3F) | 0x80;
    let hex: Vec<String> = bytes.iter().map(|byte| format!("{byte:02X}")).collect();
    let text = format!(
        "{}-{}-{}-{}-{}",
        hex[0..4].concat(),
        hex[4..6].concat(),
        hex[6..8].concat(),
        hex[8..10].concat(),
        hex[10..16].concat()
    );
    let _ = std::fs::write(&path, &text);
    text
}

define_property!(
    device_battery_monitoring,
    device_set_battery_monitoring,
    "batteryMonitoringEnabled",
    bool,
    false
);
define_property!(
    device_proximity_monitoring,
    device_set_proximity_monitoring,
    "proximityMonitoringEnabled",
    bool,
    false
);

extern "C" fn current_device(_class: Class, _selector: Sel) -> Id {
    *CURRENT_DEVICE.get_or_init(|| runtime::alloc_instance(runtime::class_named("UIDevice")))
}

extern "C" fn device_model(_this: Id, _selector: Sel) -> Id {
    let model = system_information::device_model();
    string::make(if model.starts_with("iPad") {
        "iPad"
    } else if model.starts_with("iPod") {
        "iPod touch"
    } else {
        "iPhone"
    })
}

extern "C" fn device_system_name(_this: Id, _selector: Sel) -> Id {
    string::make("iPhone OS")
}

extern "C" fn device_system_version(_this: Id, _selector: Sel) -> Id {
    string::make(reported_system_version())
}

extern "C" fn device_name(_this: Id, _selector: Sel) -> Id {
    string::make("Game Bridge")
}

extern "C" fn device_idiom(_this: Id, _selector: Sel) -> isize {
    if system_information::device_model().starts_with("iPad") {
        IDIOM_PAD
    } else {
        IDIOM_PHONE
    }
}

/// Reports the physical orientation derived from motion sensors, falling back to interface orientation.
///
/// Before any sensor sample arrives, UIKit's interface orientation number matches
/// `UIDeviceOrientation` directly (for example, value 3 is both interface landscape-right and
/// device landscape-left).
extern "C" fn device_orientation(_this: Id, _selector: Sel) -> isize {
    let physical = PHYSICAL_ORIENTATION.load(Ordering::Acquire);
    if physical != ORIENTATION_UNKNOWN {
        physical
    } else {
        current_interface().orientation
    }
}

extern "C" fn device_generating_orientation(_this: Id, _selector: Sel) -> bool {
    ORIENTATION_GENERATING_COUNT.load(Ordering::Acquire) > 0
}

extern "C" fn device_begin_orientation(_this: Id, _selector: Sel) {
    ORIENTATION_GENERATING_COUNT.fetch_add(1, Ordering::AcqRel);
}

extern "C" fn device_end_orientation(_this: Id, _selector: Sel) {
    let _ = ORIENTATION_GENERATING_COUNT.fetch_update(Ordering::AcqRel, Ordering::Acquire, |count| {
        Some(count.saturating_sub(1))
    });
}

extern "C" fn device_battery_level(_this: Id, _selector: Sel) -> f32 {
    1.0
}

extern "C" fn device_battery_state(_this: Id, _selector: Sel) -> isize {
    BATTERY_STATE_FULL
}

extern "C" fn device_unique_identifier(_this: Id, _selector: Sel) -> Id {
    string::make(&stable_id().replace('-', "").to_lowercase())
}

extern "C" fn device_identifier_for_vendor(_this: Id, _selector: Sel) -> Id {
    extras::uuid_from_string(&stable_id())
}
