//! Dynamic Type: content size categories, text styles, font weights and the methods that take them.
//!
//! Used by `super::register`, after `fonts::register` (the `UIFont` class must exist) and after
//! `screens::views` made `UIApplication`. Uses `super::fonts`, `core_data::string`,
//! `shared::object`, `apple_objects::runtime`, and `loader::symbols`.
//!
//! The device is at Apple's default text size, Large: there is no setting here to change it. A trait collection
//! may ask for any other.
//!
//! Main parts, in order: the category, text style and weight tables, `register`, the two content
//! size category functions, and the `UIFont` and `UIApplication` methods.

use std::sync::OnceLock;

use super::fonts::{font, font_with_style, system_font_name, BOLD_FONT, SYSTEM_FONT};
use crate::apple::core_data::string;
use crate::apple::graphics::drawing::with_line_share;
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

/// What a text style looks like at each text size, from extra small to the largest accessibility one.
struct TextStyle {
    name: &'static str,
    /// Letter sizes in points.
    sizes: [u8; TEXT_SIZE_COUNT],
    /// How far lines lie apart; fonts and lengths of a program's own grow as these do.
    lines: [u8; TEXT_SIZE_COUNT],
    is_semibold: bool,
}

/// All categories but "unspecified", which counts as `Large`.
const TEXT_SIZE_COUNT: usize = CONTENT_SIZE_CATEGORIES.len() - 1;
const TEXT_STYLES: [TextStyle; 11] = [
    TextStyle {
        name: "UICTFontTextStyleTitle0",
        sizes: [31, 32, 33, 34, 36, 38, 40, 44, 48, 52, 56, 60],
        lines: [38, 39, 40, 41, 43, 46, 48, 52, 57, 61, 66, 70],
        is_semibold: false,
    },
    TextStyle {
        name: "UICTFontTextStyleTitle1",
        sizes: [25, 26, 27, 28, 30, 32, 34, 38, 43, 48, 53, 58],
        lines: [31, 32, 33, 34, 36, 38, 41, 46, 51, 57, 61, 68],
        is_semibold: false,
    },
    TextStyle {
        name: "UICTFontTextStyleTitle2",
        sizes: [19, 20, 21, 22, 24, 26, 28, 34, 39, 44, 50, 56],
        lines: [24, 25, 26, 28, 30, 32, 34, 41, 47, 52, 59, 66],
        is_semibold: false,
    },
    TextStyle {
        name: "UICTFontTextStyleTitle3",
        sizes: [17, 18, 19, 20, 22, 24, 26, 31, 37, 43, 49, 55],
        lines: [22, 23, 24, 25, 28, 30, 32, 38, 44, 51, 58, 65],
        is_semibold: false,
    },
    TextStyle {
        name: "UICTFontTextStyleHeadline",
        sizes: [14, 15, 16, 17, 19, 21, 23, 28, 33, 40, 47, 53],
        lines: [19, 20, 21, 22, 24, 26, 29, 34, 40, 48, 51, 62],
        is_semibold: true,
    },
    TextStyle {
        name: "UICTFontTextStyleBody",
        sizes: [14, 15, 16, 17, 19, 21, 23, 28, 33, 40, 47, 53],
        lines: [19, 20, 21, 22, 24, 26, 29, 34, 40, 48, 56, 62],
        is_semibold: false,
    },
    TextStyle {
        name: "UICTFontTextStyleCallout",
        sizes: [13, 14, 15, 16, 18, 20, 22, 26, 32, 38, 44, 51],
        lines: [18, 19, 20, 21, 23, 25, 28, 32, 39, 46, 52, 60],
        is_semibold: false,
    },
    TextStyle {
        name: "UICTFontTextStyleSubhead",
        sizes: [12, 13, 14, 15, 17, 19, 21, 25, 30, 36, 42, 49],
        lines: [16, 18, 19, 20, 22, 24, 26, 31, 36, 43, 50, 58],
        is_semibold: false,
    },
    TextStyle {
        name: "UICTFontTextStyleFootnote",
        sizes: [12, 12, 12, 13, 15, 17, 19, 23, 27, 33, 38, 44],
        lines: [16, 16, 16, 18, 20, 22, 24, 29, 33, 40, 46, 52],
        is_semibold: false,
    },
    TextStyle {
        name: "UICTFontTextStyleCaption1",
        sizes: [11, 11, 11, 12, 14, 16, 18, 22, 26, 32, 37, 43],
        lines: [13, 13, 13, 16, 19, 21, 23, 27, 32, 39, 44, 51],
        is_semibold: false,
    },
    TextStyle {
        name: "UICTFontTextStyleCaption2",
        sizes: [11, 11, 11, 11, 13, 15, 17, 20, 24, 29, 34, 40],
        lines: [13, 13, 13, 13, 18, 20, 22, 25, 29, 35, 41, 48],
        is_semibold: false,
    },
];
/// Where Body stands in `TEXT_STYLES`; a style this table does not know counts as it.
const BODY_STYLE: usize = 5;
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
            (
                "preferredFontForTextStyle:compatibleWithTraitCollection:",
                preferred_font_for_traits as usize,
            ),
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

fn text_style(style: Id) -> &'static TextStyle {
    let wanted = if style == 0 { String::new() } else { string::get(style) };
    let canonical = match wanted.as_str() {
        "UICTFontTextStyleEmphasizedSubhead" => "UICTFontTextStyleSubhead",
        "UICTFontTextStyleShortFootnote" => "UICTFontTextStyleFootnote",
        "UICTFontTextStyleEmphasizedTitle2" => "UICTFontTextStyleTitle2",
        "UICTFontTextStyleEmphasizedTitle3" => "UICTFontTextStyleTitle3",
        other => other,
    };
    let found = TEXT_STYLES.iter().find(|listed| listed.name == canonical);
    found.unwrap_or(&TEXT_STYLES[BODY_STYLE])
}

/// The place in a style's lists of the text size a trait collection asks for (0: none, the device's own).
fn text_size_of(traits: Id) -> usize {
    let category = match traits {
        0 => 0,
        _ => runtime::send(traits, "preferredContentSizeCategory", &[]),
    };
    match category_rank(category) {
        0 => LARGE_CATEGORY - 1,
        rank => rank - 1,
    }
}

/// Returns `(point_size, is_semibold)` for a text style at the text size `traits` ask for.
pub(super) fn text_style_specification(style: Id, traits: Id) -> (f64, bool) {
    let wanted = if style == 0 { String::new() } else { string::get(style) };
    let entry = text_style(style);
    let emphasized = entry.is_semibold || wanted.contains("Emphasized");
    (f64::from(entry.sizes[text_size_of(traits)]), emphasized)
}

/// Returns the system font name nearest to `weight`.
pub(super) fn font_name_for_weight(weight: f64) -> &'static str {
    let distance = |listed: f32| (f64::from(listed) - weight).abs();
    let legacy = FONT_WEIGHTS
        .iter()
        .min_by(|left, right| distance(left.1).total_cmp(&distance(right.1)))
        .map_or(SYSTEM_FONT, |&(_, _, name)| name);
    system_font_name(legacy)
}

/// Returns a font with `text_style` and explicit `weight` at the default content size category.
pub(super) fn styled_font_with_weight(style_name: &str, weight: f64) -> Id {
    let style_id = string::hand_out(style_name);
    let (size, _) = text_style_specification(style_id, 0);
    let share = line_share_of_style(style_name, size);
    style_font(font_name_for_weight(weight), size, share, style_name)
}

/// How far apart lines of a text style lie at this letter size, as a share of the size.
pub(super) fn line_share_of_style(style_name: &str, size: f64) -> f64 {
    let style = text_style(string::hand_out(style_name));
    let usual = LARGE_CATEGORY - 1;
    let mut places = std::iter::once(usual).chain(0..TEXT_SIZE_COUNT);
    let place = places.find(|&place| f64::from(style.sizes[place]) == size);
    let place = place.unwrap_or(usual);
    f64::from(style.lines[place]) / f64::from(style.sizes[place])
}

/// The font of a text style, with the space it wants between lines.
fn style_font(name: &str, size: f64, share: f64, style_name: &str) -> Id {
    font_with_style(&with_line_share(system_font_name(name), share), size, style_name)
}

/// How much bigger than usual lengths beside a text style are at the text size `traits` ask for.
pub(super) fn growth(style: Id, traits: Id) -> f64 {
    let lines = text_style(style).lines;
    f64::from(lines[text_size_of(traits)]) / f64::from(lines[LARGE_CATEGORY - 1])
}

/// `+[UIFont preferredFontForTextStyle:]`: the system font at the style's usual size.
extern "C" fn preferred_font(class: Class, selector: Sel, style: Id) -> Id {
    preferred_font_for_traits(class, selector, style, 0)
}

extern "C" fn preferred_font_for_traits(_: Class, _: Sel, style: Id, traits: Id) -> Id {
    let (size, semibold) = text_style_specification(style, traits);
    let style_name = if style == 0 {
        TEXT_STYLES[BODY_STYLE].name.to_string()
    } else {
        string::get(style)
    };
    let place = text_size_of(traits);
    let look = text_style(style);
    let share = f64::from(look.lines[place]) / f64::from(look.sizes[place]);
    style_font(if semibold { BOLD_FONT } else { SYSTEM_FONT }, size, share, &style_name)
}

/// `+[UIFont systemFontOfSize:weight:]`: the system font of the nearest of the nine weights.
extern "C" fn system_font_of_weight(_: Class, _: Sel, size: f64, weight: f64) -> Id {
    font(font_name_for_weight(weight), size)
}

/// `-[UIApplication preferredContentSizeCategory]`.
extern "C" fn preferred_category(_: Id, _: Sel) -> Id {
    PREFERRED_CATEGORY.get().copied().unwrap_or(0)
}
