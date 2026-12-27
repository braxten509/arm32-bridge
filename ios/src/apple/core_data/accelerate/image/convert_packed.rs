//! vImage's conversions to and from 16-bit and 10-bit packed pixels: 565, 1555, 5551 and 2101010.
//!
//! Used by `super::register`. Uses `super` for buffers, `super::channels` and `loader::symbols`.
//!
//! Widening repeats the value over the wider range with rounding; narrowing rounds to nearest.
//!
//! Main parts, in order: the packings, unpacking, packing, the planar forms, 10-bit words, and `register`.

use super::channels::pixel;
use super::{read_planes, status, Buffer, INVALID_PARAMETER, ROI_LARGER_THAN_INPUT};
use crate::loader::symbols::Registry;

// The 16-bit layouts, as numbers so they can be generic parameters.
const RGB_565: u8 = 0;
const ARGB_1555: u8 = 1;
const RGBA_5551: u8 = 2;

/// Each 16-bit layout's `(shift, bits)` for alpha, red, green and blue.
fn fields(layout: u8) -> [(u32, u32); 4] {
    match layout {
        RGB_565 => [(0, 0), (11, 5), (5, 6), (0, 5)],
        ARGB_1555 => [(15, 1), (10, 5), (5, 5), (0, 5)],
        _ => [(0, 1), (11, 5), (6, 5), (1, 5)],
    }
}

fn widen(value: u32, bits: u32) -> u8 {
    let most = (1 << bits) - 1;
    ((value * 255 + most / 2) / most) as u8
}

fn narrow(value: u8, bits: u32) -> u16 {
    let most = (1 << bits) - 1;
    ((u32::from(value) * most + 127) / 255) as u16
}

/// A packed pixel as `[alpha, red, green, blue]`; `alpha` answers for layouts without one.
#[inline(always)]
fn unpack<const LAYOUT: u8>(word: u16, alpha: u8) -> [u8; 4] {
    fields(LAYOUT).map(|(shift, bits)| {
        if bits == 0 {
            alpha
        } else {
            widen((u32::from(word) >> shift) & ((1 << bits) - 1), bits)
        }
    })
}

#[inline(always)]
fn pack<const LAYOUT: u8>(argb: [u8; 4]) -> u16 {
    fields(LAYOUT)
        .iter()
        .zip(argb)
        .filter(|((_, bits), _)| *bits > 0)
        .fold(0, |word, (&(shift, bits), value)| word | narrow(value, bits) << shift)
}

/// Runs `work(x, y)` over a target checked against a source of `source_size` byte pixels.
unsafe fn each(
    source: *const Buffer,
    source_size: usize,
    target: *const Buffer,
    target_size: usize,
    work: impl Fn(&Buffer, &Buffer, usize, usize),
) -> Result<(), isize> {
    let target = Buffer::read(target, target_size)?;
    let source = Buffer::read(source, source_size)?;
    if source.width < target.width || source.height < target.height {
        return Err(ROI_LARGER_THAN_INPUT);
    }
    for y in 0..target.height {
        for x in 0..target.width {
            work(&source, &target, x, y);
        }
    }
    Ok(())
}

/// The order an `[alpha, red, green, blue]` value takes in an 8888 pixel: ARGB, BGRA or RGBA.
fn arranged(order: u8, [alpha, red, green, blue]: [u8; 4]) -> [u8; 4] {
    match order {
        0 => [alpha, red, green, blue],
        1 => [blue, green, red, alpha],
        _ => [red, green, blue, alpha],
    }
}

fn read_back(order: u8, pixel: [u8; 4]) -> [u8; 4] {
    match order {
        0 => pixel,
        1 => [pixel[3], pixel[2], pixel[1], pixel[0]],
        _ => [pixel[3], pixel[0], pixel[1], pixel[2]],
    }
}

/// Unpacks into 8888 pixels, with a constant alpha.
extern "C" fn unpack_with_alpha<const LAYOUT: u8, const ORDER: u8>(
    alpha: u8,
    source: *const Buffer,
    target: *const Buffer,
    flags: u32,
) -> isize {
    status(flags, || unsafe {
        each(source, 2, target, 4, |source, target, x, y| {
            target.set(x, y, arranged(ORDER, unpack::<LAYOUT>(source.get(x, y), alpha)));
        })
    })
}

/// Unpacks into 8888 pixels, taking the packed pixel's own alpha.
extern "C" fn unpack_whole<const LAYOUT: u8, const ORDER: u8>(
    source: *const Buffer,
    target: *const Buffer,
    flags: u32,
) -> isize {
    unpack_with_alpha::<LAYOUT, ORDER>(255, source, target, flags)
}

extern "C" fn pack_pixels<const LAYOUT: u8, const ORDER: u8>(
    source: *const Buffer,
    target: *const Buffer,
    flags: u32,
) -> isize {
    status(flags, || unsafe {
        each(source, 4, target, 2, |source, target, x, y| {
            target.set(x, y, pack::<LAYOUT>(read_back(ORDER, source.get(x, y))));
        })
    })
}

extern "C" fn to_three<const LAYOUT: u8>(source: *const Buffer, target: *const Buffer, flags: u32) -> isize {
    status(flags, || unsafe {
        each(source, 2, target, 3, |source, target, x, y| {
            let [_, red, green, blue] = unpack::<LAYOUT>(source.get(x, y), 255);
            target.set(x, y, [red, green, blue]);
        })
    })
}

extern "C" fn from_three<const LAYOUT: u8>(source: *const Buffer, target: *const Buffer, flags: u32) -> isize {
    status(flags, || unsafe {
        each(source, 3, target, 2, |source, target, x, y| {
            let [red, green, blue]: [u8; 3] = source.get(x, y);
            target.set(x, y, pack::<LAYOUT>([255, red, green, blue]));
        })
    })
}

/// Unpacks into one plane per channel; `FIRST` is the first field wanted (0 with alpha, 1 without).
unsafe fn into_planes<const LAYOUT: u8, const COUNT: usize>(
    source: *const Buffer,
    targets: [*const Buffer; COUNT],
) -> Result<(), isize> {
    let source = Buffer::read(source, 2)?;
    let mut planes = [source; COUNT];
    for (plane, target) in planes.iter_mut().zip(targets) {
        *plane = Buffer::read(target, 1)?;
        if plane.width > source.width || plane.height > source.height {
            return Err(ROI_LARGER_THAN_INPUT);
        }
    }
    for y in 0..planes[0].height {
        for x in 0..planes[0].width {
            let argb = unpack::<LAYOUT>(source.get(x, y), 255);
            for (plane, value) in planes.iter().zip(&argb[4 - COUNT..]) {
                plane.set(x, y, *value);
            }
        }
    }
    Ok(())
}

extern "C" fn into_three_planes<const LAYOUT: u8>(
    source: *const Buffer,
    red: *const Buffer,
    green: *const Buffer,
    blue: *const Buffer,
    flags: u32,
) -> isize {
    status(flags, || unsafe {
        into_planes::<LAYOUT, 3>(source, [red, green, blue])
    })
}

extern "C" fn into_four_planes<const LAYOUT: u8>(
    source: *const Buffer,
    alpha: *const Buffer,
    red: *const Buffer,
    green: *const Buffer,
    blue: *const Buffer,
    flags: u32,
) -> isize {
    status(flags, || unsafe {
        into_planes::<LAYOUT, 4>(source, [alpha, red, green, blue])
    })
}

extern "C" fn from_three_planes<const LAYOUT: u8>(
    red: *const Buffer,
    green: *const Buffer,
    blue: *const Buffer,
    target: *const Buffer,
    flags: u32,
) -> isize {
    status(flags, || unsafe {
        let target = Buffer::read(target, 2)?;
        let planes = read_planes([red, green, blue], 1, target.width, target.height)?;
        for y in 0..target.height {
            for x in 0..target.width {
                let [red, green, blue] = std::array::from_fn(|channel| planes[channel].get::<u8>(x, y));
                target.set(x, y, pack::<LAYOUT>([255, red, green, blue]));
            }
        }
        Ok(())
    })
}

extern "C" fn from_four_planes<const LAYOUT: u8>(
    alpha: *const Buffer,
    red: *const Buffer,
    green: *const Buffer,
    blue: *const Buffer,
    target: *const Buffer,
    flags: u32,
) -> isize {
    status(flags, || unsafe {
        let target = Buffer::read(target, 2)?;
        let planes = read_planes([alpha, red, green, blue], 1, target.width, target.height)?;
        for y in 0..target.height {
            for x in 0..target.width {
                target.set(
                    x,
                    y,
                    pack::<LAYOUT>(std::array::from_fn(|channel| planes[channel].get::<u8>(x, y))),
                );
            }
        }
        Ok(())
    })
}

/// The 10-bit codes that mean zero and full, and the range codes are held to.
#[derive(Clone, Copy)]
struct Range {
    zero: f32,
    full: f32,
    lowest: f32,
    highest: f32,
}

unsafe fn permute_of(map: *const u8) -> Result<[usize; 4], isize> {
    let map: [u8; 4] = pixel(map.cast())?;
    if map.iter().any(|&place| place > 3) {
        return Err(INVALID_PARAMETER);
    }
    Ok(map.map(usize::from))
}

/// One 2101010 (`HIGH_ALPHA`: two alpha bits on top) or 1010102 word as `[alpha, red, green, blue]`.
fn ten_fields<const HIGH_ALPHA: bool>(word: u32) -> [u32; 4] {
    if HIGH_ALPHA {
        [word >> 30, (word >> 20) & 0x3FF, (word >> 10) & 0x3FF, word & 0x3FF]
    } else {
        [word & 3, word >> 22, (word >> 12) & 0x3FF, (word >> 2) & 0x3FF]
    }
}

fn ten_word<const HIGH_ALPHA: bool>([alpha, red, green, blue]: [u32; 4]) -> u32 {
    if HIGH_ALPHA {
        alpha << 30 | red << 20 | green << 10 | blue
    } else {
        red << 22 | green << 12 | blue << 2 | alpha
    }
}

/// 10-bit words to four channels of `S`, whose full value is `FULL`.
unsafe fn widen_ten<const HIGH_ALPHA: bool, S: Copy>(
    source: *const Buffer,
    target: *const Buffer,
    range: Range,
    map: *const u8,
    make: impl Fn(f32) -> S,
) -> Result<(), isize> {
    let map = permute_of(map)?;
    each(source, 4, target, size_of::<[S; 4]>(), |source, target, x, y| {
        let [alpha, colors @ ..] = ten_fields::<HIGH_ALPHA>(source.get::<u32>(x, y));
        let color = |code: u32| (code as f32 - range.zero) / (range.full - range.zero);
        let argb = [alpha as f32 / 3.0, color(colors[0]), color(colors[1]), color(colors[2])];
        target.set(x, y, map.map(|place| make(argb[place])));
    })
}

unsafe fn narrow_ten<const HIGH_ALPHA: bool, S: Copy>(
    source: *const Buffer,
    target: *const Buffer,
    range: Range,
    map: *const u8,
    read: impl Fn(S) -> f32,
) -> Result<(), isize> {
    let map = permute_of(map)?;
    each(source, size_of::<[S; 4]>(), target, 4, |source, target, x, y| {
        let pixel: [S; 4] = source.get(x, y);
        let argb: [f32; 4] = map.map(|place| read(pixel[place]));
        let code = |value: f32| {
            let code = value * (range.full - range.zero) + range.zero;
            code.clamp(range.lowest, range.highest.max(range.lowest)).round() as u32
        };
        let alpha = (argb[0].clamp(0.0, 1.0) * 3.0).round() as u32;
        target.set(
            x,
            y,
            ten_word::<HIGH_ALPHA>([alpha, code(argb[1]), code(argb[2]), code(argb[3])]),
        );
    })
}

/// The range of a packing without video range arguments: all 1024 codes.
const WHOLE: Range = Range {
    zero: 0.0,
    full: 1023.0,
    lowest: 0.0,
    highest: 1023.0,
};

extern "C" fn ten_to_bytes<const HIGH_ALPHA: bool>(
    source: *const Buffer,
    target: *const Buffer,
    zero: i32,
    full: i32,
    map: *const u8,
    flags: u32,
) -> isize {
    let range = Range {
        zero: zero as f32,
        full: full as f32,
        ..WHOLE
    };
    status(flags, || unsafe {
        widen_ten::<HIGH_ALPHA, u8>(source, target, range, map, |value| {
            (value.clamp(0.0, 1.0) * 255.0 + 0.5) as u8
        })
    })
}

extern "C" fn ten_to_words<const HIGH_ALPHA: bool>(
    source: *const Buffer,
    target: *const Buffer,
    zero: i32,
    full: i32,
    map: *const u8,
    flags: u32,
) -> isize {
    let range = Range {
        zero: zero as f32,
        full: full as f32,
        ..WHOLE
    };
    status(flags, || unsafe {
        widen_ten::<HIGH_ALPHA, u16>(source, target, range, map, |value| {
            (value.clamp(0.0, 1.0) * 65535.0 + 0.5) as u16
        })
    })
}

extern "C" fn bytes_to_ten<const HIGH_ALPHA: bool>(
    source: *const Buffer,
    target: *const Buffer,
    zero: i32,
    full: i32,
    lowest: i32,
    highest: i32,
    map: *const u8,
    flags: u32,
) -> isize {
    let range = Range {
        zero: zero as f32,
        full: full as f32,
        lowest: lowest as f32,
        highest: highest as f32,
    };
    status(flags, || unsafe {
        narrow_ten::<HIGH_ALPHA, u8>(source, target, range, map, |value| f32::from(value) / 255.0)
    })
}

extern "C" fn words_to_ten<const HIGH_ALPHA: bool>(
    source: *const Buffer,
    target: *const Buffer,
    zero: i32,
    full: i32,
    lowest: i32,
    highest: i32,
    map: *const u8,
    flags: u32,
) -> isize {
    let range = Range {
        zero: zero as f32,
        full: full as f32,
        lowest: lowest as f32,
        highest: highest as f32,
    };
    status(flags, || unsafe {
        narrow_ten::<HIGH_ALPHA, u16>(source, target, range, map, |value| f32::from(value) / 65535.0)
    })
}

/// Registers the packed pixel conversions.
pub(super) fn register(registry: &mut Registry) {
    macro_rules! named {
        ($($name:literal => $function:expr),* $(,)?) => {$(
            registry.function(concat!("vImageConvert_", $name), $function as usize);
        )*};
    }
    named!(
        "RGB565toARGB8888" => unpack_with_alpha::<RGB_565, 0>,
        "RGB565toBGRA8888" => unpack_with_alpha::<RGB_565, 1>,
        "RGB565toRGBA8888" => unpack_with_alpha::<RGB_565, 2>,
        "ARGB8888toRGB565" => pack_pixels::<RGB_565, 0>, "BGRA8888toRGB565" => pack_pixels::<RGB_565, 1>,
        "RGBA8888toRGB565" => pack_pixels::<RGB_565, 2>,
        "RGB565toRGB888" => to_three::<RGB_565>, "RGB888toRGB565" => from_three::<RGB_565>,
        "RGB565toPlanar8" => into_three_planes::<RGB_565>, "Planar8toRGB565" => from_three_planes::<RGB_565>,
        "ARGB1555toARGB8888" => unpack_whole::<ARGB_1555, 0>,
        "ARGB8888toARGB1555" => pack_pixels::<ARGB_1555, 0>,
        "ARGB1555toPlanar8" => into_four_planes::<ARGB_1555>, "Planar8toARGB1555" => from_four_planes::<ARGB_1555>,
        "RGBA5551toRGBA8888" => unpack_whole::<RGBA_5551, 2>,
        "RGBA8888toRGBA5551" => pack_pixels::<RGBA_5551, 2>,
        "RGBA5551toRGB888" => to_three::<RGBA_5551>, "RGB888toRGBA5551" => from_three::<RGBA_5551>,
        "ARGB2101010ToARGB8888" => ten_to_bytes::<true>, "ARGB2101010ToARGB16U" => ten_to_words::<true>,
        "ARGB8888ToARGB2101010" => bytes_to_ten::<true>, "ARGB16UToARGB2101010" => words_to_ten::<true>,
        "RGBA1010102ToARGB8888" => ten_to_bytes::<false>, "RGBA1010102ToARGB16U" => ten_to_words::<false>,
        "ARGB8888ToRGBA1010102" => bytes_to_ten::<false>, "ARGB16UToRGBA1010102" => words_to_ten::<false>,
    );
}
