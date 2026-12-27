//! vImage's channel work: permuting, overwriting, extracting and selecting channels, filling and swapping.
//!
//! Used by `super::register`. Uses `super` for buffers and `loader::symbols`.
//!
//! A copy mask names channels by bit: 8 is the first channel in memory, 1 the fourth.
//!
//! Main parts, in order: permuting, overwriting, extracting and selecting, filling, byte swapping, and
//! `register`.

use super::{map_pixels, status, Buffer, Half, INVALID_PARAMETER, NULL_POINTER_ARGUMENT, ROI_LARGER_THAN_INPUT};
use crate::loader::symbols::Registry;

/// Whether the copy mask names channel `index`.
pub(super) fn named(mask: u8, index: usize) -> bool {
    mask & (8 >> index) != 0
}

/// Reads a small array a program passes by address (pixels, permute maps).
pub(super) unsafe fn pixel<P: Copy>(address: *const P) -> Result<P, isize> {
    if address.is_null() {
        Err(NULL_POINTER_ARGUMENT)
    } else {
        Ok(address.read_unaligned())
    }
}

unsafe fn permute_map<const COUNT: usize>(map: *const u8) -> Result<[usize; COUNT], isize> {
    let map: [u8; COUNT] = pixel(map.cast())?;
    if map.iter().any(|&place| place as usize >= COUNT) {
        return Err(INVALID_PARAMETER);
    }
    Ok(map.map(usize::from))
}

extern "C" fn permute<S: Copy, const COUNT: usize>(
    source: *const Buffer,
    target: *const Buffer,
    map: *const u8,
    flags: u32,
) -> isize {
    match unsafe { permute_map::<COUNT>(map) } {
        Ok(map) => unsafe { map_pixels(source, target, flags, |from: [S; COUNT]| map.map(|place| from[place])) },
        Err(error) => error,
    }
}

/// Permutes, but channels the mask names come from `background`.
extern "C" fn permute_with_insert<S: Copy>(
    source: *const Buffer,
    target: *const Buffer,
    map: *const u8,
    mask: u8,
    background: *const [S; 4],
    flags: u32,
) -> isize {
    let (map, background) = match unsafe { (permute_map::<4>(map), pixel(background)) } {
        (Ok(map), Ok(background)) => (map, background),
        (Err(error), _) | (_, Err(error)) => return error,
    };
    unsafe {
        map_pixels(source, target, flags, |from: [S; 4]| {
            std::array::from_fn::<S, 4, _>(|channel| {
                if named(mask, channel) {
                    background[channel]
                } else {
                    from[map[channel]]
                }
            })
        })
    }
}

/// Calls `work` with each destination place after checking `sources` cover the destination.
unsafe fn across<const COUNT: usize>(
    sources: [(*const Buffer, usize); COUNT],
    target: *const Buffer,
    target_size: usize,
    work: impl Fn(&[Buffer; COUNT], Buffer, usize, usize),
) -> Result<(), isize> {
    let target = Buffer::read(target, target_size)?;
    let mut read = [target; COUNT];
    for (slot, (buffer, size)) in read.iter_mut().zip(sources) {
        *slot = Buffer::read(buffer, size)?;
        if slot.width < target.width || slot.height < target.height {
            return Err(ROI_LARGER_THAN_INPUT);
        }
    }
    for y in 0..target.height {
        for x in 0..target.width {
            work(&read, target, x, y);
        }
    }
    Ok(())
}

/// Replaces the named channels with a single-channel buffer's values.
extern "C" fn overwrite<S: Copy>(
    replacement: *const Buffer,
    original: *const Buffer,
    target: *const Buffer,
    mask: u8,
    flags: u32,
) -> isize {
    status(flags, || unsafe {
        let sources = [(replacement, size_of::<S>()), (original, size_of::<[S; 4]>())];
        across(sources, target, size_of::<[S; 4]>(), |sources, target, x, y| {
            let value: S = sources[0].get(x, y);
            let mut made: [S; 4] = sources[1].get(x, y);
            for (channel, slot) in made.iter_mut().enumerate() {
                if named(mask, channel) {
                    *slot = value;
                }
            }
            target.set(x, y, made);
        })
    })
}

extern "C" fn overwrite_with_scalar<S: Copy>(
    value: S,
    source: *const Buffer,
    target: *const Buffer,
    mask: u8,
    flags: u32,
) -> isize {
    unsafe {
        map_pixels(source, target, flags, |mut from: [S; 4]| {
            for (channel, slot) in from.iter_mut().enumerate() {
                if named(mask, channel) {
                    *slot = value;
                }
            }
            from
        })
    }
}

extern "C" fn overwrite_with_pixel<S: Copy>(
    value: *const [S; 4],
    source: *const Buffer,
    target: *const Buffer,
    mask: u8,
    flags: u32,
) -> isize {
    match unsafe { pixel(value) } {
        Ok(value) => unsafe {
            map_pixels(source, target, flags, |from: [S; 4]| {
                std::array::from_fn::<S, 4, _>(|channel| {
                    if named(mask, channel) {
                        value[channel]
                    } else {
                        from[channel]
                    }
                })
            })
        },
        Err(error) => error,
    }
}

/// Fills a single-channel buffer with one value.
extern "C" fn fill_plane<S: Copy>(value: S, target: *const Buffer, flags: u32) -> isize {
    status(flags, || unsafe {
        let target = Buffer::read(target, size_of::<S>())?;
        for y in 0..target.height {
            for x in 0..target.width {
                target.set(x, y, value);
            }
        }
        Ok(())
    })
}

/// Fills every pixel with one color.
extern "C" fn fill_pixels<P: Copy>(target: *const Buffer, color: *const P, flags: u32) -> isize {
    status(flags, || unsafe {
        let color = pixel(color)?;
        let target = Buffer::read(target, size_of::<P>())?;
        for y in 0..target.height {
            for x in 0..target.width {
                target.set(x, y, color);
            }
        }
        Ok(())
    })
}

extern "C" fn extract<S: Copy>(source: *const Buffer, target: *const Buffer, channel: isize, flags: u32) -> isize {
    if !(0..4).contains(&channel) {
        return INVALID_PARAMETER;
    }
    unsafe { map_pixels(source, target, flags, |from: [S; 4]| from[channel as usize]) }
}

/// The named channels from the first source, the others from the second.
extern "C" fn select<S: Copy>(
    chosen: *const Buffer,
    original: *const Buffer,
    target: *const Buffer,
    mask: u8,
    flags: u32,
) -> isize {
    status(flags, || unsafe {
        let size = size_of::<[S; 4]>();
        across(
            [(chosen, size), (original, size)],
            target,
            size,
            |sources, target, x, y| {
                let new: [S; 4] = sources[0].get(x, y);
                let old: [S; 4] = sources[1].get(x, y);
                target.set(
                    x,
                    y,
                    std::array::from_fn::<S, 4, _>(|channel| {
                        if named(mask, channel) {
                            new[channel]
                        } else {
                            old[channel]
                        }
                    }),
                );
            },
        )
    })
}

extern "C" fn swap_bytes(source: *const Buffer, target: *const Buffer, flags: u32) -> isize {
    unsafe { map_pixels(source, target, flags, u16::swap_bytes) }
}

/// Registers the channel functions.
pub(super) fn register(registry: &mut Registry) {
    macro_rules! four_channel {
        ($($ending:literal => $kind:ty),*) => {$(
            registry.function(concat!("vImagePermuteChannels_ARGB", $ending), permute::<$kind, 4> as usize);
            registry.function(
                concat!("vImagePermuteChannelsWithMaskedInsert_ARGB", $ending),
                permute_with_insert::<$kind> as usize,
            );
            registry.function(
                concat!("vImageOverwriteChannelsWithPixel_ARGB", $ending),
                overwrite_with_pixel::<$kind> as usize,
            );
            registry.function(concat!("vImageExtractChannel_ARGB", $ending), extract::<$kind> as usize);
        )*};
    }
    four_channel!("8888" => u8, "16U" => u16, "16F" => Half, "FFFF" => f32);
    registry.function("vImagePermuteChannels_RGB888", permute::<u8, 3> as usize);
    registry.function("vImageOverwriteChannels_ARGB8888", overwrite::<u8> as usize);
    registry.function("vImageOverwriteChannels_ARGBFFFF", overwrite::<f32> as usize);
    registry.function(
        "vImageOverwriteChannelsWithScalar_ARGB8888",
        overwrite_with_scalar::<u8> as usize,
    );
    registry.function(
        "vImageOverwriteChannelsWithScalar_ARGBFFFF",
        overwrite_with_scalar::<f32> as usize,
    );
    registry.function("vImageOverwriteChannelsWithScalar_Planar8", fill_plane::<u8> as usize);
    registry.function("vImageOverwriteChannelsWithScalar_PlanarF", fill_plane::<f32> as usize);
    registry.function(
        "vImageOverwriteChannelsWithScalar_Planar16F",
        fill_plane::<u16> as usize,
    );
    registry.function(
        "vImageOverwriteChannelsWithScalar_Planar16U",
        fill_plane::<u16> as usize,
    );
    registry.function(
        "vImageOverwriteChannelsWithScalar_Planar16S",
        fill_plane::<i16> as usize,
    );
    registry.function("vImageSelectChannels_ARGB8888", select::<u8> as usize);
    registry.function("vImageSelectChannels_ARGBFFFF", select::<f32> as usize);
    registry.function("vImageByteSwap_Planar16U", swap_bytes as usize);
    macro_rules! fills {
        ($($name:literal => $kind:ty),*) => {$(
            registry.function(concat!("vImageBufferFill_", $name), fill_pixels::<$kind> as usize);
        )*};
    }
    fills!(
        "ARGB8888" => [u8; 4], "ARGB16U" => [u16; 4], "ARGB16S" => [i16; 4], "ARGB16F" => [u16; 4],
        "ARGBFFFF" => [f32; 4], "CbCr8" => [u8; 2], "CbCr16U" => [u16; 2], "CbCr16S" => [i16; 2],
        "CbCr16F" => [u16; 2]
    );
}
