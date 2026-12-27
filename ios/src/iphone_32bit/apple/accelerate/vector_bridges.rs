//! `vDSP` calls of 32-bit games that take lists: of addresses, or of element numbers.
//!
//! Used by `super::register`. Uses `super::call` for the host function and guest addresses, and
//! `crate::apple::core_data::accelerate` for a filter bank's channel count.
//!
//! Main parts, in order: list copying, sorting element numbers, the two gathers, the biquad bank and
//! `register`.

use arm32_bridge::engine::runtime::{mem, ArgSource, Args, Ret, Uc};

use crate::apple::core_data::accelerate::bank_channels;

use super::super::{handle_to_host, register_all};
use super::call::{by_name, host, pointer};

/// The host addresses of `count` guest pointers, `step` words apart.
fn addresses(list: u32, step: i32, count: u32) -> Vec<u64> {
    (0..count)
        .map(|index| list.wrapping_add_signed(step.wrapping_mul(index as i32 * 4)))
        .map(|slot| pointer(mem().read_u32(slot)))
        .collect()
}

/// `count` guest `vDSP_Length`s, `step` elements apart, as host ones.
fn lengths(list: u32, step: i32, count: u32) -> Vec<u64> {
    (0..count)
        .map(|index| list.wrapping_add_signed(step.wrapping_mul(index as i32 * 4)))
        .map(|slot| u64::from(mem().read_u32(slot)))
        .collect()
}

/// `vDSP_vsorti(values, indices, temporary, count, order)`.
fn sort_indices(uc: &mut Uc, args: &mut Args, name: &str) -> Ret {
    type Sort = unsafe extern "C" fn(u64, *mut u64, u64, u64, i32);
    let sort = host!(uc, name, Sort);
    let (values, indices, _, count, order) = (args.u32(), args.u32(), args.u32(), args.u32(), args.i32());
    if values == 0 || indices == 0 {
        return Ret::Void;
    }
    let mut numbers = lengths(indices, 1, count);
    unsafe { sort(pointer(values), numbers.as_mut_ptr(), 0, u64::from(count), order) };
    for (index, number) in numbers.iter().enumerate() {
        mem().write_u32(indices + index as u32 * 4, *number as u32);
    }
    Ret::Void
}

/// `vDSP_vgathr(values, indices, index_stride, output, output_stride, count)`.
fn gather(uc: &mut Uc, args: &mut Args, name: &str) -> Ret {
    type Gather = unsafe extern "C" fn(u64, *const u64, i64, u64, i64, u64);
    let gather = host!(uc, name, Gather);
    let (values, indices, index_stride) = (args.u32(), args.u32(), args.i32());
    let (output, output_stride, count) = (args.u32(), args.i32(), args.u32());
    if values == 0 || indices == 0 || output == 0 {
        return Ret::Void;
    }
    let numbers = lengths(indices, index_stride, count);
    let (values, output) = (pointer(values), pointer(output));
    unsafe {
        gather(
            values,
            numbers.as_ptr(),
            1,
            output,
            i64::from(output_stride),
            u64::from(count),
        )
    };
    Ret::Void
}

/// `vDSP_vgathra(addresses, address_stride, output, output_stride, count)`.
fn gather_addresses(uc: &mut Uc, args: &mut Args, name: &str) -> Ret {
    type Gather = unsafe extern "C" fn(*const u64, i64, u64, i64, u64);
    let gather = host!(uc, name, Gather);
    let (list, list_stride) = (args.u32(), args.i32());
    let (output, output_stride, count) = (args.u32(), args.i32(), args.u32());
    if list == 0 || output == 0 {
        return Ret::Void;
    }
    let values = addresses(list, list_stride, count);
    let output = pointer(output);
    unsafe { gather(values.as_ptr(), 1, output, i64::from(output_stride), u64::from(count)) };
    Ret::Void
}

/// `vDSP_biquadm(setup, inputs, input_stride, outputs, output_stride, count)`.
fn filter_bank(uc: &mut Uc, args: &mut Args, name: &str) -> Ret {
    type Run = unsafe extern "C" fn(usize, *const u64, i64, *const u64, i64, u64);
    let run = host!(uc, name, Run);
    let setup = handle_to_host(args.u32());
    let (inputs, input_stride) = (args.u32(), args.i32());
    let (outputs, output_stride, count) = (args.u32(), args.i32(), args.u32());
    if setup == 0 || inputs == 0 || outputs == 0 {
        return Ret::Void;
    }
    let channels = bank_channels(setup) as u32;
    let (inputs, outputs) = (addresses(inputs, 1, channels), addresses(outputs, 1, channels));
    unsafe {
        run(
            setup,
            inputs.as_ptr(),
            i64::from(input_stride),
            outputs.as_ptr(),
            i64::from(output_stride),
            u64::from(count),
        )
    };
    Ret::Void
}

/// Registers the list-taking vector calls.
pub(super) fn register() {
    register_all(by_name! {
        "vDSP_vsorti" => sort_indices,
        "vDSP_vsortiD" => sort_indices,
        "vDSP_vgathr" => gather,
        "vDSP_vgathrD" => gather,
        "vDSP_vgathra" => gather_addresses,
        "vDSP_vgathraD" => gather_addresses,
        "vDSP_biquadm" => filter_bank,
        "vDSP_biquadmD" => filter_bank,
    });
}
