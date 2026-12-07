//! 32-bit `Accelerate` (`vDSP` and `cblas`) C bindings forwarding to the 64-bit host routines.
//!
//! Used by `apple::register`. Bridges single-precision `vDSP_*` vector/matrix/FFT functions and
//! `cblas_s*` linear algebra functions, translating 32-bit `DSPSplitComplex` pointer pairs to
//! 64-bit `SplitComplex` structs for `vDSP_ctoz`, `vDSP_ztoc`, and `vDSP_fft_zrip`.
//!
//! Uses `arm32_bridge::{engine::runtime, handler}`, `crate::apple::core_data::accelerate`,
//! and `super::{handle_to_host, host_fn, host_functions, register_all}`.
//!
//! Main parts, in order: `register` (`host_functions!` table plus split-complex adapters) and
//! the `read_split_complex` guest layout helper.

use arm32_bridge::engine::runtime::{mem, ArgSource, Ret};
use arm32_bridge::handler;

use crate::apple::core_data::accelerate::SplitComplex;

use super::{handle_to_host, host_fn, host_functions, register_all, Handle, Long, Ptr, Word, F32, I32};

const WORD_BYTES: u32 = 4;

/// Registers 32-bit `vDSP_*` and `cblas_*` stand-in functions.
pub fn register() {
    register_all(host_functions! {
        "vDSP_vadd" => fn(first: Ptr, first_stride: Long, second: Ptr, second_stride: Long, output: Ptr, output_stride: Long, count: Word);
        "vDSP_vsub" => fn(subtracted: Ptr, subtracted_stride: Long, minuend: Ptr, minuend_stride: Long, output: Ptr, output_stride: Long, count: Word);
        "vDSP_vmul" => fn(first: Ptr, first_stride: Long, second: Ptr, second_stride: Long, output: Ptr, output_stride: Long, count: Word);
        "vDSP_vdiv" => fn(divisor: Ptr, divisor_stride: Long, dividend: Ptr, dividend_stride: Long, output: Ptr, output_stride: Long, count: Word);
        "vDSP_vsmul" => fn(input: Ptr, input_stride: Long, scalar: Ptr, output: Ptr, output_stride: Long, count: Word);
        "vDSP_vsadd" => fn(input: Ptr, input_stride: Long, scalar: Ptr, output: Ptr, output_stride: Long, count: Word);
        "vDSP_vma" => fn(first: Ptr, first_stride: Long, second: Ptr, second_stride: Long, added: Ptr, added_stride: Long, output: Ptr, output_stride: Long, count: Word);
        "vDSP_vsma" => fn(input: Ptr, input_stride: Long, scalar: Ptr, added: Ptr, added_stride: Long, output: Ptr, output_stride: Long, count: Word);
        "vDSP_dotpr" => fn(first: Ptr, first_stride: Long, second: Ptr, second_stride: Long, output: Ptr, count: Word);
        "vDSP_vclr" => fn(output: Ptr, output_stride: Long, count: Word);
        "vDSP_vfill" => fn(scalar: Ptr, output: Ptr, output_stride: Long, count: Word);
        "vDSP_vclip" => fn(input: Ptr, input_stride: Long, low: Ptr, high: Ptr, output: Ptr, output_stride: Long, count: Word);
        "vDSP_vmax" => fn(first: Ptr, first_stride: Long, second: Ptr, second_stride: Long, output: Ptr, output_stride: Long, count: Word);
        "vDSP_vmin" => fn(first: Ptr, first_stride: Long, second: Ptr, second_stride: Long, output: Ptr, output_stride: Long, count: Word);
        "vDSP_maxv" => fn(input: Ptr, input_stride: Long, output: Ptr, count: Word);
        "vDSP_minv" => fn(input: Ptr, input_stride: Long, output: Ptr, count: Word);
        "vDSP_meanv" => fn(input: Ptr, input_stride: Long, output: Ptr, count: Word);
        "vDSP_sve" => fn(input: Ptr, input_stride: Long, output: Ptr, count: Word);
        "vDSP_svesq" => fn(input: Ptr, input_stride: Long, output: Ptr, count: Word);
        "vDSP_vabs" => fn(input: Ptr, input_stride: Long, output: Ptr, output_stride: Long, count: Word);
        "vDSP_vneg" => fn(input: Ptr, input_stride: Long, output: Ptr, output_stride: Long, count: Word);
        "vDSP_vsq" => fn(input: Ptr, input_stride: Long, output: Ptr, output_stride: Long, count: Word);
        "vDSP_vflt16" => fn(input: Ptr, input_stride: Long, output: Ptr, output_stride: Long, count: Word);
        "vDSP_vfix16" => fn(input: Ptr, input_stride: Long, output: Ptr, output_stride: Long, count: Word);
        "vDSP_vflt32" => fn(input: Ptr, input_stride: Long, output: Ptr, output_stride: Long, count: Word);
        "vDSP_vfix32" => fn(input: Ptr, input_stride: Long, output: Ptr, output_stride: Long, count: Word);
        "vDSP_mmul" => fn(left: Ptr, left_stride: Long, right: Ptr, right_stride: Long, output: Ptr, output_stride: Long, rows: Word, columns: Word, inner: Word);
        "vDSP_mtrans" => fn(input: Ptr, input_stride: Long, output: Ptr, output_stride: Long, rows: Word, columns: Word);
        "vDSP_create_fftsetup" => fn(log2n: Word, radix: I32) -> Handle;
        "vDSP_destroy_fftsetup" => fn(setup: Handle);
        "cblas_sgemm" => fn(order: I32, first_transpose: I32, second_transpose: I32, rows: I32, columns: I32, inner: I32, alpha: F32, first_matrix: Ptr, first_leading: I32, second_matrix: Ptr, second_leading: I32, beta: F32, output_matrix: Ptr, output_leading: I32);
        "cblas_sgemv" => fn(order: I32, transpose: I32, rows: I32, columns: I32, alpha: F32, matrix: Ptr, leading: I32, input_vector: Ptr, input_step: I32, beta: F32, output_vector: Ptr, output_step: I32);
        "cblas_sdot" => fn(count: I32, first: Ptr, step_first: I32, second: Ptr, step_second: I32) -> F32;
        "cblas_saxpy" => fn(count: I32, alpha: F32, source: Ptr, step_source: I32, target: Ptr, step_target: I32);
        "cblas_sscal" => fn(count: I32, alpha: F32, target: Ptr, step_target: I32);
        "cblas_snrm2" => fn(count: I32, input: Ptr, step: I32) -> F32;
        "cblas_scopy" => fn(count: I32, source: Ptr, step_source: I32, target: Ptr, step_target: I32);
    });

    super::super::function(
        "vDSP_ctoz",
        handler!(|uc, args| {
            let (interleaved, interleaved_stride, split_guest, split_stride, count) = (
                args.u32(),
                args.i32() as isize,
                args.u32(),
                args.i32() as isize,
                args.u32() as usize,
            );
            type Ctoz = unsafe extern "C" fn(*const u8, isize, *const SplitComplex, isize, usize);
            let Some(function) = host_fn!("vDSP_ctoz": Ctoz) else {
                return super::no_host_function(uc, "vDSP_ctoz");
            };
            if let Some(split) = read_split_complex(split_guest) {
                unsafe {
                    function(
                        mem().host_or_null(interleaved),
                        interleaved_stride,
                        &split,
                        split_stride,
                        count,
                    )
                };
            }
            Ret::Void
        })
        .unwrap(),
    );
    super::super::function(
        "vDSP_ztoc",
        handler!(|uc, args| {
            let (split_guest, split_stride, interleaved, interleaved_stride, count) = (
                args.u32(),
                args.i32() as isize,
                args.u32(),
                args.i32() as isize,
                args.u32() as usize,
            );
            type Ztoc = unsafe extern "C" fn(*const SplitComplex, isize, *mut u8, isize, usize);
            let Some(function) = host_fn!("vDSP_ztoc": Ztoc) else {
                return super::no_host_function(uc, "vDSP_ztoc");
            };
            if let Some(split) = read_split_complex(split_guest) {
                unsafe {
                    function(
                        &split,
                        split_stride,
                        mem().host_or_null(interleaved),
                        interleaved_stride,
                        count,
                    )
                };
            }
            Ret::Void
        })
        .unwrap(),
    );
    super::super::function(
        "vDSP_fft_zrip",
        handler!(|uc, args| {
            let (setup, split_guest, stride, log2n, direction) = (
                handle_to_host(args.u32()),
                args.u32(),
                args.i32() as isize,
                args.u32() as usize,
                args.i32(),
            );
            type Fft = unsafe extern "C" fn(usize, *const SplitComplex, isize, usize, i32);
            let Some(function) = host_fn!("vDSP_fft_zrip": Fft) else {
                return super::no_host_function(uc, "vDSP_fft_zrip");
            };
            if let Some(split) = read_split_complex(split_guest) {
                unsafe { function(setup, &split, stride, log2n, direction) };
            }
            Ret::Void
        })
        .unwrap(),
    );
}

fn read_split_complex(guest_address: u32) -> Option<SplitComplex> {
    if guest_address == 0 {
        return None;
    }
    let memory = mem();
    let real_guest = memory.read_u32(guest_address);
    let imaginary_guest = memory.read_u32(guest_address + WORD_BYTES);
    Some(SplitComplex {
        real: memory.host_or_null(real_guest).cast(),
        imaginary: memory.host_or_null(imaginary_guest).cast(),
    })
}
