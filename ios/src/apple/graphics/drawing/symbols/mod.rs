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
mod wheel;

use std::cell::Cell;
use std::collections::HashMap;
use std::sync::Mutex;

use super::context_calls::{
    graphics_begin_image_context_with_options, graphics_end_image_context,
    graphics_get_image_from_current_image_context,
};
use super::current_context;
use crate::apple::graphics::geometry::Size;
use crate::apple::screens::views;
use crate::apple::shared::counted;
use crate::apple_objects::runtime::Id;

pub use wheel::{growing_wheel_picture, wheel_picture};

const BLACK: [f64; 4] = [0.0, 0.0, 0.0, 1.0];
const ORIGINAL: i64 = 1;
/// `UIImageRenderingModeAlwaysTemplate`: symbols take the color of what shows them.
const TEMPLATE: i64 = 2;
/// How wide a symbol's square is for the size of the letters beside it.
pub const SIDE_PER_POINT: f64 = 1.2;
/// How many drawn symbols are kept at most.
const MOST_KEPT: usize = 256;

/// How a symbol shall look.
#[derive(Clone, Copy)]
pub struct SymbolLook {
    /// The size of the letters beside it.
    pub points: f64,
    /// Times the usual thickness.
    pub weight: f64,
    /// Colors of its own for what it says and what is around that, instead of the color of what shows it.
    pub colors: Option<[[f64; 4]; 2]>,
    /// How much of it lights up, for symbols such as `wifi` that show an amount.
    pub value: Option<f64>,
}

/// What tells drawn symbols apart: the name, then side, weight, screen scale and amount.
type Kept = (String, [u64; 4]);

/// An autoreleased template picture for a symbol beside letters of `points` size, `weight` times the usual thickness.
pub fn symbol_picture(name: &str, points: f64, weight: f64) -> Id {
    let look = SymbolLook {
        points,
        weight,
        colors: None,
        value: None,
    };
    symbol_picture_in(name, &look)
}

/// An autoreleased picture of a symbol, or 0 for a name that isn't one.
///
/// Each look without colors is drawn once, and every caller gets an image of its own with those pixels.
pub fn symbol_picture_in(name: &str, look: &SymbolLook) -> Id {
    static DRAWN: Mutex<Option<HashMap<Kept, Id>>> = Mutex::new(None);
    let side = (look.points * SIDE_PER_POINT * 8.0).round().clamp(8.0, 8192.0) / 8.0;
    if look.colors.is_some() {
        // They keep their colors wherever they show.
        let picture = drawn_symbol(name, side, look);
        return views::image_changed(picture, |info| info.rendering_mode = ORIGINAL);
    }
    let numbers = [side, look.weight, views::screen_points().2, look.value.unwrap_or(-1.0)];
    let kept = (name.to_string(), numbers.map(f64::to_bits));
    let drawn = || DRAWN.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let known = drawn().as_ref().and_then(|all| all.get(&kept).copied());
    let picture = known.unwrap_or_else(|| {
        let picture = drawn_symbol(name, side, look);
        let mut all = drawn();
        let all = all.get_or_insert_with(HashMap::new);
        // One that isn't kept is just drawn again the next time.
        if picture != 0 && all.len() < MOST_KEPT {
            all.entry(kept).or_insert_with(|| counted::retain(picture));
        }
        picture
    });
    views::image_changed(picture, |info| info.rendering_mode = TEMPLATE)
}

fn drawn_symbol(name: &str, side: f64, look: &SymbolLook) -> Id {
    let Some(symbol) = reading::read(name) else {
        return 0;
    };
    let size = Size {
        width: side,
        height: side,
    };
    graphics_begin_image_context_with_options(size, false, 0.0);
    let brush = painting::Brush {
        context: current_context(),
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
