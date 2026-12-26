//! What a layer does to its finished picture: blurs, colour changes, and mixing with what is behind it.
//!
//! Used by `graphics::pictures`, which draws a layer with such effects as one picture, and by our SwiftUI library,
//! which sets them through Core Animation's own names. Uses `core_data::{collections, string}`,
//! `shared::{object, properties}`, `super::key_value`, and `apple_objects::runtime`.
//!
//! Main parts, in order: the filters and effects, colour tables for each filter kind, reading a layer's
//! `filters`, `backgroundFilters` and `compositingFilter`, and the `CAFilter` class.
//!
//! As on an iPhone only `CAFilter`s count here: a `CIFilter` set on a layer changes nothing.

use super::key_value::number_value;
use crate::apple::core_data::{collections, string};
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{property_get, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

/// Room for the object header of a plain object.
const OBJECT_SIZE: usize = 16;

/// How bright each colour is to the eye (Rec. 709), as every colour table here weighs them.
pub(crate) const LUMA: [f32; 3] = [0.2126, 0.7152, 0.0722];

/// Our own filter type for the materials of blurred views.
const MATERIAL: &str = "blurredMaterial";
const NAME: &str = "filterName";
const VALUES: &str = "filterValues";

/// Four rows (red, green, blue, alpha) of four weights and one added value, for straight colours.
pub type ColorTable = [f32; 20];

/// A change to a finished picture.
#[derive(Clone, Debug, PartialEq)]
pub enum Filter {
    /// A blur of this deviation, in the layer's points.
    Blur(f64),
    Colors(ColorTable),
    /// What a blurred material makes of the colours behind it.
    Material(Material),
    /// Shows this straight colour where the picture is at least so solid, and nothing elsewhere.
    Threshold(f32, [f32; 4]),
}

/// All that happens to a layer's finished picture.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Effects {
    pub filters: Vec<Filter>,
    /// Changes to what lies behind the layer, shown inside its bounds.
    pub behind: Vec<Filter>,
    /// How it mixes with what is behind it (`CGBlendMode`; 0 covers it).
    pub blend: i32,
}

impl Effects {
    pub fn is_empty(&self) -> bool {
        self.filters.is_empty() && self.behind.is_empty() && self.blend == 0
    }
}

/// How far past a picture's edges its filters reach, in the layer's points.
pub fn reach(filters: &[Filter]) -> f64 {
    let blurs = filters.iter().map(|filter| match filter {
        Filter::Blur(radius) => 3.0 * radius,
        _ => 0.0,
    });
    blurs.sum()
}

/// The table that keeps `amount` of each colour's strength and gives the rest its brightness alone.
fn saturation(amount: f32) -> ColorTable {
    let mut table = [0.0; 20];
    for row in 0..3 {
        for (column, luma) in LUMA.iter().enumerate() {
            table[row * 5 + column] = luma * (1.0 - amount) + if row == column { amount } else { 0.0 };
        }
    }
    table[18] = 1.0;
    table
}

/// Scales every colour by `scale` and adds `added`.
fn scaled(scale: [f32; 4], added: f32) -> ColorTable {
    let mut table = [0.0; 20];
    for row in 0..4 {
        table[row * 5 + row] = scale[row];
        if row < 3 {
            table[row * 5 + 4] = added;
        }
    }
    table
}

/// Turns every colour's hue by `angle` radians, its brightness kept.
fn hue_turned(angle: f32) -> ColorTable {
    let (sine, cosine) = angle.sin_cos();
    let [red, green, blue] = LUMA;
    // The parts of the turn that go with the sine, for the same weights.
    let turn = [
        [-red, -green, 1.0 - blue],
        [0.143, 0.140, -0.283],
        [-(1.0 - red), green, blue],
    ];
    let mut table = [0.0; 20];
    for row in 0..3 {
        for column in 0..3 {
            let own = if row == column { 1.0 } else { 0.0 };
            table[row * 5 + column] = LUMA[column] + cosine * (own - LUMA[column]) + sine * turn[row][column];
        }
    }
    table[18] = 1.0;
    table
}

/// Gives every colour the hue of `color` at its own brightness, `amount` of the way.
fn one_hue(color: [f32; 4], amount: f32, bias: f32) -> ColorTable {
    let mut table = [0.0; 20];
    for row in 0..3 {
        for (column, luma) in LUMA.iter().enumerate() {
            let own = if row == column { 1.0 - amount } else { 0.0 };
            table[row * 5 + column] = own + amount * color[row] * luma;
        }
        table[row * 5 + 4] = amount * bias * color[row];
    }
    table[18] = 1.0;
    table
}

/// How a blurred material changes the colours behind it.
#[derive(Clone, Debug, PartialEq)]
pub struct Material {
    /// The grey it makes of each grey behind it, from black to white in even steps.
    pub greys: Vec<f32>,
    /// How much of a colour's difference from its grey stays.
    pub strength: f32,
    /// Whether the colours are made stronger before each goes through the greys, and not beside that.
    pub first: bool,
}

/// Shows `material` over what is behind `layer`, blurred by `radius` (`None`: nothing any more).
pub fn show_material(layer: Id, material: Option<(f64, &Material)>) {
    let Some((radius, material)) = material else {
        runtime::send(layer, "setBackgroundFilters:", &[0]);
        return;
    };
    let number = |value: f64| runtime::send(collections::number_float(value), "autorelease", &[]);
    let filter = |name: &str, values: &[(&str, Id)]| {
        let made = filter_with_type(runtime::class_named("CAFilter"), 0, string::make(name));
        for &(key, value) in values {
            set_value(made, 0, value, string::make(key));
        }
        made
    };
    let greys: Vec<Id> = material.greys.iter().map(|&grey| number(f64::from(grey))).collect();
    let greys = runtime::send(collections::array_from(&greys), "autorelease", &[]);
    let changes = [
        ("inputValues", greys),
        ("inputAmount", number(f64::from(material.strength))),
        ("inputFirst", collections::number_bool(material.first)),
    ];
    let filters = [
        filter(MATERIAL, &changes),
        filter("gaussianBlur", &[("inputRadius", number(radius))]),
    ];
    let filters = collections::array_from(&filters);
    runtime::send(layer, "setBackgroundFilters:", &[filters]);
    counted::release(filters);
}

fn number(filter: Id, name: &str, fallback: f64) -> f64 {
    let value = filter_value(filter, name);
    if value == 0 {
        return fallback;
    }
    number_value(value)
}

fn numbers(filter: Id, name: &str) -> Vec<f32> {
    let list = filter_value(filter, name);
    if list == 0 || !runtime::is_kind_of(list, runtime::class_named("NSArray")) {
        return Vec::new();
    }
    let values = collections::array_items(list).into_iter();
    values.map(|item| number_value(item) as f32).collect()
}

fn color_of(filter: Id) -> [f32; 4] {
    let value = filter_value(filter, "inputColor");
    crate::apple::graphics::drawing::color_rgba(value).map_or([0.0, 0.0, 0.0, 1.0], |rgba| rgba.map(|part| part as f32))
}

/// What one `CAFilter` does.
fn filter_of(filter: Id) -> Option<Filter> {
    if !runtime::is_kind_of(filter, runtime::class_named("CAFilter")) {
        return None;
    }
    let amount = |fallback: f64| number(filter, "inputAmount", fallback) as f32;
    let table = match string::get(property_get(filter, NAME)? as Id).as_str() {
        "gaussianBlur" => {
            let radius = number(filter, "inputRadius", 10.0);
            return (radius > 0.0).then_some(Filter::Blur(radius));
        }
        "alphaThreshold" => return Some(Filter::Threshold(amount(0.5), color_of(filter))),
        MATERIAL => {
            let greys = numbers(filter, "inputValues");
            let strength = amount(1.0);
            let first = number(filter, "inputFirst", 0.0) != 0.0;
            return (greys.len() > 1).then_some(Filter::Material(Material { greys, strength, first }));
        }
        "colorMatrix" => numbers(filter, "inputColorMatrix").try_into().ok()?,
        "colorBrightness" => scaled([1.0; 4], amount(0.0)),
        "colorContrast" => {
            let amount = amount(1.0);
            scaled([amount, amount, amount, 1.0], (1.0 - amount) / 2.0)
        }
        "colorSaturate" => saturation(amount(1.0)),
        "colorHueRotate" => hue_turned(number(filter, "inputAngle", 0.0) as f32),
        "colorInvert" => scaled([-1.0, -1.0, -1.0, 1.0], 1.0),
        "colorMonochrome" => one_hue(color_of(filter), amount(0.0), number(filter, "inputBias", 0.0) as f32),
        "multiplyColor" => scaled(color_of(filter), 0.0),
        "luminanceToAlpha" => {
            let mut table = [0.0; 20];
            table[15..18].copy_from_slice(&LUMA);
            table
        }
        _ => return None,
    };
    Some(Filter::Colors(table))
}

fn filters_in(layer: Id, key: &'static str) -> Vec<Filter> {
    let list = property_get(layer, key).unwrap_or(0) as Id;
    if list == 0 {
        return Vec::new();
    }
    collections::array_items(list)
        .into_iter()
        .filter_map(filter_of)
        .collect()
}

/// The `CGBlendMode` for one of Core Animation's names, given alone or as a filter.
fn blend_named(filter: Id) -> i32 {
    const MODES: [(&str, i32); 27] = [
        ("multiplyBlendMode", 1),
        ("screenBlendMode", 2),
        ("overlayBlendMode", 3),
        ("darkenBlendMode", 4),
        ("lightenBlendMode", 5),
        ("colorDodgeBlendMode", 6),
        ("colorBurnBlendMode", 7),
        ("softLightBlendMode", 8),
        ("hardLightBlendMode", 9),
        ("differenceBlendMode", 10),
        ("exclusionBlendMode", 11),
        ("hueBlendMode", 12),
        ("saturationBlendMode", 13),
        ("colorBlendMode", 14),
        ("luminosityBlendMode", 15),
        ("clear", 16),
        ("copy", 17),
        ("sourceIn", 18),
        ("sourceOut", 19),
        ("sourceAtop", 20),
        ("destOver", 21),
        ("destIn", 22),
        ("destOut", 23),
        ("destAtop", 24),
        ("xor", 25),
        ("plusD", 26),
        ("plusL", 27),
    ];
    let name = if string::is_string(filter) {
        string::get(filter)
    } else if runtime::is_kind_of(filter, runtime::class_named("CAFilter")) {
        property_get(filter, NAME).map_or_else(String::new, |name| string::get(name as Id))
    } else {
        return 0;
    };
    MODES
        .iter()
        .find(|(known, _)| *known == name)
        .map_or(0, |(_, mode)| *mode)
}

/// What happens to `layer`'s finished picture.
pub fn effects(layer: Id) -> Effects {
    let mixing = property_get(layer, "compositingFilter").unwrap_or(0) as Id;
    Effects {
        filters: filters_in(layer, "filters"),
        behind: filters_in(layer, "backgroundFilters"),
        blend: if mixing == 0 { 0 } else { blend_named(mixing) },
    }
}

/// Registers `CAFilter`.
pub(super) fn register() {
    let class = define_class("CAFilter", "NSObject", OBJECT_SIZE);
    class_methods(
        class,
        &[
            ("filterWithType:", filter_with_type as usize),
            ("filterWithName:", filter_with_type as usize),
        ],
    );
    methods(
        class,
        &[
            ("initWithType:", init_with_type as usize),
            ("initWithName:", init_with_type as usize),
            ("type", filter_name as usize),
            ("name", filter_name as usize),
            ("setValue:forKey:", set_value as usize),
            ("valueForKey:", value_for_key as usize),
            ("copyWithZone:", copy as usize),
        ],
    );
}

extern "C" fn filter_with_type(class: Class, _: Sel, name: Id) -> Id {
    let filter = init_with_type(runtime::send(class, "alloc", &[]), 0, name);
    runtime::send(filter, "autorelease", &[])
}

extern "C" fn init_with_type(this: Id, _: Sel, name: Id) -> Id {
    property_set_object(this, NAME, name);
    let values = runtime::send(runtime::class_named("NSMutableDictionary"), "new", &[]);
    property_set_object(this, VALUES, values);
    runtime::send(values, "release", &[]);
    this
}

extern "C" fn filter_name(this: Id, _: Sel) -> Id {
    property_get(this, NAME).unwrap_or(0) as Id
}

fn filter_value(filter: Id, name: &str) -> Id {
    value_for_key(filter, 0, string::make(name))
}

extern "C" fn set_value(this: Id, _: Sel, value: Id, key: Id) {
    let values = property_get(this, VALUES).unwrap_or(0) as Id;
    if value == 0 {
        runtime::send(values, "removeObjectForKey:", &[key]);
    } else {
        runtime::send(values, "setObject:forKey:", &[value, key]);
    }
}

extern "C" fn value_for_key(this: Id, _: Sel, key: Id) -> Id {
    let values = property_get(this, VALUES).unwrap_or(0) as Id;
    runtime::send(values, "objectForKey:", &[key])
}

extern "C" fn copy(this: Id, _: Sel, _zone: usize) -> Id {
    let class = runtime::send(this, "class", &[]);
    let copied = init_with_type(runtime::send(class, "alloc", &[]), 0, filter_name(this, 0));
    let values = property_get(this, VALUES).unwrap_or(0) as Id;
    let own = property_get(copied, VALUES).unwrap_or(0) as Id;
    runtime::send(own, "addEntriesFromDictionary:", &[values]);
    copied
}
