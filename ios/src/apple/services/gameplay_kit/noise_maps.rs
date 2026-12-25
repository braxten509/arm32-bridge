//! `GKNoiseMap`: a piece of a noise as rows of numbers, and as a sprite's picture.
//!
//! Used by `super::register`. Uses `super::noise`, `super::noise_recipes` and `crate::apple::shared`.
//!
//! Main parts, in order: `register`, making maps, reading and writing their numbers, and pictures.

// Apple passes its small vectors in vector registers, as these types do.
#![allow(improper_ctypes_definitions)]

use super::graph_nodes::{as_square, from_square, Square};
use super::noise::{floor_spot, recipe_of};
use super::noise_recipes::Recipe;
use super::paths::from_flat;
use super::{allocated, handed_over, kept, PerObject, INSTANCE_SIZE};
use crate::apple::core_data::{collections, data};
use crate::apple::graphics::geometry::Size;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::property_set_object;
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use std::arch::aarch64::{float32x2_t, float64x2_t};

/// The colors of the noise a map was made from.
const COLORS: &str = "gkGradientColors";
/// Numbers each way in a map made without a count.
const USUAL_COUNT: i32 = 100;
/// The most numbers each way: larger maps would not fit into memory.
const MOST_COUNT: i32 = 16_384;
/// Further off than any map reaches.
const FARTHEST: f32 = 1e6;

#[derive(Clone, Default)]
struct Map {
    size: [f64; 2],
    origin: [f64; 2],
    count: [i32; 2],
    seamless: bool,
    values: Vec<f32>,
}

static MAPS: PerObject<Map> = PerObject::new();

pub(super) fn register() {
    let map = define_class("GKNoiseMap", "NSObject", INSTANCE_SIZE);
    class_methods(
        map,
        &[
            ("noiseMapWithNoise:", make as usize),
            (
                "noiseMapWithNoise:size:origin:sampleCount:seamless:",
                make_piece as usize,
            ),
        ],
    );
    methods(
        map,
        &[
            ("init", init_empty as usize),
            ("initWithNoise:", init as usize),
            ("initWithNoise:size:origin:sampleCount:seamless:", init_piece as usize),
            ("size", size as usize),
            ("origin", origin as usize),
            ("sampleCount", count as usize),
            ("isSeamless", seamless as usize),
            ("valueAtPosition:", value_at as usize),
            ("interpolatedValueAtPosition:", value_between as usize),
            ("setValue:atPosition:", set_value as usize),
        ],
    );
    class_methods(
        runtime::class_named("SKTexture"),
        &[("textureWithNoiseMap:", texture as usize)],
    );
    runtime::on_object_finished(|object| {
        MAPS.forget(object);
    });
}

fn pair(value: float64x2_t) -> [f64; 2] {
    // SAFETY: both are two doubles.
    unsafe { std::mem::transmute(value) }
}

fn as_pair(value: [f64; 2]) -> float64x2_t {
    // SAFETY: both are two doubles.
    unsafe { std::mem::transmute(value) }
}

fn fill(this: Id, noise: Id, mut map: Map) -> Id {
    map.count = map.count.map(|count| count.clamp(1, MOST_COUNT));
    let recipe = recipe_of(noise);
    let [across, up] = map.count;
    map.values = (0..up)
        .flat_map(|row| (0..across).map(move |column| (column, row)))
        .map(|(column, row)| map.sample(&recipe, column, row) as f32)
        .collect();
    MAPS.with(this, |kept| *kept = map);
    property_set_object(this, COLORS, runtime::send(noise, "gradientColors", &[]));
    this
}

impl Map {
    fn sample(&self, recipe: &Recipe, column: i32, row: i32) -> f64 {
        let part = [column as f64 / self.count[0] as f64, row as f64 / self.count[1] as f64];
        let spot = |along: usize| self.origin[along] + part[along] * self.size[along];
        let (across, up) = (spot(0), spot(1));
        let here = recipe.value(floor_spot(across, up));
        if !self.seamless {
            return here;
        }
        // Toward each edge it turns into what lies one size further, so that both edges meet.
        let (wide, high) = (self.size[0], self.size[1]);
        let beside = recipe.value(floor_spot(across + wide, up));
        let above = recipe.value(floor_spot(across, up + high));
        let both = recipe.value(floor_spot(across + wide, up + high));
        let low = here * part[0] + beside * (1.0 - part[0]);
        let far = above * part[0] + both * (1.0 - part[0]);
        low * part[1] + far * (1.0 - part[1])
    }

    fn place(&self, [column, row]: [i32; 2]) -> Option<usize> {
        let inside = (0..self.count[0]).contains(&column) && (0..self.count[1]).contains(&row);
        inside.then(|| row as usize * self.count[0] as usize + column as usize)
    }

    /// The number at a square, or at the nearest one inside.
    fn value(&self, square: [i32; 2]) -> f32 {
        let near = [0, 1].map(|along| square[along].clamp(0, (self.count[along] - 1).max(0)));
        self.place(near).map_or(0.0, |place| self.values[place])
    }
}

fn usual() -> Map {
    Map {
        size: [1.0; 2],
        count: [USUAL_COUNT; 2],
        ..Map::default()
    }
}

extern "C" fn init_empty(this: Id, _: Sel) -> Id {
    fill(this, 0, usual())
}

extern "C" fn make(class: Class, _: Sel, noise: Id) -> Id {
    handed_over(fill(allocated(class), noise, usual()))
}

extern "C" fn init(this: Id, _: Sel, noise: Id) -> Id {
    fill(this, noise, usual())
}

extern "C" fn make_piece(
    class: Class,
    selector: Sel,
    noise: Id,
    size: float64x2_t,
    origin: float64x2_t,
    count: Square,
    seamless: u8,
) -> Id {
    let made = allocated(class);
    handed_over(init_piece(made, selector, noise, size, origin, count, seamless))
}

extern "C" fn init_piece(
    this: Id,
    _: Sel,
    noise: Id,
    size: float64x2_t,
    origin: float64x2_t,
    count: Square,
    seamless: u8,
) -> Id {
    let map = Map {
        size: pair(size),
        origin: pair(origin),
        count: from_square(count),
        seamless: seamless != 0,
        values: Vec::new(),
    };
    fill(this, noise, map)
}

extern "C" fn size(this: Id, _: Sel) -> float64x2_t {
    as_pair(MAPS.with(this, |map| map.size))
}

extern "C" fn origin(this: Id, _: Sel) -> float64x2_t {
    as_pair(MAPS.with(this, |map| map.origin))
}

extern "C" fn count(this: Id, _: Sel) -> Square {
    as_square(MAPS.with(this, |map| map.count))
}

extern "C" fn seamless(this: Id, _: Sel) -> bool {
    MAPS.with(this, |map| map.seamless)
}

extern "C" fn value_at(this: Id, _: Sel, square: Square) -> f32 {
    let square = from_square(square);
    MAPS.with(this, |map| map.value(square))
}

extern "C" fn value_between(this: Id, _: Sel, place: float32x2_t) -> f32 {
    // Squares beyond the map are those at its edge, however far off.
    let near = |place: f32| {
        if place.is_nan() {
            0.0
        } else {
            place.clamp(-FARTHEST, FARTHEST)
        }
    };
    let [across, up, _] = from_flat(place).map(near);
    let (column, row) = (across.floor(), up.floor());
    let (right, above) = (across - column, up - row);
    MAPS.with(this, |map| {
        let value = |step: i32, rise: i32| map.value([column as i32 + step, row as i32 + rise]);
        let low = value(0, 0) * (1.0 - right) + value(1, 0) * right;
        let high = value(0, 1) * (1.0 - right) + value(1, 1) * right;
        low * (1.0 - above) + high * above
    })
}

extern "C" fn set_value(this: Id, _: Sel, value: f32, square: Square) {
    let square = from_square(square);
    MAPS.with(this, |map| {
        if let Some(place) = map.place(square) {
            map.values[place] = value;
        }
    });
}

/// The noise's colors from low to high; black to white when it has none.
fn colors_of(map: Id) -> Vec<(f64, [f64; 4])> {
    let selector = runtime::sel("getRed:green:blue:alpha:");
    let mut colors: Vec<(f64, [f64; 4])> = collections::dictionary_pairs(kept(map, COLORS))
        .into_iter()
        .filter_map(|(value, color)| {
            let implementation = runtime::imp_for(color, selector)?;
            let mut parts = [0.0, 0.0, 0.0, 1.0];
            let [red, green, blue, alpha] = &mut parts;
            // SAFETY: this method of a color writes four doubles.
            let call: extern "C" fn(Id, Sel, &mut f64, &mut f64, &mut f64, &mut f64) -> bool =
                unsafe { std::mem::transmute(implementation) };
            call(color, selector, red, green, blue, alpha);
            Some((collections::number_as_f64(value), parts))
        })
        .collect();
    colors.sort_by(|first, second| first.0.total_cmp(&second.0));
    if colors.is_empty() {
        colors = vec![(-1.0, [0.0, 0.0, 0.0, 1.0]), (1.0, [1.0; 4])];
    }
    colors
}

fn color_at(colors: &[(f64, [f64; 4])], value: f64) -> [u8; 4] {
    let after = colors.iter().position(|color| color.0 > value);
    let color = match after {
        Some(0) => colors[0].1,
        None => colors[colors.len() - 1].1,
        Some(after) => {
            let (low, high) = (colors[after - 1], colors[after]);
            let part = (value - low.0) / (high.0 - low.0);
            std::array::from_fn(|index| low.1[index] + (high.1[index] - low.1[index]) * part)
        }
    };
    let alpha = color[3].clamp(0.0, 1.0);
    let byte = |number: f64| (number.clamp(0.0, 1.0) * 255.0).round() as u8;
    [
        byte(color[0] * alpha),
        byte(color[1] * alpha),
        byte(color[2] * alpha),
        byte(alpha),
    ]
}

extern "C" fn texture(class: Class, _: Sel, map: Id) -> Id {
    let colors = colors_of(map);
    let (count, values) = MAPS.with(map, |map| (map.count, map.values.clone()));
    let pixels: Vec<u8> = values
        .into_iter()
        .flat_map(|value| color_at(&colors, value as f64))
        .collect();
    let selector = runtime::sel("textureWithData:size:");
    let Some(implementation) = runtime::imp_for(class, selector) else {
        return 0;
    };
    // SAFETY: this maker of a texture takes the pixels and a size.
    let call: extern "C" fn(Class, Sel, Id, Size) -> Id = unsafe { std::mem::transmute(implementation) };
    let size = Size {
        width: count[0] as f64,
        height: count[1] as f64,
    };
    call(class, selector, handed_over(data::make(&pixels)), size)
}
