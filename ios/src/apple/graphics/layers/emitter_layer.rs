//! `CAEmitterLayer` and `CAEmitterCell`: snow, sparks and confetti in a layer.
//!
//! Used by `super::register` and `graphics::pictures`. Uses `super::emitter_particles` for the particles
//! themselves, `super::{key_value, state, timing}`, `super::super::{drawing, geometry}`,
//! `crate::apple::core_data` and `crate::apple::shared`.
//!
//! Particles are drawn one over the other: the adding of light that `renderMode` can ask for is not done.
//!
//! Main parts, in order: `register`, key names, the properties of both classes, reading a cell and a
//! layer for the particles, and `particles`.

use std::collections::HashMap;
use std::sync::Mutex;

use super::super::drawing;
use super::super::geometry::{Point, Rect, Size};
use super::emitter_particles::{Cell, Drawn, Form, Source, Swarm};
use super::key_value::{kvc_get, kvc_set, Kind};
use super::state::is_kind;
use super::timing::local_time;
use crate::apple::core_data::{changes, collections, string};
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::define_property;
use crate::apple_objects::runtime::{self, Class, Id, Sel};

const INSTANCE_SIZE: usize = 8;

/// The particles of each layer that was shown.
static SWARMS: Mutex<Option<HashMap<Id, Swarm>>> = Mutex::new(None);

/// The names both classes take in `setValue:forKey:`, with how they are kept.
const KEYS: &[(&str, Kind)] = &[
    ("name", Kind::Object),
    ("enabled", Kind::Bool),
    ("birthRate", Kind::Float),
    ("lifetime", Kind::Float),
    ("lifetimeRange", Kind::Float),
    ("emissionLatitude", Kind::Double),
    ("emissionLongitude", Kind::Double),
    ("emissionRange", Kind::Double),
    ("velocity", Kind::Double),
    ("velocityRange", Kind::Double),
    ("xAcceleration", Kind::Double),
    ("yAcceleration", Kind::Double),
    ("zAcceleration", Kind::Double),
    ("scale", Kind::Double),
    ("scaleRange", Kind::Double),
    ("scaleSpeed", Kind::Double),
    ("spin", Kind::Double),
    ("spinRange", Kind::Double),
    ("color", Kind::Object),
    ("redRange", Kind::Float),
    ("greenRange", Kind::Float),
    ("blueRange", Kind::Float),
    ("alphaRange", Kind::Float),
    ("redSpeed", Kind::Float),
    ("greenSpeed", Kind::Float),
    ("blueSpeed", Kind::Float),
    ("alphaSpeed", Kind::Float),
    ("contents", Kind::Object),
    ("contentsScale", Kind::Double),
    ("contentsRect", Kind::Rect),
    ("emitterCells", Kind::Object),
    ("beginTime", Kind::Double),
    ("duration", Kind::Double),
    ("speed", Kind::Float),
    ("timeOffset", Kind::Double),
];
/// The layer's own names, where they are kept in another way than a cell's or a plain layer's.
const LAYER_KEYS: &[(&str, Kind)] = &[
    ("birthRate", Kind::Float),
    ("lifetime", Kind::Float),
    ("velocity", Kind::Float),
    ("scale", Kind::Float),
    ("spin", Kind::Float),
    ("emitterCells", Kind::Object),
    ("emitterPosition", Kind::Point),
    ("emitterZPosition", Kind::Double),
    ("emitterSize", Kind::Size),
    ("emitterDepth", Kind::Double),
    ("emitterShape", Kind::Object),
    ("emitterMode", Kind::Object),
    ("renderMode", Kind::Object),
];

/// Defines both classes.
pub(super) fn register() {
    register_cell();
    let layer = define_class("CAEmitterLayer", "CALayer", INSTANCE_SIZE);
    methods(
        layer,
        &[
            ("emitterCells", layer_cells as usize),
            ("setEmitterCells:", set_layer_cells as usize),
            ("birthRate", layer_birth_rate as usize),
            ("setBirthRate:", set_layer_birth_rate as usize),
            ("lifetime", layer_lifetime as usize),
            ("setLifetime:", set_layer_lifetime as usize),
            ("velocity", layer_velocity as usize),
            ("setVelocity:", set_layer_velocity as usize),
            ("scale", layer_scale as usize),
            ("setScale:", set_layer_scale as usize),
            ("spin", layer_spin as usize),
            ("setSpin:", set_layer_spin as usize),
            ("seed", layer_seed as usize),
            ("setSeed:", set_layer_seed as usize),
            ("emitterPosition", emitter_position as usize),
            ("setEmitterPosition:", set_emitter_position as usize),
            ("emitterZPosition", emitter_z as usize),
            ("setEmitterZPosition:", set_emitter_z as usize),
            ("emitterSize", emitter_size as usize),
            ("setEmitterSize:", set_emitter_size as usize),
            ("emitterDepth", emitter_depth as usize),
            ("setEmitterDepth:", set_emitter_depth as usize),
            ("emitterShape", emitter_shape as usize),
            ("setEmitterShape:", set_emitter_shape as usize),
            ("emitterMode", emitter_mode as usize),
            ("setEmitterMode:", set_emitter_mode as usize),
            ("renderMode", render_mode as usize),
            ("setRenderMode:", set_render_mode as usize),
            ("preservesDepth", preserves_depth as usize),
            ("setPreservesDepth:", set_preserves_depth as usize),
            ("valueForKey:", layer_value as usize),
            ("setValue:forKey:", set_layer_value as usize),
            ("valueForKeyPath:", value_at_path as usize),
            ("setValue:forKeyPath:", set_value_at_path as usize),
        ],
    );
    runtime::on_object_finished(|object| {
        let gone = swarms(|all| all.remove(&object));
        drop(gone);
    });
}

fn register_cell() {
    let cell = define_class("CAEmitterCell", "NSObject", INSTANCE_SIZE);
    class_methods(cell, &[("emitterCell", make_cell as usize)]);
    methods(
        cell,
        &[
            ("name", cell_name as usize),
            ("setName:", set_cell_name as usize),
            ("isEnabled", enabled as usize),
            ("setEnabled:", set_enabled as usize),
            ("birthRate", birth_rate as usize),
            ("setBirthRate:", set_birth_rate as usize),
            ("lifetime", lifetime as usize),
            ("setLifetime:", set_lifetime as usize),
            ("lifetimeRange", lifetime_range as usize),
            ("setLifetimeRange:", set_lifetime_range as usize),
            ("emissionLatitude", latitude as usize),
            ("setEmissionLatitude:", set_latitude as usize),
            ("emissionLongitude", longitude as usize),
            ("setEmissionLongitude:", set_longitude as usize),
            ("emissionRange", emission_range as usize),
            ("setEmissionRange:", set_emission_range as usize),
            ("velocity", velocity as usize),
            ("setVelocity:", set_velocity as usize),
            ("velocityRange", velocity_range as usize),
            ("setVelocityRange:", set_velocity_range as usize),
            ("xAcceleration", x_acceleration as usize),
            ("setXAcceleration:", set_x_acceleration as usize),
            ("yAcceleration", y_acceleration as usize),
            ("setYAcceleration:", set_y_acceleration as usize),
            ("zAcceleration", z_acceleration as usize),
            ("setZAcceleration:", set_z_acceleration as usize),
            ("scale", scale as usize),
            ("setScale:", set_scale as usize),
            ("scaleRange", scale_range as usize),
            ("setScaleRange:", set_scale_range as usize),
            ("scaleSpeed", scale_speed as usize),
            ("setScaleSpeed:", set_scale_speed as usize),
            ("spin", spin as usize),
            ("setSpin:", set_spin as usize),
            ("spinRange", spin_range as usize),
            ("setSpinRange:", set_spin_range as usize),
        ],
    );
    methods(
        cell,
        &[
            ("color", cell_color as usize),
            ("setColor:", set_cell_color as usize),
            ("redRange", red_range as usize),
            ("setRedRange:", set_red_range as usize),
            ("greenRange", green_range as usize),
            ("setGreenRange:", set_green_range as usize),
            ("blueRange", blue_range as usize),
            ("setBlueRange:", set_blue_range as usize),
            ("alphaRange", alpha_range as usize),
            ("setAlphaRange:", set_alpha_range as usize),
            ("redSpeed", red_speed as usize),
            ("setRedSpeed:", set_red_speed as usize),
            ("greenSpeed", green_speed as usize),
            ("setGreenSpeed:", set_green_speed as usize),
            ("blueSpeed", blue_speed as usize),
            ("setBlueSpeed:", set_blue_speed as usize),
            ("alphaSpeed", alpha_speed as usize),
            ("setAlphaSpeed:", set_alpha_speed as usize),
            ("contents", contents as usize),
            ("setContents:", set_contents as usize),
            ("contentsRect", contents_rect as usize),
            ("setContentsRect:", set_contents_rect as usize),
            ("contentsScale", contents_scale as usize),
            ("setContentsScale:", set_contents_scale as usize),
            ("minificationFilter", shrink_filter as usize),
            ("setMinificationFilter:", set_shrink_filter as usize),
            ("magnificationFilter", grow_filter as usize),
            ("setMagnificationFilter:", set_grow_filter as usize),
            ("minificationFilterBias", filter_bias as usize),
            ("setMinificationFilterBias:", set_filter_bias as usize),
            ("emitterCells", cell_cells as usize),
            ("setEmitterCells:", set_cell_cells as usize),
            ("style", cell_style as usize),
            ("setStyle:", set_cell_style as usize),
            ("beginTime", begin_time as usize),
            ("setBeginTime:", set_begin_time as usize),
            ("duration", duration as usize),
            ("setDuration:", set_duration as usize),
            ("speed", cell_speed as usize),
            ("setSpeed:", set_cell_speed as usize),
            ("timeOffset", time_offset as usize),
            ("setTimeOffset:", set_time_offset as usize),
            ("valueForKey:", cell_value as usize),
            ("setValue:forKey:", set_cell_value as usize),
            ("valueForKeyPath:", value_at_path as usize),
            ("setValue:forKeyPath:", set_value_at_path as usize),
        ],
    );
}

extern "C" fn make_cell(class: Class, _: Sel) -> Id {
    let made = runtime::send(runtime::send(class, "alloc", &[]), "init", &[]);
    runtime::send(made, "autorelease", &[])
}

define_property!(cell_name, set_cell_name, "emitterName", copy, 0);
define_property!(enabled, set_enabled, "emitterEnabled", bool, true);
define_property!(birth_rate, set_birth_rate, "emitterBirthRate", f32, 0.0);
define_property!(lifetime, set_lifetime, "emitterLifetime", f32, 0.0);
define_property!(lifetime_range, set_lifetime_range, "emitterLifetimeRange", f32, 0.0);
define_property!(latitude, set_latitude, "emitterLatitude", f64, 0.0);
define_property!(longitude, set_longitude, "emitterLongitude", f64, 0.0);
define_property!(emission_range, set_emission_range, "emitterRange", f64, 0.0);
define_property!(velocity, set_velocity, "emitterVelocity", f64, 0.0);
define_property!(velocity_range, set_velocity_range, "emitterVelocityRange", f64, 0.0);
define_property!(x_acceleration, set_x_acceleration, "emitterPullAcross", f64, 0.0);
define_property!(y_acceleration, set_y_acceleration, "emitterPullDown", f64, 0.0);
define_property!(z_acceleration, set_z_acceleration, "emitterPullNear", f64, 0.0);
define_property!(scale, set_scale, "emitterScale", f64, 1.0);
define_property!(scale_range, set_scale_range, "emitterScaleRange", f64, 0.0);
define_property!(scale_speed, set_scale_speed, "emitterScaleSpeed", f64, 0.0);
define_property!(spin, set_spin, "emitterSpin", f64, 0.0);
define_property!(spin_range, set_spin_range, "emitterSpinRange", f64, 0.0);
define_property!(own_color, set_cell_color, "emitterColor", id, 0);
define_property!(red_range, set_red_range, "emitterRedRange", f32, 0.0);
define_property!(green_range, set_green_range, "emitterGreenRange", f32, 0.0);
define_property!(blue_range, set_blue_range, "emitterBlueRange", f32, 0.0);
define_property!(alpha_range, set_alpha_range, "emitterAlphaRange", f32, 0.0);
define_property!(red_speed, set_red_speed, "emitterRedSpeed", f32, 0.0);
define_property!(green_speed, set_green_speed, "emitterGreenSpeed", f32, 0.0);
define_property!(blue_speed, set_blue_speed, "emitterBlueSpeed", f32, 0.0);
define_property!(alpha_speed, set_alpha_speed, "emitterAlphaSpeed", f32, 0.0);
define_property!(contents, set_contents, "emitterContents", id, 0);
define_property!(contents_scale, set_contents_scale, "emitterContentsScale", f64, 1.0);
define_property!(shrink_filter, set_shrink_filter, "emitterShrinkFilter", id, linear());
define_property!(grow_filter, set_grow_filter, "emitterGrowFilter", id, linear());
define_property!(filter_bias, set_filter_bias, "emitterFilterBias", f32, 0.0);
define_property!(cell_cells, set_cell_cells, "emitterCells", copy, 0);
define_property!(cell_style, set_cell_style, "emitterStyle", copy, 0);
define_property!(begin_time, set_begin_time, "emitterBeginTime", f64, 0.0);
define_property!(duration, set_duration, "emitterDuration", f64, f64::INFINITY);
define_property!(cell_speed, set_cell_speed, "emitterSpeed", f32, 1.0);
define_property!(time_offset, set_time_offset, "emitterTimeOffset", f64, 0.0);

define_property!(layer_cells, set_layer_cells, "emitterCells", copy, 0);
define_property!(layer_birth_rate, set_layer_birth_rate, "emitterBirthRate", f32, 1.0);
define_property!(layer_lifetime, set_layer_lifetime, "emitterLifetime", f32, 1.0);
define_property!(layer_velocity, set_layer_velocity, "emitterVelocity", f32, 1.0);
define_property!(layer_scale, set_layer_scale, "emitterScale", f32, 1.0);
define_property!(layer_spin, set_layer_spin, "emitterSpin", f32, 1.0);
define_property!(emitter_z, set_emitter_z, "emitterZPosition", f64, 0.0);
define_property!(emitter_depth, set_emitter_depth, "emitterDepth", f64, 0.0);
define_property!(
    emitter_shape,
    set_emitter_shape,
    "emitterShape",
    copy,
    string::make("point")
);
define_property!(
    emitter_mode,
    set_emitter_mode,
    "emitterMode",
    copy,
    string::make("volume")
);
define_property!(
    render_mode,
    set_render_mode,
    "emitterRenderMode",
    copy,
    string::make("unordered")
);
define_property!(
    preserves_depth,
    set_preserves_depth,
    "emitterPreservesDepth",
    bool,
    false
);
define_property!(across, set_across, "emitterAcross", f64, 0.0);
define_property!(down, set_down, "emitterDown", f64, 0.0);
define_property!(wide, set_wide, "emitterWide", f64, 0.0);
define_property!(high, set_high, "emitterHigh", f64, 0.0);
define_property!(seed_number, set_seed_number, "emitterSeed", isize, 0);

fn linear() -> Id {
    string::make("linear")
}

/// Opaque white when the game chose none: the picture as it is.
extern "C" fn cell_color(this: Id, selector: Sel) -> Id {
    match own_color(this, selector) {
        0 => drawing::make_color([1.0; 4]),
        color => color,
    }
}

/// Only the whole picture is drawn, whatever part the game names.
extern "C" fn contents_rect(_: Id, _: Sel) -> Rect {
    Rect::new(0.0, 0.0, 1.0, 1.0)
}

extern "C" fn set_contents_rect(_: Id, _: Sel, _part: Rect) {}

extern "C" fn layer_seed(this: Id, selector: Sel) -> u32 {
    seed_number(this, selector) as u32
}

extern "C" fn set_layer_seed(this: Id, selector: Sel, seed: u32) {
    set_seed_number(this, selector, seed as isize);
}

extern "C" fn emitter_position(this: Id, selector: Sel) -> Point {
    Point {
        x: across(this, selector),
        y: down(this, selector),
    }
}

extern "C" fn set_emitter_position(this: Id, selector: Sel, place: Point) {
    set_across(this, selector, place.x);
    set_down(this, selector, place.y);
}

extern "C" fn emitter_size(this: Id, selector: Sel) -> Size {
    Size {
        width: wide(this, selector),
        height: high(this, selector),
    }
}

extern "C" fn set_emitter_size(this: Id, selector: Sel, size: Size) {
    set_wide(this, selector, size.width);
    set_high(this, selector, size.height);
}

// ----- By key -----

extern "C" fn cell_value(this: Id, _: Sel, key: Id) -> Id {
    kvc_get(this, key, KEYS)
}

extern "C" fn set_cell_value(this: Id, _: Sel, value: Id, key: Id) {
    kvc_set(this, value, key, KEYS);
}

fn is_layer_key(key: Id) -> bool {
    let name = string::get(key);
    LAYER_KEYS.iter().any(|(known, _)| *known == name)
}

extern "C" fn layer_value(this: Id, selector: Sel, key: Id) -> Id {
    if is_layer_key(key) {
        kvc_get(this, key, LAYER_KEYS)
    } else {
        super::key_value::layer_value_for_key(this, selector, key)
    }
}

extern "C" fn set_layer_value(this: Id, selector: Sel, value: Id, key: Id) {
    if is_layer_key(key) {
        kvc_set(this, value, key, LAYER_KEYS);
    } else {
        super::key_value::layer_set_value_for_key(this, selector, value, key);
    }
}

/// The thing a path such as `emitterCells.spark.birthRate` ends at, and the last name in it.
///
/// After `emitterCells` comes the name of one of them; a path that ends there means the cell itself, with no name.
fn follow(object: Id, path: Id) -> (Id, Id) {
    let path = string::get(path);
    let mut names = path.split('.').peekable();
    let mut current = object;
    while let Some(name) = names.next() {
        if names.peek().is_none() {
            return (current, string::make(name));
        }
        let next = runtime::send(current, "valueForKey:", &[string::make(name)]);
        current = if name == "emitterCells" {
            let wanted = names.next().unwrap_or_default();
            let named = |&cell: &Id| match cell_name(cell, 0) {
                0 => false,
                own => string::get(own) == wanted,
            };
            collections::array_items(next).into_iter().find(named).unwrap_or(0)
        } else {
            next
        };
    }
    (current, 0)
}

extern "C" fn value_at_path(this: Id, _: Sel, path: Id) -> Id {
    let (object, key) = follow(this, path);
    if key == 0 {
        return object;
    }
    runtime::send(object, "valueForKey:", &[key])
}

extern "C" fn set_value_at_path(this: Id, _: Sel, value: Id, path: Id) {
    let (object, key) = follow(this, path);
    if key != 0 {
        runtime::send(object, "setValue:forKey:", &[value, key]);
        changes::changed(this);
    }
}

// ----- For the particles -----

/// Everything about a cell, and about those its particles give off.
fn read_cell(cell: Id, depth: usize) -> Cell {
    const DEEPEST: usize = 4;
    let color = drawing::color_rgba(cell_color(cell, 0)).unwrap_or([1.0; 4]);
    let inside = if depth < DEEPEST {
        collections::array_items(cell_cells(cell, 0))
    } else {
        Vec::new()
    };
    let picture = contents(cell, 0);
    let scale_of_contents = contents_scale(cell, 0);
    let pixels = drawing::cg_size(picture).unwrap_or((0, 0));
    let points = |count: usize| {
        count as f64
            / if scale_of_contents > 0.0 {
                scale_of_contents
            } else {
                1.0
            }
    };
    Cell {
        key: cell,
        rate: if enabled(cell, 0) {
            f64::from(birth_rate(cell, 0)).max(0.0)
        } else {
            0.0
        },
        begin: begin_time(cell, 0),
        duration: duration(cell, 0),
        life: (f64::from(lifetime(cell, 0)), f64::from(lifetime_range(cell, 0))),
        tilt: latitude(cell, 0),
        angle: (longitude(cell, 0), emission_range(cell, 0)),
        speed: (velocity(cell, 0), velocity_range(cell, 0)),
        pull: [x_acceleration(cell, 0), y_acceleration(cell, 0)],
        scale: (scale(cell, 0), scale_range(cell, 0)),
        growth: scale_speed(cell, 0),
        spin: (spin(cell, 0), spin_range(cell, 0)),
        color,
        color_range: [
            red_range(cell, 0),
            green_range(cell, 0),
            blue_range(cell, 0),
            alpha_range(cell, 0),
        ]
        .map(f64::from),
        color_speed: [
            red_speed(cell, 0),
            green_speed(cell, 0),
            blue_speed(cell, 0),
            alpha_speed(cell, 0),
        ]
        .map(f64::from),
        picture,
        size: (points(pixels.0), points(pixels.1)),
        inside: inside.into_iter().map(|cell| read_cell(cell, depth + 1)).collect(),
    }
}

fn read_layer(layer: Id) -> Source {
    let cells = collections::array_items(layer_cells(layer, 0));
    let place = emitter_position(layer, 0);
    let size = emitter_size(layer, 0);
    Source {
        cells: cells.into_iter().map(|cell| read_cell(cell, 0)).collect(),
        rate: f64::from(layer_birth_rate(layer, 0)).max(0.0),
        life: f64::from(layer_lifetime(layer, 0)),
        speed: f64::from(layer_velocity(layer, 0)),
        scale: f64::from(layer_scale(layer, 0)),
        spin: f64::from(layer_spin(layer, 0)),
        place: [place.x, place.y],
        size: [size.width, size.height],
        form: Form::named(
            &string::get(emitter_shape(layer, 0)),
            &string::get(emitter_mode(layer, 0)),
        ),
        newest_below: matches!(
            string::get(render_mode(layer, 0)).as_str(),
            "oldestLast" | "backToFront"
        ),
    }
}

fn swarms<Answer>(work: impl FnOnce(&mut HashMap<Id, Swarm>) -> Answer) -> Answer {
    let mut all = SWARMS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    work(all.get_or_insert_with(HashMap::new))
}

/// The particles of an emitter layer at media time `now`, back to front, each also at the `coming`
/// times. `None` for another kind of layer.
pub fn particles(layer: Id, now: f64, coming: &[f64]) -> Option<Vec<Vec<Drawn>>> {
    if !is_kind(layer, "CAEmitterLayer") {
        return None;
    }
    let source = read_layer(layer);
    let time = local_time(layer, now);
    let later: Vec<f64> = coming.iter().map(|&time| local_time(layer, time)).collect();
    let mut swarm =
        swarms(|all| all.remove(&layer)).unwrap_or_else(|| Swarm::new(seed_number(layer, 0) as u64 ^ layer as u64));
    swarm.go_on(&source, time);
    let drawn = swarm.drawn(&source, time, &later);
    swarms(|all| all.insert(layer, swarm));
    Some(drawn)
}
