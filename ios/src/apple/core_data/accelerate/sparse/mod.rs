//! Accelerate Sparse Solvers (`Solve.h`) and Sparse BLAS (`Sparse/BLAS/BLAS.h`) registration.
//!
//! Used by `super::register`. Uses `convert`, `factor` (with `dense_factors`), `solve`, `subfactors`,
//! `iterative`, `gmres`, `lsmr`, `opaque_blas`, `types`, and `crate::loader::symbols::Registry`.
//!
//! Main parts, in order: submodule declarations and `register`, which binds every exported
//! Double, Float, symbolic, and opaque Sparse BLAS symbol.

mod convert;
mod dense_factors;
mod factor;
mod gmres;
mod iterative;
mod lsmr;
mod opaque_blas;
mod solve;
mod subfactors;
mod types;

use crate::loader::symbols::Registry;

/// Registers all Accelerate Sparse Solvers and Sparse BLAS functions.
pub fn register(registry: &mut Registry) {
    // Precision-independent symbolic and helper routines from SolveImplementation.h.
    registry.function(
        "_SparseSymbolicFactorSymmetric",
        factor::symbolic_factor_symmetric as usize,
    );
    registry.function("_SparseSymbolicFactorQR", factor::symbolic_factor_qr as usize);
    registry.function("_SparseSymbolicFactorLU", factor::symbolic_factor_lu as usize);
    registry.function("_SparseRetainSymbolic", factor::retain_symbolic as usize);
    registry.function("_SparseDestroyOpaqueSymbolic", factor::destroy_symbolic as usize);
    registry.function(
        "_SparseGetOptionsFromSymbolicFactor",
        factor::options_from_symbolic as usize,
    );
    registry.function("_SparseTrap", types::sparse_trap as usize);
    registry.function("_SparseFromKindComplex", types::from_kind_complex as usize);
    registry.function("_SparseToKindComplex", types::to_kind_complex as usize);
    registry.function("_SparseFromAttributeComplex", types::from_attribute_complex as usize);
    registry.function("_SparseToAttributeComplex", types::to_attribute_complex as usize);
    registry.function("_SparseFromStructureComplex", types::from_structure_complex as usize);
    registry.function("_SparseToStructureComplex", types::to_structure_complex as usize);

    // Typed Solve.h routines for Double and Float.
    macro_rules! register_typed {
        ($suffix:literal, $number:ty) => {
            registry.function(
                concat!("_SparseConvertFromCoordinate_", $suffix),
                convert::convert_from_coordinate::<$number> as usize,
            );
            registry.function(
                concat!("_SparseConvertFromOpaque_", $suffix),
                opaque_blas::convert_from_opaque::<$number> as usize,
            );
            registry.function(
                concat!("_SparseSpMV_", $suffix),
                convert::sparse_multiply::<$number> as usize,
            );
            registry.function(
                concat!("_SparseNumericFactorSymmetric_", $suffix),
                factor::numeric_factor::<$number> as usize,
            );
            registry.function(
                concat!("_SparseNumericFactorQR_", $suffix),
                factor::numeric_factor::<$number> as usize,
            );
            registry.function(
                concat!("_SparseNumericFactorLU_", $suffix),
                factor::numeric_factor::<$number> as usize,
            );
            registry.function(
                concat!("_SparseFactorSymmetric_", $suffix),
                factor::combined_factor::<$number> as usize,
            );
            registry.function(
                concat!("_SparseFactorQR_", $suffix),
                factor::combined_factor::<$number> as usize,
            );
            registry.function(
                concat!("_SparseFactorLU_", $suffix),
                factor::combined_factor::<$number> as usize,
            );
            registry.function(
                concat!("_SparseRefactorSymmetric_", $suffix),
                factor::refactor::<$number> as usize,
            );
            registry.function(
                concat!("_SparseRefactorQR_", $suffix),
                factor::refactor::<$number> as usize,
            );
            registry.function(
                concat!("_SparseRefactorLU_", $suffix),
                factor::refactor::<$number> as usize,
            );
            registry.function(
                concat!("_SparseUpdatePartialRefactorLU_", $suffix),
                factor::update_partial_refactor_lu::<$number> as usize,
            );
            registry.function(
                concat!("_SparseMultiplySubfactor_", $suffix),
                subfactors::multiply_subfactor::<$number> as usize,
            );
            registry.function(
                concat!("_SparseSolveSubfactor_", $suffix),
                subfactors::solve_subfactor::<$number> as usize,
            );
            registry.function(
                concat!("_SparseSolveOpaque_", $suffix),
                solve::solve_opaque::<$number> as usize,
            );
            registry.function(
                concat!("_SparseDestroyOpaqueNumeric_", $suffix),
                factor::destroy_numeric as usize,
            );
            registry.function(
                concat!("_SparseRetainNumeric_", $suffix),
                factor::retain_numeric as usize,
            );
            registry.function(
                concat!("_SparseGetOptionsFromNumericFactor_", $suffix),
                factor::options_from_numeric as usize,
            );
            registry.function(
                concat!("_SparseGetWorkspaceRequired_", $suffix),
                subfactors::workspace_required::<$number> as usize,
            );
            registry.function(
                concat!("_SparseGetIterativeStateSize_", $suffix),
                iterative::iterative_state_size::<$number> as usize,
            );
            registry.function(
                concat!("_SparseCGIterate_", $suffix),
                iterative::cg_iterate::<$number> as usize,
            );
            registry.function(
                concat!("_SparseCGSolve_", $suffix),
                iterative::cg_solve::<$number> as usize,
            );
            registry.function(
                concat!("_SparseGMRESIterate_", $suffix),
                gmres::gmres_iterate::<$number> as usize,
            );
            registry.function(
                concat!("_SparseGMRESSolve_", $suffix),
                gmres::gmres_solve::<$number> as usize,
            );
            registry.function(
                concat!("_SparseLSMRIterate_", $suffix),
                lsmr::lsmr_iterate::<$number> as usize,
            );
            registry.function(
                concat!("_SparseLSMRSolve_", $suffix),
                lsmr::lsmr_solve::<$number> as usize,
            );
            registry.function(
                concat!("_SparseCreatePreconditioner_", $suffix),
                iterative::create_preconditioner::<$number> as usize,
            );
            registry.function(
                concat!("_SparseReleaseOpaquePreconditioner_", $suffix),
                iterative::release_preconditioner::<$number> as usize,
            );
        };
    }
    register_typed!("Double", f64);
    register_typed!("Float", f32);

    // Old-style opaque Sparse BLAS routines (`sparse_*`).
    registry.function("sparse_matrix_destroy", opaque_blas::matrix_destroy as usize);
    registry.function("sparse_commit", opaque_blas::commit as usize);
    registry.function(
        "sparse_get_matrix_number_of_rows",
        opaque_blas::matrix_number_of_rows as usize,
    );
    registry.function(
        "sparse_get_matrix_number_of_columns",
        opaque_blas::matrix_number_of_columns as usize,
    );
    registry.function("sparse_get_matrix_property", opaque_blas::get_matrix_property as usize);
    registry.function("sparse_set_matrix_property", opaque_blas::set_matrix_property as usize);
    registry.function(
        "sparse_get_block_dimension_for_row",
        opaque_blas::block_dimension as usize,
    );
    registry.function(
        "sparse_get_block_dimension_for_col",
        opaque_blas::block_dimension as usize,
    );

    macro_rules! register_opaque_blas {
        ($suffix:literal, $number:ty) => {
            registry.function(
                concat!("sparse_matrix_create_", $suffix),
                opaque_blas::matrix_create as usize,
            );
            registry.function(
                concat!("sparse_matrix_block_create_", $suffix),
                opaque_blas::matrix_block_create as usize,
            );
            registry.function(
                concat!("sparse_insert_entry_", $suffix),
                opaque_blas::insert_entry::<$number> as usize,
            );
            registry.function(
                concat!("sparse_insert_entries_", $suffix),
                opaque_blas::insert_entries::<$number> as usize,
            );
            registry.function(
                concat!("sparse_insert_row_", $suffix),
                opaque_blas::insert_row::<$number> as usize,
            );
            registry.function(
                concat!("sparse_insert_col_", $suffix),
                opaque_blas::insert_column::<$number> as usize,
            );
            registry.function(
                concat!("sparse_insert_block_", $suffix),
                opaque_blas::insert_block::<$number> as usize,
            );
            registry.function(
                concat!("sparse_extract_sparse_row_", $suffix),
                opaque_blas::extract_sparse_row::<$number> as usize,
            );
            registry.function(
                concat!("sparse_extract_sparse_column_", $suffix),
                opaque_blas::extract_sparse_column::<$number> as usize,
            );
            registry.function(
                concat!("sparse_matrix_vector_product_dense_", $suffix),
                opaque_blas::matrix_vector_product_dense::<$number> as usize,
            );
            registry.function(
                concat!("sparse_matrix_product_dense_", $suffix),
                opaque_blas::matrix_product_dense::<$number> as usize,
            );
            registry.function(
                concat!("sparse_matrix_triangular_solve_dense_", $suffix),
                opaque_blas::matrix_triangular_solve_dense::<$number> as usize,
            );
            registry.function(
                concat!("sparse_vector_triangular_solve_dense_", $suffix),
                opaque_blas::vector_triangular_solve_dense::<$number> as usize,
            );
            registry.function(
                concat!("sparse_matrix_trace_", $suffix),
                opaque_blas::matrix_trace::<$number> as usize,
            );
            registry.function(
                concat!("sparse_matrix_norm_", $suffix),
                opaque_blas::matrix_norm::<$number> as usize,
            );
            registry.function(
                concat!("sparse_elementwise_norm_", $suffix),
                opaque_blas::matrix_norm::<$number> as usize,
            );
            registry.function(
                concat!("sparse_vector_norm_", $suffix),
                opaque_blas::vector_norm_sparse::<$number> as usize,
            );
            registry.function(
                concat!("sparse_inner_product_dense_", $suffix),
                opaque_blas::inner_product_dense::<$number> as usize,
            );
            registry.function(
                concat!("sparse_vector_add_with_scale_", $suffix),
                opaque_blas::vector_add_with_scale::<$number> as usize,
            );
        };
    }
    register_opaque_blas!("double", f64);
    register_opaque_blas!("float", f32);
}
