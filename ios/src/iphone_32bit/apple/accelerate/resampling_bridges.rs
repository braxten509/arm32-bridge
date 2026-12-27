//! `vImage` resampling filters for 32-bit games, including their own kernel functions.
//!
//! Used by `super::register`. A filter lives in the game's memory, where the 64-bit side writes it;
//! a game's kernel is reached through `kernel`. Uses `super::call`.
//!
//! Main parts, in order: the table of game kernels, `kernel`, making and destroying filters and
//! `register`.

use std::sync::Mutex;

use arm32_bridge::engine::runtime::{self, mem, ArgSource, Args, Ret, Uc};

use super::super::register_all;
use super::call::{by_name, host, pointer};

/// `(guest function, guest user data)` of each custom kernel, by the number the filter holds.
static KERNELS: Mutex<Vec<(u32, u32)>> = Mutex::new(Vec::new());

/// The 64-bit form of a kernel: `(positions, weights, count, user data)`.
extern "C" fn kernel(positions: *const f32, weights: *mut f32, count: usize, number: usize) {
    let found = KERNELS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(number)
        .copied();
    let (Some((function, user_data)), Ok(numbers)) = (found, u32::try_from(count)) else {
        return;
    };
    let bytes = numbers.saturating_mul(4);
    let memory = crate::iphone_32bit::alloc(bytes.saturating_mul(2).max(4));
    if memory == 0 {
        return;
    }
    let results = memory + bytes;
    for index in 0..numbers {
        let position = unsafe { positions.add(index as usize).read_unaligned() };
        mem().write_u32(memory + index * 4, position.to_bits());
        mem().write_u32(results + index * 4, position.to_bits());
    }
    let _guard = runtime::hold_gil();
    let arguments = [memory, results, numbers, user_data];
    if let Err(fault) = crate::iphone_32bit::call(runtime::engine(), function, &arguments) {
        crate::log!("32-bit: a vImage resampling kernel failed: {fault}");
    }
    for index in 0..numbers {
        let weight = f32::from_bits(mem().read_u32(results + index * 4));
        unsafe { weights.add(index as usize).write_unaligned(weight) };
    }
    crate::iphone_32bit::free(memory);
}

/// The number standing for a game kernel, one for each pair of function and user data.
fn number_of(function: u32, user_data: u32) -> usize {
    let mut kernels = KERNELS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    match kernels.iter().position(|&kept| kept == (function, user_data)) {
        Some(number) => number,
        None => {
            kernels.push((function, user_data));
            kernels.len() - 1
        }
    }
}

type MakeFilter = unsafe extern "C" fn(u64, f32, usize, f32, usize, u32) -> i64;

/// `vImageNewResamplingFilter(scale, flags)`: the filter is a block of the game's heap.
fn new_filter(uc: &mut Uc, args: &mut Args, _name: &str) -> Ret {
    type Size = unsafe extern "C" fn(f32, usize, f32, u32) -> u64;
    let size = host!(uc, "vImageGetResamplingFilterSize", Size);
    let make = host!(uc, "vImageNewResamplingFilterForFunctionUsingBuffer", MakeFilter);
    let (scale, flags) = (args.f32(), args.u32());
    let bytes = unsafe { size(scale, 0, 0.0, flags) };
    let filter = u32::try_from(bytes).map_or(0, crate::iphone_32bit::alloc);
    if filter != 0 {
        unsafe { make(pointer(filter), scale, 0, 0.0, 0, flags) };
    }
    Ret::U32(filter)
}

/// `vImageNewResamplingFilterForFunctionUsingBuffer(filter, scale, function, width, user_data, flags)`.
fn filter_for_function(uc: &mut Uc, args: &mut Args, name: &str) -> Ret {
    let make = host!(uc, name, MakeFilter);
    let (filter, scale, function) = (args.u32(), args.f32(), args.u32());
    let (width, user_data, flags) = (args.f32(), args.u32(), args.u32());
    let (thunk, number) = match function {
        0 => (0, 0),
        _ => (kernel as usize, number_of(function, user_data)),
    };
    let status = unsafe { make(pointer(filter), scale, thunk, width, number, flags) };
    Ret::U32(status as u32)
}

/// `vImageDestroyResamplingFilter(filter)`.
fn destroy_filter(_uc: &mut Uc, args: &mut Args, _name: &str) -> Ret {
    let filter = args.u32();
    if filter != 0 {
        crate::iphone_32bit::free(filter);
    }
    Ret::Void
}

/// Registers the calls that make and destroy filters.
pub(super) fn register() {
    register_all(by_name! {
        "vImageNewResamplingFilter" => new_filter,
        "vImageNewResamplingFilterForFunctionUsingBuffer" => filter_for_function,
        "vImageDestroyResamplingFilter" => destroy_filter,
    });
}
