//! `UIContentUnavailableConfiguration`: what a screen says when it has nothing to show, is loading or found nothing.
//!
//! Used by `super::{register, unavailable_view}`. Uses `super::{background, states}`, `controls::helpers`, `shared`
//! and `apple_objects::runtime`.
//!
//! Main parts, in order: the tables, `Style`, `register`, making, another state, text, looks, margins, and comparing.

use super::states::UNAVAILABLE_STATE;
use super::{background, same_values, system_color};
use crate::apple::core_data::string;
use crate::apple::screens::controls::helpers::{get_id, Insets};
use crate::apple::shared::counted;
use crate::apple::shared::described::Answer::Part;
use crate::apple::shared::described::Kind::{Copied, Flag, Pair, Real, Strong, Whole};
use crate::apple::shared::described::{describe, Described, BARE};
use crate::apple::shared::object::{class_methods, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

pub(super) const CLASS: &str = "UIContentUnavailableConfiguration";
const TEXT: &str = "UIContentUnavailableTextProperties";
const IMAGE: &str = "UIContentUnavailableImageProperties";
const BUTTON: &str = "UIContentUnavailableButtonProperties";
/// Which ready-made one it is; also kept by its texts.
pub(super) const STYLE: &str = "unavailableStyle";
const IS_SECOND: &str = "isSecondText";
const MARGINS: [&str; 4] = ["marginTop", "marginLeading", "marginBottom", "marginTrailing"];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Style {
    Empty,
    Loading,
    Search,
}

const MAKERS: [(Style, &str); 3] = [
    (Style::Empty, "emptyConfiguration"),
    (Style::Loading, "loadingConfiguration"),
    (Style::Search, "searchConfiguration"),
];

const CLASSES: &[Described] = &[
    Described {
        name: TEXT,
        properties: &[
            ("font", Strong),
            ("color", Strong),
            ("lineBreakMode", Whole(0)),
            ("numberOfLines", Whole(0)),
            ("adjustsFontSizeToFitWidth", Flag(false)),
            ("minimumScaleFactor", Real(0.0)),
            ("allowsDefaultTighteningForTruncation", Flag(false)),
            (IS_SECOND, Flag(false)),
            (STYLE, Whole(0)),
        ],
        ..BARE
    },
    Described {
        name: IMAGE,
        properties: &[
            ("preferredSymbolConfiguration", Copied),
            ("tintColor", Strong),
            ("cornerRadius", Real(0.0)),
            ("maximumSize", Pair("maximumHeight")),
            ("accessibilityIgnoresInvertColors", Flag(false)),
        ],
        ..BARE
    },
    Described {
        name: BUTTON,
        properties: &[
            ("primaryAction", Copied),
            ("menu", Copied),
            ("enabled", Flag(true)),
            ("role", Whole(0)),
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
            ("button", Copied),
            ("secondaryButton", Copied),
            ("background", Copied),
            ("alignment", Whole(0)),
            ("axesPreservingSuperviewLayoutMargins", Whole(3)),
            ("imageToTextPadding", Real(15.0)),
            ("textToSecondaryTextPadding", Real(10.0)),
            ("textToButtonPadding", Real(20.0)),
            ("buttonToSecondaryButtonPadding", Real(12.0)),
            (MARGINS[0], Real(0.0)),
            (MARGINS[1], Real(0.0)),
            (MARGINS[2], Real(0.0)),
            (MARGINS[3], Real(0.0)),
            (STYLE, Whole(0)),
        ],
        of_object: &[
            ("textProperties", Part(TEXT)),
            ("secondaryTextProperties", Part(TEXT)),
            ("imageProperties", Part(IMAGE)),
            ("buttonProperties", Part(BUTTON)),
            ("secondaryButtonProperties", Part(BUTTON)),
        ],
        ..BARE
    },
];
const PARTS: [&str; 5] = [
    "textProperties",
    "secondaryTextProperties",
    "imageProperties",
    "buttonProperties",
    "secondaryButtonProperties",
];

pub(super) fn register() {
    describe(CLASSES);
    let class = runtime::class_named(CLASS);
    for (_, name) in MAKERS {
        class_methods(class, &[(name, ready_made as usize)]);
    }
    methods(
        class,
        &[
            ("makeContentView", super::unavailable_view::make as usize),
            ("updatedConfigurationForState:", for_state as usize),
            ("setText:", set_text as usize),
            ("setAttributedText:", set_attributed as usize),
            ("setSecondaryText:", set_second_text as usize),
            ("setSecondaryAttributedText:", set_second_attributed as usize),
            ("background", background_of as usize),
            ("button", button as usize),
            ("secondaryButton", second_button as usize),
            ("directionalLayoutMargins", margins as usize),
            ("setDirectionalLayoutMargins:", set_margins as usize),
        ],
    );
    methods(
        runtime::class_named(TEXT),
        &[("font", font as usize), ("color", color as usize)],
    );
    methods(runtime::class_named(IMAGE), &[("tintColor", tint as usize)]);
    for class in CLASSES {
        methods(
            runtime::class_named(class.name),
            &[("isEqual:", is_equal as usize), ("hash", hash as usize)],
        );
    }
}

// ----- Making -----

extern "C" fn ready_made(class: Class, selector: Sel) -> Id {
    let name = runtime::lock().sel_name(selector);
    let style = MAKERS
        .iter()
        .find(|(_, maker)| *maker == name)
        .map_or(Style::Empty, |(style, _)| *style);
    let made = runtime::send(runtime::send(class, "alloc", &[]), "init", &[]);
    property_set(made, STYLE, style as u64);
    for (name, is_second) in [(PARTS[0], 0), (PARTS[1], 1)] {
        let part = runtime::send(made, name, &[]);
        property_set(part, STYLE, style as u64);
        property_set(part, IS_SECOND, is_second);
    }
    if style == Style::Search {
        let name = string::hand_out("magnifyingglass");
        let image = runtime::send(runtime::class_named("UIImage"), "systemImageNamed:", &[name]);
        property_set_object(made, "image", image);
        runtime::send(made, "setText:", &[string::hand_out("No Results")]);
        runtime::send(
            made,
            "setSecondaryText:",
            &[string::hand_out("Check the spelling or try a new search.")],
        );
    }
    counted::autorelease(made)
}

pub(super) fn style_of(settings: Id) -> Style {
    let known = property_get(settings, STYLE).unwrap_or(0) as usize;
    MAKERS.get(known).map_or(Style::Empty, |(style, _)| *style)
}

// ----- Another state -----

/// A search without results names what was searched for.
extern "C" fn for_state(this: Id, _: Sel, state: Id) -> Id {
    let copy = counted::autorelease(runtime::send(this, "copy", &[]));
    let is_ours = state != 0 && runtime::is_kind_of(state, runtime::class_named(UNAVAILABLE_STATE));
    if style_of(this) == Style::Search && is_ours {
        let searched = get_id(state, "searchText");
        let text = if searched == 0 {
            String::new()
        } else {
            string::get(searched)
        };
        if !text.is_empty() {
            let text = format!("No Results for \u{201c}{text}\u{201d}");
            runtime::send(copy, "setText:", &[string::hand_out(&text)]);
        }
    }
    copy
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

// ----- Looks -----

extern "C" fn font(this: Id, _: Sel) -> Id {
    let own = get_id(this, "font");
    if own != 0 {
        return own;
    }
    let is_second = property_get(this, IS_SECOND).unwrap_or(0) != 0;
    let (style, is_bold) = match (style_of(this), is_second) {
        (Style::Loading, false) | (_, true) => ("UICTFontTextStyleSubhead", false),
        _ => ("UICTFontTextStyleTitle2", true),
    };
    super::text_style_font(style, is_bold)
}

extern "C" fn color(this: Id, _: Sel) -> Id {
    if let Some(own) = property_get(this, "color") {
        return own as Id;
    }
    let is_second = property_get(this, IS_SECOND).unwrap_or(0) != 0;
    let is_quiet = is_second || style_of(this) == Style::Loading;
    system_color(if is_quiet { "secondaryLabelColor" } else { "labelColor" })
}

extern "C" fn tint(this: Id, _: Sel) -> Id {
    match property_get(this, "tintColor") {
        Some(own) => own as Id,
        None => system_color("secondaryLabelColor"),
    }
}

/// A part the program can change in place, made when it is first asked for.
fn own_part(this: Id, key: &'static str, make: impl FnOnce() -> Id) -> Id {
    if get_id(this, key) == 0 {
        let made = make();
        property_set_object(this, key, made);
    }
    get_id(this, key)
}

extern "C" fn background_of(this: Id, _: Sel) -> Id {
    own_part(this, "background", || background::named("clearConfiguration"))
}

fn plain_button() -> Id {
    runtime::send(
        runtime::class_named("UIButtonConfiguration"),
        "plainButtonConfiguration",
        &[],
    )
}

extern "C" fn button(this: Id, _: Sel) -> Id {
    own_part(this, "button", plain_button)
}

extern "C" fn second_button(this: Id, _: Sel) -> Id {
    own_part(this, "secondaryButton", plain_button)
}

// ----- Margins -----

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
    CLASSES.iter().find(|table| is(this, table.name)).is_some_and(|table| {
        let own = table.properties.iter().map(|(name, _)| *name);
        // Sizes have no key of their own, and what is ours is not compared.
        let mut names: Vec<&str> = own
            .filter(|name| ![STYLE, IS_SECOND, "maximumSize"].contains(name))
            .collect();
        if table.name == CLASS {
            names.extend(PARTS);
        }
        let size = |object: Id| ["maximumSize", "maximumHeight"].map(|key| property_get(object, key).unwrap_or(0));
        is(other, table.name) && size(this) == size(other) && same_values(this, other, &names)
    })
}

extern "C" fn hash(this: Id, _: Sel) -> usize {
    match get_id(this, "text") {
        0 => 0,
        text => runtime::send(text, "hash", &[]),
    }
}
