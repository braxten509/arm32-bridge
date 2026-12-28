//! `UIContentUnavailableConfiguration`: what a screen says when it has nothing to show, is loading or found nothing.
//!
//! Used by `super::{register, unavailable_view}`. Uses `super::{background, states}`, `controls::helpers`, `shared`
//! and `apple_objects::runtime`.
//!
//! Main parts, in order: the tables, `Style`, `register`, making, another state, text, looks, margins, and comparing.

use super::states::UNAVAILABLE_STATE;
use super::{background, same_values, system_color};
use crate::apple::core_data::string;
use crate::apple::core_data::system_version::newer_looks;
use crate::apple::screens::controls::helpers::{get_id, Insets};
use crate::apple::shared::asking::ask;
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
/// Whether the program set the text; one that came with the configuration changes with the state.
const OWN_TEXT: &str = "hasOwnText";
/// `NSLineBreakByTruncatingTail`
const AT_THE_END: isize = 4;
/// The size of a symbol above the text, and in a page that is loading.
const SYMBOL_POINTS: f64 = 48.0;
const LOADING_SYMBOL_POINTS: f64 = 32.0;
const USUAL_MARGINS: [f64; 4] = [16.0, 32.0, 16.0, 32.0];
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
            ("lineBreakMode", Whole(AT_THE_END)),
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
            (STYLE, Whole(0)),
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
            ("axesPreservingSuperviewLayoutMargins", Whole(1)),
            ("imageToTextPadding", Real(15.0)),
            ("textToSecondaryTextPadding", Real(3.0)),
            ("textToButtonPadding", Real(20.0)),
            ("buttonToSecondaryButtonPadding", Real(15.0)),
            (MARGINS[0], Real(USUAL_MARGINS[0])),
            (MARGINS[1], Real(USUAL_MARGINS[1])),
            (MARGINS[2], Real(USUAL_MARGINS[2])),
            (MARGINS[3], Real(USUAL_MARGINS[3])),
            (OWN_TEXT, Flag(false)),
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
const NO_RESULTS: &str = "No Results";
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
            ("gamebridgeTakePart:named:", super::content::take_part as usize),
        ],
    );
    methods(
        runtime::class_named(TEXT),
        &[("font", font as usize), ("color", color as usize)],
    );
    methods(
        runtime::class_named(IMAGE),
        &[
            ("tintColor", tint as usize),
            ("preferredSymbolConfiguration", symbol_look as usize),
        ],
    );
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
    for name in &PARTS[..3] {
        property_set(runtime::send(made, name, &[]), STYLE, style as u64);
    }
    property_set(runtime::send(made, PARTS[1], &[]), IS_SECOND, 1);
    if style == Style::Loading {
        /// Between the wheel and the text.
        const GAP: f64 = 8.0;
        property_set(made, "imageToTextPadding", GAP.to_bits());
        let loading = if newer_looks() { "Loading…" } else { "Loading..." };
        put_text(made, "text", string::hand_out(loading), "attributedText");
    }
    if style == Style::Search {
        let name = string::hand_out("magnifyingglass");
        let image = runtime::send(runtime::class_named("UIImage"), "systemImageNamed:", &[name]);
        property_set_object(made, "image", image);
        put_text(made, "text", string::hand_out(NO_RESULTS), "attributedText");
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

/// A search without results names what was searched for, unless the program has set a text of its own.
///
/// The text of a page that is loading goes with its first state.
extern "C" fn for_state(this: Id, _: Sel, state: Id) -> Id {
    let copy = counted::autorelease(runtime::send(this, "copy", &[]));
    let is_ours = state != 0 && runtime::is_kind_of(state, runtime::class_named(UNAVAILABLE_STATE));
    if !is_ours || property_get(this, OWN_TEXT).unwrap_or(0) != 0 {
        return copy;
    }
    if style_of(this) == Style::Loading {
        put_text(copy, "text", 0, "attributedText");
    }
    if style_of(this) == Style::Search {
        let searched = get_id(state, "searchText");
        let text = if searched == 0 {
            String::new()
        } else {
            string::get(searched)
        };
        let text = match text.is_empty() {
            true => NO_RESULTS.to_string(),
            false => format!("{NO_RESULTS} for \u{201c}{text}\u{201d}"),
        };
        put_text(copy, "text", string::hand_out(&text), "attributedText");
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
    property_set(this, OWN_TEXT, 1);
    put_text(this, "text", text, "attributedText");
}

extern "C" fn set_attributed(this: Id, _: Sel, text: Id) {
    property_set(this, OWN_TEXT, 1);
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

extern "C" fn symbol_look(this: Id, _: Sel) -> Id {
    if let Some(own) = property_get(this, "preferredSymbolConfiguration") {
        return own as Id;
    }
    let points = match style_of(this) {
        Style::Loading => LOADING_SYMBOL_POINTS,
        _ => SYMBOL_POINTS,
    };
    let class = runtime::class_named("UIImageSymbolConfiguration");
    let selector = runtime::sel("configurationWithPointSize:");
    runtime::imp_for(class, selector).map_or(0, |function| {
        let make: extern "C" fn(Id, Sel, f64) -> Id = unsafe { std::mem::transmute(function) };
        make(class, selector, points)
    })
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
    /// `UIButtonConfigurationSizeSmall`
    const SMALL: usize = 1;
    let class = runtime::class_named("UIButtonConfiguration");
    let made = runtime::send(class, "plainButtonConfiguration", &[]);
    runtime::send(made, "setButtonSize:", &[SMALL]);
    made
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
    let [top, left, bottom, right] = MARGINS.map(|key| ask::<f64>(this, key));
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
            .filter(|name| ![STYLE, IS_SECOND, OWN_TEXT, "maximumSize"].contains(name))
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
