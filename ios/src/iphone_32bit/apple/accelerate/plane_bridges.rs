//! `vImage` calls of 32-bit games that take lists: of buffers, channels, coefficients or counts.
//!
//! Used by `super::register`. Uses `super::picture_format` for buffers, `super::call` for the host
//! function, and `crate::apple::core_data::accelerate` for a lookup table's plane counts.
//!
//! Main parts, in order: list copying, the matrices, chunky and planar pixels, piecewise curves, the
//! multidimensional tables and `register`.

use arm32_bridge::engine::runtime::{mem, ArgSource, Args, Ret, Uc};

use crate::apple::core_data::accelerate::table_channels;

use super::super::{object_to_host, register_all};
use super::call::{by_name, host, pointer};
use super::picture_format::HostBuffer;

/// The most planes or curve pieces a game plausibly hands over; longer lists are refused.
const LONGEST_LIST: u32 = 1 << 16;
/// `kvImageInvalidParameter`.
const INVALID_PARAMETER: i32 = -21773;
/// `kvImageNullPointerArgument`.
const NULL_POINTER_ARGUMENT: i32 = -21772;

/// Copies of the buffers a list of guest addresses names, with the host list pointing at them.
struct BufferList {
    _buffers: Vec<HostBuffer>,
    addresses: Vec<u64>,
}

fn buffer_list(list: u32, count: u32) -> BufferList {
    let named: Vec<u32> = (0..count).map(|index| mem().read_u32(list + index * 4)).collect();
    let buffers: Vec<HostBuffer> = named.iter().map(|&address| HostBuffer::read(address)).collect();
    let addresses = named
        .iter()
        .zip(&buffers)
        .map(|(&address, buffer)| {
            if address == 0 {
                0
            } else {
                std::ptr::from_ref(buffer) as u64
            }
        })
        .collect();
    BufferList {
        _buffers: buffers,
        addresses,
    }
}

/// The host addresses of a list of guest pointers.
fn pointer_list(list: u32, count: u32) -> Vec<u64> {
    (0..count)
        .map(|index| pointer(mem().read_u32(list + index * 4)))
        .collect()
}

/// `vImageMatrixMultiply_Planar*`: the planar integer forms have a divisor, the float form has none.
fn matrix(uc: &mut Uc, args: &mut Args, name: &str) -> Ret {
    let (sources, targets) = (args.u32(), args.u32());
    let (source_count, target_count, values) = (args.u32(), args.u32(), args.u32());
    let whole = !name.ends_with("PlanarF");
    let divisor = if whole { args.i32() } else { 0 };
    let (before, after, flags) = (args.u32(), args.u32(), args.u32());
    if sources == 0 || targets == 0 {
        return Ret::U32(NULL_POINTER_ARGUMENT as u32);
    }
    if source_count > LONGEST_LIST || target_count > LONGEST_LIST {
        return Ret::U32(INVALID_PARAMETER as u32);
    }
    let from = buffer_list(sources, source_count);
    let to = buffer_list(targets, target_count);
    let (from, to) = (from.addresses.as_ptr(), to.addresses.as_ptr());
    let (values, before, after) = (pointer(values), pointer(before), pointer(after));
    let status = if whole {
        type Whole = unsafe extern "C" fn(*const u64, *const u64, u32, u32, u64, i32, u64, u64, u32) -> i64;
        let run = host!(uc, name, Whole);
        unsafe {
            run(
                from,
                to,
                source_count,
                target_count,
                values,
                divisor,
                before,
                after,
                flags,
            )
        }
    } else {
        type Real = unsafe extern "C" fn(*const u64, *const u64, u32, u32, u64, u64, u64, u32) -> i64;
        let run = host!(uc, name, Real);
        unsafe { run(from, to, source_count, target_count, values, before, after, flags) }
    };
    Ret::U32(status as u32)
}

/// `vImageConvert_ChunkyToPlanar*` (channels first) and `vImageConvert_PlanarToChunky*` (planes first).
fn chunky(uc: &mut Uc, args: &mut Args, name: &str) -> Ret {
    type Convert = unsafe extern "C" fn(*const u64, *const u64, u32, u64, u64, u64, u64, u32) -> i64;
    let convert = host!(uc, name, Convert);
    let (first, second, count) = (args.u32(), args.u32(), args.u32());
    let (stride, width, height, row_bytes, flags) = (args.u32(), args.u32(), args.u32(), args.u32(), args.u32());
    if first == 0 || second == 0 {
        return Ret::U32(NULL_POINTER_ARGUMENT as u32);
    }
    if count > LONGEST_LIST {
        return Ret::U32(INVALID_PARAMETER as u32);
    }
    let to_planes = name.contains("ChunkyToPlanar");
    let (planes, channels) = if to_planes { (second, first) } else { (first, second) };
    let planes = buffer_list(planes, count);
    let channels = pointer_list(channels, count);
    let (one, two) = if to_planes {
        (channels.as_ptr(), planes.addresses.as_ptr())
    } else {
        (planes.addresses.as_ptr(), channels.as_ptr())
    };
    let sizes = [stride, width, height, row_bytes].map(u64::from);
    let status = unsafe { convert(one, two, count, sizes[0], sizes[1], sizes[2], sizes[3], flags) };
    Ret::U32(status as u32)
}

/// `vImage[Symmetric]PiecewisePolynomial_*(source, target, coefficients, boundaries, order, log2, flags)`.
fn polynomial(uc: &mut Uc, args: &mut Args, name: &str) -> Ret {
    type Run = unsafe extern "C" fn(*const HostBuffer, *const HostBuffer, *const u64, u64, u32, u32, u32) -> i64;
    let run = host!(uc, name, Run);
    let (source, target, coefficients) = (args.u32(), args.u32(), args.u32());
    let (boundaries, order, pieces, flags) = (args.u32(), args.u32(), args.u32(), args.u32());
    if source == 0 || target == 0 || coefficients == 0 {
        return Ret::U32(NULL_POINTER_ARGUMENT as u32);
    }
    let Some(count) = 1u32.checked_shl(pieces).filter(|&count| count <= LONGEST_LIST) else {
        return Ret::U32(INVALID_PARAMETER as u32);
    };
    let (from, to) = (HostBuffer::read(source), HostBuffer::read(target));
    let coefficients = pointer_list(coefficients, count);
    let boundaries = pointer(boundaries);
    let status = unsafe { run(&from, &to, coefficients.as_ptr(), boundaries, order, pieces, flags) };
    Ret::U32(status as u32)
}

/// `vImagePiecewiseRational_PlanarF(source, target, top, bottom, boundaries, orders, log2, flags)`.
fn rational(uc: &mut Uc, args: &mut Args, name: &str) -> Ret {
    type Run = unsafe extern "C" fn(
        *const HostBuffer,
        *const HostBuffer,
        *const u64,
        *const u64,
        u64,
        u32,
        u32,
        u32,
        u32,
    ) -> i64;
    let run = host!(uc, name, Run);
    let (source, target, top, bottom) = (args.u32(), args.u32(), args.u32(), args.u32());
    let (boundaries, top_order, bottom_order) = (args.u32(), args.u32(), args.u32());
    let (pieces, flags) = (args.u32(), args.u32());
    if source == 0 || target == 0 || top == 0 || bottom == 0 {
        return Ret::U32(NULL_POINTER_ARGUMENT as u32);
    }
    let Some(count) = 1u32.checked_shl(pieces).filter(|&count| count <= LONGEST_LIST) else {
        return Ret::U32(INVALID_PARAMETER as u32);
    };
    let (from, to) = (HostBuffer::read(source), HostBuffer::read(target));
    let (top, bottom) = (pointer_list(top, count), pointer_list(bottom, count));
    let boundaries = pointer(boundaries);
    let status = unsafe {
        run(
            &from,
            &to,
            top.as_ptr(),
            bottom.as_ptr(),
            boundaries,
            top_order,
            bottom_order,
            pieces,
            flags,
        )
    };
    Ret::U32(status as u32)
}

/// `vImageMultiDimensionalInterpolatedLookupTable_*(sources, targets, temporary, table, method, flags)`,
/// where `sources` and `targets` are buffers one after another, as many as the table takes and gives.
fn table(uc: &mut Uc, args: &mut Args, name: &str) -> Ret {
    type Look = unsafe extern "C" fn(*const HostBuffer, *const HostBuffer, u64, usize, u32, u32) -> i64;
    let look = host!(uc, name, Look);
    let (sources, targets, _) = (args.u32(), args.u32(), args.u32());
    let (table, method, flags) = (object_to_host(args.u32()), args.u32(), args.u32());
    let channels = table_channels(table);
    let read = |first: u32, count: usize| -> Vec<HostBuffer> {
        (0..count as u32)
            .map(|index| HostBuffer::read(first + index * 16))
            .collect()
    };
    let (source_count, target_count) = channels.unwrap_or((0, 0));
    let from = read(sources, if sources == 0 { 0 } else { source_count });
    let to = read(targets, if targets == 0 { 0 } else { target_count });
    let from = if from.is_empty() {
        std::ptr::null()
    } else {
        from.as_ptr()
    };
    let to = if to.is_empty() { std::ptr::null() } else { to.as_ptr() };
    // Without a table, the 64-bit side gives the error; its lists are then never read.
    let status = unsafe { look(from, to, 0, table, method, flags) };
    Ret::U32(status as u32)
}

/// `vImageConvolveMultiKernel_ARGB8888` and `vImageConvolveMultiKernel_ARGBFFFF`, whose
/// `kernels` argument is a list of four guest pointers.
fn multi_kernel(uc: &mut Uc, args: &mut Args, name: &str) -> Ret {
    let (source, target, temporary) = (args.u32(), args.u32(), args.u32());
    let (offset_x, offset_y, kernels) = (args.u32(), args.u32(), args.u32());
    let (height, width) = (args.u32(), args.u32());
    let whole = name.ends_with("ARGB8888");
    let divisors = if whole { args.u32() } else { 0 };
    let (biases, background, flags) = (args.u32(), args.u32(), args.u32());
    let from = (source != 0).then(|| HostBuffer::read(source));
    let to = (target != 0).then(|| HostBuffer::read(target));
    let host_kernels = (kernels != 0).then(|| pointer_list(kernels, 4));
    let from_pointer = from.as_ref().map_or(std::ptr::null(), std::ptr::from_ref);
    let to_pointer = to.as_ref().map_or(std::ptr::null(), std::ptr::from_ref);
    let kernels_pointer = host_kernels.as_ref().map_or(std::ptr::null(), Vec::as_ptr);
    let (temporary, offset_x, offset_y) = (pointer(temporary), u64::from(offset_x), u64::from(offset_y));
    let (divisors, biases, background) = (pointer(divisors), pointer(biases), pointer(background));
    let status = if whole {
        type Whole = unsafe extern "C" fn(
            *const HostBuffer,
            *const HostBuffer,
            u64,
            u64,
            u64,
            *const u64,
            u32,
            u32,
            u64,
            u64,
            u64,
            u32,
        ) -> i64;
        let run = host!(uc, name, Whole);
        unsafe {
            run(
                from_pointer,
                to_pointer,
                temporary,
                offset_x,
                offset_y,
                kernels_pointer,
                height,
                width,
                divisors,
                biases,
                background,
                flags,
            )
        }
    } else {
        type Real = unsafe extern "C" fn(
            *const HostBuffer,
            *const HostBuffer,
            u64,
            u64,
            u64,
            *const u64,
            u32,
            u32,
            u64,
            u64,
            u32,
        ) -> i64;
        let run = host!(uc, name, Real);
        unsafe {
            run(
                from_pointer,
                to_pointer,
                temporary,
                offset_x,
                offset_y,
                kernels_pointer,
                height,
                width,
                biases,
                background,
                flags,
            )
        }
    };
    Ret::U32(status as u32)
}

/// Registers the list-taking picture calls.
pub(super) fn register() {
    register_all(by_name! {
        "vImageConvolveMultiKernel_ARGB8888" => multi_kernel,
        "vImageConvolveMultiKernel_ARGBFFFF" => multi_kernel,
        "vImageMatrixMultiply_Planar8" => matrix,
        "vImageMatrixMultiply_Planar16S" => matrix,
        "vImageMatrixMultiply_PlanarF" => matrix,
        "vImageConvert_ChunkyToPlanar8" => chunky,
        "vImageConvert_ChunkyToPlanarF" => chunky,
        "vImageConvert_PlanarToChunky8" => chunky,
        "vImageConvert_PlanarToChunkyF" => chunky,
        "vImagePiecewisePolynomial_PlanarF" => polynomial,
        "vImagePiecewisePolynomial_Planar8toPlanarF" => polynomial,
        "vImagePiecewisePolynomial_PlanarFtoPlanar8" => polynomial,
        "vImageSymmetricPiecewisePolynomial_PlanarF" => polynomial,
        "vImagePiecewiseRational_PlanarF" => rational,
        "vImageMultiDimensionalInterpolatedLookupTable_PlanarF" => table,
        "vImageMultiDimensionalInterpolatedLookupTable_Planar16Q12" => table,
    });
}
