//! `CIImageAccumulator` stateful dirty-rect image accumulator.
//!
//! Used by `super::render_target`. Uses `super::{counted_class, image, raster, recipe,
//! render_target::FORMAT_RGBA8}`, `graphics::{drawing, geometry}`, `shared::{counted, object}`,
//! and `apple_objects::runtime`.
//!
//! Main parts, in order: `AccumulatorState` storage, `register_accumulator`, and
//! `CIImageAccumulator` handlers.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use super::image::{new_image, recipe_of};
use super::raster::{to_encoded, Raster};
use super::recipe::{area_within, covering, Recipe};
use super::render_target::FORMAT_RGBA8;
use super::{copy_is_self, counted_class};
use crate::apple::graphics::drawing::{Bitmap, Space, PREMULTIPLIED_LAST};
use crate::apple::graphics::geometry::Rect;
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, methods};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

struct AccumulatorState {
    extent: Rect,
    format: i32,
    raster: Raster,
}

static ACCUMULATORS: Mutex<Option<HashMap<Id, AccumulatorState>>> = Mutex::new(None);

/// Registers `CIImageAccumulator` class and instance selectors.
pub(super) fn register_accumulator() {
    let accumulator = counted_class("CIImageAccumulator");
    class_methods(
        accumulator,
        &[
            ("imageAccumulatorWithExtent:format:", accumulator_with_extent as usize),
            (
                "imageAccumulatorWithExtent:format:colorSpace:",
                accumulator_with_extent_space as usize,
            ),
        ],
    );
    methods(
        accumulator,
        &[
            ("initWithExtent:format:", accumulator_init_extent as usize),
            (
                "initWithExtent:format:colorSpace:",
                accumulator_init_extent_space as usize,
            ),
            ("extent", accumulator_extent as usize),
            ("format", accumulator_format as usize),
            ("image", accumulator_image as usize),
            ("setImage:", accumulator_set_image as usize),
            ("setImage:dirtyRect:", accumulator_set_image_dirty as usize),
            ("clear", accumulator_clear as usize),
            ("copyWithZone:", copy_is_self as usize),
        ],
    );
}

fn store_accumulator(object: Id, extent: Rect, format: i32) -> Id {
    let area = covering(extent);
    let Some(raster) = Raster::new(area) else {
        counted::release(object);
        return 0;
    };
    ACCUMULATORS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_or_insert_with(HashMap::new)
        .insert(object, AccumulatorState { extent, format, raster });
    if !counted::is_tracked(object) {
        counted::track(object, free_accumulator);
    }
    object
}

fn free_accumulator(object: Id) {
    if let Some(table) = ACCUMULATORS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_mut()
    {
        table.remove(&object);
    }
}

extern "C" fn accumulator_with_extent(class: Class, _: Sel, extent: Rect, format: i32) -> Id {
    counted::autorelease(store_accumulator(runtime::alloc_instance(class), extent, format))
}

extern "C" fn accumulator_with_extent_space(class: Class, _: Sel, extent: Rect, format: i32, _space: Id) -> Id {
    counted::autorelease(store_accumulator(runtime::alloc_instance(class), extent, format))
}

extern "C" fn accumulator_init_extent(this: Id, _: Sel, extent: Rect, format: i32) -> Id {
    store_accumulator(this, extent, format)
}

extern "C" fn accumulator_init_extent_space(this: Id, _: Sel, extent: Rect, format: i32, _space: Id) -> Id {
    store_accumulator(this, extent, format)
}

extern "C" fn accumulator_extent(this: Id, _: Sel) -> Rect {
    ACCUMULATORS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|table| table.get(&this))
        .map_or_else(Rect::default, |state| state.extent)
}

extern "C" fn accumulator_format(this: Id, _: Sel) -> i32 {
    ACCUMULATORS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|table| table.get(&this))
        .map_or(FORMAT_RGBA8, |state| state.format)
}

extern "C" fn accumulator_image(this: Id, _: Sel) -> Id {
    let snapshot = ACCUMULATORS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|table| table.get(&this))
        .map(|state| (state.raster.area, state.raster.pixels.clone()));
    let Some((area, pixels)) = snapshot else { return 0 };
    if area.width == 0 || area.height == 0 {
        return new_image(Arc::new(Recipe::Empty));
    }
    let mut bytes = Vec::with_capacity(pixels.len() * 4);
    for row in pixels.chunks_exact(area.width).rev() {
        for &pixel in row {
            let alpha = pixel[3].clamp(0.0, 1.0);
            let channel = |value: f32| {
                let encoded = if alpha > 0.0 {
                    to_encoded((value / alpha).clamp(0.0, 1.0)) * alpha
                } else {
                    value
                };
                (encoded.clamp(0.0, 1.0) * 255.0 + 0.5) as u8
            };
            bytes.extend_from_slice(&[
                channel(pixel[0]),
                channel(pixel[1]),
                channel(pixel[2]),
                (alpha * 255.0 + 0.5) as u8,
            ]);
        }
    }
    let bitmap = Arc::new(Bitmap {
        width: area.width,
        height: area.height,
        bits_per_pixel: 32,
        bytes_per_row: area.width * 4,
        info: PREMULTIPLIED_LAST,
        space: Space::Rgb,
        data: bytes,
    });
    new_image(Arc::new(Recipe::Bitmap(bitmap)))
}

extern "C" fn accumulator_set_image(this: Id, selector: Sel, image: Id) {
    let extent = accumulator_extent(this, selector);
    accumulator_set_image_dirty(this, selector, image, extent);
}

extern "C" fn accumulator_set_image_dirty(this: Id, _: Sel, image: Id, dirty: Rect) {
    let Some(recipe) = recipe_of(image) else { return };
    let area = ACCUMULATORS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|table| table.get(&this))
        .map(|state| area_within(state.raster.area, dirty));
    let Some(update_area) = area else { return };
    if update_area.width == 0 || update_area.height == 0 {
        return;
    }
    let Some(rendered) = recipe.render(update_area, true) else {
        return;
    };
    if let Some(state) = ACCUMULATORS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_mut()
        .and_then(|table| table.get_mut(&this))
    {
        let target_area = state.raster.area;
        for y in update_area.y..update_area.top() {
            for x in update_area.x..update_area.right() {
                let target_index = (y - target_area.y) as usize * target_area.width + (x - target_area.x) as usize;
                state.raster.pixels[target_index] = rendered.get(x, y);
            }
        }
    }
}

extern "C" fn accumulator_clear(this: Id, _: Sel) {
    if let Some(state) = ACCUMULATORS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_mut()
        .and_then(|table| table.get_mut(&this))
    {
        state.raster.pixels.fill([0.0; 4]);
    }
}
