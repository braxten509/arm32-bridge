//! `vImage` histograms for 32-bit games, whose counts are 4 bytes where the 64-bit ones are 8.
//!
//! Used by `super::register`. Uses `super::picture_format` for buffers and `super::call` for the host
//! function.
//!
//! Main parts, in order: `Counts`, the counting calls, the specification calls and `register`.

use arm32_bridge::engine::runtime::{mem, ArgSource, Args, Ret, Uc};

use super::super::register_all;
use super::call::{by_name, host};
use super::picture_format::HostBuffer;

/// The entries of an 8-bit histogram.
const BYTE_ENTRIES: u32 = 256;
/// The most entries a float histogram may ask for.
const MOST_ENTRIES: u32 = 1 << 20;
/// `kvImageInvalidParameter`.
const INVALID_PARAMETER: i32 = -21773;
/// `kvImageNullPointerArgument`.
const NULL_POINTER_ARGUMENT: i32 = -21772;

/// The histograms of one call: one for planar pixels, four for ARGB ones.
struct Counts {
    guests: Vec<u32>,
    hosts: Vec<Vec<u64>>,
    addresses: Vec<u64>,
}

impl Counts {
    /// Copies the histogram at `list`, or for four channels the four that the list names.
    fn read(list: u32, chunky: bool, entries: u32) -> Option<Counts> {
        let guests: Vec<u32> = if chunky {
            if list == 0 {
                return None;
            }
            (0..4).map(|index| mem().read_u32(list + index * 4)).collect()
        } else {
            vec![list]
        };
        if guests.contains(&0) {
            return None;
        }
        let mut hosts: Vec<Vec<u64>> = guests
            .iter()
            .map(|&guest| {
                (0..entries)
                    .map(|index| u64::from(mem().read_u32(guest + index * 4)))
                    .collect()
            })
            .collect();
        let addresses = hosts.iter_mut().map(|counts| counts.as_mut_ptr() as u64).collect();
        Some(Counts {
            guests,
            hosts,
            addresses,
        })
    }

    /// What the host function takes: the one histogram, or the list of four.
    fn argument(&self, chunky: bool) -> u64 {
        if chunky {
            self.addresses.as_ptr() as u64
        } else {
            self.addresses[0]
        }
    }

    fn write_back(&self) {
        for (&guest, counts) in self.guests.iter().zip(&self.hosts) {
            for (index, &count) in counts.iter().enumerate() {
                mem().write_u32(guest + index as u32 * 4, count as u32);
            }
        }
    }
}

/// `vImageHistogramCalculation_*(source, histogram, [entries, lowest, highest,] flags)`.
fn count(uc: &mut Uc, args: &mut Args, name: &str) -> Ret {
    let chunky = name.contains("ARGB");
    let real = name.ends_with('F');
    let (source, histogram) = (args.u32(), args.u32());
    let entries = if real { args.u32() } else { BYTE_ENTRIES };
    let (lowest, highest) = if real { (args.f32(), args.f32()) } else { (0.0, 0.0) };
    let flags = args.u32();
    if entries > MOST_ENTRIES {
        return Ret::U32(INVALID_PARAMETER as u32);
    }
    let Some(counts) = Counts::read(histogram, chunky, entries) else {
        return Ret::U32(NULL_POINTER_ARGUMENT as u32);
    };
    let buffer = HostBuffer::read(source);
    let from = if source == 0 {
        std::ptr::null()
    } else {
        &raw const buffer
    };
    let status = if real {
        type Real = unsafe extern "C" fn(*const HostBuffer, u64, u32, f32, f32, u32) -> i64;
        let run = host!(uc, name, Real);
        unsafe { run(from, counts.argument(chunky), entries, lowest, highest, flags) }
    } else {
        type Whole = unsafe extern "C" fn(*const HostBuffer, u64, u32) -> i64;
        let run = host!(uc, name, Whole);
        unsafe { run(from, counts.argument(chunky), flags) }
    };
    if status == 0 {
        counts.write_back();
    }
    Ret::U32(status as u32)
}

/// `vImageHistogramSpecification_*(source, target, [temporary,] histogram, [entries, lowest, highest,]
/// flags)`.
fn specify(uc: &mut Uc, args: &mut Args, name: &str) -> Ret {
    let chunky = name.contains("ARGB");
    let real = name.ends_with('F');
    let (source, target) = (args.u32(), args.u32());
    if real {
        // The temporary buffer is not used.
        args.u32();
    }
    let histogram = args.u32();
    let entries = if real { args.u32() } else { BYTE_ENTRIES };
    let (lowest, highest) = if real { (args.f32(), args.f32()) } else { (0.0, 0.0) };
    let flags = args.u32();
    if entries > MOST_ENTRIES {
        return Ret::U32(INVALID_PARAMETER as u32);
    }
    let Some(counts) = Counts::read(histogram, chunky, entries) else {
        return Ret::U32(NULL_POINTER_ARGUMENT as u32);
    };
    let (from_buffer, to_buffer) = (HostBuffer::read(source), HostBuffer::read(target));
    let from = if source == 0 {
        std::ptr::null()
    } else {
        &raw const from_buffer
    };
    let to = if target == 0 {
        std::ptr::null()
    } else {
        &raw const to_buffer
    };
    let status = if real {
        type Real = unsafe extern "C" fn(*const HostBuffer, *const HostBuffer, u64, u64, u32, f32, f32, u32) -> i64;
        let run = host!(uc, name, Real);
        unsafe { run(from, to, 0, counts.argument(chunky), entries, lowest, highest, flags) }
    } else {
        type Whole = unsafe extern "C" fn(*const HostBuffer, *const HostBuffer, u64, u32) -> i64;
        let run = host!(uc, name, Whole);
        unsafe { run(from, to, counts.argument(chunky), flags) }
    };
    Ret::U32(status as u32)
}

/// Registers the histogram calls that carry counts.
pub(super) fn register() {
    register_all(by_name! {
        "vImageHistogramCalculation_Planar8" => count,
        "vImageHistogramCalculation_ARGB8888" => count,
        "vImageHistogramCalculation_PlanarF" => count,
        "vImageHistogramCalculation_ARGBFFFF" => count,
        "vImageHistogramSpecification_Planar8" => specify,
        "vImageHistogramSpecification_ARGB8888" => specify,
        "vImageHistogramSpecification_PlanarF" => specify,
        "vImageHistogramSpecification_ARGBFFFF" => specify,
    });
}
