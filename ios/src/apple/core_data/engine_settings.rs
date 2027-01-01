//! Choices a game engine offers in the app's `Info.plist`, answered the way that suits Game Bridge.
//!
//! Flutter draws into shared picture memory by default and hands each finished picture to a plain layer.
//! Its own documented switch `FLTUseFlutterMetalLayer` makes it use Apple's Metal layer instead, which is
//! shown here straight from the graphics chip. A game that sets the switch itself keeps its own answer.
//!
//! Used by `super::foundation::bundle` and `super::core_foundation::bundles`, which read the app's own `Info.plist`.
//! Uses `super::plist`.
//!
//! Main parts, in order: the switch's name and the engine's folder, and `apply`.

use super::plist::Value;
use std::path::Path;

const FLUTTER_LAYER_KEY: &str = "FLTUseFlutterMetalLayer";
const FLUTTER_ENGINE: &str = "Frameworks/Flutter.framework";

/// Adds the engine's choices to the `Info.plist` contents of the app in `app_folder`.
pub fn apply(info: &mut Value, app_folder: &str) {
    let Value::Dict(entries) = info else { return };
    let says_itself = entries.iter().any(|(name, _)| name == FLUTTER_LAYER_KEY);
    if !says_itself && Path::new(app_folder).join(FLUTTER_ENGINE).is_dir() {
        entries.push((FLUTTER_LAYER_KEY.to_string(), Value::Bool(false)));
    }
}
