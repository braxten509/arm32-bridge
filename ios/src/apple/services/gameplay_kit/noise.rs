//! `GKNoiseSource`, its kinds, and `GKNoise`.
//!
//! Used by `super::register` and `super::noise_maps`. Uses `super::noise_recipes`,
//! `crate::apple::core_data` and `crate::apple::shared`.
//!
//! Main parts, in order: `register`, sources, noises, and what changes a noise.

// Apple passes its small vectors in vector registers, as these types do.
#![allow(improper_ctypes_definitions)]

use super::noise_recipes::{Layers, Recipe, Spot};
use super::paths::from_flat;
use super::{allocated, handed_over, PerObject, INSTANCE_SIZE};
use crate::apple::core_data::collections;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{define_property, property_get};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use std::arch::aarch64::float32x2_t;
use std::sync::Arc;

#[derive(Clone)]
pub(super) struct Noise(pub(super) Arc<Recipe>);

impl Default for Noise {
    fn default() -> Self {
        Noise(Arc::new(Recipe::Constant(0.0)))
    }
}

pub(super) static NOISES: PerObject<Noise> = PerObject::new();

const FREQUENCY: &str = "gkFrequency";
const LAYERS: &str = "gkOctaves";
const PERSISTENCE: &str = "gkPersistence";
const LACUNARITY: &str = "gkLacunarity";
const SEED: &str = "gkNoiseSeed";
const DISPLACEMENT: &str = "gkDisplacement";
const WITH_DISTANCE: &str = "gkWithDistance";
/// A constant's value, or the size of a checkerboard's squares.
const NUMBER: &str = "gkNumber";

define_property!(frequency, set_frequency, "gkFrequency", f64, 1.0);
define_property!(layers, set_layers, "gkOctaves", isize, 6);
define_property!(persistence, set_persistence, "gkPersistence", f64, 0.5);
define_property!(lacunarity, set_lacunarity, "gkLacunarity", f64, 2.0);
define_property!(displacement, set_displacement, "gkDisplacement", f64, 1.0);
define_property!(with_distance, set_with_distance, "gkWithDistance", bool, false);
define_property!(number, set_number, "gkNumber", f64, 1.0);
define_property!(colors, set_colors, "gkGradientColors", copy, 0);

pub(super) fn register() {
    define_class("GKNoiseSource", "NSObject", INSTANCE_SIZE);
    let coherent = define_class("GKCoherentNoiseSource", "GKNoiseSource", INSTANCE_SIZE);
    methods(
        coherent,
        &[
            ("frequency", frequency as usize),
            ("setFrequency:", set_frequency as usize),
            ("octaveCount", layers as usize),
            ("setOctaveCount:", set_layers as usize),
            ("lacunarity", lacunarity as usize),
            ("setLacunarity:", set_lacunarity as usize),
            ("seed", seed as usize),
            ("setSeed:", set_seed as usize),
        ],
    );
    for (name, maker, initializer) in [
        (
            "GKPerlinNoiseSource",
            "perlinNoiseSourceWithFrequency:octaveCount:persistence:lacunarity:seed:",
            "initWithFrequency:octaveCount:persistence:lacunarity:seed:",
        ),
        (
            "GKBillowNoiseSource",
            "billowNoiseSourceWithFrequency:octaveCount:persistence:lacunarity:seed:",
            "initWithFrequency:octaveCount:persistence:lacunarity:seed:",
        ),
    ] {
        let class = define_class(name, "GKCoherentNoiseSource", INSTANCE_SIZE);
        class_methods(class, &[(maker, make_layered as usize)]);
        methods(
            class,
            &[
                (initializer, init_layered as usize),
                ("persistence", persistence as usize),
                ("setPersistence:", set_persistence as usize),
            ],
        );
    }
    let ridged = define_class("GKRidgedNoiseSource", "GKCoherentNoiseSource", INSTANCE_SIZE);
    let maker = "ridgedNoiseSourceWithFrequency:octaveCount:lacunarity:seed:";
    class_methods(ridged, &[(maker, make_ridged as usize)]);
    methods(
        ridged,
        &[("initWithFrequency:octaveCount:lacunarity:seed:", init_ridged as usize)],
    );
    register_simple_sources();
    register_noise();
    runtime::on_object_finished(|object| {
        NOISES.forget(object);
    });
}

fn register_simple_sources() {
    let cells = define_class("GKVoronoiNoiseSource", "GKNoiseSource", INSTANCE_SIZE);
    let maker = "voronoiNoiseWithFrequency:displacement:distanceEnabled:seed:";
    class_methods(cells, &[(maker, make_cells as usize)]);
    methods(
        cells,
        &[
            (
                "initWithFrequency:displacement:distanceEnabled:seed:",
                init_cells as usize,
            ),
            ("frequency", frequency as usize),
            ("setFrequency:", set_frequency as usize),
            ("displacement", displacement as usize),
            ("setDisplacement:", set_displacement as usize),
            ("isDistanceEnabled", with_distance as usize),
            ("setDistanceEnabled:", set_with_distance as usize),
            ("seed", seed as usize),
            ("setSeed:", set_seed as usize),
        ],
    );
    for (name, maker) in [
        ("GKCylindersNoiseSource", "cylindersNoiseWithFrequency:"),
        ("GKSpheresNoiseSource", "spheresNoiseWithFrequency:"),
    ] {
        let class = define_class(name, "GKNoiseSource", INSTANCE_SIZE);
        class_methods(class, &[(maker, make_rings as usize)]);
        methods(
            class,
            &[
                ("initWithFrequency:", init_rings as usize),
                ("frequency", frequency as usize),
                ("setFrequency:", set_frequency as usize),
            ],
        );
    }
    for (name, maker, initializer, getter, setter) in [
        (
            "GKCheckerboardNoiseSource",
            "checkerboardNoiseWithSquareSize:",
            "initWithSquareSize:",
            "squareSize",
            "setSquareSize:",
        ),
        (
            "GKConstantNoiseSource",
            "constantNoiseWithValue:",
            "initWithValue:",
            "value",
            "setValue:",
        ),
    ] {
        let class = define_class(name, "GKNoiseSource", INSTANCE_SIZE);
        class_methods(class, &[(maker, make_number as usize)]);
        methods(
            class,
            &[
                (initializer, init_number as usize),
                (getter, number as usize),
                (setter, set_number as usize),
            ],
        );
    }
}

fn register_noise() {
    let noise = define_class("GKNoise", "NSObject", INSTANCE_SIZE);
    class_methods(
        noise,
        &[
            ("noiseWithNoiseSource:", make_noise as usize),
            ("noiseWithNoiseSource:gradientColors:", make_colored as usize),
            ("noiseWithComponentNoises:selectionNoise:", make_even_choice as usize),
            (
                "noiseWithComponentNoises:selectionNoise:componentBoundaries:boundaryBlendDistances:",
                make_choice as usize,
            ),
        ],
    );
    methods(
        noise,
        &[
            ("initWithNoiseSource:", init_noise as usize),
            ("initWithNoiseSource:gradientColors:", init_colored as usize),
            ("gradientColors", colors as usize),
            ("setGradientColors:", set_colors as usize),
            ("valueAtPosition:", value_at as usize),
            ("applyAbsoluteValue", absolute as usize),
            ("clampWithLowerBound:upperBound:", clamp as usize),
            ("raiseToPower:", power as usize),
            ("invert", invert as usize),
            (
                "applyTurbulenceWithFrequency:power:roughness:seed:",
                turbulence as usize,
            ),
            ("remapValuesToCurveWithControlPoints:", curve as usize),
            ("remapValuesToTerracesWithPeaks:terracesInverted:", terraces as usize),
            ("raiseToPowerWithNoise:", power_of as usize),
            ("addWithNoise:", add as usize),
            ("multiplyWithNoise:", multiply as usize),
            ("minimumWithNoise:", least as usize),
            ("maximumWithNoise:", greatest as usize),
            ("displaceXWithNoise:yWithNoise:zWithNoise:", displace as usize),
            ("moveBy:", move_by as usize),
            ("scaleBy:", scale_by as usize),
            ("rotateBy:", rotate_by as usize),
        ],
    );
}

extern "C" fn seed(this: Id, _: Sel) -> i32 {
    property_get(this, SEED).unwrap_or(0) as i32
}

extern "C" fn set_seed(this: Id, _: Sel, seed: i32) {
    crate::apple::shared::properties::property_set(this, SEED, seed as u64);
}

type Real = f64;

extern "C" fn make_layered(
    class: Class,
    selector: Sel,
    frequency: Real,
    count: isize,
    persistence: Real,
    lacunarity: Real,
    seed: i32,
) -> Id {
    let made = allocated(class);
    handed_over(init_layered(
        made,
        selector,
        frequency,
        count,
        persistence,
        lacunarity,
        seed,
    ))
}

extern "C" fn init_layered(
    this: Id,
    selector: Sel,
    frequency: Real,
    count: isize,
    persistence: Real,
    lacunarity: Real,
    seed: i32,
) -> Id {
    set_persistence(this, selector, persistence);
    init_ridged(this, selector, frequency, count, lacunarity, seed)
}

extern "C" fn make_ridged(
    class: Class,
    selector: Sel,
    frequency: Real,
    count: isize,
    lacunarity: Real,
    seed: i32,
) -> Id {
    handed_over(init_ridged(
        allocated(class),
        selector,
        frequency,
        count,
        lacunarity,
        seed,
    ))
}

extern "C" fn init_ridged(this: Id, selector: Sel, frequency: Real, count: isize, lacunarity: Real, seed: i32) -> Id {
    set_frequency(this, selector, frequency);
    set_layers(this, selector, count);
    set_lacunarity(this, selector, lacunarity);
    set_seed(this, selector, seed);
    this
}

extern "C" fn make_cells(
    class: Class,
    selector: Sel,
    frequency: Real,
    displacement: Real,
    distance: u8,
    seed: i32,
) -> Id {
    let made = allocated(class);
    handed_over(init_cells(made, selector, frequency, displacement, distance, seed))
}

extern "C" fn init_cells(this: Id, selector: Sel, frequency: Real, displacement: Real, distance: u8, seed: i32) -> Id {
    set_frequency(this, selector, frequency);
    set_displacement(this, selector, displacement);
    set_with_distance(this, selector, distance);
    set_seed(this, selector, seed);
    this
}

extern "C" fn make_rings(class: Class, selector: Sel, frequency: Real) -> Id {
    handed_over(init_rings(allocated(class), selector, frequency))
}

extern "C" fn init_rings(this: Id, selector: Sel, frequency: Real) -> Id {
    set_frequency(this, selector, frequency);
    this
}

extern "C" fn make_number(class: Class, selector: Sel, number: Real) -> Id {
    handed_over(init_number(allocated(class), selector, number))
}

extern "C" fn init_number(this: Id, selector: Sel, number: Real) -> Id {
    set_number(this, selector, number);
    this
}

/// What a source describes, as it is set now.
fn recipe_of_source(source: Id) -> Recipe {
    let real = |key, default| property_get(source, key).map_or(default, f64::from_bits);
    let frequency = real(FREQUENCY, 1.0);
    let seed = property_get(source, SEED).unwrap_or(0) as i32;
    let layers = Layers {
        frequency,
        count: property_get(source, LAYERS).map_or(6, |count| count as isize),
        persistence: real(PERSISTENCE, 0.5),
        lacunarity: real(LACUNARITY, 2.0),
        seed,
    };
    let is = |name| super::is_kind(source, name);
    if is("GKPerlinNoiseSource") {
        Recipe::Perlin(layers)
    } else if is("GKBillowNoiseSource") {
        Recipe::Billow(layers)
    } else if is("GKRidgedNoiseSource") {
        Recipe::Ridged(layers)
    } else if is("GKVoronoiNoiseSource") {
        Recipe::Cells {
            frequency,
            displacement: real(DISPLACEMENT, 1.0),
            with_distance: property_get(source, WITH_DISTANCE) == Some(1),
            seed,
        }
    } else if is("GKCylindersNoiseSource") {
        Recipe::Cylinders(frequency)
    } else if is("GKSpheresNoiseSource") {
        Recipe::Spheres(frequency)
    } else if is("GKCheckerboardNoiseSource") {
        Recipe::Checkerboard(real(NUMBER, 1.0))
    } else if is("GKConstantNoiseSource") {
        Recipe::Constant(real(NUMBER, 1.0))
    } else {
        Recipe::Constant(0.0)
    }
}

/// The recipe of a `GKNoise`; the constant 0 for none.
pub(super) fn recipe_of(noise: Id) -> Arc<Recipe> {
    if noise == 0 {
        return Noise::default().0;
    }
    NOISES.with(noise, |kept| kept.0.clone())
}

/// Replaces a noise's recipe by one made from it.
fn change(noise: Id, make: impl FnOnce(Arc<Recipe>) -> Recipe) {
    let changed = Arc::new(make(recipe_of(noise)));
    NOISES.with(noise, |kept| kept.0 = changed);
}

extern "C" fn make_noise(class: Class, selector: Sel, source: Id) -> Id {
    handed_over(init_colored(allocated(class), selector, source, 0))
}

extern "C" fn make_colored(class: Class, selector: Sel, source: Id, colors: Id) -> Id {
    handed_over(init_colored(allocated(class), selector, source, colors))
}

extern "C" fn init_noise(this: Id, selector: Sel, source: Id) -> Id {
    init_colored(this, selector, source, 0)
}

extern "C" fn init_colored(this: Id, selector: Sel, source: Id, colors: Id) -> Id {
    change(this, |_| recipe_of_source(source));
    if colors != 0 {
        set_colors(this, selector, colors);
    }
    this
}

fn numbers(list: Id) -> Vec<f64> {
    collections::array_items(list)
        .into_iter()
        .map(collections::number_as_f64)
        .collect()
}

fn choice(class: Class, parts: Id, chooser: Id, borders: Vec<f64>, blends: Vec<f64>) -> Id {
    let made = allocated(class);
    let parts = collections::array_items(parts).into_iter().map(recipe_of).collect();
    let choice = recipe_of(chooser);
    change(made, |_| Recipe::Selected {
        parts,
        choice,
        borders,
        blends,
    });
    handed_over(made)
}

/// The whole range from -1 to 1 is shared evenly.
extern "C" fn make_even_choice(class: Class, _: Sel, parts: Id, chooser: Id) -> Id {
    let count = collections::array_items(parts).len();
    let borders: Vec<f64> = (1..count)
        .map(|index| index as f64 * 2.0 / count as f64 - 1.0)
        .collect();
    let blends = vec![0.0; borders.len()];
    choice(class, parts, chooser, borders, blends)
}

extern "C" fn make_choice(class: Class, _: Sel, parts: Id, chooser: Id, borders: Id, blends: Id) -> Id {
    choice(class, parts, chooser, numbers(borders), numbers(blends))
}

/// The value on the noise's floor: Apple's flat places are its first and third direction.
pub(super) fn floor_spot(across: f64, up: f64) -> Spot {
    [across, 0.0, up]
}

extern "C" fn value_at(this: Id, _: Sel, place: float32x2_t) -> f32 {
    let [across, up, _] = from_flat(place);
    recipe_of(this).value(floor_spot(across as f64, up as f64)) as f32
}

extern "C" fn absolute(this: Id, _: Sel) {
    change(this, Recipe::Absolute);
}

extern "C" fn clamp(this: Id, _: Sel, low: f64, high: f64) {
    change(this, |inner| Recipe::Clamped(inner, low, high));
}

extern "C" fn power(this: Id, _: Sel, power: f64) {
    change(this, |inner| Recipe::Power(inner, power));
}

extern "C" fn invert(this: Id, _: Sel) {
    change(this, Recipe::Inverted);
}

extern "C" fn turbulence(this: Id, _: Sel, frequency: f64, power: f64, roughness: i32, seed: i32) {
    let layers = Layers {
        frequency,
        count: roughness as isize,
        persistence: 0.5,
        lacunarity: 2.0,
        seed,
    };
    change(this, |inner| Recipe::Turbulent(inner, layers, power));
}

extern "C" fn curve(this: Id, _: Sel, points: Id) {
    let mut points: Vec<(f64, f64)> = collections::dictionary_pairs(points)
        .into_iter()
        .map(|(from, to)| (collections::number_as_f64(from), collections::number_as_f64(to)))
        .collect();
    points.sort_by(|first, second| first.0.total_cmp(&second.0));
    change(this, |inner| Recipe::Curve(inner, points));
}

extern "C" fn terraces(this: Id, _: Sel, peaks: Id, inverted: u8) {
    let mut peaks = numbers(peaks);
    peaks.sort_by(f64::total_cmp);
    change(this, |inner| Recipe::Terraces(inner, peaks, inverted != 0));
}

/// A call that joins this noise with another one.
macro_rules! joined {
    ($name:ident, $recipe:ident) => {
        extern "C" fn $name(this: Id, _: Sel, other: Id) {
            let other = recipe_of(other);
            change(this, |inner| Recipe::$recipe(inner, other));
        }
    };
}

joined!(power_of, PowerOf);
joined!(add, Sum);
joined!(multiply, Product);
joined!(least, Least);
joined!(greatest, Greatest);

extern "C" fn displace(this: Id, _: Sel, across: Id, up: Id, deep: Id) {
    let by = [across, up, deep].map(recipe_of);
    change(this, |inner| Recipe::Displaced(inner, by));
}

/// Reads a `vector_double3`, which is too large for a register and comes by its address.
fn read_spot(spot: *const [f64; 3]) -> Spot {
    if spot.is_null() {
        return [0.0; 3];
    }
    // SAFETY: the caller keeps the vector in its memory during the call.
    unsafe { spot.read_unaligned() }
}

extern "C" fn move_by(this: Id, _: Sel, by: *const [f64; 3]) {
    let by = read_spot(by);
    change(this, |inner| Recipe::Moved(inner, by));
}

extern "C" fn scale_by(this: Id, _: Sel, by: *const [f64; 3]) {
    let by = read_spot(by);
    change(this, |inner| Recipe::Scaled(inner, by));
}

/// Turns by three angles in degrees, one around each direction.
extern "C" fn rotate_by(this: Id, _: Sel, by: *const [f64; 3]) {
    let [first, second, third] = read_spot(by).map(f64::to_radians);
    let ((sine_1, cosine_1), (sine_2, cosine_2), (sine_3, cosine_3)) =
        (first.sin_cos(), second.sin_cos(), third.sin_cos());
    let rows = [
        [
            sine_2 * sine_1 * sine_3 + cosine_2 * cosine_3,
            cosine_1 * sine_3,
            sine_2 * cosine_3 - cosine_2 * sine_1 * sine_3,
        ],
        [
            sine_2 * sine_1 * cosine_3 - cosine_2 * sine_3,
            cosine_1 * cosine_3,
            -cosine_2 * sine_1 * cosine_3 - sine_2 * sine_3,
        ],
        [-sine_2 * cosine_1, sine_1, cosine_2 * cosine_1],
    ];
    change(this, |inner| Recipe::Turned(inner, rows));
}
