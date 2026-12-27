//! vImage's conversions between sample depths: 8, 12 and 16-bit integers, fixed point, half and float.
//!
//! Used by `super::register`. Uses `super` for buffers and `loader::symbols`.
//!
//! These work sample by sample, so a multichannel buffer converts when its width counts samples.
//!
//! Main parts, in order: the float ranges, offset and scale conversions, the fixed conversions, packed
//! 12-bit, and `register`.

use super::{map_pixels, status, Buffer, Half, ROI_LARGER_THAN_INPUT};
use crate::loader::symbols::Registry;

/// 1.0 in the signed 4.12 fixed format.
const ONE_FIXED: f32 = 4096.0;
const LARGEST_12: u32 = 4095;

fn byte(value: f32) -> u8 {
    (value + 0.5) as u8
}

fn word(value: f32) -> u16 {
    (value + 0.5) as u16
}

/// `[0, 255]` onto `[minimum, maximum]`; Apple passes the maximum first.
extern "C" fn bytes_to_floats(
    source: *const Buffer,
    target: *const Buffer,
    maximum: f32,
    minimum: f32,
    flags: u32,
) -> isize {
    let step = (maximum - minimum) / 255.0;
    unsafe { map_pixels(source, target, flags, |value: u8| f32::from(value) * step + minimum) }
}

extern "C" fn floats_to_bytes(
    source: *const Buffer,
    target: *const Buffer,
    maximum: f32,
    minimum: f32,
    flags: u32,
) -> isize {
    let step = 255.0 / (maximum - minimum);
    unsafe {
        map_pixels(source, target, flags, |value: f32| {
            byte(((value - minimum) * step).clamp(0.0, 255.0))
        })
    }
}

/// `value * scale + offset`.
extern "C" fn signed_to_floats(
    source: *const Buffer,
    target: *const Buffer,
    offset: f32,
    scale: f32,
    flags: u32,
) -> isize {
    unsafe { map_pixels(source, target, flags, |value: i16| f32::from(value) * scale + offset) }
}

extern "C" fn unsigned_to_floats(
    source: *const Buffer,
    target: *const Buffer,
    offset: f32,
    scale: f32,
    flags: u32,
) -> isize {
    unsafe { map_pixels(source, target, flags, |value: u16| f32::from(value) * scale + offset) }
}

/// `(value - offset) / scale`, rounded and held.
extern "C" fn floats_to_signed(
    source: *const Buffer,
    target: *const Buffer,
    offset: f32,
    scale: f32,
    flags: u32,
) -> isize {
    unsafe {
        map_pixels(source, target, flags, |value: f32| {
            ((value - offset) / scale).round_ties_even() as i16
        })
    }
}

extern "C" fn floats_to_unsigned(
    source: *const Buffer,
    target: *const Buffer,
    offset: f32,
    scale: f32,
    flags: u32,
) -> isize {
    unsafe {
        map_pixels(source, target, flags, |value: f32| {
            ((value - offset) / scale).round_ties_even() as u16
        })
    }
}

/// Makes `name(source, target, flags)` from the conversion of one sample.
macro_rules! plain {
    ($($name:ident: ($value:ident: $from:ty) -> $to:ty = $body:expr;)*) => {$(
        extern "C" fn $name(source: *const Buffer, target: *const Buffer, flags: u32) -> isize {
            unsafe { map_pixels(source, target, flags, |$value: $from| -> $to { $body }) }
        }
    )*};
}

plain! {
    words_to_bytes: (value: u16) -> u8 = ((u32::from(value) * 255 + 32767) / 65535) as u8;
    bytes_to_words: (value: u8) -> u16 = u16::from(value) * 257;
    halves_to_words: (value: Half) -> u16 = word((value.single() * 65535.0).clamp(0.0, 65535.0));
    words_to_halves: (value: u16) -> Half = Half::from_single(f32::from(value) / 65535.0);
    halves_to_floats: (value: Half) -> f32 = value.single();
    floats_to_halves: (value: f32) -> Half = Half::from_single(value);
    bytes_to_halves: (value: u8) -> Half = Half::from_single(f32::from(value) / 255.0);
    halves_to_bytes: (value: Half) -> u8 = byte((value.single() * 255.0).clamp(0.0, 255.0));
    fixed_to_floats: (value: i16) -> f32 = f32::from(value) / ONE_FIXED;
    floats_to_fixed: (value: f32) -> i16 = (value * ONE_FIXED).round() as i16;
    fixed_to_words: (value: i16) -> u16 = word((f32::from(value) / ONE_FIXED * 65535.0).clamp(0.0, 65535.0));
    words_to_fixed: (value: u16) -> i16 = (f32::from(value) / 65535.0 * ONE_FIXED).round() as i16;
    fixed_to_bytes: (value: i16) -> u8 = byte((f32::from(value) / ONE_FIXED * 255.0).clamp(0.0, 255.0));
    bytes_to_fixed: (value: u8) -> i16 = (f32::from(value) / 255.0 * ONE_FIXED).round() as i16;
    fixed_to_halves: (value: i16) -> Half = Half::from_single(f32::from(value) / ONE_FIXED);
    halves_to_fixed: (value: Half) -> i16 = (value.single() * ONE_FIXED).round() as i16;
}

/// Two 12-bit samples in three bytes, most significant bits first.
fn packed_value(row: *const u8, index: usize) -> u32 {
    unsafe {
        let start = row.add(index / 2 * 3);
        if index.is_multiple_of(2) {
            u32::from(*start) << 4 | u32::from(*start.add(1)) >> 4
        } else {
            u32::from(*start.add(1) & 0x0F) << 8 | u32::from(*start.add(2))
        }
    }
}

extern "C" fn twelve_to_words(source: *const Buffer, target: *const Buffer, flags: u32) -> isize {
    status(flags, || unsafe {
        let target = Buffer::read(target, 2)?;
        let source = Buffer::read(source, 1)?;
        if source.height < target.height || source.row_bytes * 2 < target.width * 3 {
            return Err(ROI_LARGER_THAN_INPUT);
        }
        for y in 0..target.height {
            for x in 0..target.width {
                let value = packed_value(source.row(y), x);
                target.set(x, y, ((value * 65535 + LARGEST_12 / 2) / LARGEST_12) as u16);
            }
        }
        Ok(())
    })
}

extern "C" fn words_to_twelve(source: *const Buffer, target: *const Buffer, flags: u32) -> isize {
    status(flags, || unsafe {
        let source = Buffer::read(source, 2)?;
        let target = Buffer::read(target, 1)?;
        if target.row_bytes * 2 < target.width * 3 || source.width < target.width || source.height < target.height {
            return Err(ROI_LARGER_THAN_INPUT);
        }
        for y in 0..target.height {
            let row = target.row(y);
            for x in 0..target.width {
                let value = (u32::from(source.get::<u16>(x, y)) * LARGEST_12 + 32767) / 65535;
                let start = row.add(x / 2 * 3);
                if x.is_multiple_of(2) {
                    *start = (value >> 4) as u8;
                    *start.add(1) = ((value & 0x0F) << 4) as u8;
                } else {
                    *start.add(1) |= (value >> 8) as u8;
                    *start.add(2) = value as u8;
                }
            }
        }
        Ok(())
    })
}

/// Registers the depth conversions.
pub(super) fn register(registry: &mut Registry) {
    macro_rules! named {
        ($($name:literal => $function:ident),* $(,)?) => {$(
            registry.function(concat!("vImageConvert_", $name), $function as usize);
        )*};
    }
    named!(
        "Planar8toPlanarF" => bytes_to_floats, "PlanarFtoPlanar8" => floats_to_bytes,
        "16SToF" => signed_to_floats, "16UToF" => unsigned_to_floats,
        "FTo16S" => floats_to_signed, "FTo16U" => floats_to_unsigned,
        "16UToPlanar8" => words_to_bytes, "16UtoPlanar8" => words_to_bytes, "Planar8To16U" => bytes_to_words,
        "Planar8to16U" => bytes_to_words, "16Fto16U" => halves_to_words, "16Uto16F" => words_to_halves,
        "Planar16FtoPlanarF" => halves_to_floats, "PlanarFtoPlanar16F" => floats_to_halves,
        "Planar8toPlanar16F" => bytes_to_halves, "Planar16FtoPlanar8" => halves_to_bytes,
        "16Q12toF" => fixed_to_floats, "FTo16Q12" => floats_to_fixed, "16Q12to16U" => fixed_to_words,
        "16Uto16Q12" => words_to_fixed, "16Q12to8" => fixed_to_bytes, "16Q12toPlanar8" => fixed_to_bytes,
        "Planar8to16Q12" => bytes_to_fixed, "8to16Q12" => bytes_to_fixed, "16Q12to16F" => fixed_to_halves,
        "16Fto16Q12" => halves_to_fixed, "12UTo16U" => twelve_to_words, "16UTo12U" => words_to_twelve,
    );
}
