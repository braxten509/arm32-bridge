//! `Accelerate` for 32-bit games: every `vDSP`, `vForce`, `cblas`, `LAPACK` and `vImage` call.
//!
//! Used by `apple::register`. Most calls only need their arguments moved, so they are lines of the
//! tables; the rest are written out in the bridge files. Uses `crate::loader::symbols` through `call`.
//!
//! Main parts, in order: the marshaller (`call`), the call tables, the hand bridges and `register`.

mod call;

mod blas_calls;
mod conversion_calls;
mod geometry_calls;
mod lapack_calls;
mod math_calls;
mod picture_calls;
mod signal_calls;
mod vector_calls;

mod buffer_bridges;
mod converter_bridges;
mod histogram_bridges;
mod picture_format;
mod plane_bridges;
mod resampling_bridges;
mod vector_bridges;

/// Registers every 32-bit `Accelerate` stand-in.
pub(super) fn register() {
    math_calls::register();
    vector_calls::register();
    signal_calls::register();
    blas_calls::register();
    lapack_calls::register();
    geometry_calls::register();
    conversion_calls::register();
    picture_calls::register();
    vector_bridges::register();
    buffer_bridges::register();
    plane_bridges::register();
    histogram_bridges::register();
    converter_bridges::register();
    resampling_bridges::register();
}
