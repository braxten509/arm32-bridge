//! `LAPACK` routines for 32-bit games: every argument is an address.
//!
//! Used by `super::register`. Uses `super::call`, whose letters name each argument and result.
//!
//! Main parts, in order: `register` and its table, one line for each argument list.

use super::super::register_all;
use super::call::bridged;

/// Registers the LAPACK calls.
pub(super) fn register() {
    register_all(bridged! {
        "ppppp" 'i': "dpotrf" "dpotrf_" "dpotri" "dpotri_" "spotrf" "spotrf_" "spotri" "spotri_";
        "pppppp" 'i': "dgetrf" "dgetrf_" "sgetrf" "sgetrf_";
        "ppppppp" 'i': "dgetri" "dgetri_" "ilaenv" "ilaenv_" "sgetri" "sgetri_";
        "pppppppp" 'i': "dgeqrf" "dgeqrf_" "dgesv" "dgesv_" "dposv" "dposv_" "dpotrs" "dpotrs_" "dsytrf" "dsytrf_"
            "sgeqrf" "sgeqrf_" "sgesv" "sgesv_" "sposv" "sposv_" "spotrs" "spotrs_" "ssytrf" "ssytrf_";
        "ppppppppp" 'i': "dgetrs" "dgetrs_" "dorgqr" "dorgqr_" "dsyev" "dsyev_" "dsytrs" "dsytrs_" "sgetrs" "sgetrs_"
            "sorgqr" "sorgqr_" "ssyev" "ssyev_" "ssytrs" "ssytrs_";
        "pppppppppp" 'i': "dtrtrs" "dtrtrs_" "strtrs" "strtrs_";
        "ppppppppppp" 'i': "dgels" "dgels_" "dsyevd" "dsyevd_" "dsysv" "dsysv_" "sgels" "sgels_"
            "ssyevd" "ssyevd_" "ssysv" "ssysv_";
        "ppppppppppppp" 'i': "dormqr" "dormqr_" "sormqr" "sormqr_";
        "pppppppppppppp" 'i': "dgeev" "dgeev_" "dgesdd" "dgesdd_" "dgesvd" "dgesvd_" "sgeev" "sgeev_" "sgesdd"
            "sgesdd_" "sgesvd" "sgesvd_";
    });
}
