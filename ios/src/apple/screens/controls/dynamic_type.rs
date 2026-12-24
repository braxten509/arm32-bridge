//! Dynamic Type: content size categories, text styles, font weights and the methods that take them.
//!
//! Used by `super::register`, after `fonts::register` (the `UIFont` class must exist) and after
//! `screens::views` made `UIApplication`. Uses `super::fonts`, `core_data::string`,
//! `shared::object`, `apple_objects::runtime`, and `loader::symbols`.
//!
//! The device is at Apple's default text size, Large: there is no setting here to change it.
//!
//! Main parts, in order: the category, text style and weight tables, `register`, the two content
//! size category functions, and the `UIFont` and `UIApplication` methods.

use std::sync::OnceLock;

use super::fonts::{font, BOLD_FONT, SYSTEM_FONT};
use crate::apple::core_data::string;
use crate::apple::shared::object::{class_methods, methods};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::loader::symbols::{leak, Registry};

/// `UIContentSizeCategory` symbols and strings in Apple's order: unspecified, then small to large.
const CONTENT_SIZE_CATEGORIES: [(&str, &str); 13] = [
    (
        "UIContentSizeCategoryUnspecified",
        "_UICTContentSizeCategoryUnspecified",
    ),
    ("UIContentSizeCategoryExtraSmall", "UICTContentSizeCategoryXS"),
    ("UIContentSizeCategorySmall", "UICTContentSizeCategoryS"),
    ("UIContentSizeCategoryMedium", "UICTContentSizeCategoryM"),
    ("UIContentSizeCategoryLarge", "UICTContentSizeCategoryL"),
    ("UIContentSizeCategoryExtraLarge", "UICTContentSizeCategoryXL"),
    ("UIContentSizeCategoryExtraExtraLarge", "UICTContentSizeCategoryXXL"),
    (
        "UIContentSizeCategoryExtraExtraExtraLarge",
        "UICTContentSizeCategoryXXXL",
    ),
    (
        "UIContentSizeCategoryAccessibilityMedium",
        "UICTContentSizeCategoryAccessibilityM",
    ),
    (
        "UIContentSizeCategoryAccessibilityLarge",
        "UICTContentSizeCategoryAccessibilityL",
    ),
    (
        "UIContentSizeCategoryAccessibilityExtraLarge",
        "UICTContentSizeCategoryAccessibilityXL",
    ),
    (
        "UIContentSizeCategoryAccessibilityExtraExtraLarge",
        "UICTContentSizeCategoryAccessibilityXXL",
    ),
    (
        "UIContentSizeCategoryAccessibilityExtraExtraExtraLarge",
        "UICTContentSizeCategoryAccessibilityXXXL",
    ),
];
/// Where `Large` and the first accessibility size stand in `CONTENT_SIZE_CATEGORIES`.
const LARGE_CATEGORY: usize = 4;
const FIRST_ACCESSIBILITY_CATEGORY: usize = 8;

/// Text style strings with their point size and whether they are semibold, at the Large size.
const TEXT_STYLES: [(&str, f64, bool); 11] = [
    ("UICTFontTextStyleTitle0", 34.0, false),
    ("UICTFontTextStyleTitle1", 28.0, false),
    ("UICTFontTextStyleTitle2", 22.0, false),
    ("UICTFontTextStyleTitle3", 20.0, false),
    ("UICTFontTextStyleHeadline", 17.0, true),
    ("UICTFontTextStyleBody", 17.0, false),
    ("UICTFontTextStyleCallout", 16.0, false),
    ("UICTFontTextStyleSubhead", 15.0, false),
    ("UICTFontTextStyleFootnote", 13.0, false),
    ("UICTFontTextStyleCaption1", 12.0, false),
    ("UICTFontTextStyleCaption2", 11.0, false),
];
/// The size of a style this table does not know: the Body size.
const BODY_SIZE: f64 = 17.0;
const TEXT_STYLE_SYMBOLS: [(&str, &str); 11] = [
    ("UIFontTextStyleLargeTitle", "UICTFontTextStyleTitle0"),
    ("UIFontTextStyleTitle1", "UICTFontTextStyleTitle1"),
    ("UIFontTextStyleTitle2", "UICTFontTextStyleTitle2"),
    ("UIFontTextStyleTitle3", "UICTFontTextStyleTitle3"),
    ("UIFontTextStyleHeadline", "UICTFontTextStyleHeadline"),
    ("UIFontTextStyleSubheadline", "UICTFontTextStyleSubhead"),
    ("UIFontTextStyleBody", "UICTFontTextStyleBody"),
    ("UIFontTextStyleCallout", "UICTFontTextStyleCallout"),
    ("UIFontTextStyleFootnote", "UICTFontTextStyleFootnote"),
    ("UIFontTextStyleCaption1", "UICTFontTextStyleCaption1"),
    ("UIFontTextStyleCaption2", "UICTFontTextStyleCaption2"),
];

/// `UIFontWeight` symbols, their values (Apple keeps them as `float`) and the system font's name.
const FONT_WEIGHTS: [(&str, f32, &str); 9] = [
    ("UIFontWeightUltraLight", -0.8, ".HelveticaNeueInterface-UltraLight"),
    ("UIFontWeightThin", -0.6, ".HelveticaNeueInterface-Thin"),
    ("UIFontWeightLight", -0.4, ".HelveticaNeueInterface-Light"),
    ("UIFontWeightRegular", 0.0, SYSTEM_FONT),
    ("UIFontWeightMedium", 0.23, ".HelveticaNeueInterface-Medium"),
    ("UIFontWeightSemibold", 0.3, BOLD_FONT),
    ("UIFontWeightBold", 0.4, ".HelveticaNeueInterface-Bold"),
    ("UIFontWeightHeavy", 0.56, ".HelveticaNeueInterface-Heavy"),
    ("UIFontWeightBlack", 0.62, ".HelveticaNeueInterface-Black"),
];

/// The string object of the device's category, the same one its exported symbol holds.
static PREFERRED_CATEGORY: OnceLock<Id> = OnceLock::new();

/// Registers the constants, the category functions and the `UIFont` and `UIApplication` methods.
pub(super) fn register(registry: &mut Registry) {
    for (index, (symbol, value)) in CONTENT_SIZE_CATEGORIES.into_iter().enumerate() {
        let object = string::make(value);
        if index == LARGE_CATEGORY {
            let _ = PREFERRED_CATEGORY.set(object);
        }
        registry.data(symbol, leak(object));
    }
    for (symbol, value) in TEXT_STYLE_SYMBOLS {
        registry.data(symbol, leak(string::make(value)));
    }
    for (symbol, weight, _) in FONT_WEIGHTS {
        registry.data(symbol, leak(f64::from(weight)));
    }
    registry.function(
        "UIContentSizeCategoryIsAccessibilityCategory",
        is_accessibility_category as usize,
    );
    registry.function("UIContentSizeCategoryCompareToCategory", compare_categories as usize);
    class_methods(
        runtime::class_named("UIFont"),
        &[
            ("preferredFontForTextStyle:", preferred_font as usize),
            ("systemFontOfSize:weight:", system_font_of_weight as usize),
        ],
    );
    methods(
        runtime::class_named("UIApplication"),
        &[("preferredContentSizeCategory", preferred_category as usize)],
    );
}

/// `UIContentSizeCategoryIsAccessibilityCategory(category)`.
extern "C" fn is_accessibility_category(category: Id) -> bool {
    category_rank(category) >= FIRST_ACCESSIBILITY_CATEGORY
}

/// `UIContentSizeCategoryCompareToCategory(left, right)`: an `NSComparisonResult`.
extern "C" fn compare_categories(left: Id, right: Id) -> isize {
    category_rank(left).cmp(&category_rank(right)) as isize
}

/// The category's place in Apple's order; nil and unknown strings count as unspecified.
fn category_rank(category: Id) -> usize {
    if category == 0 || !string::is_string(category) {
        return 0;
    }
    let text = string::get(category);
    CONTENT_SIZE_CATEGORIES
        .iter()
        .position(|&(_, value)| value == text)
        .unwrap_or(0)
}

/// Returns `(point_size, is_semibold)` for a Dynamic Type text style at the Large default size.
pub(super) fn text_style_specification(style: Id) -> (f64, bool) {
    let wanted = if style == 0 { String::new() } else { string::get(style) };
    TEXT_STYLES
        .iter()
        .find(|&&(value, _, _)| value == wanted)
        .map_or((BODY_SIZE, false), |&(_, size, semibold)| (size, semibold))
}

/// `+[UIFont preferredFontForTextStyle:]`: the system font at the style's Large size.
extern "C" fn preferred_font(_: Class, _: Sel, style: Id) -> Id {
    let (size, semibold) = text_style_specification(style);
    font(if semibold { BOLD_FONT } else { SYSTEM_FONT }, size)
}

/// `+[UIFont systemFontOfSize:weight:]`: the system font of the nearest of the nine weights.
extern "C" fn system_font_of_weight(_: Class, _: Sel, size: f64, weight: f64) -> Id {
    let distance = |listed: f32| (f64::from(listed) - weight).abs();
    let name = FONT_WEIGHTS
        .iter()
        .min_by(|left, right| distance(left.1).total_cmp(&distance(right.1)))
        .map_or(SYSTEM_FONT, |&(_, _, name)| name);
    font(name, size)
}

/// `-[UIApplication preferredContentSizeCategory]`.
extern "C" fn preferred_category(_: Id, _: Sel) -> Id {
    PREFERRED_CATEGORY.get().copied().unwrap_or(0)
}
