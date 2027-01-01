//! The pictures a game gives a `UINavigationBar` or `UIToolbar` of its own: setting and reading them.
//!
//! Used by `super::register`. Uses `super::{bar_layout, helpers}`, which draws the pictures, and
//! `shared::{object, properties}`.
//!
//! Each place and set of bar metrics keeps its own background, as on Apple; the bar draws the one for the
//! usual metrics. Looks set with a `UIBarAppearance` are elsewhere and come before these.
//!
//! Main parts, in order: `register`, backgrounds, the shadow and the back indicator.

use super::bar_layout::{refresh_bar, BAR_PICTURE, BAR_SHADOW};
use super::helpers::get_id;
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::{define_property, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};

/// `UIBarPosition`: any, bottom, top and top attached.
const POSITIONS: usize = 4;
/// `UIBarPositionAny`, which the calls without a position mean.
const ANY_POSITION: isize = 0;
/// The background kept for each position, then for each `UIBarMetrics`: default, compact and the two
/// with a prompt.
const BACKGROUNDS: [[&str; 4]; POSITIONS] = [
    [
        "barPictureAny",
        "barPictureAnyCompact",
        "barPictureAnyPrompt",
        "barPictureAnyCompactPrompt",
    ],
    [
        "barPictureBottom",
        "barPictureBottomCompact",
        "barPictureBottomPrompt",
        "barPictureBottomCompactPrompt",
    ],
    [
        "barPictureTop",
        "barPictureTopCompact",
        "barPictureTopPrompt",
        "barPictureTopCompactPrompt",
    ],
    [
        "barPictureHigh",
        "barPictureHighCompact",
        "barPictureHighPrompt",
        "barPictureHighCompactPrompt",
    ],
];
const SHADOWS: [&str; POSITIONS] = ["barShadowAny", "barShadowBottom", "barShadowTop", "barShadowHigh"];
pub(super) const BACK_INDICATOR: &str = "barBackIndicator";

pub(super) fn register() {
    let navigation = runtime::class_named("UINavigationBar");
    methods(
        navigation,
        &[
            ("setBackgroundImage:forBarMetrics:", set_background as usize),
            ("backgroundImageForBarMetrics:", background as usize),
            (
                "setBackgroundImage:forBarPosition:barMetrics:",
                set_background_at as usize,
            ),
            ("backgroundImageForBarPosition:barMetrics:", background_at as usize),
            ("setShadowImage:", set_shadow as usize),
            ("shadowImage", shadow as usize),
            ("backIndicatorImage", back_indicator as usize),
            ("setBackIndicatorImage:", set_back_indicator as usize),
            ("backIndicatorTransitionMaskImage", back_mask as usize),
            ("setBackIndicatorTransitionMaskImage:", set_back_mask as usize),
        ],
    );
    methods(
        runtime::class_named("UIToolbar"),
        &[
            (
                "setBackgroundImage:forToolbarPosition:barMetrics:",
                set_background_at as usize,
            ),
            ("backgroundImageForToolbarPosition:barMetrics:", background_at as usize),
            ("setShadowImage:", set_shadow as usize),
            ("setShadowImage:forToolbarPosition:", set_shadow_at as usize),
            ("shadowImageForToolbarPosition:", shadow_at as usize),
        ],
    );
}

// ----- Backgrounds -----

/// Where the background of a position and metrics is kept; nothing for values Apple does not have.
fn background_key(position: isize, metrics: isize) -> Option<&'static str> {
    let metrics = match metrics {
        0 => 0,
        1 => 1,
        101 => 2,
        102 => 3,
        _ => return None,
    };
    let places = BACKGROUNDS.get(usize::try_from(position).ok()?)?;
    Some(places[metrics])
}

extern "C" fn set_background_at(this: Id, _: Sel, image: Id, position: isize, metrics: isize) {
    let Some(key) = background_key(position, metrics) else {
        return;
    };
    property_set_object(this, key, image);
    if metrics == 0 {
        property_set_object(this, BAR_PICTURE, image);
        refresh_bar(this);
    }
}

extern "C" fn set_background(this: Id, selector: Sel, image: Id, metrics: isize) {
    set_background_at(this, selector, image, ANY_POSITION, metrics);
}

extern "C" fn background_at(this: Id, _: Sel, position: isize, metrics: isize) -> Id {
    background_key(position, metrics).map_or(0, |key| get_id(this, key))
}

extern "C" fn background(this: Id, selector: Sel, metrics: isize) -> Id {
    background_at(this, selector, ANY_POSITION, metrics)
}

// ----- The shadow and the back indicator -----

extern "C" fn set_shadow_at(this: Id, _: Sel, image: Id, position: isize) {
    let Some(&key) = usize::try_from(position).ok().and_then(|place| SHADOWS.get(place)) else {
        return;
    };
    property_set_object(this, key, image);
    property_set_object(this, BAR_SHADOW, image);
    refresh_bar(this);
}

extern "C" fn set_shadow(this: Id, selector: Sel, image: Id) {
    set_shadow_at(this, selector, image, ANY_POSITION);
}

extern "C" fn shadow(this: Id, _: Sel) -> Id {
    get_id(this, SHADOWS[0])
}

extern "C" fn shadow_at(this: Id, _: Sel, position: isize) -> Id {
    let key = usize::try_from(position).ok().and_then(|place| SHADOWS.get(place));
    key.map_or(0, |&key| get_id(this, key))
}

define_property!(back_indicator, set_back_indicator_raw, "barBackIndicator", id, 0);
define_property!(back_mask, set_back_mask, "barBackIndicatorMask", id, 0);

extern "C" fn set_back_indicator(this: Id, selector: Sel, image: Id) {
    set_back_indicator_raw(this, selector, image);
    refresh_bar(this);
}
