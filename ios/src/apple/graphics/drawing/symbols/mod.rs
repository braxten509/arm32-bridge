//! Pictures for Apple's symbol names (`xmark`, `person.crop.circle.badge.plus`, …), and the turning wheel.
//!
//! Used by `screens::controls::{modern::symbols, spinners, buttons, bar_layout, field_looks}`. Uses
//! `super::context_calls`, `screens::views` and `shared::counted`.
//!
//! Apple's own symbols may not be shipped. Drawings of our own and Tabler's open icons stand for the things that the
//! names tell, and what the other words of a name add is drawn around, over and beside them.
//!
//! Main parts, in order: `SymbolLook` and the pictures.

mod forms;
mod icons;
mod marks;
mod painting;
mod reading;
mod sizes;
mod wheel;

use std::cell::Cell;
use std::collections::HashMap;
use std::sync::Mutex;

use super::context_calls::{
    graphics_begin_image_context_with_options, graphics_end_image_context,
    graphics_get_image_from_current_image_context,
};
use super::current_context;
use crate::apple::graphics::geometry::{Point, Size};
use crate::apple::screens::views;
use crate::apple::shared::counted;
use crate::apple_objects::runtime::Id;

pub use wheel::{growing_wheel_picture, wheel_picture};

const BLACK: [f64; 4] = [0.0, 0.0, 0.0, 1.0];
/// `UIImageRenderingModeAutomatic`: system symbols report automatic mode and tint unless colored.
const AUTOMATIC: i64 = 0;
const ORIGINAL: i64 = 1;
/// `UIImageRenderingModeAlwaysTemplate`: internal drawings take the color of what shows them.
const TEMPLATE: i64 = 2;
/// How wide a symbol's square is for the size of the letters beside it when unmeasured.
pub const SIDE_PER_POINT: f64 = 1.2;
/// How many drawn symbols are kept at most.
const MOST_KEPT: usize = 256;
/// `UIImageSymbolWeightRegular` and `UIImageSymbolScaleMedium`.
const REGULAR_WEIGHT: u8 = 4;
const MEDIUM_SCALE: u8 = 2;

/// How a symbol shall look.
#[derive(Clone, Copy)]
pub struct SymbolLook {
    /// The size of the letters beside it (before small/medium/large scaling).
    pub points: f64,
    /// Times the usual thickness for strokes.
    pub weight: f64,
    /// `UIImageSymbolWeight` (1..=9, 4 = regular).
    pub weight_level: u8,
    /// `UIImageSymbolScale` (1 = small, 2 = medium, 3 = large).
    pub scale: u8,
    /// Colors of its own for what it says and what is around that, instead of the color of what shows it.
    pub colors: Option<[[f64; 4]; 2]>,
    /// How much of it lights up, for symbols such as `wifi` that show an amount.
    pub value: Option<f64>,
}

/// What tells drawn symbols apart: the name, then width, height, stroke weight, screen scale and amount.
type Kept = (String, [u64; 5]);

/// An autoreleased template picture for a symbol beside letters of `points` size, `weight` times the usual thickness.
pub fn symbol_picture(name: &str, points: f64, weight: f64) -> Id {
    let look = SymbolLook {
        points,
        weight,
        weight_level: REGULAR_WEIGHT,
        scale: MEDIUM_SCALE,
        colors: None,
        value: None,
    };
    let side = (points * SIDE_PER_POINT * 8.0).round().clamp(8.0, 8192.0) / 8.0;
    let size = Size {
        width: side,
        height: side,
    };
    kept_picture(name, &look, size, TEMPLATE)
}

/// Such a picture that is exactly this big.
pub fn symbol_picture_sized(name: &str, size: Size, weight: f64) -> Id {
    let look = SymbolLook {
        points: size.height / SIDE_PER_POINT,
        weight,
        weight_level: REGULAR_WEIGHT,
        scale: MEDIUM_SCALE,
        colors: None,
        value: None,
    };
    kept_picture(name, &look, size, TEMPLATE)
}

/// An autoreleased picture of a symbol as large as Apple's, or 0 for a name that isn't one.
pub fn symbol_picture_in(name: &str, look: &SymbolLook) -> Id {
    let screen_scale = views::screen_points().2.max(1.0);
    let metrics = sizes::metrics_for(name, look.points, look.weight_level, look.scale, screen_scale);
    let size = Size {
        width: metrics.width,
        height: metrics.height,
    };
    let picture = if look.colors.is_some() {
        // They keep their colors wherever they show.
        let picture = drawn_symbol(name, size, look);
        views::image_changed(picture, |info| info.rendering_mode = ORIGINAL)
    } else {
        kept_picture(name, look, size, AUTOMATIC)
    };
    views::image_changed(picture, |info| {
        info.aligned = metrics.insets;
        info.baseline = Some(metrics.baseline);
    })
}

/// Each look without colors is drawn once, and every caller gets an image of its own with those pixels.
fn kept_picture(name: &str, look: &SymbolLook, size: Size, mode: i64) -> Id {
    static DRAWN: Mutex<Option<HashMap<Kept, Id>>> = Mutex::new(None);
    let numbers = [
        size.width,
        size.height,
        look.weight,
        views::screen_points().2.max(1.0),
        look.value.unwrap_or(-1.0),
    ];
    let kept = (name.to_string(), numbers.map(f64::to_bits));
    let drawn = || DRAWN.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let known = drawn().as_ref().and_then(|all| all.get(&kept).copied());
    let picture = known.unwrap_or_else(|| {
        let picture = drawn_symbol(name, size, look);
        let mut all = drawn();
        let all = all.get_or_insert_with(HashMap::new);
        // One that isn't kept is just drawn again the next time.
        if picture != 0 && all.len() < MOST_KEPT {
            all.entry(kept).or_insert_with(|| counted::retain(picture));
        }
        picture
    });
    views::image_changed(picture, |info| info.rendering_mode = mode)
}

fn drawn_symbol(name: &str, size: Size, look: &SymbolLook) -> Id {
    let Some(symbol) = reading::read(name) else {
        return 0;
    };
    let side = size.width.min(size.height);
    let origin = Point {
        x: (size.width - side) * 0.5,
        y: (size.height - side) * 0.5,
    };
    graphics_begin_image_context_with_options(size, false, 0.0);
    let brush = painting::Brush {
        context: current_context(),
        origin,
        side,
        weight: look.weight,
        colors: look.colors.unwrap_or([BLACK; 2]),
        cuts_out: look.colors.is_none(),
        value: look.value,
        erases: Cell::new(false),
    };
    painting::paint(&brush, &symbol);
    let picture = graphics_get_image_from_current_image_context();
    graphics_end_image_context();
    picture
}
