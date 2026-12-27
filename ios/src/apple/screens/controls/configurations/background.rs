//! `UIBackgroundConfiguration`: the fill, border, picture and shadow behind a cell, heading or button.
//!
//! Used by `super::{register, background_view, hosting}` and `controls::modern`. Uses `super::{color_changes,
//! states}`, `controls::helpers`, `shared` and `apple_objects::runtime`.
//!
//! Like a content configuration it remembers which ready-made one it is and for which state, and answers from
//! those what a program did not set itself.
//!
//! Main parts, in order: the tables, `Style` and its colors, `register`, making and another state, colors, insets,
//! and comparing.

use super::color_changes::changed;
use super::states::Marks;
use super::{same_values, system_color};
use crate::apple::screens::controls::helpers::{get_id, Insets};
use crate::apple::shared::counted;
use crate::apple::shared::described::Answer::Part;
use crate::apple::shared::described::Kind::{Copied, Pair, Real, Strong, Whole};
use crate::apple::shared::described::{describe, Described, BARE};
use crate::apple::shared::object::{class_methods, methods};
use crate::apple::shared::properties::{property_get, property_set};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

pub(super) const CLASS: &str = "UIBackgroundConfiguration";
const SHADOW: &str = "UIShadowProperties";
const STYLE: &str = "backgroundStyle";
const MARKS: &str = "backgroundMarks";
const INSETS: [&str; 4] = ["insetTop", "insetLeading", "insetBottom", "insetTrailing"];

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
        ],
        of_object: &[("shadowProperties", Part(SHADOW))],
        ..BARE
    },
];

// ----- The ready-made ones -----

/// The color messages of a ready-made background: usually, and while its cell is pressed or chosen.
struct Style {
    makers: &'static [&'static str],
    usual: &'static str,
    marked: &'static str,
}

/// The gray of a chosen row, by the message `UIColor` has for it.
const CHOSEN: &str = "systemGray4Color";

const STYLES: &[Style] = &[
    Style {
        makers: &["clearConfiguration"],
        usual: "clearColor",
        marked: "clearColor",
    },
    Style {
        makers: &["listCellConfiguration", "listPlainCellConfiguration"],
        usual: "systemBackgroundColor",
        marked: CHOSEN,
    },
    Style {
        makers: &["listGroupedCellConfiguration"],
        usual: "secondarySystemGroupedBackgroundColor",
        marked: CHOSEN,
    },
    Style {
        makers: &[
            "listHeaderConfiguration",
            "listFooterConfiguration",
            "listPlainHeaderFooterConfiguration",
            "listGroupedHeaderFooterConfiguration",
            "listSidebarHeaderConfiguration",
        ],
        usual: "clearColor",
        marked: "clearColor",
    },
    Style {
        makers: &[
            "listSidebarCellConfiguration",
            "listAccompaniedSidebarCellConfiguration",
        ],
        usual: "clearColor",
        marked: CHOSEN,
    },
];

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
    counted::autorelease(made)
}

extern "C" fn for_state(this: Id, _: Sel, state: Id) -> Id {
    let copy = runtime::send(this, "copy", &[]);
    property_set(copy, MARKS, Marks::of(state).0);
    counted::autorelease(copy)
}

// ----- Colors -----

extern "C" fn color(this: Id, _: Sel) -> Id {
    if let Some(own) = property_get(this, "backgroundColor") {
        return own as Id;
    }
    let style = property_get(this, STYLE).unwrap_or(0) as usize;
    let Some(style) = style.checked_sub(1).and_then(|place| STYLES.get(place)) else {
        return 0;
    };
    let marks = Marks(property_get(this, MARKS).unwrap_or(0));
    let is_marked = marks.has("highlighted") || marks.has("selected") || marks.takes_drop();
    system_color(if is_marked { style.marked } else { style.usual })
}

/// The color to fill with, or 0 for none: a clear one and none at all look the same.
pub(super) extern "C" fn resolved_color(this: Id, selector: Sel, usual: Id) -> Id {
    let own = color(this, selector);
    changed(
        get_id(this, "backgroundColorTransformer"),
        if own == 0 { usual } else { own },
    )
}

pub(super) extern "C" fn resolved_stroke(this: Id, _: Sel, usual: Id) -> Id {
    let own = get_id(this, "strokeColor");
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
    let mut names: Vec<&str> = names.filter(|name| ![STYLE, MARKS].contains(name)).collect();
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
