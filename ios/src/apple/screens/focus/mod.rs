//! The focus system: arrow keys, Tab and a controller move between things that can be focused.
//!
//! Used by `screens::register_late` and `loader::android` (`key`). Uses its own parts and
//! `core_data::run_loop`.
//!
//! Main parts, in order: `items` (what can be focused and which is next), `moving` (changing the
//! focused item and telling about it), `system` (the program's calls), the keys, and `register`.
//!
//! As on an iPad the system is there once a hardware key or controller is used; a program nobody
//! presses keys in sees no focus at all.

mod items;
mod moving;
mod system;

use crate::apple::core_data::run_loop;

/// What a key asks for, with the number the platform sends for it.
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Press {
    Up,
    Down,
    Left,
    Right,
    Next,
    Previous,
    Select,
}

const PRESSES: [Press; 7] = [
    Press::Up,
    Press::Down,
    Press::Left,
    Press::Right,
    Press::Next,
    Press::Previous,
    Press::Select,
];

/// A key the focus system may use: 1 up, 2 down, 3 left, 4 right, 5 next, 6 previous, 7 select.
pub fn key(number: i32) {
    let Some(&press) = usize::try_from(number - 1).ok().and_then(|place| PRESSES.get(place)) else {
        return;
    };
    run_loop::post(run_loop::Work::Native(Box::new(move || moving::pressed(press))));
}

pub(super) fn register() {
    system::register();
}
