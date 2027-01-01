//! The version number a game is told it has, when its player turned on "Pretend to be up to date".
//!
//! Some games ask their server whether their version is still good, and stop when it is too old. With
//! `IOS_TOLD_VERSION=2.22.98` every game reads that number as its own instead of the one in its `Info.plist`.
//! The phone app sets it from the game's settings (`GameSettings.kt`); with no number nothing changes.
//!
//! Used by `super::foundation::bundle` and `super::core_foundation::bundles`, which read the app's own `Info.plist`.
//! Uses `super::plist`.
//!
//! Main parts, in order: `apply`, and `told`, the number from the switch.

use super::plist::Value;

const VERSION_KEY: &str = "CFBundleShortVersionString";
const BUILD_KEY: &str = "CFBundleVersion";

/// The number the player's setting gives.
fn told() -> Option<String> {
    std::env::var("IOS_TOLD_VERSION")
        .ok()
        .filter(|number| !number.is_empty())
}

/// Puts the told version into the app's own `Info.plist` contents.
///
/// The build number only changes when it was the same as the version. Otherwise it counts something of
/// the game's own, and no one outside the game knows its newer value.
pub fn apply(info: &mut Value) {
    let (Some(number), Value::Dict(entries)) = (told(), info) else {
        return;
    };
    let text_of = |key: &str| {
        entries.iter().find_map(|(name, value)| match value {
            Value::String(text) if name == key => Some(text.clone()),
            _ => None,
        })
    };
    let own = text_of(VERSION_KEY);
    let same_build = own.is_some() && own == text_of(BUILD_KEY);
    crate::log!(
        "the game is told it is version {number} (its own is {})",
        own.as_deref().unwrap_or("not given")
    );
    entries.retain(|(name, _)| name != VERSION_KEY && !(same_build && name == BUILD_KEY));
    entries.push((VERSION_KEY.to_string(), Value::String(number.clone())));
    if same_build {
        entries.push((BUILD_KEY.to_string(), Value::String(number)));
    }
}
