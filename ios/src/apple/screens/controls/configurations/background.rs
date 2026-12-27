//! `UIBackgroundConfiguration`: the fill, border, picture and shadow behind a cell, heading or button.
//!
//! Used by `super::{register, background_view, hosting}` and `controls::modern`. Uses `super::{color_changes,
//! states}`, `controls::{helpers, visual_effects}`, `shared` and `apple_objects::runtime`.
//!
//! Like a content configuration it remembers which ready-made one it is and for which state, and answers from
//! those what a program did not set itself.
//!
//! Main parts, in order: the tables, `Style` and its colors, `register`, making and another state, colors, effects,
//! insets, and comparing.

use super::color_changes::{alpha_eighty_block, changed, disabled_background_block, focused_tint_block};
use super::states::Marks;
use super::{same_values, system_color};
use crate::apple::screens::controls::helpers::{get_flag, get_id, Insets};
use crate::apple::screens::controls::visual_effects::blur_with_radius;
use crate::apple::shared::counted;
use crate::apple::shared::described::Answer::Part;
use crate::apple::shared::described::Kind::{Copied, Flag, Pair, Real, Strong, Whole};
use crate::apple::shared::described::{describe, Described, BARE};
use crate::apple::shared::object::{class_methods, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

pub(super) const CLASS: &str = "UIBackgroundConfiguration";
const SHADOW: &str = "UIShadowProperties";
const STYLE: &str = "backgroundStyle";
const MARKS: &str = "backgroundMarks";
const OWN_COLOR: &str = "backgroundOwnColor";
const OWN_TRANSFORMER: &str = "backgroundOwnTransformer";
const OWN_EFFECT: &str = "backgroundOwnEffect";
const OWN_STROKE: &str = "backgroundOwnStroke";
const INSETS: [&str; 4] = ["insetTop", "insetLeading", "insetBottom", "insetTrailing"];
/// `UIBlurEffectStyleSystemChromeMaterial`.
const CHROME_MATERIAL_STYLE: usize = 10;
/// Blur radius used behind a cell while it is being reordered.
const REORDER_BLUR_RADIUS: f64 = 4.0;
/// Corner radius of sidebar cells, sidebar headers, and grouped headers/footers.
const ROUNDED_RADIUS: f64 = 10.0;

const CLASSES: &[Described] = &[
    Described {
        name: SHADOW,
        properties: &[
            ("color", Strong),
            ("opacity", Real(0.0)),
            ("radius", Real(3.0)),
            ("offset", Pair("offsetHeight")),
            ("path", Copied),
        ],
        ..BARE
    },
    Described {
        name: CLASS,
        properties: &[
            ("customView", Strong),
            ("cornerRadius", Real(0.0)),
            ("edgesAddingLayoutMarginsToBackgroundInsets", Whole(0)),
            ("backgroundColor", Strong),
            ("backgroundColorTransformer", Copied),
            ("visualEffect", Copied),
            ("image", Strong),
            ("imageContentMode", Whole(0)),
            ("strokeColor", Strong),
            ("strokeColorTransformer", Copied),
            ("strokeWidth", Real(0.0)),
            ("strokeOutset", Real(0.0)),
            (INSETS[0], Real(0.0)),
            (INSETS[1], Real(0.0)),
            (INSETS[2], Real(0.0)),
            (INSETS[3], Real(0.0)),
            (STYLE, Whole(0)),
            (MARKS, Whole(0)),
            (OWN_COLOR, Flag(false)),
            (OWN_TRANSFORMER, Flag(false)),
            (OWN_EFFECT, Flag(false)),
            (OWN_STROKE, Flag(false)),
        ],
        of_object: &[("shadowProperties", Part(SHADOW))],
        ..BARE
    },
];

// ----- The ready-made ones -----

/// How state flags modify a ready-made background configuration.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum StateMode {
    Clear,
    ListCell,
    PlainHeaderFooter,
    GroupedHeaderFooter,
    SidebarCell,
}

/// How one ready-made background looks by default and across states.
struct Style {
    makers: &'static [&'static str],
    usual: &'static str,
    corner_radius: f64,
    state_mode: StateMode,
}

const STYLES: &[Style] = &[
    Style {
        makers: &["clearConfiguration"],
        usual: "clearColor",
        corner_radius: 0.0,
        state_mode: StateMode::Clear,
    },
    Style {
        makers: &["listCellConfiguration", "listPlainCellConfiguration"],
        usual: "systemBackgroundColor",
        corner_radius: 0.0,
        state_mode: StateMode::ListCell,
    },
    Style {
        makers: &["listGroupedCellConfiguration"],
        usual: "secondarySystemGroupedBackgroundColor",
        corner_radius: 0.0,
        state_mode: StateMode::ListCell,
    },
    Style {
        makers: &[
            "listHeaderConfiguration",
            "listFooterConfiguration",
            "listPlainHeaderFooterConfiguration",
        ],
        usual: "clearColor",
        corner_radius: 0.0,
        state_mode: StateMode::PlainHeaderFooter,
    },
    Style {
        makers: &["listGroupedHeaderFooterConfiguration", "listSidebarHeaderConfiguration"],
        usual: "clearColor",
        corner_radius: ROUNDED_RADIUS,
        state_mode: StateMode::GroupedHeaderFooter,
    },
    Style {
        makers: &[
            "listSidebarCellConfiguration",
            "listAccompaniedSidebarCellConfiguration",
        ],
        usual: "clearColor",
        corner_radius: ROUNDED_RADIUS,
        state_mode: StateMode::SidebarCell,
    },
];

fn style_of(object: Id) -> Option<&'static Style> {
    let style = property_get(object, STYLE).unwrap_or(0) as usize;
    style.checked_sub(1).and_then(|place| STYLES.get(place))
}

fn marks_of(object: Id) -> Marks {
    Marks(property_get(object, MARKS).unwrap_or(0))
}

pub(super) fn register() {
    describe(CLASSES);
    let class = runtime::class_named(CLASS);
    for name in STYLES.iter().flat_map(|style| style.makers) {
        class_methods(class, &[(name, ready_made as usize)]);
    }
    methods(
        class,
        &[
            ("updatedConfigurationForState:", for_state as usize),
            ("backgroundColor", color as usize),
            ("setBackgroundColor:", set_color as usize),
            ("backgroundColorTransformer", transformer as usize),
            ("setBackgroundColorTransformer:", set_transformer as usize),
            ("visualEffect", visual_effect as usize),
            ("setVisualEffect:", set_visual_effect as usize),
            ("strokeColor", stroke_color as usize),
            ("setStrokeColor:", set_stroke_color as usize),
            ("resolvedBackgroundColorForTintColor:", resolved_color as usize),
            ("resolvedStrokeColorForTintColor:", resolved_stroke as usize),
            ("backgroundInsets", insets as usize),
            ("setBackgroundInsets:", set_insets as usize),
            ("isEqual:", is_equal as usize),
            ("hash", hash as usize),
        ],
    );
    methods(
        runtime::class_named(SHADOW),
        &[("isEqual:", is_same_shadow as usize), ("hash", hash as usize)],
    );
}

// ----- Making and another state -----

/// The configuration a class method of this name makes.
pub(super) fn named(name: &str) -> Id {
    runtime::send(runtime::class_named(CLASS), name, &[])
}

extern "C" fn ready_made(class: Class, selector: Sel) -> Id {
    let name = runtime::lock().sel_name(selector);
    let place = STYLES.iter().position(|style| style.makers.contains(&name.as_str()));
    let made = runtime::send(runtime::send(class, "alloc", &[]), "init", &[]);
    // 0 is a configuration nobody named, which has no color of its own.
    property_set(made, STYLE, place.map_or(0, |place| place as u64 + 1));
    if let Some(style) = place.map(|place| &STYLES[place]) {
        property_set(made, "cornerRadius", style.corner_radius.to_bits());
    }
    counted::autorelease(made)
}

extern "C" fn for_state(this: Id, _: Sel, state: Id) -> Id {
    let copy = runtime::send(this, "copy", &[]);
    property_set(copy, MARKS, Marks::of(state).0);
    counted::autorelease(copy)
}

// ----- Colors and effects -----

fn color_with_alpha(base: Id, alpha: f64) -> Id {
    if base == 0 {
        return 0;
    }
    let selector = runtime::sel("colorWithAlphaComponent:");
    match runtime::imp_for(base, selector) {
        Some(function) => {
            let faded: extern "C" fn(Id, Sel, f64) -> Id = unsafe { std::mem::transmute(function) };
            faded(base, selector, alpha)
        }
        None => base,
    }
}

extern "C" fn set_color(this: Id, _: Sel, value: Id) {
    property_set(this, OWN_COLOR, 1);
    property_set_object(this, "backgroundColor", value);
}

extern "C" fn set_transformer(this: Id, _: Sel, value: Id) {
    property_set(this, OWN_TRANSFORMER, 1);
    let copy = if value == 0 {
        0
    } else {
        runtime::send(value, "copy", &[])
    };
    property_set_object(this, "backgroundColorTransformer", copy);
    counted::release(copy);
}

extern "C" fn set_visual_effect(this: Id, _: Sel, value: Id) {
    property_set(this, OWN_EFFECT, 1);
    let copy = if value == 0 {
        0
    } else {
        runtime::send(value, "copy", &[])
    };
    property_set_object(this, "visualEffect", copy);
    counted::release(copy);
}

extern "C" fn set_stroke_color(this: Id, _: Sel, value: Id) {
    property_set(this, OWN_STROKE, 1);
    property_set_object(this, "strokeColor", value);
}

extern "C" fn color(this: Id, _: Sel) -> Id {
    if get_flag(this, OWN_COLOR, false) {
        return get_id(this, "backgroundColor");
    }
    let Some(style) = style_of(this) else {
        return get_id(this, "backgroundColor");
    };
    let marks = marks_of(this);
    match style.state_mode {
        StateMode::Clear | StateMode::PlainHeaderFooter => system_color(style.usual),
        StateMode::GroupedHeaderFooter => {
            if marks.has("focused") {
                0
            } else {
                system_color(style.usual)
            }
        }
        StateMode::ListCell => {
            if marks.has("focused") {
                0
            } else if marks.has("highlighted") || marks.has("selected") || marks.takes_drop() {
                system_color("systemGray4Color")
            } else if marks.has("reordering") {
                color_with_alpha(system_color(style.usual), 0.8)
            } else {
                system_color(style.usual)
            }
        }
        StateMode::SidebarCell => {
            if marks.has("focused") {
                0
            } else if marks.has("selected") && !marks.has("editing") {
                system_color("systemBackgroundColor")
            } else if marks.has("swiped") {
                system_color("systemGray5Color")
            } else if marks.has("reordering") {
                system_color("systemGray6Color")
            } else {
                system_color(style.usual)
            }
        }
    }
}

extern "C" fn transformer(this: Id, _: Sel) -> usize {
    if get_flag(this, OWN_TRANSFORMER, false) {
        return get_id(this, "backgroundColorTransformer");
    }
    let Some(style) = style_of(this) else {
        return 0;
    };
    let marks = marks_of(this);
    match style.state_mode {
        StateMode::ListCell | StateMode::GroupedHeaderFooter if marks.has("focused") => focused_tint_block(),
        StateMode::SidebarCell => {
            if marks.has("focused") {
                focused_tint_block()
            } else if marks.has("reordering") {
                alpha_eighty_block()
            } else if marks.has("disabled") {
                disabled_background_block()
            } else {
                0
            }
        }
        _ => 0,
    }
}

extern "C" fn visual_effect(this: Id, _: Sel) -> Id {
    if get_flag(this, OWN_EFFECT, false) {
        return get_id(this, "visualEffect");
    }
    let Some(style) = style_of(this) else {
        return 0;
    };
    let marks = marks_of(this);
    match style.state_mode {
        StateMode::ListCell | StateMode::SidebarCell if marks.has("reordering") => {
            blur_with_radius(REORDER_BLUR_RADIUS)
        }
        StateMode::PlainHeaderFooter if marks.has("pinned") => runtime::send(
            runtime::class_named("UIBlurEffect"),
            "effectWithStyle:",
            &[CHROME_MATERIAL_STYLE],
        ),
        _ => 0,
    }
}

extern "C" fn stroke_color(this: Id, _: Sel) -> Id {
    if get_flag(this, OWN_STROKE, false) {
        return get_id(this, "strokeColor");
    }
    if style_of(this).is_some() {
        system_color("clearColor")
    } else {
        get_id(this, "strokeColor")
    }
}

/// The color to fill with, or 0 for none: a clear one and none at all look the same.
pub(super) extern "C" fn resolved_color(this: Id, selector: Sel, usual: Id) -> Id {
    let own = color(this, selector);
    changed(transformer(this, selector), if own == 0 { usual } else { own })
}

pub(super) extern "C" fn resolved_stroke(this: Id, selector: Sel, usual: Id) -> Id {
    let own = stroke_color(this, selector);
    changed(
        get_id(this, "strokeColorTransformer"),
        if own == 0 { usual } else { own },
    )
}

// ----- Insets -----

/// Top, leading, bottom and trailing.
pub(super) extern "C" fn insets(this: Id, _: Sel) -> Insets {
    let [top, left, bottom, right] = INSETS.map(|key| property_get(this, key).map_or(0.0, f64::from_bits));
    Insets {
        top,
        left,
        bottom,
        right,
    }
}

extern "C" fn set_insets(this: Id, _: Sel, insets: Insets) {
    let sides = [insets.top, insets.left, insets.bottom, insets.right];
    for (key, side) in INSETS.iter().zip(sides) {
        property_set(this, key, side.to_bits());
    }
}

// ----- Comparing -----

fn is(object: Id, name: &str) -> bool {
    object != 0 && runtime::is_kind_of(object, runtime::class_named(name))
}

extern "C" fn is_equal(this: Id, _: Sel, other: Id) -> bool {
    let names = CLASSES[1].properties.iter().map(|(name, _)| *name);
    let mut names: Vec<&str> = names
        .filter(|name| ![STYLE, MARKS, OWN_COLOR, OWN_TRANSFORMER, OWN_EFFECT, OWN_STROKE].contains(name))
        .collect();
    names.push("shadowProperties");
    this == other || is(other, CLASS) && same_values(this, other, &names)
}

extern "C" fn is_same_shadow(this: Id, _: Sel, other: Id) -> bool {
    let offset = |shadow: Id| ["offset", "offsetHeight"].map(|key| property_get(shadow, key).unwrap_or(0));
    this == other
        || is(other, SHADOW)
            && offset(this) == offset(other)
            && same_values(this, other, &["color", "opacity", "radius", "path"])
}

extern "C" fn hash(this: Id, _: Sel) -> usize {
    let numbers = ["cornerRadius", "strokeWidth", "opacity", "radius"];
    let numbers = numbers.map(|key| property_get(this, key).unwrap_or(0) as usize);
    numbers.iter().fold(0, |sum, number| sum.rotate_left(7) ^ number)
}
