//! vImage's conversions between planar buffers and interleaved RGB, ARGB, BGRA and RGBA pixels.
//!
//! Used by `super::register`. Uses `super` for buffers, `super::channels` and `loader::symbols`.
//!
//! An order says where red, green, blue and alpha sit in an interleaved pixel.
//!
//! Main parts, in order: interleaving and splitting planes, RGB to and from four channels, the float
//! range forms, chunky buffers, and `register`.

use super::channels::pixel;
use super::{
    map_pixels, read_planes, status, Buffer, Sample, INVALID_PARAMETER, NULL_POINTER_ARGUMENT, ROI_LARGER_THAN_INPUT,
};
use crate::loader::symbols::Registry;

/// The places of red, green, blue and alpha in memory.
const ARGB: usize = 0;
const BGRA: usize = 1;
const RGBA: usize = 2;

fn places(order: usize) -> [usize; 4] {
    match order {
        BGRA => [2, 1, 0, 3],
        RGBA => [0, 1, 2, 3],
        _ => [1, 2, 3, 0],
    }
}

/// `N` planes into one pixel each.
unsafe fn interleave<S: Copy + Default, const COUNT: usize>(
    sources: [*const Buffer; COUNT],
    target: *const Buffer,
) -> Result<(), isize> {
    let target = Buffer::read(target, size_of::<[S; COUNT]>())?;
    let planes = read_planes(sources, size_of::<S>(), target.width, target.height)?;
    for y in 0..target.height {
        for x in 0..target.width {
            target.set(
                x,
                y,
                std::array::from_fn::<S, COUNT, _>(|channel| planes[channel].get(x, y)),
            );
        }
    }
    Ok(())
}

/// One pixel each into `N` planes.
unsafe fn split<S: Copy, const COUNT: usize>(
    source: *const Buffer,
    targets: [*const Buffer; COUNT],
) -> Result<(), isize> {
    let source = Buffer::read(source, size_of::<[S; COUNT]>())?;
    let mut planes = [source; COUNT];
    for (plane, target) in planes.iter_mut().zip(targets) {
        *plane = Buffer::read(target, size_of::<S>())?;
        if plane.width > source.width || plane.height > source.height {
            return Err(ROI_LARGER_THAN_INPUT);
        }
    }
    for y in 0..planes[0].height {
        for x in 0..planes[0].width {
            let value: [S; COUNT] = source.get(x, y);
            for (plane, part) in planes.iter().zip(value) {
                plane.set(x, y, part);
            }
        }
    }
    Ok(())
}

extern "C" fn join_three<S: Copy + Default>(
    first: *const Buffer,
    second: *const Buffer,
    third: *const Buffer,
    target: *const Buffer,
    flags: u32,
) -> isize {
    status(flags, || unsafe { interleave::<S, 3>([first, second, third], target) })
}

extern "C" fn split_three<S: Copy>(
    source: *const Buffer,
    first: *const Buffer,
    second: *const Buffer,
    third: *const Buffer,
    flags: u32,
) -> isize {
    status(flags, || unsafe { split::<S, 3>(source, [first, second, third]) })
}

extern "C" fn join_four<S: Copy + Default>(
    first: *const Buffer,
    second: *const Buffer,
    third: *const Buffer,
    fourth: *const Buffer,
    target: *const Buffer,
    flags: u32,
) -> isize {
    status(flags, || unsafe {
        interleave::<S, 4>([first, second, third, fourth], target)
    })
}

extern "C" fn split_four<S: Copy>(
    source: *const Buffer,
    first: *const Buffer,
    second: *const Buffer,
    third: *const Buffer,
    fourth: *const Buffer,
    flags: u32,
) -> isize {
    status(flags, || unsafe {
        split::<S, 4>(source, [first, second, third, fourth])
    })
}

/// Three color planes and one constant for the fourth channel, which leads (`XRGB`) or trails (`BGRX`).
unsafe fn join_with_constant<S: Copy>(
    colors: [*const Buffer; 3],
    constant: S,
    leading: bool,
    target: *const Buffer,
) -> Result<(), isize> {
    let target = Buffer::read(target, size_of::<[S; 4]>())?;
    let planes = read_planes(colors, size_of::<S>(), target.width, target.height)?;
    for y in 0..target.height {
        for x in 0..target.width {
            let [first, second, third]: [S; 3] = std::array::from_fn(|channel| planes[channel].get(x, y));
            let value = if leading {
                [constant, first, second, third]
            } else {
                [first, second, third, constant]
            };
            target.set(x, y, value);
        }
    }
    Ok(())
}

extern "C" fn join_leading<S: Copy>(
    constant: S,
    first: *const Buffer,
    second: *const Buffer,
    third: *const Buffer,
    target: *const Buffer,
    flags: u32,
) -> isize {
    status(flags, || unsafe {
        join_with_constant([first, second, third], constant, true, target)
    })
}

extern "C" fn join_trailing<S: Copy>(
    first: *const Buffer,
    second: *const Buffer,
    third: *const Buffer,
    constant: S,
    target: *const Buffer,
    flags: u32,
) -> isize {
    status(flags, || unsafe {
        join_with_constant([first, second, third], constant, false, target)
    })
}

/// Splits `XRGB` (`LEADING`) or `BGRX` into the three color planes.
extern "C" fn drop_fourth<S: Copy, const LEADING: bool>(
    source: *const Buffer,
    first: *const Buffer,
    second: *const Buffer,
    third: *const Buffer,
    flags: u32,
) -> isize {
    let start = usize::from(LEADING);
    status(flags, || unsafe {
        let source = Buffer::read(source, size_of::<[S; 4]>())?;
        let mut planes = [source; 3];
        for (plane, target) in planes.iter_mut().zip([first, second, third]) {
            *plane = Buffer::read(target, size_of::<S>())?;
            if plane.width > source.width || plane.height > source.height {
                return Err(ROI_LARGER_THAN_INPUT);
            }
        }
        for y in 0..planes[0].height {
            for x in 0..planes[0].width {
                let value: [S; 4] = source.get(x, y);
                for (channel, plane) in planes.iter().enumerate() {
                    plane.set(x, y, value[start + channel]);
                }
            }
        }
        Ok(())
    })
}

/// RGB to four channels, with alpha from a plane or a constant.
extern "C" fn add_alpha<S: Sample, const ORDER: usize, const WHITE: u32>(
    source: *const Buffer,
    alpha_plane: *const Buffer,
    alpha: S,
    target: *const Buffer,
    premultiply: bool,
    flags: u32,
) -> isize {
    status(flags, || unsafe {
        let target = Buffer::read(target, size_of::<[S; 4]>())?;
        let source = Buffer::read(source, size_of::<[S; 3]>())?;
        let plane = if alpha_plane.is_null() {
            None
        } else {
            Some(Buffer::read(alpha_plane, size_of::<S>())?)
        };
        if source.width < target.width || source.height < target.height {
            return Err(ROI_LARGER_THAN_INPUT);
        }
        // The channel value that means opaque: 255, 65535, or (0 standing for) 1.0.
        let white = if WHITE == 0 { 1.0 } else { WHITE as f32 };
        let places = places(ORDER);
        for y in 0..target.height {
            for x in 0..target.width {
                let color: [S; 3] = source.get(x, y);
                let opacity = plane.map_or(alpha, |plane| plane.get(x, y));
                let factor = opacity.value() / white;
                let mut made = [opacity; 4];
                for channel in 0..3 {
                    made[places[channel]] = if premultiply {
                        S::from_value(color[channel].value() * factor)
                    } else {
                        color[channel]
                    };
                }
                target.set(x, y, made);
            }
        }
        Ok(())
    })
}

extern "C" fn drop_alpha<S: Copy, const ORDER: usize, const BLUE_FIRST: bool>(
    source: *const Buffer,
    target: *const Buffer,
    flags: u32,
) -> isize {
    let places = places(ORDER);
    unsafe {
        map_pixels(source, target, flags, |from: [S; 4]| {
            let color = [from[places[0]], from[places[1]], from[places[2]]];
            if BLUE_FIRST {
                [color[2], color[1], color[0]]
            } else {
                color
            }
        })
    }
}

/// Four maxima or minima a program passes by address.
unsafe fn four(values: *const f32) -> Result<[f32; 4], isize> {
    pixel(values.cast())
}

extern "C" fn byte_planes_to_floats(
    first: *const Buffer,
    second: *const Buffer,
    third: *const Buffer,
    fourth: *const Buffer,
    target: *const Buffer,
    maximum: *const f32,
    minimum: *const f32,
    flags: u32,
) -> isize {
    status(flags, || unsafe {
        let (maximum, minimum) = (four(maximum)?, four(minimum)?);
        let target = Buffer::read(target, 16)?;
        let planes = read_planes([first, second, third, fourth], 1, target.width, target.height)?;
        for y in 0..target.height {
            for x in 0..target.width {
                let made: [f32; 4] = std::array::from_fn(|channel| {
                    f32::from(planes[channel].get::<u8>(x, y)) * (maximum[channel] - minimum[channel]) / 255.0
                        + minimum[channel]
                });
                target.set(x, y, made);
            }
        }
        Ok(())
    })
}

fn to_byte_in_range(value: f32, minimum: f32, maximum: f32) -> u8 {
    (((value - minimum) * 255.0 / (maximum - minimum)).clamp(0.0, 255.0) + 0.5) as u8
}

extern "C" fn float_planes_to_bytes(
    first: *const Buffer,
    second: *const Buffer,
    third: *const Buffer,
    fourth: *const Buffer,
    target: *const Buffer,
    maximum: *const f32,
    minimum: *const f32,
    flags: u32,
) -> isize {
    status(flags, || unsafe {
        let (maximum, minimum) = (four(maximum)?, four(minimum)?);
        let target = Buffer::read(target, 4)?;
        let planes = read_planes([first, second, third, fourth], 4, target.width, target.height)?;
        for y in 0..target.height {
            for x in 0..target.width {
                let made: [u8; 4] = std::array::from_fn(|channel| {
                    to_byte_in_range(planes[channel].get(x, y), minimum[channel], maximum[channel])
                });
                target.set(x, y, made);
            }
        }
        Ok(())
    })
}

extern "C" fn bytes_to_float_planes(
    source: *const Buffer,
    first: *const Buffer,
    second: *const Buffer,
    third: *const Buffer,
    fourth: *const Buffer,
    maximum: *const f32,
    minimum: *const f32,
    flags: u32,
) -> isize {
    status(flags, || unsafe {
        let (maximum, minimum) = (four(maximum)?, four(minimum)?);
        let source = Buffer::read(source, 4)?;
        let planes = read_planes([first, second, third, fourth], 4, 0, 0)?;
        for (channel, plane) in planes.iter().enumerate() {
            if plane.width > source.width || plane.height > source.height {
                return Err(ROI_LARGER_THAN_INPUT);
            }
            for y in 0..plane.height {
                for x in 0..plane.width {
                    let value: [u8; 4] = source.get(x, y);
                    plane.set(
                        x,
                        y,
                        f32::from(value[channel]) * (maximum[channel] - minimum[channel]) / 255.0 + minimum[channel],
                    );
                }
            }
        }
        Ok(())
    })
}

extern "C" fn floats_to_byte_planes(
    source: *const Buffer,
    first: *const Buffer,
    second: *const Buffer,
    third: *const Buffer,
    fourth: *const Buffer,
    maximum: *const f32,
    minimum: *const f32,
    flags: u32,
) -> isize {
    status(flags, || unsafe {
        let (maximum, minimum) = (four(maximum)?, four(minimum)?);
        let source = Buffer::read(source, 16)?;
        let planes = read_planes([first, second, third, fourth], 1, 0, 0)?;
        for (channel, plane) in planes.iter().enumerate() {
            if plane.width > source.width || plane.height > source.height {
                return Err(ROI_LARGER_THAN_INPUT);
            }
            for y in 0..plane.height {
                for x in 0..plane.width {
                    let value: [f32; 4] = source.get(x, y);
                    plane.set(
                        x,
                        y,
                        to_byte_in_range(value[channel], minimum[channel], maximum[channel]),
                    );
                }
            }
        }
        Ok(())
    })
}

/// Channels scattered through memory (`stride` bytes between pixels) into planar buffers.
extern "C" fn chunky_to_planar<S: Copy>(
    channels: *const *const u8,
    planes: *const *const Buffer,
    count: u32,
    stride: usize,
    width: usize,
    height: usize,
    row_bytes: usize,
    flags: u32,
) -> isize {
    status(flags, || unsafe {
        if channels.is_null() || planes.is_null() {
            return Err(NULL_POINTER_ARGUMENT);
        }
        for channel in 0..count as usize {
            let start = channels.add(channel).read_unaligned();
            let plane = Buffer::read(planes.add(channel).read_unaligned(), size_of::<S>())?;
            if start.is_null() || stride == 0 {
                return Err(INVALID_PARAMETER);
            }
            for y in 0..height.min(plane.height) {
                for x in 0..width.min(plane.width) {
                    plane.set(x, y, start.add(y * row_bytes + x * stride).cast::<S>().read_unaligned());
                }
            }
        }
        Ok(())
    })
}

extern "C" fn planar_to_chunky<S: Copy>(
    planes: *const *const Buffer,
    channels: *const *mut u8,
    count: u32,
    stride: usize,
    width: usize,
    height: usize,
    row_bytes: usize,
    flags: u32,
) -> isize {
    status(flags, || unsafe {
        if channels.is_null() || planes.is_null() {
            return Err(NULL_POINTER_ARGUMENT);
        }
        for channel in 0..count as usize {
            let start = channels.add(channel).read_unaligned();
            let plane = Buffer::read(planes.add(channel).read_unaligned(), size_of::<S>())?;
            if start.is_null() || stride == 0 {
                return Err(INVALID_PARAMETER);
            }
            for y in 0..height.min(plane.height) {
                for x in 0..width.min(plane.width) {
                    start
                        .add(y * row_bytes + x * stride)
                        .cast::<S>()
                        .write_unaligned(plane.get(x, y));
                }
            }
        }
        Ok(())
    })
}

/// Registers the planar and interleaved conversions.
pub(super) fn register(registry: &mut Registry) {
    macro_rules! named {
        ($($name:literal => $function:expr),* $(,)?) => {$(
            registry.function(concat!("vImageConvert_", $name), $function as usize);
        )*};
    }
    named!(
        "Planar8toRGB888" => join_three::<u8>, "RGB888toPlanar8" => split_three::<u8>,
        "PlanarFtoRGBFFF" => join_three::<f32>, "RGBFFFtoPlanarF" => split_three::<f32>,
        "Planar16UtoRGB16U" => join_three::<u16>, "RGB16UtoPlanar16U" => split_three::<u16>,
        "Planar8toARGB8888" => join_four::<u8>, "ARGB8888toPlanar8" => split_four::<u8>,
        "PlanarFtoARGBFFFF" => join_four::<f32>, "ARGBFFFFtoPlanarF" => split_four::<f32>,
        "Planar16UtoARGB16U" => join_four::<u16>, "ARGB16UtoPlanar16U" => split_four::<u16>,
        "Planar8ToXRGB8888" => join_leading::<u8>, "Planar8ToBGRX8888" => join_trailing::<u8>,
        "PlanarFToXRGBFFFF" => join_leading::<f32>, "PlanarFToBGRXFFFF" => join_trailing::<f32>,
        "XRGB8888ToPlanar8" => drop_fourth::<u8, true>, "BGRX8888ToPlanar8" => drop_fourth::<u8, false>,
        "XRGBFFFFToPlanarF" => drop_fourth::<f32, true>, "BGRXFFFFToPlanarF" => drop_fourth::<f32, false>,
        "RGB888toARGB8888" => add_alpha::<u8, ARGB, 255>, "RGB888toBGRA8888" => add_alpha::<u8, BGRA, 255>,
        "RGB888toRGBA8888" => add_alpha::<u8, RGBA, 255>,
        "RGB16UtoARGB16U" => add_alpha::<u16, ARGB, 65535>, "RGB16UtoBGRA16U" => add_alpha::<u16, BGRA, 65535>,
        "RGB16UtoRGBA16U" => add_alpha::<u16, RGBA, 65535>,
        "RGBFFFtoARGBFFFF" => add_alpha::<f32, ARGB, 0>, "RGBFFFtoBGRAFFFF" => add_alpha::<f32, BGRA, 0>,
        "RGBFFFtoRGBAFFFF" => add_alpha::<f32, RGBA, 0>,
        "ARGB8888toRGB888" => drop_alpha::<u8, ARGB, false>, "BGRA8888toRGB888" => drop_alpha::<u8, BGRA, false>,
        "RGBA8888toRGB888" => drop_alpha::<u8, RGBA, false>, "RGBA8888toBGR888" => drop_alpha::<u8, RGBA, true>,
        "ARGB8888toBGR888" => drop_alpha::<u8, ARGB, true>, "BGRA8888toBGR888" => drop_alpha::<u8, BGRA, true>,
        "ARGB16UtoRGB16U" => drop_alpha::<u16, ARGB, false>, "BGRA16UtoRGB16U" => drop_alpha::<u16, BGRA, false>,
        "RGBA16UtoRGB16U" => drop_alpha::<u16, RGBA, false>,
        "ARGBFFFFtoRGBFFF" => drop_alpha::<f32, ARGB, false>, "BGRAFFFFtoRGBFFF" => drop_alpha::<f32, BGRA, false>,
        "RGBAFFFFtoRGBFFF" => drop_alpha::<f32, RGBA, false>,
        "Planar8toARGBFFFF" => byte_planes_to_floats, "PlanarFToARGB8888" => float_planes_to_bytes,
        "ARGB8888toPlanarF" => bytes_to_float_planes, "ARGBFFFFtoPlanar8" => floats_to_byte_planes,
        "ChunkyToPlanar8" => chunky_to_planar::<u8>, "PlanarToChunky8" => planar_to_chunky::<u8>,
        "ChunkyToPlanarF" => chunky_to_planar::<f32>, "PlanarToChunkyF" => planar_to_chunky::<f32>,
    );
}
