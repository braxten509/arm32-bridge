//! A mouse or trackpad: hovering, the pointer's styles, tooltips and dragging a selection band.
//!
//! Used by `screens::controls::register`, `loader::android` (`mouse`, `set_pointer_screen`) and the phone app's
//! mouse events. Uses its own parts, `screens::{touch, views}` and `core_data::run_loop`.
//!
//! Main parts, in order: its parts, `register`, `Mouse` events and their delivery.

mod appearance;
mod band;
pub mod cursor;
mod hover;
mod pointing;
mod shapes;
mod styles;
mod tool_tips;

pub use cursor::set_pointer_screen;

use crate::apple::core_data::run_loop;
use crate::apple::graphics::geometry::Point;
use crate::apple::screens::touch::{hit_test, screen_to_window_with};
use crate::apple::screens::views::{key_window, window_turn};
use crate::apple_objects::runtime::{self, Id};
use crate::loader::symbols::Registry;

pub(crate) fn register(registry: &mut Registry) {
    runtime::on_object_finished(forget);
    shapes::register();
    hover::register();
    styles::register(registry);
    pointing::register();
    tool_tips::register();
    band::register();
}

/// What the mouse did.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mouse {
    /// Moved with no button down.
    Hover,
    /// Left the screen.
    Gone,
    Down,
    Drag,
    Up,
}

/// Takes one mouse event from the platform, at a point in screen points.
pub fn mouse(what: Mouse, point: Point, modifiers: usize) {
    run_loop::post(run_loop::Work::Native(Box::new(move || {
        deliver(what, point, modifiers)
    })));
}

fn deliver(what: Mouse, screen: Point, modifiers: usize) {
    let window = key_window();
    if window == 0 {
        return;
    }
    let point = screen_to_window_with(window_turn(), screen);
    let view = hit_test(window, point);
    match what {
        Mouse::Gone => {
            band::finish();
            hover::left();
            pointing::leave();
            tool_tips::left();
        }
        Mouse::Hover => {
            hover::moved(view, point);
            pointing::moved(view, point, modifiers);
            tool_tips::moved(view, point);
        }
        Mouse::Down => {
            tool_tips::left();
            hover::moved(view, point);
            band::down(view, point, modifiers);
        }
        Mouse::Drag => {
            cursor::moved(point);
            band::drag(point);
        }
        Mouse::Up => {
            band::finish();
            hover::moved(view, point);
            pointing::moved(view, point, modifiers);
        }
    }
}

/// Releases any active mouse drag, hover, pointer interaction, and tooltip on focus loss.
#[cfg(target_os = "android")]
pub fn cancel_all() {
    band::finish();
    hover::left();
    pointing::leave();
    tool_tips::left();
}

fn forget(object: Id) {
    appearance::forget(object);
    pointing::forget(object);
}
