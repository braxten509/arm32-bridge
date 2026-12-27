//! Core Graphics color spaces (`CGColorSpace`), colors (`CGColor`/`UIColor`), and `CGGradient`.
//!
//! Used across `super` (`apple::graphics::drawing`), `animation`, `layers`, `pickers`, `typing`,
//! and `uikit` to create and inspect colors, convert space components to RGBA, and evaluate
//! gradient color stops.
//!
//! Uses `super::image_objects`, `super::pixel_format`, `crate::apple::core_data::collections`,
//! `crate::apple_objects::runtime`, and `crate::loader::symbols`.
//!
//! Main parts, in order: `Gradient` stop-interpolation type, public color constructors/readers,
//! shared color-space helpers and registration, and Core Graphics C entry points.

use std::sync::{Mutex, OnceLock};

use super::color_extras::{
    color_release, color_space_component_count, convert_space_to_rgba, record_color_space, record_numbers,
    register_indexed_palette,
};
use super::color_models::ColorModel;
use super::image_objects::{classes, complain, nothing, state, wrap};
use super::pixel_format::{palette_ref, Palette, Space};
use crate::apple::core_data::collections;
use crate::apple_objects::runtime::{self, Id};
use crate::loader::symbols::Registry;

pub(super) struct Gradient {
    pub(super) stops: Vec<(f64, [f64; 4])>,
}

impl Gradient {
    /// Evaluates the straight RGBA color at position `fraction` (`0..=1`) between adjacent stops.
    pub(super) fn at(&self, fraction: f64) -> [f64; 4] {
        let first = self.stops[0];
        if fraction <= first.0 {
            return first.1;
        }
        for pair in self.stops.windows(2) {
            let ((start_loc, start_color), (end_loc, end_color)) = (pair[0], pair[1]);
            if fraction <= end_loc {
                let blend = if end_loc > start_loc {
                    (fraction - start_loc) / (end_loc - start_loc)
                } else {
                    1.0
                };
                return [0, 1, 2, 3].map(|i| start_color[i] + (end_color[i] - start_color[i]) * blend);
            }
        }
        self.stops[self.stops.len() - 1].1
    }
}

/// Allocates a `UIColor` (which shares layout with `CGColor`) from straight RGBA channels.
pub fn make_color(rgba: [f64; 4]) -> Id {
    let object = runtime::alloc_instance(runtime::class_named("UIColor"));
    unsafe { *((object + 8) as *mut [f64; 4]) = rgba };
    object
}

/// Reads straight red, green, blue, and alpha components from a `UIColor` or `CGColor`.
pub fn color_rgba(color: Id) -> Option<[f64; 4]> {
    if color == 0 {
        return None;
    }
    let now = crate::apple::screens::traits::resolved_now(color);
    now.or_else(|| Some(unsafe { *((color + 8) as *const [f64; 4]) }))
}

/// The parts of a value that may be anything; `None` for all but colors.
pub fn rgba_if_color(value: Id) -> Option<[f64; 4]> {
    let is_color = runtime::is_kind_of(value, runtime::class_named("UIColor"));
    is_color.then(|| color_rgba(value)).flatten()
}

/// Registers `CGColorSpace*`, `CGColor*`, and `CGGradient*` C functions in the symbol registry.
pub(super) fn register(registry: &mut Registry) {
    // Color spaces are shared; colors and gradients are small and kept.
    registry.function("CGColorSpaceCreateDeviceRGB", space_create_rgb as usize);
    registry.function("CGColorSpaceCreateDeviceGray", space_create_gray as usize);
    registry.function("CGColorSpaceCreateIndexed", space_create_indexed as usize);
    registry.function(
        "CGColorSpaceGetNumberOfComponents",
        space_get_number_of_components as usize,
    );
    registry.function("CGColorSpaceRelease", nothing as usize);
    registry.function("CGColorCreate", color_create as usize);
    registry.function("CGColorRelease", color_release as usize);
    registry.function(
        "CGGradientCreateWithColorComponents",
        gradient_create_with_color_components as usize,
    );
    registry.function("CGGradientCreateWithColors", gradient_create_with_colors as usize);
    registry.function("CGGradientRelease", nothing as usize);
}

pub fn space_object(space: Space) -> Id {
    static OBJECTS: OnceLock<[Id; 2]> = OnceLock::new();
    // One shared object per palette, matching the device color spaces.
    static INDEXED: Mutex<Vec<(usize, Id)>> = Mutex::new(Vec::new());
    static MANAGED: Mutex<Vec<(usize, Id)>> = Mutex::new(Vec::new());
    let objects = OBJECTS.get_or_init(|| [wrap(classes().space, Space::Rgb), wrap(classes().space, Space::Gray)]);
    match space {
        Space::Rgb => objects[0],
        Space::Gray => objects[1],
        Space::None => 0,
        Space::Managed(model) => {
            let mut managed = MANAGED.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            let key = model as *const ColorModel as usize;
            match managed.iter().find(|(stored_key, _)| *stored_key == key) {
                Some(&(_, object)) => object,
                None => {
                    let object = wrap(classes().space, space);
                    managed.push((key, object));
                    object
                }
            }
        }
        Space::Indexed(palette) => {
            let key = palette as *const Palette as usize;
            let mut indexed = INDEXED.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            match indexed.iter().find(|(stored_key, _)| *stored_key == key) {
                Some(&(_, object)) => object,
                None => {
                    let object = wrap(classes().space, space);
                    indexed.push((key, object));
                    object
                }
            }
        }
    }
}

/// The kind of a `CGColorSpace` object; `Space::None` for anything else.
pub fn space_of(object: Id) -> Space {
    state::<Space>(object, classes().space).map_or(Space::None, |space| *space)
}

pub(super) fn space_components(space: Space) -> usize {
    match space {
        Space::Rgb => 3,
        Space::Gray | Space::Indexed(_) => 1,
        Space::None => 0,
        Space::Managed(model) => model.components(),
    }
}

/// Converts color components in `space` (followed by alpha) into straight RGBA.
pub(super) fn to_rgba(space: Space, values: &[f64]) -> [f64; 4] {
    match space {
        Space::Gray => [values[0], values[0], values[0], values[1]],
        Space::Indexed(palette) => {
            let [red, green, blue] =
                palette[values[0].round().clamp(0.0, 255.0) as usize].map(|channel| channel as f64 / 255.0);
            [red, green, blue, values[1]]
        }
        Space::Managed(model) => {
            let count = model.components();
            let [red, green, blue] = model.to_srgb(&values[..count]);
            [red, green, blue, values[count]]
        }
        _ => [values[0], values[1], values[2], values[3]],
    }
}

pub extern "C" fn space_create_rgb() -> Id {
    space_object(Space::Rgb)
}

pub(super) extern "C" fn space_create_gray() -> Id {
    space_object(Space::Gray)
}

fn to_byte_exact(channel: f64) -> u8 {
    (channel.clamp(0.0, 1.0) * 255.0).round() as u8
}

/// Creates an indexed color space over RGB from `last + 1` RGB triples in `table`.
pub(super) extern "C" fn space_create_indexed(base: Id, last: usize, table: *const u8) -> Id {
    let usable = match space_of(base) {
        Space::Rgb => true,
        Space::Managed(model) => model.components() == 3,
        _ => false,
    };
    if !usable || table.is_null() || last > 255 {
        return 0;
    }
    let bytes = unsafe { std::slice::from_raw_parts(table, 3 * (last + 1)) };
    let colours: Vec<[u8; 3]> = bytes
        .chunks_exact(3)
        .map(|entry| match space_of(base) {
            // The table is kept as sRGB, which pictures are drawn in.
            Space::Managed(model) => {
                let numbers = [0, 1, 2].map(|lane| f64::from(entry[lane]) / 255.0);
                model.to_srgb(&numbers).map(to_byte_exact)
            }
            _ => [entry[0], entry[1], entry[2]],
        })
        .collect();
    let space = space_object(Space::Indexed(palette_ref(&colours)));
    register_indexed_palette(space, base, last + 1, bytes.to_vec());
    space
}

pub(super) extern "C" fn space_get_number_of_components(space: Id) -> usize {
    color_space_component_count(space)
}

/// Creates a `CGColor` (sharing `UIColor`'s `{ isa, r, g, b, a }` layout) from `components`.
pub(super) extern "C" fn color_create(space: Id, components: *const f64) -> Id {
    let component_count = color_space_component_count(space);
    if component_count == 0 || components.is_null() {
        return 0;
    }
    let values = unsafe { std::slice::from_raw_parts(components, component_count + 1) };
    let Some(rgba) = convert_space_to_rgba(space, values) else {
        return 0;
    };
    let object = make_color(rgba);
    record_color_space(object, space);
    if matches!(space_of(space), Space::Managed(_)) {
        record_numbers(object, values);
    }
    object
}

pub(super) extern "C" fn gradient_create_with_color_components(
    space: Id,
    components: *const f64,
    locations: *const f64,
    count: usize,
) -> Id {
    let space = space_of(space);
    if space == Space::None || components.is_null() || count == 0 {
        return 0;
    }
    let per = space_components(space) + 1;
    let values = unsafe { std::slice::from_raw_parts(components, per * count) };
    let mut stops: Vec<(f64, [f64; 4])> = (0..count)
        .map(|i| {
            let location = if locations.is_null() {
                if count == 1 {
                    0.0
                } else {
                    i as f64 / (count - 1) as f64
                }
            } else {
                unsafe { *locations.add(i) }
            };
            (location, to_rgba(space, &values[i * per..(i + 1) * per]))
        })
        .collect();
    stops.sort_by(|left, right| left.0.total_cmp(&right.0));
    wrap(classes().gradient, Gradient { stops })
}

/// Creates a `CGGradient` from a `CFArray` of `CGColor` objects and optional `locations`.
pub(super) extern "C" fn gradient_create_with_colors(_space: Id, colors: Id, locations: *const f64) -> Id {
    if !collections::is_array(colors) {
        complain("CGGradientCreateWithColors", "colour array", colors);
        return 0;
    }
    let colors: Vec<[f64; 4]> = collections::array_items(colors)
        .into_iter()
        .filter_map(color_rgba)
        .collect();
    if colors.is_empty() {
        return 0;
    }
    let count = colors.len();
    let mut stops: Vec<(f64, [f64; 4])> = colors
        .into_iter()
        .enumerate()
        .map(|(i, color)| {
            let location = if locations.is_null() {
                if count == 1 {
                    0.0
                } else {
                    i as f64 / (count - 1) as f64
                }
            } else {
                unsafe { *locations.add(i) }
            };
            (location, color)
        })
        .collect();
    stops.sort_by(|left, right| left.0.total_cmp(&right.0));
    wrap(classes().gradient, Gradient { stops })
}
