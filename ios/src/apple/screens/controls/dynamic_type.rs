//! Dynamic Type: content size categories, font weights and the methods that take them and the text styles.
//!
//! Used by `super::register`, after `fonts::register` (the `UIFont` class must exist) and after
//! `screens::views` made `UIApplication`. Uses `super::{fonts, text_styles}`, `core_data::string`,
//! `shared::object`, `apple_objects::runtime`, and `loader::symbols`.
//!
//! The device starts at Apple's default text size, Large, and tracks runtime text-size updates
//! from the phone. A trait collection may still ask for any other.
//!
//! Main parts, in order: the category, text style name and weight tables, `register`, the two content
//! size category functions, the text styles' fonts, and the `UIFont` and `UIApplication` methods.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::OnceLock;

use super::fonts::{font, font_with_style, system_face_name, system_font_name, BOLD_FONT, SYSTEM_FONT};
use super::text_styles::{StyleForm, USUAL_SIZE};
use crate::apple::core_data::string;
use crate::apple::graphics::drawing::{with_line_share, SystemFace};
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

const TEXT_STYLE_SYMBOLS: [(&str, &str); 13] = [
    ("UIFontTextStyleExtraLargeTitle", "UICTFontTextStyleExtraLargeTitle"),
    ("UIFontTextStyleExtraLargeTitle2", "UICTFontTextStyleExtraLargeTitle2"),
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

/// The string objects of every category, matching their exported symbols.
static CATEGORY_OBJECTS: OnceLock<[Id; 13]> = OnceLock::new();
/// The device's current category index into `CONTENT_SIZE_CATEGORIES` (`1..=12`, default `Large`).
static DEVICE_CATEGORY: AtomicUsize = AtomicUsize::new(LARGE_CATEGORY);

/// Returns the device's current `UIContentSizeCategory` index (`1..=12`).
pub fn device_category() -> usize {
    DEVICE_CATEGORY.load(Ordering::Relaxed)
}

/// Returns the `NSString` object for the device's current `UIContentSizeCategory`.
pub fn device_category_object() -> Id {
    CATEGORY_OBJECTS
        .get()
        .map_or(0, |all| all[device_category().min(all.len() - 1)])
}

/// Updates the device's `UIContentSizeCategory` index (`1..=12`), returning whether it changed.
pub fn set_device_category(index: usize) -> bool {
    let clamped = index.clamp(1, CONTENT_SIZE_CATEGORIES.len() - 1);
    DEVICE_CATEGORY.swap(clamped, Ordering::Relaxed) != clamped
}

/// Registers the constants, the category functions and the `UIFont` and `UIApplication` methods.
pub fn register(registry: &mut Registry) {
    let mut objects = [0; 13];
    for (index, (symbol, value)) in CONTENT_SIZE_CATEGORIES.into_iter().enumerate() {
        let object = string::make(value);
        objects[index] = object;
        registry.data(symbol, leak(object));
    }
    let _ = CATEGORY_OBJECTS.set(objects);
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
    registry.function(
        "UIFontWeightForImageSymbolWeight",
        font_weight_for_symbol_weight as usize,
    );
    registry.function(
        "UIImageSymbolWeightForFontWeight",
        symbol_weight_for_font_weight as usize,
    );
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

/// `UIFontWeightForImageSymbolWeight(symbolWeight)`: maps 1..=9 to `UIFontWeight` values.
extern "C" fn font_weight_for_symbol_weight(symbol_weight: isize) -> f64 {
    match usize::try_from(symbol_weight) {
        Ok(index) if (1..=FONT_WEIGHTS.len()).contains(&index) => f64::from(FONT_WEIGHTS[index - 1].1),
        _ => 0.0,
    }
}

/// `UIImageSymbolWeightForFontWeight(fontWeight)`: maps `UIFontWeight` thresholds to 0..=9.
extern "C" fn symbol_weight_for_font_weight(font_weight: f64) -> isize {
    let mut matched = 0isize;
    for (index, (_, threshold, _)) in FONT_WEIGHTS.iter().enumerate() {
        if font_weight >= f64::from(*threshold) {
            matched = (index + 1) as isize;
        }
    }
    matched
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

/// The text style form a name stands for; a name the styles don't know counts as Body.
fn form_of(style: Id) -> StyleForm {
    let name = if style == 0 { String::new() } else { string::get(style) };
    StyleForm::of_name(&name).unwrap_or(StyleForm::BODY)
}

/// The place in a style's lists of the text size a trait collection asks for (0: none, the device's own).
fn text_size_of(traits: Id) -> usize {
    let category = match traits {
        0 => 0,
        _ => runtime::send(traits, "preferredContentSizeCategory", &[]),
    };
    match category_rank(category) {
        0 => device_category().saturating_sub(1),
        rank => rank - 1,
    }
}

/// What `preferredFontForTextStyle:` and its descriptor are made of at the text size `traits` ask for.
pub(super) struct Preferred {
    /// The style's name, or Body's for none; None when the name is no text style's.
    pub(super) style: Option<String>,
    /// The name of the face.
    pub(super) face: String,
    pub(super) size: f64,
    pub(super) traits: u32,
    /// How far apart lines lie, as a share of the size.
    share: f64,
}

/// The font an iPhone gives for a name that is no text style's.
const UNKNOWN_STYLE_FACE: &str = "Helvetica";
const UNKNOWN_STYLE_SIZE: f64 = 12.0;

pub(super) fn preferred(style: Id, traits: Id) -> Preferred {
    let given = if style == 0 {
        StyleForm::BODY.name()
    } else {
        string::get(style)
    };
    let Some(form) = StyleForm::of_name(&given) else {
        return Preferred {
            style: None,
            face: UNKNOWN_STYLE_FACE.to_string(),
            size: UNKNOWN_STYLE_SIZE,
            traits: 0,
            share: 0.0,
        };
    };
    let place = text_size_of(traits);
    let size = form.size(place);
    Preferred {
        style: Some(given),
        face: system_face_name(form.face()),
        size,
        traits: form.symbolic_traits(),
        share: form.line_distance(place) / size,
    }
}

/// The system's face of the weight nearest to `weight`.
pub fn face_for_weight(weight: f64) -> SystemFace {
    SystemFace::of_name(font_name_for_weight(weight)).unwrap_or(SystemFace::REGULAR)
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

/// Returns a font with `text_style` and explicit `weight` at the device's content size category.
pub fn styled_font_with_weight(style_name: &str, weight: f64) -> Id {
    let size = form_of(string::hand_out(style_name)).size(device_category().saturating_sub(1));
    let share = line_share_of_style(style_name, size);
    style_font(font_name_for_weight(weight), size, share, style_name)
}

/// How far apart lines of a text style lie at this letter size, as a share of the size.
pub(super) fn line_share_of_style(style_name: &str, size: f64) -> f64 {
    let form = form_of(string::hand_out(style_name));
    let place = form.place_of_size(size).unwrap_or(USUAL_SIZE);
    form.converted_line_distance(place) / form.size(place)
}

/// The font of a text style, with the space it wants between lines.
fn style_font(name: &str, size: f64, share: f64, style_name: &str) -> Id {
    font_with_style(&with_line_share(system_font_name(name), share), size, style_name)
}

/// How much bigger than usual lengths beside a text style are at the text size `traits` ask for.
pub(super) fn growth(style: Id, traits: Id) -> f64 {
    let lines = form_of(style).style.lines;
    f64::from(lines[text_size_of(traits)]) / f64::from(lines[USUAL_SIZE])
}

/// `+[UIFont preferredFontForTextStyle:]`: the system font at the style's usual size.
extern "C" fn preferred_font(class: Class, selector: Sel, style: Id) -> Id {
    preferred_font_for_traits(class, selector, style, 0)
}

extern "C" fn preferred_font_for_traits(_: Class, _: Sel, style: Id, traits: Id) -> Id {
    let wanted = preferred(style, traits);
    match &wanted.style {
        Some(style) => style_font(&wanted.face, wanted.size, wanted.share, style),
        None => font(&wanted.face, wanted.size),
    }
}

/// `+[UIFont systemFontOfSize:weight:]`: the system font of the nearest of the nine weights.
extern "C" fn system_font_of_weight(_: Class, _: Sel, size: f64, weight: f64) -> Id {
    let name = font_name_for_weight(weight);
    // Semibold asked for by its weight goes by another usage name than the bold system font.
    let usage = if face_for_weight(weight) == SystemFace::of_name(BOLD_FONT).unwrap_or(SystemFace::REGULAR) {
        "CTFontDemiUsage"
    } else {
        ""
    };
    font_with_style(name, size, usage)
}

/// `-[UIApplication preferredContentSizeCategory]`.
extern "C" fn preferred_category(_: Id, _: Sel) -> Id {
    device_category_object()
}
