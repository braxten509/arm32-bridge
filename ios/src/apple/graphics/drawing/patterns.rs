//! Core Graphics `CGPattern` tiling brushes and off-screen pattern cell sampling.
//!
//! Used by `drawing::register`, `context_text`, and `iphone_32bit::apple::graphics_extras` to
//! create reference-counted `CGPatternRef` objects, inspect colored vs stencil patterns, and
//! evaluate pattern drawing callbacks safely outside any target canvas lock.
//!
//! Uses `super::{color_space, context_calls, pixel_format}`, `crate::apple::graphics::geometry`,
//! `crate::apple::shared::{counted, object, type_ids}`, `crate::apple_objects::runtime`, and
//! `crate::loader::symbols`.
//!
//! Main parts, in order: tile layout constants, `PatternCallbacks` and `PatternState` types,
//! `register()`, `pattern_is_colored()` and `sample_pattern_rgba()`, and `CGPattern*` C APIs.

use std::sync::OnceLock;

use super::color_space::space_create_rgb;
use super::context_calls::{bitmap_context_create, locked};
use super::pixel_format::PREMULTIPLIED_LAST;
use crate::apple::graphics::geometry::{Rect, Transform};
use crate::apple::shared::counted;
use crate::apple::shared::object::define_class;
use crate::apple::shared::type_ids;
use crate::apple_objects::runtime::{self, lock, Class, Id};
use crate::loader::symbols::Registry;

const INSTANCE_SIZE: usize = 16;
const PAYLOAD_OFFSET: usize = 8;
const TILE_BITS_PER_COMPONENT: usize = 8;
const TILE_BYTES_PER_PIXEL: usize = 4;
const MAX_PATTERN_TILE_SIDE: usize = 64;
const FULL_BYTE_FLOAT: f64 = 255.0;

static PATTERN_CLASS: OnceLock<(Class, usize)> = OnceLock::new();

type PatternDrawCallback = extern "C" fn(usize, Id);
type ReleaseInfoCallback = extern "C" fn(usize);

#[repr(C)]
struct PatternCallbacks {
    version: u32,
    draw_pattern: Option<PatternDrawCallback>,
    release_info: Option<ReleaseInfoCallback>,
}

/// Stored metadata for a `CGPatternRef` tiling brush.
#[allow(dead_code)]
struct PatternState {
    info: usize,
    bounds: Rect,
    matrix: Transform,
    x_step: f64,
    y_step: f64,
    tiling: i32,
    is_colored: bool,
    draw_pattern: Option<PatternDrawCallback>,
    release_info: Option<ReleaseInfoCallback>,
}

impl Drop for PatternState {
    fn drop(&mut self) {
        if let Some(release) = self.release_info {
            release(self.info);
        }
    }
}

/// Registers all 4 `CGPattern*` C functions in the symbol registry.
pub(super) fn register(registry: &mut Registry) {
    ensure_pattern_class();
    for (name, function) in [
        ("CGPatternGetTypeID", pattern_get_type_id as usize),
        ("CGPatternCreate", pattern_create as usize),
        ("CGPatternRetain", pattern_retain as usize),
        ("CGPatternRelease", pattern_release as usize),
    ] {
        registry.function(name, function);
    }
}

/// Reports whether `pattern` is a colored `CGPattern` (`Some(true)`), uncolored (`Some(false)`), or invalid.
pub(crate) fn pattern_is_colored(pattern: Id) -> Option<bool> {
    pattern_state(pattern).map(|state| state.is_colored)
}

/// Renders one cell of `pattern` off-screen outside any canvas lock and returns its representative RGBA.
pub(super) fn sample_pattern_rgba(pattern: Id, components: *const f64) -> Option<[f64; 4]> {
    let state = pattern_state(pattern)?;
    let fallback_alpha = if components.is_null() {
        1.0
    } else {
        unsafe { *components }.clamp(0.0, 1.0)
    };
    let Some(draw) = state.draw_pattern else {
        return Some([0.0, 0.0, 0.0, fallback_alpha]);
    };
    let width = (state.bounds.size.width.abs().ceil() as usize).clamp(1, MAX_PATTERN_TILE_SIDE);
    let height = (state.bounds.size.height.abs().ceil() as usize).clamp(1, MAX_PATTERN_TILE_SIDE);
    let space = space_create_rgb();
    let tile_context = bitmap_context_create(
        std::ptr::null_mut(),
        width,
        height,
        TILE_BITS_PER_COMPONENT,
        width * TILE_BYTES_PER_PIXEL,
        space,
        PREMULTIPLIED_LAST,
    );
    if tile_context == 0 {
        return Some([0.0, 0.0, 0.0, fallback_alpha]);
    }
    draw(state.info, tile_context);
    let sampled = locked(tile_context).and_then(|surface| {
        if surface.data.is_null() {
            return None;
        }
        let slice = unsafe { std::slice::from_raw_parts(surface.data, surface.bytes_per_row * surface.height) };
        let (mut red_sum, mut green_sum, mut blue_sum, mut alpha_sum, mut hits) = (0.0, 0.0, 0.0, 0.0, 0usize);
        for row in 0..surface.height {
            let row_start = row * surface.bytes_per_row;
            for column in 0..surface.width {
                let offset = row_start + column * TILE_BYTES_PER_PIXEL;
                let alpha = f64::from(slice[offset + 3]) / FULL_BYTE_FLOAT;
                if alpha > 0.0 {
                    red_sum += f64::from(slice[offset]) / FULL_BYTE_FLOAT / alpha;
                    green_sum += f64::from(slice[offset + 1]) / FULL_BYTE_FLOAT / alpha;
                    blue_sum += f64::from(slice[offset + 2]) / FULL_BYTE_FLOAT / alpha;
                    alpha_sum += alpha;
                    hits += 1;
                }
            }
        }
        (hits > 0).then(|| {
            let count = hits as f64;
            let total_pixels = (surface.width * surface.height).max(1) as f64;
            let opacity = (alpha_sum / total_pixels) * fallback_alpha;
            if state.is_colored {
                [
                    (red_sum / count).clamp(0.0, 1.0),
                    (green_sum / count).clamp(0.0, 1.0),
                    (blue_sum / count).clamp(0.0, 1.0),
                    opacity.clamp(0.0, 1.0),
                ]
            } else {
                [0.0, 0.0, 0.0, opacity.clamp(0.0, 1.0)]
            }
        })
    });
    counted::release(tile_context);
    Some(sampled.unwrap_or([0.0, 0.0, 0.0, fallback_alpha]))
}

fn ensure_pattern_class() -> (Class, usize) {
    *PATTERN_CLASS.get_or_init(|| {
        let class = define_class("CGPattern", "NSObject", INSTANCE_SIZE);
        let type_id = type_ids::bind_counted_class(class);
        (class, type_id)
    })
}

fn pattern_state(object: Id) -> Option<&'static PatternState> {
    if object == 0 || lock().class_of(object) != ensure_pattern_class().0 {
        return None;
    }
    let pointer = unsafe { *((object + PAYLOAD_OFFSET) as *const *const PatternState) };
    if pointer.is_null() {
        None
    } else {
        Some(unsafe { &*pointer })
    }
}

fn drop_pattern(object: Id) {
    let slot = (object + PAYLOAD_OFFSET) as *mut *mut PatternState;
    let pointer = unsafe { *slot };
    if !pointer.is_null() {
        unsafe {
            *slot = std::ptr::null_mut();
            drop(Box::from_raw(pointer));
        }
    }
}

extern "C" fn pattern_get_type_id() -> usize {
    ensure_pattern_class().1
}

#[allow(clippy::too_many_arguments)]
extern "C" fn pattern_create(
    info: usize,
    bounds: Rect,
    matrix: Transform,
    x_step: f64,
    y_step: f64,
    tiling: i32,
    is_colored: bool,
    callbacks: *const PatternCallbacks,
) -> Id {
    if callbacks.is_null() {
        return 0;
    }
    let table = unsafe { &*callbacks };
    let (class, _) = ensure_pattern_class();
    let object = runtime::alloc_instance(class);
    let pointer = Box::into_raw(Box::new(PatternState {
        info,
        bounds,
        matrix,
        x_step,
        y_step,
        tiling,
        is_colored,
        draw_pattern: table.draw_pattern,
        release_info: table.release_info,
    })) as usize;
    unsafe { *((object + PAYLOAD_OFFSET) as *mut usize) = pointer };
    counted::track(object, drop_pattern);
    object
}

extern "C" fn pattern_retain(pattern: Id) -> Id {
    counted::retain(pattern)
}

extern "C" fn pattern_release(pattern: Id) {
    counted::release(pattern);
}
