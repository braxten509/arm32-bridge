//! What a view needs to know about where it is shown: size classes, light or dark, letters' size, and more.
//!
//! Used by `screens::{views, controls}` and `graphics`. Uses `core_data`, `graphics::asset_packs`, `shared` and
//! `apple_objects::runtime`.
//!
//! `collection` is `UITraitCollection`, `inherited` finds what a view or controller has from everything around it
//! and its own overrides, `changes` tells who asked when that changes, `overrides` is what programs change it
//! with, `kinds` are the classes iOS 17 has for the single traits, and `colors` are colors that depend on it.
//!
//! Main parts, in order: `register`, and `register_owners`.

mod changes;
mod collection;
pub mod colors;
pub mod inherited;
mod kinds;
mod overrides;

pub(in crate::apple::screens) use changes::{remember, tell_changes};
pub(crate) use collection::wanted;
pub use colors::make_dynamic;
pub use colors::resolved_now;
pub(in crate::apple::screens) use colors::{dynamic_pair, shade, shade_color, system_blue, tint_blue, Shade};
pub use inherited::Look;
pub(in crate::apple::screens) use inherited::{has_overrides, is_dark_for};

pub(in crate::apple::screens) fn register() {
    collection::register();
    kinds::register();
    overrides::register();
}

/// Gives the classes that have traits their messages, once all of them exist.
pub fn register_owners() {
    overrides::register_owners();
    inherited::register();
    changes::register();
}

/// Registers colors that change with their surroundings; the plain color class has to exist.
pub(in crate::apple::screens) fn register_colors() {
    colors::register();
}
