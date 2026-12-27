//! `cblas` calls for 32-bit games.
//!
//! Used by `super::register`. Uses `super::call`, whose letters name each argument and result.
//!
//! Main parts, in order: `register` and its table, one line for each argument list.

use std::ffi::CStr;
use std::sync::atomic::{AtomicU32, Ordering};

use arm32_bridge::engine::runtime::{call_guest, mem, ArgSource, Args, Ret, Uc};

use super::super::register_all;
use super::call::{bridged, current_engine, host};

/// The 32-bit guest callback registered through `SetBLASParamErrorProc`.
static GUEST_ERROR_HOOK: AtomicU32 = AtomicU32::new(0);

/// Copies a host C string into `guest_buffer` at `offset` and returns its guest address and next offset.
fn write_guest_string(pointer: *const libc::c_char, guest_buffer: u32, offset: u32) -> (u32, u32) {
    if pointer.is_null() {
        return (0, offset);
    }
    let bytes = unsafe { CStr::from_ptr(pointer) }.to_bytes_with_nul();
    let address = guest_buffer + offset;
    mem().write_bytes(address, bytes);
    (address, offset + bytes.len() as u32)
}

/// Native trampoline registered with the 64-bit BLAS error hook so 32-bit guest callbacks run safely.
extern "C" fn guest_error_hook(
    function_name: *const libc::c_char,
    parameter_name: *const libc::c_char,
    parameter_position: *const i32,
    parameter_value: *const i32,
) {
    let hook = GUEST_ERROR_HOOK.load(Ordering::Relaxed);
    if hook == 0 {
        return;
    }
    let engine = current_engine();
    if engine.is_null() {
        crate::log!("BLAS: 32-bit error callback skipped outside active guest call");
        return;
    }
    let first_length = if function_name.is_null() {
        0
    } else {
        unsafe { CStr::from_ptr(function_name) }.to_bytes_with_nul().len() as u32
    };
    let second_length = if parameter_name.is_null() {
        0
    } else {
        unsafe { CStr::from_ptr(parameter_name) }.to_bytes_with_nul().len() as u32
    };
    let total = 8 + first_length + second_length;
    let buffer = super::super::super::alloc(total);
    if buffer == 0 {
        return;
    }
    let position = if parameter_position.is_null() {
        0
    } else {
        unsafe { *parameter_position }
    };
    let value = if parameter_value.is_null() {
        0
    } else {
        unsafe { *parameter_value }
    };
    mem().write_u32(buffer, position as u32);
    mem().write_u32(buffer + 4, value as u32);
    let (function_guest, next) = write_guest_string(function_name, buffer, 8);
    let (parameter_guest, _) = write_guest_string(parameter_name, buffer, next);
    let position_guest = if parameter_position.is_null() { 0 } else { buffer };
    let value_guest = if parameter_value.is_null() { 0 } else { buffer + 4 };
    let _ = call_guest(
        unsafe { &mut *engine },
        hook,
        &[function_guest, parameter_guest, position_guest, value_guest],
    );
    super::super::super::free(buffer);
}

/// Bridges `SetBLASParamErrorProc` so 32-bit guest function pointers are never invoked as 64-bit code.
fn set_error_hook(uc: &mut Uc, args: &mut Args) -> Ret {
    type SetHook = extern "C" fn(usize);
    let install = host!(uc, "SetBLASParamErrorProc", SetHook);
    let hook = args.u32();
    GUEST_ERROR_HOOK.store(hook, Ordering::Relaxed);
    install(if hook == 0 { 0 } else { guest_error_hook as usize });
    Ret::Void
}

/// Registers the BLAS calls.
pub(super) fn register() {
    register_all(bridged! {
        "idpi" 'v': "catlas_dset" "cblas_dscal" "cblas_zdscal";
        "idpidpi" 'v': "catlas_daxpby";
        "idpipi" 'v': "cblas_daxpy";
        "ifpi" 'v': "catlas_sset" "cblas_csscal" "cblas_sscal";
        "ifpifpi" 'v': "catlas_saxpby";
        "ifpipi" 'f': "cblas_sdsdot";
        "ifpipi" 'v': "cblas_saxpy";
        "iiidpip" 'v': "cblas_dspr" "cblas_zhpr";
        "iiidpipi" 'v': "cblas_dsyr" "cblas_zher";
        "iiidpipidpi" 'v': "cblas_dsymv";
        "iiidpipip" 'v': "cblas_dspr2";
        "iiidpipipi" 'v': "cblas_dger" "cblas_dsyr2";
        "iiidppidpi" 'v': "cblas_dspmv";
        "iiifpip" 'v': "cblas_chpr" "cblas_sspr";
        "iiifpipi" 'v': "cblas_cher" "cblas_ssyr";
        "iiifpipifpi" 'v': "cblas_ssymv";
        "iiifpipip" 'v': "cblas_sspr2";
        "iiifpipipi" 'v': "cblas_sger" "cblas_ssyr2";
        "iiifppifpi" 'v': "cblas_sspmv";
        "iiiidpipidpi" 'v': "cblas_dgemv" "cblas_dsbmv";
        "iiiifpipifpi" 'v': "cblas_sgemv" "cblas_ssbmv";
        "iiiiidpidpi" 'v': "cblas_dsyrk" "cblas_zherk";
        "iiiiidpipidpi" 'v': "cblas_dsymm" "cblas_dsyr2k";
        "iiiiifpifpi" 'v': "cblas_cherk" "cblas_ssyrk";
        "iiiiifpipifpi" 'v': "cblas_ssymm" "cblas_ssyr2k";
        "iiiiiidpipidpi" 'v': "cblas_dgbmv" "cblas_dgemm";
        "iiiiiifpipifpi" 'v': "cblas_sgbmv" "cblas_sgemm";
        "iiiiiiidpipi" 'v': "cblas_dtrmm" "cblas_dtrsm";
        "iiiiiiifpipi" 'v': "cblas_strmm" "cblas_strsm";
        "iiiiiiippipi" 'v': "cblas_ctrmm" "cblas_ctrsm" "cblas_ztrmm" "cblas_ztrsm";
        "iiiiiipipi" 'v': "cblas_ctbmv" "cblas_ctbsv" "cblas_dtbmv" "cblas_dtbsv" "cblas_stbmv" "cblas_stbsv"
            "cblas_ztbmv" "cblas_ztbsv";
        "iiiiiippipippi" 'v': "cblas_cgbmv" "cblas_cgemm" "cblas_zgbmv" "cblas_zgemm";
        "iiiiipipi" 'v': "cblas_ctrmv" "cblas_ctrsv" "cblas_dtrmv" "cblas_dtrsv" "cblas_strmv" "cblas_strsv"
            "cblas_ztrmv" "cblas_ztrsv";
        "iiiiippi" 'v': "cblas_ctpmv" "cblas_ctpsv" "cblas_dtpmv" "cblas_dtpsv" "cblas_stpmv" "cblas_stpsv"
            "cblas_ztpmv" "cblas_ztpsv";
        "iiiiippipidpi" 'v': "cblas_zher2k";
        "iiiiippipifpi" 'v': "cblas_cher2k";
        "iiiiippipippi" 'v': "cblas_chemm" "cblas_csymm" "cblas_csyr2k" "cblas_zhemm" "cblas_zsymm" "cblas_zsyr2k";
        "iiiiippippi" 'v': "cblas_csyrk" "cblas_zsyrk";
        "iiiippipippi" 'v': "cblas_cgemv" "cblas_chbmv" "cblas_zgemv" "cblas_zhbmv";
        "iiippipip" 'v': "cblas_chpr2" "cblas_zhpr2";
        "iiippipipi" 'v': "cblas_cgerc" "cblas_cgeru" "cblas_cher2" "cblas_zgerc" "cblas_zgeru" "cblas_zher2";
        "iiippipippi" 'v': "cblas_chemv" "cblas_zhemv";
        "iiipppippi" 'v': "cblas_chpmv" "cblas_zhpmv";
        "ipi" 'd': "cblas_dasum" "cblas_dnrm2" "cblas_dzasum" "cblas_dznrm2";
        "ipi" 'f': "cblas_sasum" "cblas_scasum" "cblas_scnrm2" "cblas_snrm2";
        "ipi" 'i': "cblas_icamax" "cblas_idamax" "cblas_isamax" "cblas_izamax";
        "ipipi" 'd': "cblas_ddot" "cblas_dsdot";
        "ipipi" 'f': "cblas_sdot";
        "ipipi" 'v': "cblas_ccopy" "cblas_cswap" "cblas_dcopy" "cblas_dswap" "cblas_scopy" "cblas_sswap"
            "cblas_zcopy" "cblas_zswap";
        "ipipidd" 'v': "cblas_drot" "cblas_zdrot";
        "ipipiff" 'v': "cblas_csrot" "cblas_srot";
        "ipipip" 'v': "cblas_cdotc_sub" "cblas_cdotu_sub" "cblas_drotm" "cblas_srotm" "cblas_zdotc_sub"
            "cblas_zdotu_sub";
        "ippi" 'v': "catlas_cset" "catlas_zset" "cblas_cscal" "cblas_zscal";
        "ippipi" 'v': "cblas_caxpy" "cblas_zaxpy";
        "ippippi" 'v': "catlas_caxpby" "catlas_zaxpby";
        "pppdp" 'v': "cblas_drotmg";
        "pppfp" 'v': "cblas_srotmg";
        "pppp" 'v': "cblas_crotg" "cblas_drotg" "cblas_srotg" "cblas_zrotg";
    });
    register_all(vec![("SetBLASParamErrorProc", set_error_hook)]);
}
