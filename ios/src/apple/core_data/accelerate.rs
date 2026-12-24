//! Apple `Accelerate` core `vDSP` float vector arithmetic, reductions, and conversions.
//!
//! Used by `crate::apple::register` and bridged for 32-bit games by `iphone_32bit::apple::accelerate`.
//! Matrix, complex packing, FFT, and `cblas` entry points live in sibling `accelerate_matrix`,
//! vImage in `accelerate_images` and `accelerate_image_filters`, registered from here.
//!
//! Uses `super::accelerate_matrix` and `crate::loader::symbols::Registry`.
//!
//! Main parts, in order: shared complex types, `register`, strided accessors, and `vDSP` vector,
//! reduction, and integer-conversion functions.

use super::{accelerate_image_filters, accelerate_images, accelerate_matrix};
use crate::loader::symbols::Registry;

/// Apple's `DSPSplitComplex` pointing at separate real and imaginary float buffers.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct SplitComplex {
    pub real: *mut f32,
    pub imaginary: *mut f32,
}

/// Apple's `DSPComplex` interleaved `{ real, imaginary }` float pair.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct Complex {
    pub real: f32,
    pub imaginary: f32,
}

/// Registers core `vDSP_*` and `cblas_*` symbols from Apple's `Accelerate` framework.
pub fn register(registry: &mut Registry) {
    for (name, function) in [
        ("vDSP_vadd", vdsp_vadd as usize),
        ("vDSP_vsub", vdsp_vsub as usize),
        ("vDSP_vmul", vdsp_vmul as usize),
        ("vDSP_vdiv", vdsp_vdiv as usize),
        ("vDSP_vsmul", vdsp_vsmul as usize),
        ("vDSP_vsdiv", vdsp_vsdiv as usize),
        ("vvexpf", vvexpf as usize),
        ("vDSP_vsadd", vdsp_vsadd as usize),
        ("vDSP_vma", vdsp_vma as usize),
        ("vDSP_vsma", vdsp_vsma as usize),
        ("vDSP_dotpr", vdsp_dotpr as usize),
        ("vDSP_vclr", vdsp_vclr as usize),
        ("vDSP_vfill", vdsp_vfill as usize),
        ("vDSP_vclip", vdsp_vclip as usize),
        ("vDSP_vmax", vdsp_vmax as usize),
        ("vDSP_vmin", vdsp_vmin as usize),
        ("vDSP_maxv", vdsp_maxv as usize),
        ("vDSP_minv", vdsp_minv as usize),
        ("vDSP_meanv", vdsp_meanv as usize),
        ("vDSP_sve", vdsp_sve as usize),
        ("vDSP_svesq", vdsp_svesq as usize),
        ("vDSP_vabs", vdsp_vabs as usize),
        ("vDSP_vneg", vdsp_vneg as usize),
        ("vDSP_vsq", vdsp_vsq as usize),
        ("vDSP_vflt16", vdsp_vflt16 as usize),
        ("vDSP_vfix16", vdsp_vfix16 as usize),
        ("vDSP_vflt32", vdsp_vflt32 as usize),
        ("vDSP_vfix32", vdsp_vfix32 as usize),
    ] {
        registry.function(name, function);
    }
    accelerate_matrix::register_matrix_and_fft(registry);
    accelerate_images::register(registry);
    accelerate_image_filters::register(registry);
}

pub(super) unsafe fn read_strided(base: *const f32, stride: isize, index: usize) -> f32 {
    *base.offset(index as isize * stride)
}

pub(super) unsafe fn write_strided(base: *mut f32, stride: isize, index: usize, value: f32) {
    *base.offset(index as isize * stride) = value;
}

extern "C" fn vdsp_vadd(
    first: *const f32,
    first_stride: isize,
    second: *const f32,
    second_stride: isize,
    output: *mut f32,
    output_stride: isize,
    count: usize,
) {
    for index in 0..count {
        unsafe {
            let value = read_strided(first, first_stride, index) + read_strided(second, second_stride, index);
            write_strided(output, output_stride, index, value);
        }
    }
}

/// Apple `vDSP_vsub(B, ib, A, ia, C, ic, n)` computes `C[i] = A[i] - B[i]`.
extern "C" fn vdsp_vsub(
    subtracted: *const f32,
    subtracted_stride: isize,
    minuend: *const f32,
    minuend_stride: isize,
    output: *mut f32,
    output_stride: isize,
    count: usize,
) {
    for index in 0..count {
        unsafe {
            let value =
                read_strided(minuend, minuend_stride, index) - read_strided(subtracted, subtracted_stride, index);
            write_strided(output, output_stride, index, value);
        }
    }
}

extern "C" fn vdsp_vmul(
    first: *const f32,
    first_stride: isize,
    second: *const f32,
    second_stride: isize,
    output: *mut f32,
    output_stride: isize,
    count: usize,
) {
    for index in 0..count {
        unsafe {
            let value = read_strided(first, first_stride, index) * read_strided(second, second_stride, index);
            write_strided(output, output_stride, index, value);
        }
    }
}

/// Apple `vDSP_vdiv(B, ib, A, ia, C, ic, n)` computes `C[i] = A[i] / B[i]`.
extern "C" fn vdsp_vdiv(
    divisor: *const f32,
    divisor_stride: isize,
    dividend: *const f32,
    dividend_stride: isize,
    output: *mut f32,
    output_stride: isize,
    count: usize,
) {
    for index in 0..count {
        unsafe {
            let value = read_strided(dividend, dividend_stride, index) / read_strided(divisor, divisor_stride, index);
            write_strided(output, output_stride, index, value);
        }
    }
}

extern "C" fn vdsp_vsmul(
    input: *const f32,
    input_stride: isize,
    scalar: *const f32,
    output: *mut f32,
    output_stride: isize,
    count: usize,
) {
    let factor = unsafe { *scalar };
    for index in 0..count {
        unsafe {
            write_strided(
                output,
                output_stride,
                index,
                read_strided(input, input_stride, index) * factor,
            );
        }
    }
}

extern "C" fn vdsp_vsdiv(
    input: *const f32,
    input_stride: isize,
    scalar: *const f32,
    output: *mut f32,
    output_stride: isize,
    count: usize,
) {
    let divisor = unsafe { *scalar };
    for index in 0..count {
        unsafe {
            write_strided(
                output,
                output_stride,
                index,
                read_strided(input, input_stride, index) / divisor,
            );
        }
    }
}

/// vForce `vvexpf(y, x, n)`: `y[i] = expf(x[i])`, with the count passed by address.
extern "C" fn vvexpf(output: *mut f32, input: *const f32, count: *const i32) {
    for index in 0..unsafe { *count }.max(0) as usize {
        unsafe { *output.add(index) = (*input.add(index)).exp() };
    }
}

extern "C" fn vdsp_vsadd(
    input: *const f32,
    input_stride: isize,
    scalar: *const f32,
    output: *mut f32,
    output_stride: isize,
    count: usize,
) {
    let offset = unsafe { *scalar };
    for index in 0..count {
        unsafe {
            write_strided(
                output,
                output_stride,
                index,
                read_strided(input, input_stride, index) + offset,
            );
        }
    }
}

extern "C" fn vdsp_vma(
    first: *const f32,
    first_stride: isize,
    second: *const f32,
    second_stride: isize,
    added: *const f32,
    added_stride: isize,
    output: *mut f32,
    output_stride: isize,
    count: usize,
) {
    for index in 0..count {
        unsafe {
            let value = read_strided(first, first_stride, index) * read_strided(second, second_stride, index)
                + read_strided(added, added_stride, index);
            write_strided(output, output_stride, index, value);
        }
    }
}

extern "C" fn vdsp_vsma(
    input: *const f32,
    input_stride: isize,
    scalar: *const f32,
    added: *const f32,
    added_stride: isize,
    output: *mut f32,
    output_stride: isize,
    count: usize,
) {
    let factor = unsafe { *scalar };
    for index in 0..count {
        unsafe {
            let value = read_strided(input, input_stride, index) * factor + read_strided(added, added_stride, index);
            write_strided(output, output_stride, index, value);
        }
    }
}

extern "C" fn vdsp_dotpr(
    first: *const f32,
    first_stride: isize,
    second: *const f32,
    second_stride: isize,
    output: *mut f32,
    count: usize,
) {
    let mut sum = 0.0f32;
    for index in 0..count {
        unsafe {
            sum += read_strided(first, first_stride, index) * read_strided(second, second_stride, index);
        }
    }
    unsafe { *output = sum };
}

extern "C" fn vdsp_vclr(output: *mut f32, output_stride: isize, count: usize) {
    for index in 0..count {
        unsafe { write_strided(output, output_stride, index, 0.0) };
    }
}

extern "C" fn vdsp_vfill(scalar: *const f32, output: *mut f32, output_stride: isize, count: usize) {
    let value = unsafe { *scalar };
    for index in 0..count {
        unsafe { write_strided(output, output_stride, index, value) };
    }
}

extern "C" fn vdsp_vclip(
    input: *const f32,
    input_stride: isize,
    low: *const f32,
    high: *const f32,
    output: *mut f32,
    output_stride: isize,
    count: usize,
) {
    let (minimum, maximum) = unsafe { (*low, *high) };
    for index in 0..count {
        unsafe {
            let clamped = read_strided(input, input_stride, index).clamp(minimum, maximum);
            write_strided(output, output_stride, index, clamped);
        }
    }
}

extern "C" fn vdsp_vmax(
    first: *const f32,
    first_stride: isize,
    second: *const f32,
    second_stride: isize,
    output: *mut f32,
    output_stride: isize,
    count: usize,
) {
    for index in 0..count {
        unsafe {
            let value = read_strided(first, first_stride, index).max(read_strided(second, second_stride, index));
            write_strided(output, output_stride, index, value);
        }
    }
}

extern "C" fn vdsp_vmin(
    first: *const f32,
    first_stride: isize,
    second: *const f32,
    second_stride: isize,
    output: *mut f32,
    output_stride: isize,
    count: usize,
) {
    for index in 0..count {
        unsafe {
            let value = read_strided(first, first_stride, index).min(read_strided(second, second_stride, index));
            write_strided(output, output_stride, index, value);
        }
    }
}

extern "C" fn vdsp_maxv(input: *const f32, input_stride: isize, output: *mut f32, count: usize) {
    let mut best = f32::NEG_INFINITY;
    for index in 0..count {
        best = best.max(unsafe { read_strided(input, input_stride, index) });
    }
    unsafe { *output = best };
}

extern "C" fn vdsp_minv(input: *const f32, input_stride: isize, output: *mut f32, count: usize) {
    let mut best = f32::INFINITY;
    for index in 0..count {
        best = best.min(unsafe { read_strided(input, input_stride, index) });
    }
    unsafe { *output = best };
}

extern "C" fn vdsp_meanv(input: *const f32, input_stride: isize, output: *mut f32, count: usize) {
    if count == 0 {
        unsafe { *output = 0.0 };
        return;
    }
    let mut sum = 0.0f32;
    for index in 0..count {
        sum += unsafe { read_strided(input, input_stride, index) };
    }
    unsafe { *output = sum / count as f32 };
}

extern "C" fn vdsp_sve(input: *const f32, input_stride: isize, output: *mut f32, count: usize) {
    let mut sum = 0.0f32;
    for index in 0..count {
        sum += unsafe { read_strided(input, input_stride, index) };
    }
    unsafe { *output = sum };
}

extern "C" fn vdsp_svesq(input: *const f32, input_stride: isize, output: *mut f32, count: usize) {
    let mut sum = 0.0f32;
    for index in 0..count {
        let value = unsafe { read_strided(input, input_stride, index) };
        sum += value * value;
    }
    unsafe { *output = sum };
}

extern "C" fn vdsp_vabs(input: *const f32, input_stride: isize, output: *mut f32, output_stride: isize, count: usize) {
    for index in 0..count {
        unsafe {
            write_strided(
                output,
                output_stride,
                index,
                read_strided(input, input_stride, index).abs(),
            )
        };
    }
}

extern "C" fn vdsp_vneg(input: *const f32, input_stride: isize, output: *mut f32, output_stride: isize, count: usize) {
    for index in 0..count {
        unsafe { write_strided(output, output_stride, index, -read_strided(input, input_stride, index)) };
    }
}

extern "C" fn vdsp_vsq(input: *const f32, input_stride: isize, output: *mut f32, output_stride: isize, count: usize) {
    for index in 0..count {
        unsafe {
            let value = read_strided(input, input_stride, index);
            write_strided(output, output_stride, index, value * value);
        }
    }
}

extern "C" fn vdsp_vflt16(
    input: *const i16,
    input_stride: isize,
    output: *mut f32,
    output_stride: isize,
    count: usize,
) {
    for index in 0..count {
        unsafe {
            let value = *input.offset(index as isize * input_stride) as f32;
            write_strided(output, output_stride, index, value);
        }
    }
}

extern "C" fn vdsp_vfix16(
    input: *const f32,
    input_stride: isize,
    output: *mut i16,
    output_stride: isize,
    count: usize,
) {
    for index in 0..count {
        unsafe {
            let value = read_strided(input, input_stride, index).clamp(i16::MIN as f32, i16::MAX as f32) as i16;
            *output.offset(index as isize * output_stride) = value;
        }
    }
}

extern "C" fn vdsp_vflt32(
    input: *const i32,
    input_stride: isize,
    output: *mut f32,
    output_stride: isize,
    count: usize,
) {
    for index in 0..count {
        unsafe {
            let value = *input.offset(index as isize * input_stride) as f32;
            write_strided(output, output_stride, index, value);
        }
    }
}

extern "C" fn vdsp_vfix32(
    input: *const f32,
    input_stride: isize,
    output: *mut i32,
    output_stride: isize,
    count: usize,
) {
    for index in 0..count {
        unsafe {
            let value = read_strided(input, input_stride, index).clamp(i32::MIN as f32, i32::MAX as f32) as i32;
            *output.offset(index as isize * output_stride) = value;
        }
    }
}
