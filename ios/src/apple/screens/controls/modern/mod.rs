//! What later systems than iOS 6 added to UIKit's classes, by kind.
//!
//! Used by `apple::register`, last of all, so that anything a class already answers stays as it is.
//! Uses its own parts, `core_data::collections` and `shared::counted`.
//!
//! Main parts, in order: the parts, `list`, and `register`.

pub use gamebridge_graphics::apple::screens::controls::modern::{symbol_looks, symbols};

mod actions;
pub(super) mod button_contents;
pub(super) mod button_looks;
pub(super) mod configured_button;
mod control_settings;
mod framework_protocols;
mod menus;
mod missing_classes;
mod missing_methods;
mod missing_protocols;
mod missing_settings;
mod missing_symbols;
mod missing_view_methods;
mod pictures;
mod saved_pictures;
mod screen_settings;
mod symbol_effects;
mod symbol_motion;
mod text_editing;
mod touch_details;
mod view_details;

pub(super) use button_looks::has_ground as button_ground;

use crate::apple::core_data::collections;
use crate::apple::shared::counted;
use crate::apple_objects::runtime::Id;

/// A list that goes by itself.
fn list(items: &[Id]) -> Id {
    counted::autorelease(collections::array_from(items))
}

pub fn register() {
    touch_details::register();
    view_details::register();
    text_editing::register();
    actions::register();
    super::bar_items::register_commands();
    button_looks::register();
    menus::register();
    symbol_looks::register();
    pictures::register();
    symbol_effects::register();
    symbol_motion::register();
    screen_settings::register();
    control_settings::register();
    super::text_kit::register();
    super::menus::register();
    super::presses::register();
    super::find::register();
    super::formatting::register();
    super::text_protocol::register();
    super::selection::register();
    super::writing::register();
    super::drag_and_drop::register();
    super::text_drag::register();
    super::printing::register();
    super::spelling::register();
    missing_classes::register();
    missing_methods::register();
    missing_view_methods::register();
    missing_settings::register();
    missing_protocols::register();
    missing_symbols::register();
}

/// Registers UIKit C functions and constants added in recent iOS releases.
pub fn register_symbols(registry: &mut crate::loader::symbols::Registry) {
    missing_symbols::register_symbols(registry);
}
