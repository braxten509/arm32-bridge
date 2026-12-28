//! PhotosUI: the photo picker, its filters and results, and the shared album screens.
//!
//! Used by `super::register`. Uses `crate::apple::shared`, `screens::controls` and
//! `loader::android_photos`, which opens Android's photo picker.
//!
//! Main parts, in order: `register`.

pub mod camera_screen;
mod filter;
mod live_and_extras;
pub mod picker;
mod shared_albums;

use crate::loader::symbols::Registry;

#[cfg(all(target_arch = "aarch64", target_os = "android"))]
pub use picker::media_picked;

/// Registers every class of the framework.
pub fn register(registry: &mut Registry) {
    filter::register();
    picker::register();
    shared_albums::register();
    live_and_extras::register(registry);
}
