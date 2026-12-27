//! PhotosUI: the photo picker, its filters and results, and the shared album screens.
//!
//! Used by `super::register`. Uses `crate::apple::shared`, `screens::controls` and
//! `loader::android_photos`, which opens Android's photo picker.
//!
//! Main parts, in order: `register`.

mod filter;
mod picker;
mod shared_albums;

#[cfg(all(target_arch = "aarch64", target_os = "android"))]
pub(crate) use picker::media_picked;

/// Registers every class of the framework.
pub(crate) fn register() {
    filter::register();
    picker::register();
    shared_albums::register();
}
