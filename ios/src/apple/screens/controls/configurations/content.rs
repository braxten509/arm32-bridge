//! `UIListContentConfiguration`: a picture, a text and a second text, as a row or heading of a list shows them.
//!
//! Used by `super::{register, content_view, hosting}`. Uses `super::{color_changes, states}`, `controls::helpers`,
//! `shared` and `apple_objects::runtime`.
//!
//! A configuration remembers which ready-made one it is and for which state. What a program did not set itself is
//! answered from those two, so another state changes it and leaves the program's own values.
//!
//! Main parts, in order: the tables, `Style` and its looks, `register`, making, another state, text, picture, the
//! rest, and comparing.

use super::color_changes::{alpha_thirty_block, changed};
use super::states::Marks;
use super::{same_values, system_color, text_style_font_weighted};
use crate::apple::core_data::string;
use crate::apple::core_data::system_version::newer_looks;
use crate::apple::screens::controls::helpers::{get_id, Insets};
use crate::apple::shared::counted;
use crate::apple::shared::described::Answer::Part;
use crate::apple::shared::described::Kind::{Copied, Flag, Pair, Real, Strong, Whole};
use crate::apple::shared::described::{describe, give_part, Described, BARE};
use crate::apple::shared::object::{class_methods, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::loader::symbols::{leak, Registry};

pub(super) const CLASS: &str = "UIListContentConfiguration";
const TEXT: &str = "UIListContentTextProperties";
const IMAGE: &str = "UIListContentImageProperties";
/// `UIListContentImageStandardDimension`: as wide as symbols are in rows.
pub(super) const STANDARD_DIMENSION: f64 = -f64::MAX;
/// Which ready-made configuration this is, and for which state; also kept by its parts.
const STYLE: &str = "listStyle";
const MARKS: &str = "listMarks";
/// Set in the properties of the second text.
const IS_SECOND: &str = "isSecondText";
const PARTS: [&str; 3] = ["textProperties", "secondaryTextProperties", "imageProperties"];
const MARGINS: [&str; 4] = ["marginTop", "marginLeading", "marginBottom", "marginTrailing"];
/// `UIFontWeight` constants used by the ready-made styles.
const REGULAR_WEIGHT: f64 = 0.0;
const MEDIUM_WEIGHT: f64 = 0.23;
const SEMIBOLD_WEIGHT: f64 = 0.3;
const BOLD_WEIGHT: f64 = 0.4;
/// `UIImageSymbolScaleLarge` and `UIImageSymbolWeightMedium`.
const LARGE_SYMBOL_SCALE: usize = 3;
const MEDIUM_SYMBOL_WEIGHT: usize = 5;

const CLASSES: &[Described] = &[
    Described {
        name: TEXT,
        properties: &[
            ("font", Strong),
            ("color", Strong),
            ("colorTransformer", Copied),
            ("alignment", Whole(0)),
            ("lineBreakMode", Whole(4)),
            ("numberOfLines", Whole(0)),
            ("adjustsFontSizeToFitWidth", Flag(false)),
            ("minimumScaleFactor", Real(0.0)),
            ("allowsDefaultTighteningForTruncation", Flag(false)),
            ("adjustsFontForContentSizeCategory", Flag(true)),
            ("transform", Whole(0)),
            ("showsExpansionTextWhenTruncated", Flag(false)),
            (IS_SECOND, Flag(false)),
            (STYLE, Whole(0)),
            (MARKS, Whole(0)),
        ],
        ..BARE
    },
    Described {
        name: IMAGE,
        properties: &[
            ("preferredSymbolConfiguration", Copied),
            ("tintColor", Strong),
            ("tintColorTransformer", Copied),
            ("cornerRadius", Real(0.0)),
            ("maximumSize", Pair("maximumHeight")),
            ("reservedLayoutSize", Pair("reservedHeight")),
            ("accessibilityIgnoresInvertColors", Flag(false)),
            ("strokeColor", Strong),
            ("strokeColorTransformer", Copied),
            ("strokeWidth", Real(0.0)),
            (STYLE, Whole(0)),
            (MARKS, Whole(0)),
        ],
        ..BARE
    },
    Described {
        name: CLASS,
        properties: &[
            ("image", Strong),
            ("text", Copied),
            ("attributedText", Copied),
            ("secondaryText", Copied),
            ("secondaryAttributedText", Copied),
            ("axesPreservingSuperviewLayoutMargins", Whole(1)),
            ("prefersSideBySideTextAndSecondaryText", Flag(false)),
            ("imageToTextPadding", Real(16.0)),
            ("textToSecondaryTextHorizontalPadding", Real(8.0)),
            ("textToSecondaryTextVerticalPadding", Real(3.0)),
            ("alpha", Real(1.0)),
            (MARGINS[0], Real(0.0)),
            (MARGINS[1], Real(0.0)),
            (MARGINS[2], Real(0.0)),
            (MARGINS[3], Real(0.0)),
            (STYLE, Whole(0)),
            (MARKS, Whole(0)),
        ],
        of_object: &[(PARTS[0], Part(TEXT)), (PARTS[1], Part(TEXT)), (PARTS[2], Part(IMAGE))],
        ..BARE
    },
];

// ----- The ready-made ones -----

/// A font of the system by its text style, explicit weight, and color.
#[derive(Clone, Copy, Debug)]
struct Letters {
    font: &'static str,
    weight: f64,
    color: &'static str,
}

const fn letters(font: &'static str, weight: f64, color: &'static str) -> Letters {
    Letters { font, weight, color }
}

/// How state flags modify a ready-made content configuration.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum StateMode {
    Cell,
    ValueCell,
    Header,
    ProminentHeader,
    SidebarCell,
    SidebarHeader,
}

/// How one ready-made configuration looks.
struct Style {
    makers: &'static [&'static str],
    margins: [f64; 4],
    preserve_axes: u64,
    side_by_side: bool,
    gaps: [f64; 3],
    texts: [Letters; 2],
    is_uppercase: bool,
    compact_fit: bool,
    state_mode: StateMode,
}

const NEWER_ABOVE: f64 = 15.0;
const NEWER_TEXT_GAP: f64 = 4.0;
const NEWER_SECOND_ROW_TEXT: Letters = SUBHEAD_SECONDARY;
const NEWER_HEADER_ABOVE: f64 = 10.0;
const NEWER_HEADER_TEXT: Letters = letters("UICTFontTextStyleHeadline", SEMIBOLD_WEIGHT, "secondaryLabelColor");
const BODY_LABEL: Letters = letters("UICTFontTextStyleBody", REGULAR_WEIGHT, "labelColor");
const BODY_MEDIUM_SECONDARY: Letters = letters("UICTFontTextStyleBody", MEDIUM_WEIGHT, "secondaryLabelColor");
const BODY_SECONDARY: Letters = letters("UICTFontTextStyleBody", REGULAR_WEIGHT, "secondaryLabelColor");
const CAPTION_LABEL: Letters = letters("UICTFontTextStyleCaption1", REGULAR_WEIGHT, "labelColor");
const FOOTNOTE_SECONDARY: Letters = letters("UICTFontTextStyleFootnote", REGULAR_WEIGHT, "secondaryLabelColor");
const SHORT_FOOTNOTE: Letters = letters("UICTFontTextStyleShortFootnote", REGULAR_WEIGHT, "secondaryLabelColor");
const SUBHEAD_SECONDARY: Letters = letters("UICTFontTextStyleSubhead", REGULAR_WEIGHT, "secondaryLabelColor");
const EMPHASIZED_SUBHEAD: Letters = letters(
    "UICTFontTextStyleEmphasizedSubhead",
    SEMIBOLD_WEIGHT,
    "secondaryLabelColor",
);
const EMPHASIZED_TITLE_THREE: Letters = letters("UICTFontTextStyleEmphasizedTitle3", SEMIBOLD_WEIGHT, "labelColor");
const EMPHASIZED_TITLE_TWO: Letters = letters("UICTFontTextStyleEmphasizedTitle2", BOLD_WEIGHT, "labelColor");

const STYLES: &[Style] = &[
    Style {
        makers: &["cellConfiguration"],
        margins: [11.0, 16.0, 11.0, 8.0],
        preserve_axes: 1,
        side_by_side: false,
        gaps: [16.0, 8.0, 3.0],
        texts: [BODY_LABEL, CAPTION_LABEL],
        is_uppercase: false,
        compact_fit: false,
        state_mode: StateMode::Cell,
    },
    Style {
        makers: &["subtitleCellConfiguration"],
        margins: [4.0, 16.0, 4.0, 8.0],
        preserve_axes: 1,
        side_by_side: false,
        gaps: [16.0, 8.0, 0.0],
        texts: [BODY_LABEL, CAPTION_LABEL],
        is_uppercase: false,
        compact_fit: false,
        state_mode: StateMode::Cell,
    },
    Style {
        makers: &["valueCellConfiguration"],
        margins: [11.0, 16.0, 11.0, 8.0],
        preserve_axes: 1,
        side_by_side: true,
        gaps: [16.0, 8.0, 3.0],
        texts: [BODY_LABEL, BODY_SECONDARY],
        is_uppercase: false,
        compact_fit: false,
        state_mode: StateMode::ValueCell,
    },
    Style {
        makers: &["sidebarCellConfiguration", "accompaniedSidebarCellConfiguration"],
        margins: [11.0, 8.0, 11.0, 8.0],
        preserve_axes: 1,
        side_by_side: false,
        gaps: [10.0, 8.0, 3.0],
        texts: [BODY_LABEL, FOOTNOTE_SECONDARY],
        is_uppercase: false,
        compact_fit: true,
        state_mode: StateMode::SidebarCell,
    },
    Style {
        makers: &[
            "sidebarSubtitleCellConfiguration",
            "accompaniedSidebarSubtitleCellConfiguration",
        ],
        margins: [4.0, 8.0, 4.0, 8.0],
        preserve_axes: 1,
        side_by_side: false,
        gaps: [10.0, 8.0, 0.0],
        texts: [BODY_LABEL, FOOTNOTE_SECONDARY],
        is_uppercase: false,
        compact_fit: true,
        state_mode: StateMode::SidebarCell,
    },
    Style {
        makers: &["sidebarHeaderConfiguration"],
        margins: [11.0, 8.0, 11.0, 8.0],
        preserve_axes: 1,
        side_by_side: false,
        gaps: [10.0, 8.0, 3.0],
        texts: [BODY_MEDIUM_SECONDARY, FOOTNOTE_SECONDARY],
        is_uppercase: false,
        compact_fit: true,
        state_mode: StateMode::SidebarHeader,
    },
    Style {
        makers: &[
            "headerConfiguration",
            "footerConfiguration",
            "plainHeaderConfiguration",
            "plainFooterConfiguration",
        ],
        margins: [4.0, 8.0, 4.0, 8.0],
        preserve_axes: 1,
        side_by_side: false,
        gaps: [16.0, 8.0, 3.0],
        texts: [EMPHASIZED_SUBHEAD, EMPHASIZED_SUBHEAD],
        is_uppercase: false,
        compact_fit: false,
        state_mode: StateMode::Header,
    },
    Style {
        makers: &["groupedHeaderConfiguration"],
        margins: [17.0, 8.0, 6.0, 8.0],
        preserve_axes: 1,
        side_by_side: false,
        gaps: [16.0, 8.0, 3.0],
        texts: [FOOTNOTE_SECONDARY, FOOTNOTE_SECONDARY],
        is_uppercase: true,
        compact_fit: false,
        state_mode: StateMode::Header,
    },
    Style {
        makers: &["groupedFooterConfiguration"],
        margins: [6.0, 8.0, 12.0, 8.0],
        preserve_axes: 1,
        side_by_side: false,
        gaps: [16.0, 8.0, 3.0],
        texts: [SHORT_FOOTNOTE, SHORT_FOOTNOTE],
        is_uppercase: false,
        compact_fit: false,
        state_mode: StateMode::Header,
    },
    Style {
        makers: &["prominentInsetGroupedHeaderConfiguration"],
        margins: [8.0, 3.0, 11.0, 3.0],
        preserve_axes: 0,
        side_by_side: false,
        gaps: [16.0, 8.0, 3.0],
        texts: [EMPHASIZED_TITLE_THREE, SUBHEAD_SECONDARY],
        is_uppercase: false,
        compact_fit: false,
        state_mode: StateMode::ProminentHeader,
    },
    Style {
        makers: &["extraProminentInsetGroupedHeaderConfiguration"],
        margins: [9.0, 3.0, 10.0, 3.0],
        preserve_axes: 0,
        side_by_side: false,
        gaps: [16.0, 8.0, 3.0],
        texts: [EMPHASIZED_TITLE_TWO, SUBHEAD_SECONDARY],
        is_uppercase: false,
        compact_fit: false,
        state_mode: StateMode::ProminentHeader,
    },
];

fn is_grouped_header(style: &Style) -> bool {
    style.makers.contains(&"groupedHeaderConfiguration")
}

/// The configurations of a row's own contents.
fn is_row(style: &Style) -> bool {
    matches!(style.state_mode, StateMode::Cell | StateMode::ValueCell)
}

pub(super) fn is_row_content(configuration: Id) -> bool {
    is_row(style_of(configuration))
}

fn style_of(object: Id) -> &'static Style {
    &STYLES[property_get(object, STYLE).unwrap_or(0) as usize % STYLES.len()]
}

fn marks_of(object: Id) -> Marks {
    Marks(property_get(object, MARKS).unwrap_or(0))
}

fn is_sidebar_selected(style: &Style, marks: Marks) -> bool {
    style.state_mode == StateMode::SidebarCell && marks.has("selected") && !marks.has("editing")
}

fn dims_on_highlight(style: &Style, marks: Marks) -> bool {
    marks.has("highlighted")
        && matches!(
            style.state_mode,
            StateMode::SidebarCell | StateMode::SidebarHeader | StateMode::ProminentHeader
        )
}

pub(super) fn register(registry: &mut Registry) {
    describe(CLASSES);
    let class = runtime::class_named(CLASS);
    for name in STYLES.iter().flat_map(|style| style.makers) {
        class_methods(class, &[(name, ready_made as usize)]);
    }
    methods(
        class,
        &[
            ("makeContentView", super::content_view::make as usize),
            ("updatedConfigurationForState:", for_state as usize),
            ("setText:", set_text as usize),
            ("setAttributedText:", set_attributed as usize),
            ("setSecondaryText:", set_second_text as usize),
            ("setSecondaryAttributedText:", set_second_attributed as usize),
            ("directionalLayoutMargins", margins as usize),
            ("setDirectionalLayoutMargins:", set_margins as usize),
            ("gamebridgeTakePart:named:", take_part as usize),
            ("isEqual:", is_equal as usize),
            ("hash", hash as usize),
        ],
    );
    let text = runtime::class_named(TEXT);
    methods(
        text,
        &[
            ("font", font as usize),
            ("color", color as usize),
            ("colorTransformer", text_transformer as usize),
            ("transform", transform as usize),
            ("resolvedColor", resolved as usize),
            ("isEqual:", is_equal as usize),
            ("hash", hash as usize),
        ],
    );
    methods(
        runtime::class_named(IMAGE),
        &[
            ("tintColor", tint as usize),
            ("tintColorTransformer", image_transformer as usize),
            ("preferredSymbolConfiguration", preferred_symbol as usize),
            ("resolvedTintColorForTintColor:", resolved_tint as usize),
            ("resolvedStrokeColorForTintColor:", resolved_stroke as usize),
            ("isEqual:", is_equal as usize),
            ("hash", hash as usize),
        ],
    );
    registry.data("UIListContentImageStandardDimension", leak(STANDARD_DIMENSION));
}

// ----- Making -----

/// The configuration a class method of this name makes.
pub(super) fn named(name: &str) -> Id {
    runtime::send(runtime::class_named(CLASS), name, &[])
}

extern "C" fn ready_made(class: Class, selector: Sel) -> Id {
    let name = runtime::lock().sel_name(selector);
    let place = STYLES.iter().position(|style| style.makers.contains(&name.as_str()));
    let place = place.unwrap_or(0);
    let made = runtime::send(runtime::send(class, "alloc", &[]), "init", &[]);
    mark(made, place as u64, Marks::default());
    let style = &STYLES[place];
    property_set(made, "axesPreservingSuperviewLayoutMargins", style.preserve_axes);
    property_set(made, "prefersSideBySideTextAndSecondaryText", style.side_by_side.into());
    property_set(made, "imageToTextPadding", style.gaps[0].to_bits());
    property_set(made, "textToSecondaryTextHorizontalPadding", style.gaps[1].to_bits());
    property_set(made, "textToSecondaryTextVerticalPadding", style.gaps[2].to_bits());
    let mut margins = style.margins;
    if newer_looks() && is_row(style) {
        // The newer rows: more room above and below, and the two texts a little apart.
        margins[0] = NEWER_ABOVE;
        margins[2] = NEWER_ABOVE;
    }
    if newer_looks() && is_grouped_header(style) {
        margins[0] = NEWER_HEADER_ABOVE;
        margins[2] = NEWER_HEADER_ABOVE;
    }
    if newer_looks() && (is_row(style) || is_grouped_header(style)) && style.gaps[2] > 0.0 {
        property_set(made, "textToSecondaryTextVerticalPadding", NEWER_TEXT_GAP.to_bits());
    }
    for (key, margin) in MARGINS.iter().zip(margins) {
        property_set(made, key, margin.to_bits());
    }
    if style.compact_fit {
        for part_name in [PARTS[0], PARTS[1]] {
            let part = runtime::send(made, part_name, &[]);
            property_set(part, "numberOfLines", 1);
            property_set(part, "adjustsFontSizeToFitWidth", 1);
            property_set(part, "minimumScaleFactor", 0.9f64.to_bits());
            property_set(part, "allowsDefaultTighteningForTruncation", 1);
        }
    }
    counted::autorelease(made)
}

/// Tells a configuration and its parts which ready-made one they belong to, and for which state.
fn mark(configuration: Id, style: u64, marks: Marks) {
    let parts = PARTS.map(|name| runtime::send(configuration, name, &[]));
    property_set(parts[1], IS_SECOND, 1);
    for object in parts.into_iter().chain([configuration]) {
        property_set(object, STYLE, style);
        property_set(object, MARKS, marks.0);
    }
}

// ----- Another state -----

/// Our own Swift library's: the settings of a picture or a text as a program changed them.
pub(super) extern "C" fn take_part(this: Id, _: Sel, part: Id, name: Id) {
    give_part(this, &string::get(name), part);
}

extern "C" fn for_state(this: Id, _: Sel, state: Id) -> Id {
    let copy = runtime::send(this, "copy", &[]);
    mark(copy, property_get(this, STYLE).unwrap_or(0), Marks::of(state));
    counted::autorelease(copy)
}

// ----- Text -----

/// A plain and an attributed text exclude each other.
fn put_text(this: Id, key: &'static str, text: Id, other: &'static str) {
    let copy = if text == 0 { 0 } else { runtime::send(text, "copy", &[]) };
    property_set_object(this, key, copy);
    counted::release(copy);
    property_set_object(this, other, 0);
}

extern "C" fn set_text(this: Id, _: Sel, text: Id) {
    put_text(this, "text", text, "attributedText");
}

extern "C" fn set_attributed(this: Id, _: Sel, text: Id) {
    put_text(this, "attributedText", text, "text");
}

extern "C" fn set_second_text(this: Id, _: Sel, text: Id) {
    put_text(this, "secondaryText", text, "secondaryAttributedText");
}

extern "C" fn set_second_attributed(this: Id, _: Sel, text: Id) {
    put_text(this, "secondaryAttributedText", text, "secondaryText");
}

fn letters_of(this: Id) -> Letters {
    let second = property_get(this, IS_SECOND).unwrap_or(0) as usize;
    let style = style_of(this);
    // The newer rows show their second text larger, the newer grouped header both.
    if second > 0 && newer_looks() && is_row(style) && style.texts[1].font == CAPTION_LABEL.font {
        return NEWER_SECOND_ROW_TEXT;
    }
    if newer_looks() && is_grouped_header(style) {
        return NEWER_HEADER_TEXT;
    }
    style.texts[second.min(1)]
}

extern "C" fn font(this: Id, _: Sel) -> Id {
    let own = get_id(this, "font");
    if own != 0 {
        return own;
    }
    let style = style_of(this);
    let marks = marks_of(this);
    let is_first = property_get(this, IS_SECOND).unwrap_or(0) == 0;
    let letters = letters_of(this);
    let weight = if is_first && is_sidebar_selected(style, marks) {
        MEDIUM_WEIGHT
    } else {
        letters.weight
    };
    text_style_font_weighted(letters.font, weight)
}

extern "C" fn color(this: Id, _: Sel) -> Id {
    if let Some(own) = property_get(this, "color") {
        return own as Id;
    }
    let style = style_of(this);
    let marks = marks_of(this);
    let is_second = property_get(this, IS_SECOND).unwrap_or(0) != 0;
    if is_sidebar_selected(style, marks) {
        return system_color("tintColor");
    }
    if marks.has("disabled") {
        match style.state_mode {
            StateMode::Cell => return system_color("tertiaryLabelColor"),
            StateMode::ValueCell => {
                return system_color(if is_second {
                    "quaternaryLabelColor"
                } else {
                    "tertiaryLabelColor"
                });
            }
            StateMode::ProminentHeader => return system_color("quaternaryLabelColor"),
            StateMode::Header | StateMode::SidebarCell | StateMode::SidebarHeader => {}
        }
    }
    system_color(letters_of(this).color)
}

extern "C" fn text_transformer(this: Id, _: Sel) -> usize {
    let own = get_id(this, "colorTransformer");
    if own != 0 {
        return own;
    }
    if dims_on_highlight(style_of(this), marks_of(this)) {
        alpha_thirty_block()
    } else {
        0
    }
}

extern "C" fn resolved(this: Id, selector: Sel) -> Id {
    changed(text_transformer(this, selector), color(this, selector))
}

/// `UIListContentTextTransform`: 1 is upper case.
extern "C" fn transform(this: Id, _: Sel) -> u64 {
    let is_first = property_get(this, IS_SECOND).unwrap_or(0) == 0;
    let style = style_of(this);
    let is_kept = newer_looks() && is_grouped_header(style);
    let usual = u64::from(is_first && style.is_uppercase && !is_kept);
    property_get(this, "transform").unwrap_or(usual)
}

// ----- Picture -----

extern "C" fn tint(this: Id, _: Sel) -> Id {
    if let Some(own) = property_get(this, "tintColor") {
        return own as Id;
    }
    let style = style_of(this);
    let marks = marks_of(this);
    if marks.has("disabled") {
        return match style.state_mode {
            StateMode::ProminentHeader => system_color("quaternaryLabelColor"),
            StateMode::Cell | StateMode::ValueCell | StateMode::Header => system_color("tertiaryLabelColor"),
            StateMode::SidebarCell | StateMode::SidebarHeader => 0,
        };
    }
    0
}

extern "C" fn image_transformer(this: Id, _: Sel) -> usize {
    let own = get_id(this, "tintColorTransformer");
    if own != 0 {
        return own;
    }
    if dims_on_highlight(style_of(this), marks_of(this)) {
        alpha_thirty_block()
    } else {
        0
    }
}

extern "C" fn preferred_symbol(this: Id, _: Sel) -> Id {
    let own = get_id(this, "preferredSymbolConfiguration");
    if own != 0 {
        return own;
    }
    let symbol_class = runtime::class_named("UIImageSymbolConfiguration");
    let base = runtime::send(
        symbol_class,
        "configurationWithTextStyle:scale:",
        &[string::hand_out("UICTFontTextStyleBody"), LARGE_SYMBOL_SCALE],
    );
    if is_sidebar_selected(style_of(this), marks_of(this)) {
        let weighted = runtime::send(symbol_class, "configurationWithWeight:", &[MEDIUM_SYMBOL_WEIGHT]);
        runtime::send(base, "configurationByApplyingConfiguration:", &[weighted])
    } else {
        base
    }
}

extern "C" fn resolved_tint(this: Id, selector: Sel, usual: Id) -> Id {
    let own = tint(this, selector);
    changed(image_transformer(this, selector), if own == 0 { usual } else { own })
}

extern "C" fn resolved_stroke(this: Id, _: Sel, usual: Id) -> Id {
    let own = get_id(this, "strokeColor");
    changed(
        get_id(this, "strokeColorTransformer"),
        if own == 0 { usual } else { own },
    )
}

// ----- The rest -----

/// Top, leading, bottom and trailing.
pub(super) extern "C" fn margins(this: Id, _: Sel) -> Insets {
    let [top, left, bottom, right] = MARGINS.map(|key| property_get(this, key).map_or(0.0, f64::from_bits));
    Insets {
        top,
        left,
        bottom,
        right,
    }
}

extern "C" fn set_margins(this: Id, _: Sel, margins: Insets) {
    let sides = [margins.top, margins.left, margins.bottom, margins.right];
    for (key, side) in MARGINS.iter().zip(sides) {
        property_set(this, key, side.to_bits());
    }
}

// ----- Comparing -----

extern "C" fn is_equal(this: Id, _: Sel, other: Id) -> bool {
    if this == other || other == 0 {
        return this == other;
    }
    let is = |object: Id, name: &str| runtime::is_kind_of(object, runtime::class_named(name));
    let table = CLASSES.iter().find(|described| is(this, described.name));
    table.is_some_and(|table| {
        // A size of two numbers has no key of its own.
        let single = table.properties.iter().filter(|(_, kind)| !matches!(kind, Pair(_)));
        let mut names: Vec<&str> = single.map(|(name, _)| *name).collect();
        names.retain(|name| ![STYLE, MARKS, IS_SECOND].contains(name));
        let parts = if table.name == CLASS { &PARTS[..] } else { &[] };
        names.extend(parts);
        let sizes = table.properties.iter().filter(|(_, kind)| matches!(kind, Pair(_)));
        let same_size = sizes.into_iter().all(|(name, kind)| {
            let Pair(second) = kind else { return true };
            [*name, *second]
                .iter()
                .all(|key| property_get(this, key) == property_get(other, key))
        });
        is(other, table.name) && same_size && same_values(this, other, &names)
    })
}

extern "C" fn hash(this: Id, _: Sel) -> usize {
    ["text", "secondaryText"]
        .iter()
        .fold(0, |sum, key| match get_id(this, key) {
            0 => sum,
            text => sum ^ runtime::send(text, "hash", &[]),
        })
}
