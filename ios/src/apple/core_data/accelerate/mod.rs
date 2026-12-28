//! Apple's `Accelerate` C functions: vForce, vDSP, BLAS, LAPACK, vImage and BNNS, written from the documentation.
//!
//! Used by `crate::apple::register` and bridged for 32-bit games by `iphone_32bit::apple::accelerate`.
//! Uses `crate::loader::symbols::Registry`.
//!
//! Main parts, in order: the registration macro, the topic modules (vector work, filters, transforms,
//! linear algebra, images, neural layers), and `register`.

/// Registers a function written over `f32` and `f64` under its float name and its double name (`…D`).
macro_rules! both {
    ($registry:expr, $($name:literal => $function:ident),* $(,)?) => {$(
        $registry.function($name, $function::<f32> as usize);
        $registry.function(concat!($name, "D"), $function::<f64> as usize);
    )*};
}

mod bidiagonal_steps;
mod bidiagonal_sweeps;
pub mod biquad;
mod blas_matrices;
mod blas_matrix_vector;
mod blas_numbers;
mod blas_vectors;
mod complex_vector;
mod discrete_fourier;
mod eigen;
mod eigen_general;
mod filters;
mod fourier;
mod fourier_batches;
mod fourier_calls;
mod hessenberg_steps;
pub mod image;
mod lapack_dense;
mod lapack_symmetric;
mod least_squares;
mod linear_solve;
mod matrix;
mod neural;
mod quadrature;
mod quadrature_adaptive;
mod quadrature_rules;
mod quadrature_rules_high;
mod reflections;
mod samples;
mod schur_vectors;
mod singular;
mod sparse;
mod symmetric_steps;
mod vector_arithmetic;
mod vector_clip;
mod vector_convert;
mod vector_force;
mod vector_generate;
mod vector_interpolate;
mod vector_ramps;
mod vector_reductions;

use crate::loader::symbols::Registry;

// What the 32-bit bridge needs to know about a setup before it can copy a list of addresses.
pub use biquad::bank_channels;
pub use image::table_channels;

/// Apple's `DSPSplitComplex`: separate arrays of real and imaginary floats.
pub type SplitComplex = samples::Split<f32>;

/// Registers every `Accelerate` function.
pub fn register(registry: &mut Registry) {
    vector_force::register(registry);
    vector_arithmetic::register(registry);
    vector_reductions::register(registry);
    vector_generate::register(registry);
    vector_ramps::register(registry);
    vector_interpolate::register(registry);
    vector_clip::register(registry);
    vector_convert::register(registry);
    complex_vector::register(registry);
    matrix::register(registry);
    filters::register(registry);
    biquad::register(registry);
    fourier_calls::register(registry);
    fourier_batches::register(registry);
    discrete_fourier::register(registry);
    blas_vectors::register(registry);
    blas_matrix_vector::register(registry);
    blas_matrices::register(registry);
    lapack_dense::register(registry);
    linear_solve::register(registry);
    lapack_symmetric::register(registry);
    least_squares::register(registry);
    eigen::register(registry);
    eigen_general::register(registry);
    singular::register(registry);
    sparse::register(registry);
    image::register(registry);
    neural::register(registry);
    quadrature::register(registry);
}
