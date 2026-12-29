//! Screens shown over others: sheets, popovers, a program's own presentations, and the transitions between screens.
//!
//! Used by `controls::register` and `screens::{views, touch}`. Uses `controls::{helpers, scroll, scroll_motion}`,
//! `screens::{traits, views}`, `graphics`, `core_data` and `shared`.
//!
//! Main parts, in order: submodules, what others use, and `register`.
//!
//! `transition` is one change from a screen to another; `context` is what programs see of it. `motions` has the usual
//! ways to move, `percent` moves them with a finger. `styles` finds the presentation controller for a screen,
//! `showing` and `hiding` use it.

mod container;
mod context;
mod controller;
mod detents;
mod hiding;
mod motions;
pub(super) mod navigation_motion;
mod old_popovers;
mod percent;
mod popover_box;
mod popovers;
mod sheet_look;
mod sheet_pulling;
mod sheets;
mod showing;
mod styles;
mod transition;

pub(in crate::apple::screens) use hiding::{hide, unlink, Leaving};
pub(in crate::apple::screens) use showing::{is_shown_so, show};
pub(in crate::apple::screens::controls) use styles::is_pad;
pub(in crate::apple::screens) use styles::{is_plain, presenter_for};
pub(in crate::apple::screens) use transition::{accompany, blocks_touches, go_along, is_busy, over};

pub(super) fn register() {
    context::register();
    percent::register();
    motions::register();
    container::register();
    controller::register();
    detents::register();
    sheet_look::register();
    sheets::register();
    popovers::register();
    old_popovers::register();
    navigation_motion::register();
    styles::register();
}
