//! C-layout structures, constants, and attribute helpers for Accelerate's Sparse Solvers.
//!
//! Used by all submodules of `sparse`. Uses `super::super::samples::Real`.
//!
//! Main parts, in order: status and enum constants, C-ABI structures matching `Solve.h`,
//! internal dense matrix helpers, and `_SparseTrap` plus complex-attribute converters.

use std::ptr;

use super::super::samples::Real;

/// Factorization status codes matching `SparseStatus_t`.
pub const STATUS_OK: i32 = 0;
pub const STATUS_FACTORIZATION_FAILED: i32 = -1;
pub const STATUS_MATRIX_IS_SINGULAR: i32 = -2;
pub const STATUS_INTERNAL_ERROR: i32 = -3;
pub const STATUS_PARAMETER_ERROR: i32 = -4;
pub const STATUS_RELEASED: i32 = -i32::MAX;

/// Matrix kinds matching `SparseKind_t`.
pub const KIND_ORDINARY: u32 = 0;
pub const KIND_TRIANGULAR: u32 = 1;
pub const KIND_UNIT_TRIANGULAR: u32 = 2;
pub const KIND_SYMMETRIC: u32 = 3;
pub const KIND_HERMITIAN: u32 = 7;

/// Triangle flags matching `SparseTriangle_t`.
pub const TRIANGLE_UPPER: u32 = 0;
pub const TRIANGLE_LOWER: u32 = 1;

/// Factorization algorithms matching `SparseFactorization_t`.
pub const FACTOR_CHOLESKY: u8 = 0;
pub const FACTOR_LDLT: u8 = 1;
pub const FACTOR_LDLT_UNPIVOTED: u8 = 2;
pub const FACTOR_LDLT_SBK: u8 = 3;
pub const FACTOR_LDLT_TPP: u8 = 4;
pub const FACTOR_QR: u8 = 40;
pub const FACTOR_CHOLESKY_ATA: u8 = 41;
pub const FACTOR_LU: u8 = 80;
pub const FACTOR_LU_UNPIVOTED: u8 = 81;
pub const FACTOR_LU_SPP: u8 = 82;
pub const FACTOR_LU_TPP: u8 = 83;

/// Ordering algorithms matching `SparseOrder_t`.
pub const ORDER_USER: u8 = 1;

/// Scaling algorithms matching `SparseScaling_t`.
pub const SCALING_DEFAULT: u8 = 0;
pub const SCALING_USER: u8 = 1;
pub const SCALING_EQUILIBRATION_INF: u8 = 2;

/// Subfactor kinds matching `SparseSubfactor_t`.
pub const SUBFACTOR_PERMUTATION: u8 = 1;
pub const SUBFACTOR_SCALING: u8 = 2;
pub const SUBFACTOR_LOWER: u8 = 3;
pub const SUBFACTOR_DIAGONAL: u8 = 4;
pub const SUBFACTOR_HALF_SYMMETRIC: u8 = 5;
pub const SUBFACTOR_ORTHOGONAL: u8 = 6;
pub const SUBFACTOR_UPPER: u8 = 7;
pub const SUBFACTOR_HALF_QR: u8 = 8;
pub const SUBFACTOR_ROW_SCALING: u8 = 9;
pub const SUBFACTOR_COLUMN_SCALING: u8 = 10;

/// Preconditioner kinds matching `SparsePreconditioner_t`.
pub const PRECONDITIONER_NONE: i32 = 0;
pub const PRECONDITIONER_DIAGONAL: i32 = 2;
pub const PRECONDITIONER_DIAG_SCALING: i32 = 3;

/// Iterative solver exit statuses matching `SparseIterativeStatus_t`.
pub const ITERATIVE_CONVERGED: i32 = 0;
pub const ITERATIVE_MAX_ITERATIONS: i32 = 1;
pub const ITERATIVE_PARAMETER_ERROR: i32 = -1;
pub const ITERATIVE_ILL_CONDITIONED: i32 = -2;

/// Iterative method tags matching `_SparseIterativeMethod`.
pub const METHOD_CG: i32 = 0;
pub const METHOD_GMRES: i32 = 1;
pub const METHOD_LSMR: i32 = 2;

/// LSMR convergence tests matching `SparseLSMRConvergenceTest_t`.
pub const LSMR_TEST_FONG_SAUNDERS: i32 = 1;

/// CBLAS transpose constants.
pub const CBLAS_NO_TRANS: i32 = 111;
pub const CBLAS_TRANS: i32 = 112;

/// Minimum reported byte size for workspaces and factor buffers.
pub const MINIMUM_BUFFER_BYTES: usize = 64;

/// `_allocatedBySparse` in `SparseAttributes_t`: `SparseCleanup` frees the arrays of such a matrix.
pub const ALLOCATED_BY_SPARSE: u32 = 1 << 15;

/// Bitfield matching `SparseAttributes_t` (4 bytes on ARM64).
#[repr(C)]
#[derive(Clone, Copy, Default, Debug)]
pub struct SparseAttributes {
    pub bits: u32,
}

impl SparseAttributes {
    /// Whether the matrix is implicitly transposed.
    pub fn transposed(self) -> bool {
        (self.bits & 1) != 0
    }

    /// Which triangle is stored (`TRIANGLE_UPPER` or `TRIANGLE_LOWER`).
    pub fn triangle(self) -> u32 {
        (self.bits >> 1) & 1
    }

    /// The matrix kind (`KIND_ORDINARY`, `KIND_TRIANGULAR`, `KIND_UNIT_TRIANGULAR`, `KIND_SYMMETRIC`).
    pub fn kind(self) -> u32 {
        (self.bits >> 2) & 3
    }

    /// Builds attributes with the given transpose flag, triangle, and kind.
    pub fn build(transposed: bool, triangle: u32, kind: u32, allocated_by_sparse: bool) -> Self {
        let mut bits = (transposed as u32) | ((triangle & 1) << 1) | ((kind & 3) << 2);
        if allocated_by_sparse {
            bits |= ALLOCATED_BY_SPARSE;
        }
        Self { bits }
    }
}

/// Bitfield matching `SparseAttributesComplex_t` (4 bytes on ARM64).
#[repr(C)]
#[derive(Clone, Copy, Default, Debug)]
pub struct SparseAttributesComplex {
    pub bits: u32,
}

/// C-ABI `SparseMatrixStructure`.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct SparseMatrixStructure {
    pub row_count: i32,
    pub column_count: i32,
    pub column_starts: *mut isize,
    pub row_indices: *mut i32,
    pub attributes: SparseAttributes,
    pub block_size: u8,
}

/// C-ABI `SparseMatrixStructureComplex`.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct SparseMatrixStructureComplex {
    pub row_count: i32,
    pub column_count: i32,
    pub column_starts: *mut isize,
    pub row_indices: *mut i32,
    pub attributes: SparseAttributesComplex,
    pub block_size: u8,
}

/// C-ABI `SparseMatrix_Double` or `SparseMatrix_Float`.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct SparseMatrix<Number: Real> {
    pub structure: SparseMatrixStructure,
    pub data: *mut Number,
}

/// C-ABI `DenseMatrix_Double` or `DenseMatrix_Float`.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct DenseMatrix<Number: Real> {
    pub row_count: i32,
    pub column_count: i32,
    pub column_stride: i32,
    pub attributes: SparseAttributes,
    pub data: *mut Number,
}

/// C-ABI `SparseSymbolicFactorOptions`.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct SparseSymbolicFactorOptions {
    pub control: u32,
    pub order_method: u8,
    pub order: *mut i32,
    pub ignore_rows_and_columns: *mut i32,
    pub allocate: Option<extern "C" fn(usize) -> *mut u8>,
    pub deallocate: Option<extern "C" fn(*mut u8)>,
    pub report_error: Option<extern "C" fn(*const i8)>,
}

unsafe impl Send for SparseSymbolicFactorOptions {}
unsafe impl Sync for SparseSymbolicFactorOptions {}

impl Default for SparseSymbolicFactorOptions {
    fn default() -> Self {
        Self {
            control: 0,
            order_method: 0,
            order: ptr::null_mut(),
            ignore_rows_and_columns: ptr::null_mut(),
            allocate: Some(system_allocate),
            deallocate: Some(system_deallocate),
            report_error: None,
        }
    }
}

impl SparseSymbolicFactorOptions {
    /// Fills null allocator callbacks with system `malloc` and `free`.
    pub fn normalized(mut self) -> Self {
        if self.allocate.is_none() {
            self.allocate = Some(system_allocate);
        }
        if self.deallocate.is_none() {
            self.deallocate = Some(system_deallocate);
        }
        self
    }
}

/// C-ABI `SparseNumericFactorOptions`.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct SparseNumericFactorOptions {
    pub control: u32,
    pub scaling_method: u8,
    pub scaling: *mut u8,
    pub pivot_tolerance: f64,
    pub zero_tolerance: f64,
}

unsafe impl Send for SparseNumericFactorOptions {}
unsafe impl Sync for SparseNumericFactorOptions {}

impl Default for SparseNumericFactorOptions {
    fn default() -> Self {
        Self {
            control: 0,
            scaling_method: SCALING_DEFAULT,
            scaling: ptr::null_mut(),
            pivot_tolerance: 0.01,
            zero_tolerance: 1e-4 * f64::EPSILON,
        }
    }
}

/// C-ABI `SparseOpaqueSymbolicFactorization`.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct SparseOpaqueSymbolicFactorization {
    pub status: i32,
    pub row_count: i32,
    pub column_count: i32,
    pub attributes: SparseAttributes,
    pub block_size: u8,
    pub factor_type: u8,
    pub factorization: *mut u8,
    pub workspace_size_float: usize,
    pub workspace_size_double: usize,
    pub factor_size_float: usize,
    pub factor_size_double: usize,
}

impl SparseOpaqueSymbolicFactorization {
    /// Empty failed symbolic factorization with the given status.
    pub fn failed(status: i32) -> Self {
        Self {
            status,
            row_count: 0,
            column_count: 0,
            attributes: SparseAttributes::default(),
            block_size: 0,
            factor_type: 0,
            factorization: ptr::null_mut(),
            workspace_size_float: 0,
            workspace_size_double: 0,
            factor_size_float: 0,
            factor_size_double: 0,
        }
    }
}

/// C-ABI `SparseOpaqueFactorization_Double` or `SparseOpaqueFactorization_Float`.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct SparseOpaqueFactorization {
    pub status: i32,
    pub attributes: SparseAttributes,
    pub symbolic_factorization: SparseOpaqueSymbolicFactorization,
    pub user_factor_storage: bool,
    pub numeric_factorization: *mut u8,
    pub solve_workspace_required_static: usize,
    pub solve_workspace_required_per_rhs: usize,
}

impl SparseOpaqueFactorization {
    /// Empty failed numeric factorization with the given status.
    pub fn failed(status: i32) -> Self {
        Self {
            status,
            attributes: SparseAttributes::default(),
            symbolic_factorization: SparseOpaqueSymbolicFactorization::failed(status),
            user_factor_storage: false,
            numeric_factorization: ptr::null_mut(),
            solve_workspace_required_static: 0,
            solve_workspace_required_per_rhs: 0,
        }
    }
}

/// C-ABI `SparseOpaqueSubfactor_Double` or `SparseOpaqueSubfactor_Float`.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct SparseOpaqueSubfactor {
    pub attributes: SparseAttributes,
    pub contents: u8,
    pub factor: SparseOpaqueFactorization,
    pub workspace_required_static: usize,
    pub workspace_required_per_rhs: usize,
}

/// C-ABI `SparseOpaquePreconditioner_Double` or `SparseOpaquePreconditioner_Float`.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct SparseOpaquePreconditioner<Number: Real> {
    pub kind: i32,
    pub memory: *mut u8,
    pub apply: Option<extern "C" fn(*mut u8, i32, DenseMatrix<Number>, DenseMatrix<Number>)>,
}

/// C-ABI `SparseCGOptions`.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct SparseConjugateGradientOptions {
    pub report_error: Option<extern "C" fn(*const i8)>,
    pub max_iterations: i32,
    pub absolute_tolerance: f64,
    pub relative_tolerance: f64,
    pub report_status: Option<extern "C" fn(*const i8)>,
}

/// C-ABI `SparseGMRESOptions`.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct SparseGmresOptions {
    pub report_error: Option<extern "C" fn(*const i8)>,
    pub variant: u8,
    pub vector_count: i32,
    pub max_iterations: i32,
    pub absolute_tolerance: f64,
    pub relative_tolerance: f64,
    pub report_status: Option<extern "C" fn(*const i8)>,
}

/// C-ABI `SparseLSMROptions`.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct SparseLsmrOptions {
    pub report_error: Option<extern "C" fn(*const i8)>,
    pub damping: f64,
    pub vector_count: i32,
    pub convergence_test: i32,
    pub absolute_tolerance: f64,
    pub relative_tolerance: f64,
    pub right_tolerance: f64,
    pub condition_limit: f64,
    pub max_iterations: i32,
    pub report_status: Option<extern "C" fn(*const i8)>,
}

/// C-ABI `SparseIterativeMethod`.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct SparseIterativeMethod {
    pub method: i32,
    pub padding: [u8; 256],
}

/// System `malloc` wrapper matching Apple's default callback signature.
pub extern "C" fn system_allocate(size: usize) -> *mut u8 {
    unsafe { libc::malloc(size.max(1)) as *mut u8 }
}

/// System `free` wrapper matching Apple's default callback signature.
pub extern "C" fn system_deallocate(memory: *mut u8) {
    if !memory.is_null() {
        unsafe { libc::free(memory as *mut libc::c_void) };
    }
}

/// Trap invoked by `SPARSE_PARAMETER_CHECK` when no error callback is installed.
pub extern "C" fn sparse_trap() {
    unsafe { libc::abort() };
}

/// Converts a complex sparse kind back to a real sparse kind.
pub extern "C" fn from_kind_complex(kind: u32) -> u32 {
    if kind == KIND_HERMITIAN {
        KIND_SYMMETRIC
    } else {
        kind & 3
    }
}

/// Converts a real sparse kind to a complex sparse kind.
pub extern "C" fn to_kind_complex(kind: u32) -> u32 {
    kind & 7
}

/// Converts `SparseAttributesComplex_t` to `SparseAttributes_t`.
pub extern "C" fn from_attribute_complex(attributes: SparseAttributesComplex) -> SparseAttributes {
    let transposed = (attributes.bits & 1) != 0;
    let triangle = (attributes.bits >> 1) & 1;
    let kind = from_kind_complex((attributes.bits >> 2) & 7);
    let allocated = ((attributes.bits >> 15) & 1) != 0;
    SparseAttributes::build(transposed, triangle, kind, allocated)
}

/// Converts `SparseAttributes_t` to `SparseAttributesComplex_t`.
pub extern "C" fn to_attribute_complex(attributes: SparseAttributes) -> SparseAttributesComplex {
    let mut bits = (attributes.bits & 3) | ((attributes.kind() & 7) << 2);
    if (attributes.bits & (1 << 15)) != 0 {
        bits |= 1 << 15;
    }
    SparseAttributesComplex { bits }
}

/// Converts `SparseMatrixStructureComplex` to `SparseMatrixStructure`.
pub extern "C" fn from_structure_complex(structure: SparseMatrixStructureComplex) -> SparseMatrixStructure {
    SparseMatrixStructure {
        row_count: structure.row_count,
        column_count: structure.column_count,
        column_starts: structure.column_starts,
        row_indices: structure.row_indices,
        attributes: from_attribute_complex(structure.attributes),
        block_size: structure.block_size,
    }
}

/// Converts `SparseMatrixStructure` to `SparseMatrixStructureComplex`.
pub extern "C" fn to_structure_complex(structure: SparseMatrixStructure) -> SparseMatrixStructureComplex {
    SparseMatrixStructureComplex {
        row_count: structure.row_count,
        column_count: structure.column_count,
        column_starts: structure.column_starts,
        row_indices: structure.row_indices,
        attributes: to_attribute_complex(structure.attributes),
        block_size: structure.block_size,
    }
}
