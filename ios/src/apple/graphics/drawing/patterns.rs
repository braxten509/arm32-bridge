//! Core Graphics `CGPattern` tiling brushes and off-screen pattern cell sampling.
//!
//! Used by `drawing::register`, `context_text`, and `iphone_32bit::apple::graphics_extras` to
//! create reference-counted `CGPatternRef` objects and tell `pattern_tiles` what they are made of.
//!
//! Uses `super::pixel_format`, `crate::apple::graphics::geometry`,
//! `crate::apple::shared::{counted, object, type_ids}`, `crate::apple_objects::runtime`, and
//! `crate::loader::symbols`.
//!
//! Main parts, in order: tile layout constants, `PatternCallbacks` and `PatternState` types,
//! `register()`, `pattern_is_colored()`, `PatternCell` and its makers, and `CGPattern*` C APIs.

use std::sync::{Arc, OnceLock};

use super::pixel_format::Bitmap;
use crate::apple::graphics::geometry::{Rect, Transform, IDENTITY};
use crate::apple::shared::counted;
use crate::apple::shared::object::define_class;
use crate::apple::shared::type_ids;
use crate::apple_objects::runtime::{self, lock, Class, Id};
use crate::loader::symbols::Registry;

const INSTANCE_SIZE: usize = 16;
const PAYLOAD_OFFSET: usize = 8;

static PATTERN_CLASS: OnceLock<(Class, usize)> = OnceLock::new();

pub(super) type PatternDrawCallback = extern "C" fn(usize, Id);
type ReleaseInfoCallback = extern "C" fn(usize);

#[repr(C)]
struct PatternCallbacks {
    version: u32,
    draw_pattern: Option<PatternDrawCallback>,
    release_info: Option<ReleaseInfoCallback>,
}

/// Stored metadata for a `CGPatternRef` tiling brush.
struct PatternState {
    info: usize,
    bounds: Rect,
    matrix: Transform,
    x_step: f64,
    y_step: f64,
    is_colored: bool,
    draw_pattern: Option<PatternDrawCallback>,
    release_info: Option<ReleaseInfoCallback>,
    /// The picture repeated, for a pattern made from one.
    picture: Option<Arc<Bitmap>>,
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

/// What a pattern's cell is made of.
pub(super) enum PatternCell {
    /// A `UIColor`'s picture, one pixel for one pixel.
    Picture { picture: Arc<Bitmap>, bounds: Rect },
    /// A cell the program draws when it is asked to.
    Drawn {
        bounds: Rect,
        matrix: Transform,
        step: (f64, f64),
        is_colored: bool,
        draw: Option<PatternDrawCallback>,
        info: usize,
    },
}

impl PatternCell {
    /// From the pattern's own points to the context's.
    pub(super) fn matrix(&self) -> Transform {
        match self {
            Self::Picture { .. } => IDENTITY,
            Self::Drawn { matrix, .. } => *matrix,
        }
    }
}

pub(super) fn pattern_cell(pattern: Id) -> Option<PatternCell> {
    let state = pattern_state(pattern)?;
    Some(match &state.picture {
        Some(picture) => PatternCell::Picture {
            picture: picture.clone(),
            bounds: state.bounds,
        },
        None => PatternCell::Drawn {
            bounds: state.bounds,
            matrix: state.matrix,
            step: (state.x_step, state.y_step),
            is_colored: state.is_colored,
            draw: state.draw_pattern,
            info: state.info,
        },
    })
}

/// A pattern, owned by the caller, that repeats a picture over `bounds`.
pub(super) fn image_pattern(picture: Arc<Bitmap>, bounds: Rect) -> Id {
    kept(PatternState {
        info: 0,
        bounds,
        matrix: IDENTITY,
        x_step: bounds.size.width,
        y_step: bounds.size.height,
        is_colored: true,
        draw_pattern: None,
        release_info: None,
        picture: Some(picture),
    })
}

fn kept(state: PatternState) -> Id {
    let (class, _) = ensure_pattern_class();
    let object = runtime::alloc_instance(class);
    let pointer = Box::into_raw(Box::new(state)) as usize;
    unsafe { *((object + PAYLOAD_OFFSET) as *mut usize) = pointer };
    counted::track(object, drop_pattern);
    object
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
    // Every way of tiling Core Graphics offers looks alike at screen sizes.
    let _ = tiling;
    kept(PatternState {
        info,
        bounds,
        matrix,
        x_step,
        y_step,
        is_colored,
        draw_pattern: table.draw_pattern,
        release_info: table.release_info,
        picture: None,
    })
}

extern "C" fn pattern_retain(pattern: Id) -> Id {
    counted::retain(pattern)
}

extern "C" fn pattern_release(pattern: Id) {
    counted::release(pattern);
}
