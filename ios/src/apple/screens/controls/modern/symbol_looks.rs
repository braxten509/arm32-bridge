//! `UIImageSymbolConfiguration`: the size, weight and colors a symbol picture is drawn with.
//!
//! Used by `super::{register, symbols}`. Uses `graphics::drawing` for colors, `controls::helpers`, `shared` and
//! `apple_objects::runtime`.
//!
//! A configuration only says some of it. Put over another one, what it says wins and the rest stays.
//!
//! Main parts, in order: the table, `register`, makers, one over another, and what it means for the drawing.

use crate::apple::core_data::{collections, string};
use crate::apple::graphics::drawing::{color_rgba, weight_of};
use crate::apple::screens::controls::helpers::{get_float, get_id};
use crate::apple::shared::asking::ask;
use crate::apple::shared::counted;
use crate::apple::shared::described::Answer::{Make, Shared};
use crate::apple::shared::described::Kind::{Copied, Real, Strong, Whole};
use crate::apple::shared::described::{describe, Described, BARE};
use crate::apple::shared::object::{class_methods, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

const CLASS: &str = "UIImageSymbolConfiguration";
/// What a configuration can say; nothing is kept for what it does not.
const NUMBERS: [&str; 5] = ["pointSize", "weight", "scale", "colorWay", "variableValueMode"];
const OBJECTS: [&str; 4] = ["textStyle", "colors", "traitCollection", "locale"];

/// The size a symbol has when nothing says another.
const USUAL_POINTS: f64 = 17.0;
/// `UIImageSymbolWeightRegular` and `UIImageSymbolScaleMedium`.
const REGULAR_WEIGHT: u8 = 4;
const MEDIUM_SCALE: u8 = 2;
/// How thick lines are for `UIImageSymbolWeight` 1 to 9, regular being the fourth.
const WEIGHTS: [f64; 9] = [0.4, 0.55, 0.75, 1.0, 1.15, 1.3, 1.5, 1.75, 2.0];

/// How a configuration wants the colors.
const MONOCHROME: u64 = 1;
const HIERARCHICAL: u64 = 2;
const PALETTE: u64 = 3;
const MULTICOLOR: u64 = 4;

const CLASSES: &[Described] = &[
    Described {
        name: "UIImageConfiguration",
        properties: &[("traitCollection", Strong), ("locale", Copied)],
        of_class: &[
            ("configurationWithTraitCollection:", Make(&["traitCollection"])),
            ("configurationWithLocale:", Make(&["locale"])),
        ],
        ..BARE
    },
    Described {
        name: CLASS,
        parent: "UIImageConfiguration",
        properties: &[
            ("pointSize", Real(0.0)),
            ("weight", Whole(0)),
            ("scale", Whole(0)),
            ("textStyle", Copied),
            ("variableValueMode", Whole(0)),
        ],
        of_class: &[
            ("unspecifiedConfiguration", Shared),
            ("configurationWithScale:", Make(&["scale"])),
            ("configurationWithPointSize:", Make(&["pointSize"])),
            ("configurationWithWeight:", Make(&["weight"])),
            ("configurationWithPointSize:weight:", Make(&["pointSize", "weight"])),
            (
                "configurationWithPointSize:weight:scale:",
                Make(&["pointSize", "weight", "scale"]),
            ),
            ("configurationWithTextStyle:", Make(&["textStyle"])),
            ("configurationWithTextStyle:scale:", Make(&["textStyle", "scale"])),
            ("configurationWithVariableValueMode:", Make(&["variableValueMode"])),
        ],
        ..BARE
    },
];

pub(super) fn register() {
    describe(CLASSES);
    methods(
        runtime::class_named("UIImageConfiguration"),
        &[
            ("configurationByApplyingConfiguration:", applying as usize),
            ("configurationWithTraitCollection:", with_traits as usize),
            ("configurationWithLocale:", with_locale as usize),
            ("isEqual:", is_equal as usize),
            ("hash", hash as usize),
            ("copyWithZone:", immutable_copy as usize),
        ],
    );
    let class = runtime::class_named(CLASS);
    class_methods(
        class,
        &[
            ("configurationWithFont:", with_font as usize),
            ("configurationWithFont:scale:", with_font_and_scale as usize),
            ("configurationPreferringMonochrome", monochrome as usize),
            ("configurationPreferringMulticolor", multicolor as usize),
            ("configurationWithHierarchicalColor:", hierarchical as usize),
            ("configurationWithPaletteColors:", palette as usize),
            ("configurationWithColorRenderingMode:", with_color_mode as usize),
        ],
    );
    methods(
        class,
        &[
            ("configurationWithoutTextStyle", without_text_style as usize),
            ("configurationWithoutScale", without_scale as usize),
            ("configurationWithoutWeight", without_weight as usize),
            ("configurationWithoutPointSizeAndWeight", without_size as usize),
            ("isEqualToConfiguration:", is_equal as usize),
            ("description", description as usize),
            ("copyWithZone:", immutable_copy as usize),
        ],
    );
}

// ----- Makers -----

fn new(class: Class) -> Id {
    counted::autorelease(runtime::send(class, "new", &[]))
}

/// The symbol weight of a font: letters have 100 to 900, symbols 1 to 9.
fn weight_of_font(font: Id) -> u64 {
    let name = runtime::send(font, "fontName", &[]);
    if name == 0 {
        return 0;
    }
    u64::from(weight_of(&string::get(name))) / 100
}

extern "C" fn with_font(class: Class, _: Sel, font: Id) -> Id {
    let made = new(class);
    if font != 0 {
        let points: f64 = ask(font, "pointSize");
        property_set(made, "pointSize", points.to_bits());
        property_set(made, "weight", weight_of_font(font));
    }
    made
}

extern "C" fn with_font_and_scale(class: Class, selector: Sel, font: Id, scale: isize) -> Id {
    let made = with_font(class, selector, font);
    property_set(made, "scale", scale as u64);
    made
}

fn in_colors(class: Class, way: u64, colors: &[Id]) -> Id {
    let made = new(class);
    property_set(made, "colorWay", way);
    if !colors.is_empty() {
        property_set_object(made, "colors", collections::array_autoreleased(colors));
    }
    made
}

extern "C" fn monochrome(class: Class, _: Sel) -> Id {
    in_colors(class, MONOCHROME, &[])
}

extern "C" fn multicolor(class: Class, _: Sel) -> Id {
    in_colors(class, MULTICOLOR, &[])
}

extern "C" fn hierarchical(class: Class, _: Sel, color: Id) -> Id {
    in_colors(class, HIERARCHICAL, &[color])
}

extern "C" fn palette(class: Class, _: Sel, colors: Id) -> Id {
    let colors = if colors == 0 {
        Vec::new()
    } else {
        collections::array_items(colors)
    };
    in_colors(class, PALETTE, &colors)
}

/// `UIImageSymbolColorRenderingMode`: flat or a gradient; the drawings here are flat either way.
extern "C" fn with_color_mode(class: Class, _: Sel, _mode: isize) -> Id {
    new(class)
}

// ----- One over another -----

fn copy_of(object: Id) -> Id {
    let made = new(runtime::send(object, "class", &[]));
    take_from(made, object);
    made
}

/// Takes over what another configuration says.
fn take_from(made: Id, other: Id) {
    let other_points = get_float(other, "pointSize", 0.0);
    let other_style = get_id(other, "textStyle");
    for name in NUMBERS {
        if let Some(value) = property_get(other, name).filter(|&value| value != 0) {
            property_set(made, name, value);
        }
    }
    for name in OBJECTS {
        let value = get_id(other, name);
        if value != 0 {
            property_set_object(made, name, value);
        }
    }
    if other_points > 0.0 && other_style == 0 {
        property_set_object(made, "textStyle", 0);
    } else if other_style != 0 && other_points <= 0.0 {
        property_set(made, "pointSize", 0);
    }
}

/// One configuration over another; either may be 0.
pub(super) fn over(old: Id, new: Id) -> Id {
    match (old, new) {
        (0, new) => new,
        (old, 0) => old,
        (old, new) => {
            let is_symbol = |object: Id| runtime::is_kind_of(object, runtime::class_named(CLASS));
            // A plain configuration over a symbol's, or the other way round, is a symbol's.
            let made = if is_symbol(old) || !is_symbol(new) {
                copy_of(old)
            } else {
                copy_of(new)
            };
            take_from(made, old);
            take_from(made, new);
            made
        }
    }
}

extern "C" fn immutable_copy(this: Id, _: Sel, _zone: usize) -> Id {
    counted::retain(this)
}

extern "C" fn applying(this: Id, _: Sel, other: Id) -> Id {
    over(this, other)
}

fn changed(this: Id, name: &'static str, value: Id) -> Id {
    let made = copy_of(this);
    property_set_object(made, name, value);
    made
}

extern "C" fn with_traits(this: Id, _: Sel, traits: Id) -> Id {
    changed(this, "traitCollection", traits)
}

extern "C" fn with_locale(this: Id, _: Sel, locale: Id) -> Id {
    changed(this, "locale", locale)
}

fn without(this: Id, names: &[&'static str]) -> Id {
    let made = copy_of(this);
    for &name in names {
        match name {
            "textStyle" => property_set_object(made, name, 0),
            _ => property_set(made, name, 0),
        }
    }
    made
}

extern "C" fn without_text_style(this: Id, _: Sel) -> Id {
    without(this, &["textStyle"])
}

extern "C" fn without_scale(this: Id, _: Sel) -> Id {
    without(this, &["scale"])
}

extern "C" fn without_weight(this: Id, _: Sel) -> Id {
    without(this, &["weight"])
}

extern "C" fn without_size(this: Id, _: Sel) -> Id {
    without(this, &["pointSize", "weight"])
}

extern "C" fn is_equal(this: Id, _: Sel, other: Id) -> bool {
    if this == other || other == 0 {
        return this == other;
    }
    let same = |name: &'static str| {
        let [one, two] = [this, other].map(|object| get_id(object, name));
        one == two || (one != 0 && two != 0 && runtime::send(one, "isEqual:", &[two]) as u8 != 0)
    };
    let number = |object: Id, name: &'static str| property_get(object, name).unwrap_or(0);
    runtime::is_kind_of(other, runtime::class_named("UIImageConfiguration"))
        && NUMBERS.iter().all(|name| number(this, name) == number(other, name))
        && OBJECTS.iter().all(|name| same(name))
}

extern "C" fn hash(this: Id, _: Sel) -> usize {
    let numbers = NUMBERS.iter().map(|name| property_get(this, name).unwrap_or(0));
    numbers.fold(7, |all, value| all.wrapping_mul(31).wrapping_add(value as usize))
}

extern "C" fn description(this: Id, _: Sel) -> Id {
    const WEIGHT_NAMES: [&str; 9] = [
        "UltraLight",
        "Thin",
        "Light",
        "Regular",
        "Medium",
        "Semibold",
        "Bold",
        "Heavy",
        "Black",
    ];
    let mut parts: Vec<String> = Vec::new();
    let style = get_id(this, "textStyle");
    if style != 0 {
        parts.push(format!("textStyle={}", string::get(style)));
    }
    let points = get_float(this, "pointSize", 0.0);
    if points > 0.0 {
        parts.push(format!("pointSize={points}"));
    }
    let weight = property_get(this, "weight").unwrap_or(0) as usize;
    if let Some(name) = weight.checked_sub(1).and_then(|index| WEIGHT_NAMES.get(index)) {
        parts.push(format!("weight={name}"));
    }
    let scale = property_get(this, "scale").unwrap_or(0);
    let scale_label = match scale {
        1 => Some("S"),
        2 => Some("M"),
        3 => Some("L"),
        _ => None,
    };
    if let Some(label) = scale_label {
        parts.push(format!("scale={label}"));
    }
    parts.push("(null)".to_string());
    string::hand_out(&parts.join(", "))
}

// ----- What it means for the drawing -----

/// The size of the letters beside a symbol, how thick its lines are, its weight level and scale, and its colors if it
/// has its own: that of what it says, and that of what is around it.
pub(super) struct Look {
    pub(super) points: f64,
    pub(super) weight: f64,
    pub(super) weight_level: u8,
    pub(super) scale: u8,
    pub(super) colors: Option<[[f64; 4]; 2]>,
}

fn colors_of(configuration: Id) -> Option<[[f64; 4]; 2]> {
    /// How strong the second layer is beside the first.
    const FAINTER: f64 = 0.4;
    let colors = match get_id(configuration, "colors") {
        0 => return None,
        colors => collections::array_items(colors),
    };
    let first = color_rgba(*colors.first()?)?;
    match property_get(configuration, "colorWay")? {
        HIERARCHICAL => Some([first, [first[0], first[1], first[2], first[3] * FAINTER]]),
        PALETTE => Some([
            first,
            colors.get(1).and_then(|&second| color_rgba(second)).unwrap_or(first),
        ]),
        _ => None,
    }
}

/// Whether `configuration` sizes a symbol from a Dynamic Type text style rather than a fixed point size.
pub(super) fn has_text_style(configuration: Id) -> bool {
    configuration != 0
        && runtime::is_kind_of(configuration, runtime::class_named(CLASS))
        && get_id(configuration, "textStyle") != 0
        && get_float(configuration, "pointSize", 0.0) <= 0.0
}

/// Whether applying `top` over `base` resolves from a Dynamic Type text style, without allocating a merged copy.
pub(super) fn merged_has_text_style(base: Id, top: Id) -> bool {
    if top != 0 && runtime::is_kind_of(top, runtime::class_named(CLASS)) {
        let top_points = get_float(top, "pointSize", 0.0);
        if top_points > 0.0 {
            return false;
        }
        if get_id(top, "textStyle") != 0 {
            return true;
        }
    }
    has_text_style(base)
}

pub(super) fn look_of_for_traits(configuration: Id, traits: Id) -> Look {
    if configuration == 0 || !runtime::is_kind_of(configuration, runtime::class_named(CLASS)) {
        return Look {
            points: USUAL_POINTS,
            weight: 1.0,
            weight_level: REGULAR_WEIGHT,
            scale: MEDIUM_SCALE,
            colors: None,
        };
    }
    let style = get_id(configuration, "textStyle");
    let effective_traits = if traits != 0 {
        traits
    } else {
        get_id(configuration, "traitCollection")
    };
    let mut style_weight = 0u64;
    let points = match get_float(configuration, "pointSize", 0.0) {
        points if points > 0.0 => points,
        _ if style != 0 => {
            let font = if effective_traits != 0 {
                runtime::send(
                    runtime::class_named("UIFont"),
                    "preferredFontForTextStyle:compatibleWithTraitCollection:",
                    &[style, effective_traits],
                )
            } else {
                runtime::send(runtime::class_named("UIFont"), "preferredFontForTextStyle:", &[style])
            };
            style_weight = weight_of_font(font);
            ask(font, "pointSize")
        }
        _ => USUAL_POINTS,
    };
    let raw_weight = property_get(configuration, "weight").map_or(0, |value| value as isize);
    let weight_level = if (1..=9).contains(&raw_weight) {
        raw_weight as u8
    } else if (1..=9).contains(&style_weight) {
        style_weight as u8
    } else {
        REGULAR_WEIGHT
    };
    let raw_scale = property_get(configuration, "scale").map_or(0, |value| value as isize);
    let scale = if (1..=3).contains(&raw_scale) {
        raw_scale as u8
    } else {
        MEDIUM_SCALE
    };
    Look {
        points,
        weight: WEIGHTS[(weight_level - 1) as usize],
        weight_level,
        scale,
        colors: colors_of(configuration),
    }
}
