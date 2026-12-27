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

use super::color_changes::changed;
use super::states::Marks;
use super::{same_values, system_color};
use crate::apple::core_data::string;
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
pub(super) const STANDARD_DIMENSION: f64 = f64::MAX;
/// Which ready-made configuration this is, and for which state; also kept by its parts.
const STYLE: &str = "listStyle";
const MARKS: &str = "listMarks";
/// Set in the properties of the second text.
const IS_SECOND: &str = "isSecondText";
const PARTS: [&str; 3] = ["textProperties", "secondaryTextProperties", "imageProperties"];
const MARGINS: [&str; 4] = ["marginTop", "marginLeading", "marginBottom", "marginTrailing"];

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
            ("axesPreservingSuperviewLayoutMargins", Whole(3)),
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

/// A font of the system by its text style, maybe bold, and a color.
#[derive(Clone, Copy, Debug)]
struct Letters {
    font: &'static str,
    bold: bool,
    color: &'static str,
}

const fn letters(font: &'static str, color: &'static str) -> Letters {
    Letters {
        font,
        bold: false,
        color,
    }
}

/// How one ready-made configuration looks.
struct Style {
    /// The class methods that make it.
    makers: &'static [&'static str],
    texts: [Letters; 2],
    is_uppercase: bool,
    is_side_by_side: bool,
    margins: [f64; 4],
}

const BODY: Letters = letters("UICTFontTextStyleBody", "labelColor");
const SMALL: Letters = letters("UICTFontTextStyleCaption1", "labelColor");
const NOTE: Letters = letters("UICTFontTextStyleFootnote", "secondaryLabelColor");
const HEADLINE: Letters = letters("UICTFontTextStyleHeadline", "labelColor");
const ROW_MARGINS: [f64; 4] = [11.0, 16.0, 11.0, 16.0];
const HEAD_MARGINS: [f64; 4] = [8.0, 16.0, 8.0, 16.0];

const fn row(makers: &'static [&'static str], second: Letters, is_side_by_side: bool) -> Style {
    Style {
        makers,
        texts: [BODY, second],
        is_uppercase: false,
        is_side_by_side,
        margins: ROW_MARGINS,
    }
}

const fn heading(makers: &'static [&'static str], text: Letters, second: Letters, is_uppercase: bool) -> Style {
    Style {
        makers,
        texts: [text, second],
        is_uppercase,
        is_side_by_side: false,
        margins: HEAD_MARGINS,
    }
}

const fn bold(font: &'static str) -> Letters {
    Letters {
        font,
        bold: true,
        color: "labelColor",
    }
}

const STYLES: &[Style] = &[
    row(
        &[
            "cellConfiguration",
            "sidebarCellConfiguration",
            "accompaniedSidebarCellConfiguration",
        ],
        SMALL,
        false,
    ),
    row(
        &[
            "subtitleCellConfiguration",
            "sidebarSubtitleCellConfiguration",
            "accompaniedSidebarSubtitleCellConfiguration",
        ],
        SMALL,
        false,
    ),
    row(
        &["valueCellConfiguration"],
        letters("UICTFontTextStyleBody", "secondaryLabelColor"),
        true,
    ),
    heading(
        &["plainHeaderConfiguration", "headerConfiguration"],
        HEADLINE,
        SMALL,
        false,
    ),
    heading(&["plainFooterConfiguration"], NOTE, NOTE, false),
    heading(&["groupedHeaderConfiguration"], NOTE, NOTE, true),
    heading(
        &["groupedFooterConfiguration", "footerConfiguration"],
        NOTE,
        NOTE,
        false,
    ),
    heading(
        &["sidebarHeaderConfiguration"],
        bold("UICTFontTextStyleTitle3"),
        SMALL,
        false,
    ),
    heading(
        &["prominentInsetGroupedHeaderConfiguration"],
        bold("UICTFontTextStyleTitle3"),
        SMALL,
        false,
    ),
    heading(
        &["extraProminentInsetGroupedHeaderConfiguration"],
        bold("UICTFontTextStyleTitle2"),
        SMALL,
        false,
    ),
];

fn style_of(object: Id) -> &'static Style {
    &STYLES[property_get(object, STYLE).unwrap_or(0) as usize % STYLES.len()]
}

fn marks_of(object: Id) -> Marks {
    Marks(property_get(object, MARKS).unwrap_or(0))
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
    property_set(
        made,
        "prefersSideBySideTextAndSecondaryText",
        style.is_side_by_side.into(),
    );
    for (key, margin) in MARGINS.iter().zip(style.margins) {
        property_set(made, key, margin.to_bits());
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
    style_of(this).texts[second.min(1)]
}

extern "C" fn font(this: Id, _: Sel) -> Id {
    let own = get_id(this, "font");
    if own != 0 {
        return own;
    }
    let letters = letters_of(this);
    super::text_style_font(letters.font, letters.bold)
}

extern "C" fn color(this: Id, _: Sel) -> Id {
    match property_get(this, "color") {
        Some(own) => own as Id,
        None if marks_of(this).has("disabled") => system_color("tertiaryLabelColor"),
        None => system_color(letters_of(this).color),
    }
}

extern "C" fn resolved(this: Id, selector: Sel) -> Id {
    changed(get_id(this, "colorTransformer"), color(this, selector))
}

/// `UIListContentTextTransform`: 1 is upper case.
extern "C" fn transform(this: Id, _: Sel) -> u64 {
    let is_first = property_get(this, IS_SECOND).unwrap_or(0) == 0;
    let usual = u64::from(is_first && style_of(this).is_uppercase);
    property_get(this, "transform").unwrap_or(usual)
}

// ----- Picture -----

extern "C" fn tint(this: Id, _: Sel) -> Id {
    match property_get(this, "tintColor") {
        Some(own) => own as Id,
        None if marks_of(this).has("disabled") => system_color("tertiaryLabelColor"),
        None => 0,
    }
}

extern "C" fn resolved_tint(this: Id, selector: Sel, usual: Id) -> Id {
    let own = tint(this, selector);
    changed(get_id(this, "tintColorTransformer"), if own == 0 { usual } else { own })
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
