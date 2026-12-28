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
pub mod wheel;

use crate::doors::graphics as doors;
use std::cell::Cell;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use super::context_calls::{
    graphics_begin_image_context_with_options, graphics_end_image_context,
    graphics_get_image_from_current_image_context,
};
use super::{current_context, image_cg};
use crate::apple::graphics::geometry::{Point, Size};
use crate::apple::screens::views::{self, ImageInfo};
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
    picture_later(name, &look, size, TEMPLATE)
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
    picture_later(name, &look, size, TEMPLATE)
}

/// An autoreleased picture of a symbol as large as Apple's, or 0 for a name that isn't one.
pub fn symbol_picture_in(name: &str, look: &SymbolLook) -> Id {
    let screen_scale = doors::screen_points().2.max(1.0);
    let metrics = sizes::metrics_for(name, look.points, look.weight_level, look.scale, screen_scale);
    let size = Size {
        width: metrics.width,
        height: metrics.height,
    };
    // Those with colors keep them wherever they show.
    let mode = if look.colors.is_some() { ORIGINAL } else { AUTOMATIC };
    let picture = picture_later(name, look, size, mode);
    views::image_changed(picture, |info| {
        info.aligned = metrics.insets;
        info.baseline = Some(metrics.baseline);
    })
}

/// A picture of a symbol that is painted when it is first shown: programs make many that never are.
///
/// Each look without colors is painted once, and every image of that look has those pixels.
fn picture_later(name: &str, look: &SymbolLook, size: Size, mode: i64) -> Id {
    if reading::read(name).is_none() {
        return 0;
    }
    let scale = doors::screen_points().2.max(1.0);
    let pixels = |side: f64| (side * scale).ceil().max(1.0) as u32;
    let (name, look) = (name.to_string(), *look);
    counted::autorelease(views::make_image(ImageInfo {
        pixels: (pixels(size.width), pixels(size.height)),
        scale,
        rendering_mode: mode,
        drawn_later: Some(Arc::new(move || {
            if look.colors.is_some() {
                painted(&name, size, &look, scale)
            } else {
                kept_pixels(&name, size, &look, scale)
            }
        })),
        ..Default::default()
    }))
}

/// The pixels of a look, painted by the first who asks for them.
fn kept_pixels(name: &str, size: Size, look: &SymbolLook, scale: f64) -> Id {
    static PAINTED: Mutex<Option<HashMap<Kept, Id>>> = Mutex::new(None);
    let numbers = [size.width, size.height, look.weight, scale, look.value.unwrap_or(-1.0)];
    let kept = (name.to_string(), numbers.map(f64::to_bits));
    let all_painted = || PAINTED.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let known = all_painted().as_ref().and_then(|all| all.get(&kept).copied());
    known.unwrap_or_else(|| {
        let pixels = painted(name, size, look, scale);
        let mut all = all_painted();
        let all = all.get_or_insert_with(HashMap::new);
        // One that isn't kept is just painted again the next time.
        if pixels != 0 && all.len() < MOST_KEPT {
            all.entry(kept).or_insert_with(|| counted::retain(pixels));
        }
        pixels
    })
}

/// Paints a symbol; an autoreleased `CGImage`.
fn painted(name: &str, size: Size, look: &SymbolLook, scale: f64) -> Id {
    let mark = counted::pool_mark();
    let pixels = counted::retain(image_cg(drawn_symbol(name, size, look, scale)));
    counted::pool_drain(mark);
    counted::autorelease(pixels)
}

fn drawn_symbol(name: &str, size: Size, look: &SymbolLook, scale: f64) -> Id {
    let Some(symbol) = reading::read(name) else {
        return 0;
    };
    let side = size.width.min(size.height);
    let origin = Point {
        x: (size.width - side) * 0.5,
        y: (size.height - side) * 0.5,
    };
    graphics_begin_image_context_with_options(size, false, scale);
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
