//! Modern Metal features: descriptors, counters, capture, residency, function tables, I/O, and tensors.
//!
//! Used by `super::register`. Uses `super` (the classes it adds to), `super::super::metal_shaders`,
//! `shared`, `core_data` and `apple_objects::runtime`.
//!
//! Main parts, in order: the submodules, `register`, and the clock.

mod capture;
mod compression;
pub(super) mod counters;
pub(super) mod encoders;
mod function_tables;
pub(super) mod indirect;
pub(super) mod linking;
mod loading;
mod pools_and_extras;
mod rate_map;
pub(super) mod raytracing;
pub(super) mod reflection;
mod residency;
mod settings;
mod stitching;
mod strides;
mod tensors;
pub(super) mod waiting;

use crate::loader::symbols::Registry;

/// Registers everything here; the classes of the older parts of Metal must be there already.
pub(super) fn register(registry: &mut Registry) {
    settings::register();
    encoders::register();
    counters::register();
    residency::register();
    capture::register();
    rate_map::register();
    function_tables::register();
    linking::register();
    compression::register(registry);
    loading::register();
    tensors::register();
    strides::register();
    indirect::register();
    reflection::register();
    raytracing::register();
    pools_and_extras::register();
}

/// The time on the clock that both the processor's and the chip's timestamps come from.
pub(super) fn nanoseconds_now() -> u64 {
    let mut time = libc::timespec { tv_sec: 0, tv_nsec: 0 };
    // SAFETY: the clock is one every system here has, and the place is valid.
    unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut time) };
    (time.tv_sec as u64).saturating_mul(1_000_000_000) + time.tv_nsec as u64
}
