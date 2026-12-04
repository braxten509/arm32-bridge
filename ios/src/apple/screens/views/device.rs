//! `UIDevice` stand-in, iOS version reporting, and persistent device identifier.
//!
//! Used by `views::mod` (`register` and `built_for_ios6` re-export) and `screens::controls`
//! (choosing iOS 6 vs iOS 7+ alert appearance). Uses `super::screen`,
//! `crate::apple::core_data::{foundation, plist, string}`, `crate::apple::services::extras`,
//! `crate::apple::shared::{object, stubs}`, `crate::apple_objects::runtime`, and `crate::apple_system::io`.
//!
//! Main parts, in order: constants and device singleton, `built_for_ios6` and `register`,
//! version/UUID helpers, and `UIDevice` Objective-C methods.

use std::sync::OnceLock;

use super::screen::{app_info, current_interface, plist_text, sdk_major};
use crate::apple::core_data::{foundation, plist, string};
use crate::apple::services::extras;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::stubs::{ignore_bool, return_false, return_nothing, return_true};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::apple_system::io;

const OBJECT_INSTANCE_SIZE: usize = 8;
const IOS6_MAX_SDK_MAJOR: u32 = 6;
const IDIOM_PHONE: isize = 0;
const IDIOM_PAD: isize = 1;
const BATTERY_STATE_FULL: isize = 3;
const UUID_STRING_LENGTH: usize = 36;
const UUID_BYTE_COUNT: usize = 16;

static CURRENT_DEVICE: OnceLock<Id> = OnceLock::new();

/// Reports whether the app was built with the iOS 6 SDK or older.
///
/// Used by UIKit controls (alerts and action sheets) that switch between iOS 6 and iOS 7+ styling.
pub(crate) fn built_for_ios6() -> bool {
    system_version_for(app_info()) == "6.1"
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
            ("isGeneratingDeviceOrientationNotifications", return_true as usize),
            ("beginGeneratingDeviceOrientationNotifications", return_nothing as usize),
            ("endGeneratingDeviceOrientationNotifications", return_nothing as usize),
            ("setBatteryMonitoringEnabled:", ignore_bool as usize),
            ("isBatteryMonitoringEnabled", return_false as usize),
            ("batteryLevel", device_battery_level as usize),
            ("batteryState", device_battery_state as usize),
            ("setProximityMonitoringEnabled:", ignore_bool as usize),
            ("uniqueIdentifier", device_unique_identifier as usize),
            ("identifierForVendor", device_identifier_for_vendor as usize),
        ],
    );
}

/// Returns the iOS version reported to the app based on its build SDK.
///
/// Apps built with the iOS 6 SDK or older get `"6.1"` so they follow their iOS 6 code paths;
/// newer apps get `"8.2"` (Infinity Blade II checks for iOS 8).
pub(super) fn system_version_for(info: Option<&plist::Value>) -> &'static str {
    let sdk = plist_text(info, "DTSDKName")
        .and_then(sdk_major)
        .or_else(|| plist_text(info, "DTPlatformVersion").and_then(sdk_major));
    if sdk.is_some_and(|major| major <= IOS6_MAX_SDK_MAJOR) {
        "6.1"
    } else {
        "8.2"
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

extern "C" fn current_device(_class: Class, _selector: Sel) -> Id {
    *CURRENT_DEVICE.get_or_init(|| runtime::alloc_instance(runtime::class_named("UIDevice")))
}

extern "C" fn device_model(_this: Id, _selector: Sel) -> Id {
    let model = io::device_model();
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
    string::make(system_version_for(app_info()))
}

extern "C" fn device_name(_this: Id, _selector: Sel) -> Id {
    string::make("Game Bridge")
}

extern "C" fn device_idiom(_this: Id, _selector: Sel) -> isize {
    if io::device_model().starts_with("iPad") {
        IDIOM_PAD
    } else {
        IDIOM_PHONE
    }
}

/// Reports the device orientation matching the active interface orientation.
///
/// UIKit assigns the same numeric value (3) to `UIInterfaceOrientationLandscapeRight` and
/// `UIDeviceOrientationLandscapeLeft`, so the interface orientation number matches directly.
extern "C" fn device_orientation(_this: Id, _selector: Sel) -> isize {
    current_interface().orientation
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
