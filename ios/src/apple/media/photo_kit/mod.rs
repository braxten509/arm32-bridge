//! PhotoKit (`PH*`) full object model, changes, fetch results, asset resources, editing, and caching built on top of `photo_manager` and `unavailable::absent_services`.
//!
//! Used by `crate::apple::register` right after `media::photo_manager::register`. Uses
//! `core_data`, `graphics::geometry`, `services::extras`, `shared::{counted, described, object,
//! properties}`, `apple_objects::runtime`, and `apple_system::mach`.
//!
//! Main parts, in order: submodules (`changes`, `resources`), shared error constants, and
//! `register`.

mod changes;
mod resources;
mod tables;

pub(in crate::apple::media) use changes::{forget_details, forget_result, make_fetch_result, make_placeholder};

use crate::loader::symbols::Registry;

pub(super) const PHOTOS_ERROR_DOMAIN: &str = "PHPhotosErrorDomain";
pub(super) const ACCESS_USER_DENIED: isize = 3311;

/// Registers all PhotoKit classes and missing methods on existing `PH*` classes.
pub fn register(_registry: &mut Registry) {
    changes::register();
    resources::register();
}
