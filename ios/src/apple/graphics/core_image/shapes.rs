//! Core Image `CIFilterShape` and `CISampler`: image domain shapes and sampling configurations.
//!
//! Used by `super::register` and `super::custom_kernels` when evaluating custom kernels and
//! querying image definitions. Uses `super::{counted_class, image, recipe}`, `core_data`,
//! `graphics::geometry`, and `apple_objects::runtime`.
//!
//! Main parts, in order: payload maps for shapes and samplers, public readers and constructors,
//! `register`, `CIFilterShape` methods, and `CISampler` methods.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use super::color::values_of;
use super::image::recipe_of;
use super::raster::Area;
use super::recipe::{area_within, covering, endless, grown, intersection, is_empty, is_endless, union, Recipe};
use super::{copy_is_self, counted_class};
use crate::apple::core_data::{collections, string};
use crate::apple::graphics::geometry::{self, Rect, Transform, IDENTITY};
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, methods};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

const WRAP_CLAMP: &str = "kCISamplerWrapClamp";
const FILTER_NEAREST: &str = "kCISamplerFilterNearest";
const KEY_AFFINE_MATRIX: &str = "kCISamplerAffineMatrix";
const KEY_WRAP_MODE: &str = "kCISamplerWrapMode";
const KEY_FILTER_MODE: &str = "kCISamplerFilterMode";

/// How coordinates outside a sampler's extent are handled.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum WrapMode {
    Black,
    Clamp,
}

/// How subpixel samples are interpolated.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum FilterMode {
    Linear,
    Nearest,
}

/// Stored geometric domain for a `CIFilterShape`.
#[derive(Clone, Debug)]
pub(super) struct ShapeState {
    pub(super) extent: Rect,
}

/// Stored sampling settings and source recipe for a `CISampler`.
#[derive(Clone)]
pub(super) struct SamplerState {
    pub(super) recipe: Arc<Recipe>,
    pub(super) transform: Transform,
    pub(super) wrap: WrapMode,
    pub(super) filter: FilterMode,
}

static SHAPES: Mutex<Option<HashMap<Id, ShapeState>>> = Mutex::new(None);
static SAMPLERS: Mutex<Option<HashMap<Id, SamplerState>>> = Mutex::new(None);

/// Registers `CIFilterShape` and `CISampler` on the Objective-C runtime.
pub(super) fn register() {
    let shape_class = counted_class("CIFilterShape");
    class_methods(shape_class, &[("shapeWithRect:", shape_with_rect as usize)]);
    methods(
        shape_class,
        &[
            ("initWithRect:", shape_init_with_rect as usize),
            ("transformBy:interior:", shape_transform_by as usize),
            ("insetByX:Y:", shape_inset_by as usize),
            ("unionWith:", shape_union_with as usize),
            ("unionWithRect:", shape_union_with_rect as usize),
            ("intersectWith:", shape_intersect_with as usize),
            ("intersectWithRect:", shape_intersect_with_rect as usize),
            ("extent", shape_extent as usize),
            ("copyWithZone:", copy_is_self as usize),
        ],
    );

    let sampler_class = counted_class("CISampler");
    class_methods(
        sampler_class,
        &[
            ("samplerWithImage:", sampler_with_image as usize),
            ("samplerWithImage:options:", sampler_with_image_options as usize),
            (
                "samplerWithImage:keysAndValues:",
                ci_sampler_with_keys_and_values as usize,
            ),
        ],
    );
    methods(
        sampler_class,
        &[
            ("initWithImage:", sampler_init_with_image as usize),
            ("initWithImage:options:", sampler_init_with_image_options as usize),
            (
                "initWithImage:keysAndValues:",
                ci_sampler_init_with_keys_and_values as usize,
            ),
            ("definition", sampler_definition as usize),
            ("extent", sampler_extent as usize),
            ("copyWithZone:", copy_is_self as usize),
        ],
    );
}

/// Creates an autoreleased `CIFilterShape` covering `rect`.
pub(super) fn new_shape(rect: Rect) -> Id {
    let class = runtime::class_named("CIFilterShape");
    let object = runtime::alloc_instance(class);
    counted::autorelease(store_shape(object, ShapeState { extent: rect }))
}

/// Reads the stored `ShapeState` of a `CIFilterShape`, if any.
pub(super) fn shape_of(object: Id) -> Option<ShapeState> {
    SHAPES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()?
        .get(&object)
        .cloned()
}

/// Reads the stored `SamplerState` of a `CISampler` or wraps a bare `CIImage`.
pub(super) fn sampler_of(object: Id) -> Option<SamplerState> {
    if let Some(found) = SAMPLERS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|table| table.get(&object).cloned())
    {
        return Some(found);
    }
    let recipe = recipe_of(object)?;
    Some(SamplerState {
        recipe,
        transform: IDENTITY,
        wrap: WrapMode::Black,
        filter: FilterMode::Linear,
    })
}

impl SamplerState {
    /// Returns the sampler's transformed extent.
    pub(super) fn extent(&self) -> Rect {
        let base = self.recipe.extent();
        if self.transform == IDENTITY {
            base
        } else {
            transform_rect(base, self.transform, false)
        }
    }

    /// Renders a block of pixels covering `area` so custom kernels can sample it quickly.
    pub(super) fn render_source(&self, area: Area, linear: bool) -> Option<super::raster::Raster> {
        let base_recipe = if self.transform == IDENTITY {
            self.recipe.clone()
        } else {
            Arc::new(Recipe::Transformed(self.recipe.clone(), self.transform))
        };
        let effective = match self.wrap {
            WrapMode::Clamp => Arc::new(Recipe::Clamped(base_recipe)),
            WrapMode::Black => base_recipe,
        };
        let bounded = if is_endless(effective.extent()) {
            area
        } else {
            area_within(area, grown(effective.extent(), 2.0))
        };
        effective.render(bounded, linear)
    }
}

fn store_shape(object: Id, state: ShapeState) -> Id {
    if object == 0 {
        return 0;
    }
    SHAPES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_or_insert_with(HashMap::new)
        .insert(object, state);
    if !counted::is_tracked(object) {
        counted::track(object, free_shape);
    }
    object
}

fn free_shape(object: Id) {
    if let Some(table) = SHAPES.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).as_mut() {
        table.remove(&object);
    }
}

fn store_sampler(object: Id, state: SamplerState) -> Id {
    if object == 0 {
        return 0;
    }
    SAMPLERS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_or_insert_with(HashMap::new)
        .insert(object, state);
    if !counted::is_tracked(object) {
        counted::track(object, free_sampler);
    }
    object
}

fn free_sampler(object: Id) {
    if let Some(table) = SAMPLERS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_mut()
    {
        table.remove(&object);
    }
}

fn transform_rect(rect: Rect, transform: Transform, interior: bool) -> Rect {
    if is_endless(rect) {
        return endless();
    }
    if is_empty(rect) {
        return Rect::default();
    }
    let left = rect.origin.x;
    let bottom = rect.origin.y;
    let right = left + rect.size.width;
    let top = bottom + rect.size.height;
    let corners =
        [(left, bottom), (right, bottom), (left, top), (right, top)].map(|(x, y)| geometry::apply(transform, x, y));
    let mut min_x = corners[0].0;
    let mut max_x = corners[0].0;
    let mut min_y = corners[0].1;
    let mut max_y = corners[0].1;
    for (x, y) in corners.iter().skip(1) {
        min_x = min_x.min(*x);
        max_x = max_x.max(*x);
        min_y = min_y.min(*y);
        max_y = max_y.max(*y);
    }
    if interior {
        let min_x = min_x.ceil();
        let min_y = min_y.ceil();
        let max_x = max_x.floor();
        let max_y = max_y.floor();
        if max_x <= min_x || max_y <= min_y {
            Rect::default()
        } else {
            Rect::new(min_x, min_y, max_x - min_x, max_y - min_y)
        }
    } else {
        let area = covering(Rect::new(min_x, min_y, max_x - min_x, max_y - min_y));
        Rect::new(area.x as f64, area.y as f64, area.width as f64, area.height as f64)
    }
}

extern "C" fn shape_with_rect(class: Class, _: Sel, rect: Rect) -> Id {
    let object = runtime::alloc_instance(class);
    counted::autorelease(store_shape(object, ShapeState { extent: rect }))
}

extern "C" fn shape_init_with_rect(this: Id, _: Sel, rect: Rect) -> Id {
    store_shape(this, ShapeState { extent: rect })
}

extern "C" fn shape_transform_by(this: Id, _: Sel, transform: Transform, interior: u8) -> Id {
    let rect = shape_of(this).map_or_else(Rect::default, |shape| shape.extent);
    new_shape(transform_rect(rect, transform, interior != 0))
}

extern "C" fn shape_inset_by(this: Id, _: Sel, delta_x: isize, delta_y: isize) -> Id {
    let rect = shape_of(this).map_or_else(Rect::default, |shape| shape.extent);
    if is_endless(rect) || is_empty(rect) {
        return new_shape(rect);
    }
    let inset_x = delta_x as f64;
    let inset_y = delta_y as f64;
    let width = rect.size.width - inset_x * 2.0;
    let height = rect.size.height - inset_y * 2.0;
    if width <= 0.0 || height <= 0.0 {
        new_shape(Rect::default())
    } else {
        new_shape(Rect::new(
            rect.origin.x + inset_x,
            rect.origin.y + inset_y,
            width,
            height,
        ))
    }
}

extern "C" fn shape_union_with(this: Id, _: Sel, other: Id) -> Id {
    let first = shape_of(this).map_or_else(Rect::default, |shape| shape.extent);
    let second = shape_of(other).map_or_else(Rect::default, |shape| shape.extent);
    new_shape(union(first, second))
}

extern "C" fn shape_union_with_rect(this: Id, _: Sel, rect: Rect) -> Id {
    let first = shape_of(this).map_or_else(Rect::default, |shape| shape.extent);
    new_shape(union(first, rect))
}

extern "C" fn shape_intersect_with(this: Id, _: Sel, other: Id) -> Id {
    let first = shape_of(this).map_or_else(Rect::default, |shape| shape.extent);
    let second = shape_of(other).map_or_else(Rect::default, |shape| shape.extent);
    new_shape(intersection(first, second))
}

extern "C" fn shape_intersect_with_rect(this: Id, _: Sel, rect: Rect) -> Id {
    let first = shape_of(this).map_or_else(Rect::default, |shape| shape.extent);
    new_shape(intersection(first, rect))
}

extern "C" fn shape_extent(this: Id, _: Sel) -> Rect {
    shape_of(this).map_or_else(Rect::default, |shape| shape.extent)
}

fn parse_sampler_options(image: Id, pairs: &[(Id, Id)]) -> Option<SamplerState> {
    let recipe = recipe_of(image)?;
    let mut transform = IDENTITY;
    let mut wrap = WrapMode::Black;
    let mut filter = FilterMode::Linear;
    for &(key, value) in pairs {
        let key_text = string::get(key);
        if key_text == KEY_WRAP_MODE || key_text == "wrap_mode" {
            let mode_text = string::get(value);
            if mode_text == WRAP_CLAMP || mode_text == "clamp" {
                wrap = WrapMode::Clamp;
            }
        } else if key_text == KEY_FILTER_MODE || key_text == "filter_mode" {
            let mode_text = string::get(value);
            if mode_text == FILTER_NEAREST || mode_text == "nearest" {
                filter = FilterMode::Nearest;
            }
        } else if key_text == KEY_AFFINE_MATRIX || key_text == "affine_matrix" {
            if let Some(values) = values_of(value) {
                if values.len() >= 6 {
                    transform = Transform {
                        a: values[0],
                        b: values[1],
                        c: values[2],
                        d: values[3],
                        tx: values[4],
                        ty: values[5],
                    };
                }
            } else if value != 0 {
                let items = collections::array_items(value);
                if items.len() >= 6 {
                    let read = |item: Id| collections::number_as_f64(item);
                    transform = Transform {
                        a: read(items[0]),
                        b: read(items[1]),
                        c: read(items[2]),
                        d: read(items[3]),
                        tx: read(items[4]),
                        ty: read(items[5]),
                    };
                }
            }
        }
    }
    Some(SamplerState {
        recipe,
        transform,
        wrap,
        filter,
    })
}

extern "C" fn sampler_with_image(class: Class, _: Sel, image: Id) -> Id {
    let Some(state) = parse_sampler_options(image, &[]) else {
        return 0;
    };
    let object = runtime::alloc_instance(class);
    counted::autorelease(store_sampler(object, state))
}

extern "C" fn sampler_with_image_options(class: Class, _: Sel, image: Id, options: Id) -> Id {
    let pairs = if options != 0 {
        collections::dictionary_pairs(options)
    } else {
        Vec::new()
    };
    let Some(state) = parse_sampler_options(image, &pairs) else {
        return 0;
    };
    let object = runtime::alloc_instance(class);
    counted::autorelease(store_sampler(object, state))
}

extern "C" fn sampler_init_with_image(this: Id, _: Sel, image: Id) -> Id {
    match parse_sampler_options(image, &[]) {
        Some(state) => store_sampler(this, state),
        None => {
            counted::release(this);
            0
        }
    }
}

extern "C" fn sampler_init_with_image_options(this: Id, _: Sel, image: Id, options: Id) -> Id {
    let pairs = if options != 0 {
        collections::dictionary_pairs(options)
    } else {
        Vec::new()
    };
    match parse_sampler_options(image, &pairs) {
        Some(state) => store_sampler(this, state),
        None => {
            counted::release(this);
            0
        }
    }
}

crate::apple_system::libc::variadic!(
    ci_sampler_with_keys_and_values,
    4,
    ci_sampler_with_keys_and_values_handler
);

crate::apple_system::libc::variadic!(
    ci_sampler_init_with_keys_and_values,
    4,
    ci_sampler_init_with_keys_and_values_handler
);

fn collect_variadic_pairs(first_key: Id, mut rest: *const u64) -> Vec<(Id, Id)> {
    let mut pairs = Vec::new();
    let mut key = first_key;
    while key != 0 {
        let value = unsafe { *rest } as Id;
        pairs.push((key, value));
        key = unsafe { *rest.add(1) } as Id;
        rest = unsafe { rest.add(2) };
    }
    pairs
}

#[no_mangle]
pub(super) extern "C" fn ci_sampler_with_keys_and_values_handler(
    class: Class,
    _: Sel,
    image: Id,
    first_key: Id,
    rest: *const u64,
) -> Id {
    let pairs = collect_variadic_pairs(first_key, rest);
    let Some(state) = parse_sampler_options(image, &pairs) else {
        return 0;
    };
    let object = runtime::alloc_instance(class);
    counted::autorelease(store_sampler(object, state))
}

#[no_mangle]
pub(super) extern "C" fn ci_sampler_init_with_keys_and_values_handler(
    this: Id,
    _: Sel,
    image: Id,
    first_key: Id,
    rest: *const u64,
) -> Id {
    let pairs = collect_variadic_pairs(first_key, rest);
    match parse_sampler_options(image, &pairs) {
        Some(state) => store_sampler(this, state),
        None => {
            counted::release(this);
            0
        }
    }
}

extern "C" fn sampler_definition(this: Id, _: Sel) -> Id {
    let extent = sampler_of(this).map_or_else(Rect::default, |sampler| sampler.extent());
    new_shape(extent)
}

extern "C" fn sampler_extent(this: Id, _: Sel) -> Rect {
    sampler_of(this).map_or_else(Rect::default, |sampler| sampler.extent())
}
