//! `UIColor`'s system colors, with the values Apple's design guide lists for the light look.
//!
//! Used by `super::register`. Uses `shared::object`, `screens::views` for making colors, and
//! `apple_objects::runtime`.
//!
//! Main parts, in order: the table, `register`, and the one function behind every name.

use std::collections::HashMap;
use std::sync::OnceLock;

use crate::apple::screens::views::color;
use crate::apple::shared::object::class_methods;
use crate::apple_objects::runtime::{self, Class, Id, Sel};

/// Red, green and blue out of 255, and how opaque.
const COLORS: &[(&str, [u8; 3], f64)] = &[
    ("systemRedColor", [255, 59, 48], 1.0),
    ("systemGreenColor", [52, 199, 89], 1.0),
    ("systemBlueColor", [0, 122, 255], 1.0),
    ("systemOrangeColor", [255, 149, 0], 1.0),
    ("systemYellowColor", [255, 204, 0], 1.0),
    ("systemPinkColor", [255, 45, 85], 1.0),
    ("systemPurpleColor", [175, 82, 222], 1.0),
    ("systemTealColor", [48, 176, 199], 1.0),
    ("systemIndigoColor", [88, 86, 214], 1.0),
    ("systemMintColor", [0, 199, 190], 1.0),
    ("systemCyanColor", [50, 173, 230], 1.0),
    ("systemBrownColor", [162, 132, 94], 1.0),
    ("systemGrayColor", [142, 142, 147], 1.0),
    ("systemGray2Color", [174, 174, 178], 1.0),
    ("systemGray3Color", [199, 199, 204], 1.0),
    ("systemGray4Color", [209, 209, 214], 1.0),
    ("systemGray5Color", [229, 229, 234], 1.0),
    ("systemGray6Color", [242, 242, 247], 1.0),
    ("tintColor", [0, 122, 255], 1.0),
    ("labelColor", [0, 0, 0], 1.0),
    ("secondaryLabelColor", [60, 60, 67], 0.6),
    ("tertiaryLabelColor", [60, 60, 67], 0.3),
    ("quaternaryLabelColor", [60, 60, 67], 0.18),
    ("linkColor", [0, 122, 255], 1.0),
    ("placeholderTextColor", [60, 60, 67], 0.3),
    ("separatorColor", [60, 60, 67], 0.29),
    ("opaqueSeparatorColor", [198, 198, 200], 1.0),
    ("systemBackgroundColor", [255, 255, 255], 1.0),
    ("secondarySystemBackgroundColor", [242, 242, 247], 1.0),
    ("tertiarySystemBackgroundColor", [255, 255, 255], 1.0),
    ("systemGroupedBackgroundColor", [242, 242, 247], 1.0),
    ("secondarySystemGroupedBackgroundColor", [255, 255, 255], 1.0),
    ("tertiarySystemGroupedBackgroundColor", [242, 242, 247], 1.0),
    ("systemFillColor", [120, 120, 128], 0.2),
    ("secondarySystemFillColor", [120, 120, 128], 0.16),
    ("tertiarySystemFillColor", [118, 118, 128], 0.12),
    ("quaternarySystemFillColor", [116, 116, 128], 0.08),
];

/// One object for each name, so that games may compare them by address.
static MADE: OnceLock<HashMap<Sel, Id>> = OnceLock::new();

pub(super) fn register() {
    let class = runtime::class_named("UIColor");
    let missing: Vec<(&str, usize)> = COLORS
        .iter()
        .filter(|(name, ..)| !runtime::responds(class, name))
        .map(|(name, ..)| (*name, system_color as usize))
        .collect();
    class_methods(class, &missing);
}

extern "C" fn system_color(_class: Class, selector: Sel) -> Id {
    let made = MADE.get_or_init(|| {
        COLORS
            .iter()
            .map(|&(name, [red, green, blue], alpha)| {
                let part = |value: u8| f64::from(value) / 255.0;
                (runtime::sel(name), color(part(red), part(green), part(blue), alpha))
            })
            .collect()
    });
    made.get(&selector).copied().unwrap_or(0)
}
