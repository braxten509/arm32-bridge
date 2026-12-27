//! vImage's alpha work: blending two images, premultiplying, unpremultiplying, clipping and flattening.
//!
//! Used by `super::register`. Uses `super` for buffers and samples, and `loader::symbols`.
//!
//! Values are worked as fractions of the depth's opaque value, so one formula serves every depth.
//!
//! Main parts, in order: reading pixels as fractions, the blend formulas, constant alpha, planar forms,
//! premultiplying, flattening, and `register`.

use super::channels::pixel;
use super::{status, Buffer, Half, Sample, INVALID_PARAMETER, ROI_LARGER_THAN_INPUT};
use crate::loader::symbols::Registry;

const BYTES: u32 = 255;
const WORDS: u32 = 65535;
/// Stands for samples whose opaque value is 1.0 (float and half).
const UNIT: u32 = 1;

// Which alpha place a pixel uses.
const FIRST: usize = 0;
const LAST: usize = 3;

// The blend formulas, as numbers so they can be generic parameters.
const OVER: u8 = 0;
const PREMULTIPLIED_OVER: u8 = 1;
const OVER_TO_PREMULTIPLIED: u8 = 2;
const DARKEN: u8 = 3;
const LIGHTEN: u8 = 4;
const MULTIPLY: u8 = 5;
const SCREEN: u8 = 6;

/// One color channel of the result, everything a fraction; `top_alpha` covers `bottom`.
#[inline(always)]
fn blend<const MODE: u8>(top: f32, top_alpha: f32, bottom: f32, bottom_alpha: f32) -> f32 {
    let rest = 1.0 - top_alpha;
    match MODE {
        OVER => {
            let alpha = top_alpha + bottom_alpha * rest;
            if alpha <= 0.0 {
                0.0
            } else {
                (top * top_alpha + bottom * bottom_alpha * rest) / alpha
            }
        }
        PREMULTIPLIED_OVER => top + bottom * rest,
        OVER_TO_PREMULTIPLIED => top * top_alpha + bottom * rest,
        _ => {
            let outside = top * (1.0 - bottom_alpha) + bottom * rest;
            match MODE {
                DARKEN => outside + (top * bottom_alpha).min(bottom * top_alpha),
                LIGHTEN => outside + (top * bottom_alpha).max(bottom * top_alpha),
                MULTIPLY => outside + top * bottom,
                _ => top + bottom - top * bottom,
            }
        }
    }
}

#[inline(always)]
unsafe fn fractions<S: Sample, const WHITE: u32>(buffer: &Buffer, x: usize, y: usize) -> [f32; 4] {
    let pixel: [S; 4] = buffer.get(x, y);
    pixel.map(|part| part.value() / WHITE as f32)
}

#[inline(always)]
unsafe fn store<S: Sample, const WHITE: u32>(buffer: &Buffer, x: usize, y: usize, parts: [f32; 4]) {
    let white = WHITE as f32;
    let made: [S; 4] = parts.map(|part| {
        // Floating point images keep values past the range; integers are held by their type.
        S::from_value(part * white)
    });
    buffer.set(x, y, made);
}

/// Checks `buffers` all cover `target` with pixels of `size` bytes.
unsafe fn covering<const COUNT: usize>(
    buffers: [*const Buffer; COUNT],
    size: usize,
    target: &Buffer,
) -> Result<[Buffer; COUNT], isize> {
    let mut read = [*target; COUNT];
    for (slot, buffer) in read.iter_mut().zip(buffers) {
        *slot = Buffer::read(buffer, size)?;
        if slot.width < target.width || slot.height < target.height {
            return Err(ROI_LARGER_THAN_INPUT);
        }
    }
    Ok(read)
}

/// Blends a four-channel image over another; the alpha channel sits at `ALPHA`.
extern "C" fn blend_images<S: Sample, const WHITE: u32, const ALPHA: usize, const MODE: u8>(
    top: *const Buffer,
    bottom: *const Buffer,
    target: *const Buffer,
    flags: u32,
) -> isize {
    status(flags, || unsafe {
        let size = size_of::<[S; 4]>();
        let target = Buffer::read(target, size)?;
        let [top, bottom] = covering([top, bottom], size, &target)?;
        for y in 0..target.height {
            for x in 0..target.width {
                let over = fractions::<S, WHITE>(&top, x, y);
                let under = fractions::<S, WHITE>(&bottom, x, y);
                let (top_alpha, bottom_alpha) = (over[ALPHA], under[ALPHA]);
                let mut made: [f32; 4] = std::array::from_fn(|channel| {
                    blend::<MODE>(over[channel], top_alpha, under[channel], bottom_alpha)
                });
                made[ALPHA] = top_alpha + bottom_alpha * (1.0 - top_alpha);
                store::<S, WHITE>(&target, x, y, made);
            }
        }
        Ok(())
    })
}

/// Premultiplied blending where the top image's channels are reordered first.
extern "C" fn blend_permuted<const ALPHA: usize>(
    top: *const Buffer,
    bottom: *const Buffer,
    target: *const Buffer,
    map: *const u8,
    opaque: bool,
    flags: u32,
) -> isize {
    status(flags, || unsafe {
        let map: [u8; 4] = pixel(map.cast())?;
        if map.iter().any(|&place| place > 3) {
            return Err(INVALID_PARAMETER);
        }
        let target = Buffer::read(target, 4)?;
        let [top, bottom] = covering([top, bottom], 4, &target)?;
        for y in 0..target.height {
            for x in 0..target.width {
                let source = fractions::<u8, BYTES>(&top, x, y);
                let over = map.map(|place| source[usize::from(place)]);
                let under = fractions::<u8, BYTES>(&bottom, x, y);
                let mut made: [f32; 4] =
                    std::array::from_fn(|channel| over[channel] + under[channel] * (1.0 - over[ALPHA]));
                if opaque {
                    made[ALPHA] = 1.0;
                }
                store::<u8, BYTES>(&target, x, y, made);
            }
        }
        Ok(())
    })
}

/// Blends with one opacity for the whole image, which also scales each pixel's own.
extern "C" fn blend_constant<S: Sample, const WHITE: u32, const PREMULTIPLIED: bool>(
    top: *const Buffer,
    constant: S,
    bottom: *const Buffer,
    target: *const Buffer,
    flags: u32,
) -> isize {
    let constant = constant.value() / WHITE as f32;
    status(flags, || unsafe {
        let size = size_of::<[S; 4]>();
        let target = Buffer::read(target, size)?;
        let [top, bottom] = covering([top, bottom], size, &target)?;
        for y in 0..target.height {
            for x in 0..target.width {
                let over = fractions::<S, WHITE>(&top, x, y);
                let under = fractions::<S, WHITE>(&bottom, x, y);
                let top_alpha = over[FIRST] * constant;
                let mut made: [f32; 4] = std::array::from_fn(|channel| {
                    let color = if PREMULTIPLIED {
                        over[channel] * constant
                    } else {
                        over[channel] * top_alpha
                    };
                    color + under[channel] * (1.0 - top_alpha)
                });
                made[FIRST] = top_alpha + under[FIRST] * (1.0 - top_alpha);
                store::<S, WHITE>(&target, x, y, made);
            }
        }
        Ok(())
    })
}

/// A planar color channel blended with separate alpha planes.
extern "C" fn blend_planar<S: Sample, const WHITE: u32>(
    top: *const Buffer,
    top_alpha: *const Buffer,
    bottom: *const Buffer,
    bottom_alpha: *const Buffer,
    target_alpha: *const Buffer,
    target: *const Buffer,
    flags: u32,
) -> isize {
    status(flags, || unsafe {
        let size = size_of::<S>();
        let target = Buffer::read(target, size)?;
        let [top, top_alpha, bottom, bottom_alpha, alpha] =
            covering([top, top_alpha, bottom, bottom_alpha, target_alpha], size, &target)?;
        let white = WHITE as f32;
        let at = |buffer: &Buffer, x, y| buffer.get::<S>(x, y).value() / white;
        for y in 0..target.height {
            for x in 0..target.width {
                let over = at(&top_alpha, x, y);
                let under = at(&bottom_alpha, x, y);
                let color = at(&top, x, y) * over + at(&bottom, x, y) * under * (1.0 - over);
                let result = at(&alpha, x, y);
                let straight = if result > 0.0 { color / result } else { 0.0 };
                target.set(x, y, S::from_value(straight * white));
            }
        }
        Ok(())
    })
}

extern "C" fn blend_planar_premultiplied<S: Sample, const WHITE: u32>(
    top: *const Buffer,
    top_alpha: *const Buffer,
    bottom: *const Buffer,
    target: *const Buffer,
    flags: u32,
) -> isize {
    status(flags, || unsafe {
        let size = size_of::<S>();
        let target = Buffer::read(target, size)?;
        let [top, top_alpha, bottom] = covering([top, top_alpha, bottom], size, &target)?;
        let white = WHITE as f32;
        let at = |buffer: &Buffer, x, y| buffer.get::<S>(x, y).value() / white;
        for y in 0..target.height {
            for x in 0..target.width {
                let color = at(&top, x, y) + at(&bottom, x, y) * (1.0 - at(&top_alpha, x, y));
                target.set(x, y, S::from_value(color * white));
            }
        }
        Ok(())
    })
}

extern "C" fn blend_planar_constant<S: Sample, const WHITE: u32, const PREMULTIPLIED: bool>(
    top: *const Buffer,
    constant: S,
    top_alpha: *const Buffer,
    bottom: *const Buffer,
    target: *const Buffer,
    flags: u32,
) -> isize {
    let white = WHITE as f32;
    let constant = constant.value() / white;
    status(flags, || unsafe {
        let size = size_of::<S>();
        let target = Buffer::read(target, size)?;
        let [top, top_alpha, bottom] = covering([top, top_alpha, bottom], size, &target)?;
        let at = |buffer: &Buffer, x, y| buffer.get::<S>(x, y).value() / white;
        for y in 0..target.height {
            for x in 0..target.width {
                let alpha = at(&top_alpha, x, y) * constant;
                let over = at(&top, x, y) * if PREMULTIPLIED { constant } else { alpha };
                target.set(x, y, S::from_value((over + at(&bottom, x, y) * (1.0 - alpha)) * white));
            }
        }
        Ok(())
    })
}

/// Multiplies (or divides) the color channels of one pixel by its alpha.
#[inline(always)]
fn scaled<const UNDO: bool>(color: f32, alpha: f32) -> f32 {
    if !UNDO {
        color * alpha
    } else if alpha > 0.0 {
        (color / alpha).min(1.0_f32.max(color))
    } else {
        0.0
    }
}

extern "C" fn premultiply<S: Sample, const WHITE: u32, const ALPHA: usize, const UNDO: bool>(
    source: *const Buffer,
    target: *const Buffer,
    flags: u32,
) -> isize {
    status(flags, || unsafe {
        let size = size_of::<[S; 4]>();
        let target = Buffer::read(target, size)?;
        let [source] = covering([source], size, &target)?;
        for y in 0..target.height {
            for x in 0..target.width {
                let parts = fractions::<S, WHITE>(&source, x, y);
                let alpha = parts[ALPHA];
                let mut made = parts.map(|color| scaled::<UNDO>(color, alpha));
                made[ALPHA] = alpha;
                store::<S, WHITE>(&target, x, y, made);
            }
        }
        Ok(())
    })
}

extern "C" fn premultiply_planar<S: Sample, const WHITE: u32, const UNDO: bool>(
    source: *const Buffer,
    alpha: *const Buffer,
    target: *const Buffer,
    flags: u32,
) -> isize {
    status(flags, || unsafe {
        let size = size_of::<S>();
        let target = Buffer::read(target, size)?;
        let [source, alpha] = covering([source, alpha], size, &target)?;
        let white = WHITE as f32;
        for y in 0..target.height {
            for x in 0..target.width {
                let opacity = alpha.get::<S>(x, y).value() / white;
                let color = source.get::<S>(x, y).value() / white;
                target.set(x, y, S::from_value(scaled::<UNDO>(color, opacity) * white));
            }
        }
        Ok(())
    })
}

/// Holds every color channel to at most the pixel's alpha.
extern "C" fn clip_to_alpha<S: Sample, const WHITE: u32, const ALPHA: usize>(
    source: *const Buffer,
    target: *const Buffer,
    flags: u32,
) -> isize {
    status(flags, || unsafe {
        let size = size_of::<[S; 4]>();
        let target = Buffer::read(target, size)?;
        let [source] = covering([source], size, &target)?;
        for y in 0..target.height {
            for x in 0..target.width {
                let parts = fractions::<S, WHITE>(&source, x, y);
                store::<S, WHITE>(&target, x, y, parts.map(|part| part.min(parts[ALPHA])));
            }
        }
        Ok(())
    })
}

extern "C" fn clip_planar_to_alpha<S: Sample, const WHITE: u32>(
    source: *const Buffer,
    alpha: *const Buffer,
    target: *const Buffer,
    flags: u32,
) -> isize {
    status(flags, || unsafe {
        let size = size_of::<S>();
        let target = Buffer::read(target, size)?;
        let [source, alpha] = covering([source, alpha], size, &target)?;
        for y in 0..target.height {
            for x in 0..target.width {
                let (color, opacity) = (source.get::<S>(x, y), alpha.get::<S>(x, y));
                target.set(
                    x,
                    y,
                    if color.value() > opacity.value() {
                        opacity
                    } else {
                        color
                    },
                );
            }
        }
        Ok(())
    })
}

/// Lays a four-channel image over one background color and drops the alpha.
extern "C" fn flatten<S: Sample, const WHITE: u32, const ALPHA: usize, const BLUE_FIRST: bool, const KEEP: bool>(
    source: *const Buffer,
    target: *const Buffer,
    background: *const [S; 4],
    premultiplied: bool,
    flags: u32,
) -> isize {
    status(flags, || unsafe {
        let back = pixel(background)?.map(|part| part.value() / WHITE as f32);
        let kept = if KEEP { size_of::<[S; 4]>() } else { size_of::<[S; 3]>() };
        let target = Buffer::read(target, kept)?;
        let [source] = covering([source], size_of::<[S; 4]>(), &target)?;
        for y in 0..target.height {
            for x in 0..target.width {
                let parts = fractions::<S, WHITE>(&source, x, y);
                let alpha = parts[ALPHA];
                let mut made: [f32; 4] = std::array::from_fn(|channel| {
                    let over = if premultiplied {
                        parts[channel]
                    } else {
                        parts[channel] * alpha
                    };
                    over + back[channel] * (1.0 - alpha)
                });
                // An opaque background makes an opaque result.
                made[ALPHA] = alpha + back[ALPHA] * (1.0 - alpha);
                if KEEP {
                    store::<S, WHITE>(&target, x, y, made);
                    continue;
                }
                let start = usize::from(ALPHA == FIRST);
                let mut color = [made[start], made[start + 1], made[start + 2]];
                if BLUE_FIRST {
                    color.reverse();
                }
                let color: [S; 3] = color.map(|part| S::from_value(part * WHITE as f32));
                target.set(x, y, color);
            }
        }
        Ok(())
    })
}

/// Registers the blending and premultiplication functions.
pub(super) fn register(registry: &mut Registry) {
    macro_rules! named {
        ($($name:literal => $function:expr),* $(,)?) => {$(
            registry.function(concat!("vImage", $name), $function as usize);
        )*};
    }
    named!(
        "AlphaBlend_ARGB8888" => blend_images::<u8, BYTES, FIRST, OVER>,
        "AlphaBlend_ARGBFFFF" => blend_images::<f32, UNIT, FIRST, OVER>,
        "PremultipliedAlphaBlend_ARGB8888" => blend_images::<u8, BYTES, FIRST, PREMULTIPLIED_OVER>,
        "PremultipliedAlphaBlend_ARGBFFFF" => blend_images::<f32, UNIT, FIRST, PREMULTIPLIED_OVER>,
        "PremultipliedAlphaBlend_BGRA8888" => blend_images::<u8, BYTES, LAST, PREMULTIPLIED_OVER>,
        "PremultipliedAlphaBlend_BGRAFFFF" => blend_images::<f32, UNIT, LAST, PREMULTIPLIED_OVER>,
        "AlphaBlend_NonpremultipliedToPremultiplied_ARGB8888"
            => blend_images::<u8, BYTES, FIRST, OVER_TO_PREMULTIPLIED>,
        "AlphaBlend_NonpremultipliedToPremultiplied_ARGBFFFF"
            => blend_images::<f32, UNIT, FIRST, OVER_TO_PREMULTIPLIED>,
        "PremultipliedAlphaBlendDarken_RGBA8888" => blend_images::<u8, BYTES, LAST, DARKEN>,
        "PremultipliedAlphaBlendLighten_RGBA8888" => blend_images::<u8, BYTES, LAST, LIGHTEN>,
        "PremultipliedAlphaBlendMultiply_RGBA8888" => blend_images::<u8, BYTES, LAST, MULTIPLY>,
        "PremultipliedAlphaBlendScreen_RGBA8888" => blend_images::<u8, BYTES, LAST, SCREEN>,
        "PremultipliedConstAlphaBlend_ARGB8888" => blend_constant::<u8, BYTES, true>,
        "PremultipliedConstAlphaBlend_ARGBFFFF" => blend_constant::<f32, UNIT, true>,
        "PremultipliedAlphaBlendWithPermute_ARGB8888" => blend_permuted::<FIRST>,
        "PremultipliedAlphaBlendWithPermute_RGBA8888" => blend_permuted::<LAST>,
        "AlphaBlend_Planar8" => blend_planar::<u8, BYTES>, "AlphaBlend_PlanarF" => blend_planar::<f32, UNIT>,
        "PremultipliedAlphaBlend_Planar8" => blend_planar_premultiplied::<u8, BYTES>,
        "PremultipliedAlphaBlend_PlanarF" => blend_planar_premultiplied::<f32, UNIT>,
        "PremultipliedConstAlphaBlend_Planar8" => blend_planar_constant::<u8, BYTES, true>,
        "PremultipliedConstAlphaBlend_PlanarF" => blend_planar_constant::<f32, UNIT, true>,
        "PremultiplyData_ARGB8888" => premultiply::<u8, BYTES, FIRST, false>,
        "PremultiplyData_RGBA8888" => premultiply::<u8, BYTES, LAST, false>,
        "PremultiplyData_ARGB16U" => premultiply::<u16, WORDS, FIRST, false>,
        "PremultiplyData_RGBA16U" => premultiply::<u16, WORDS, LAST, false>,
        "PremultiplyData_ARGBFFFF" => premultiply::<f32, UNIT, FIRST, false>,
        "PremultiplyData_RGBAFFFF" => premultiply::<f32, UNIT, LAST, false>,
        "PremultiplyData_ARGB16F" => premultiply::<Half, UNIT, FIRST, false>,
        "PremultiplyData_RGBA16F" => premultiply::<Half, UNIT, LAST, false>,
        "PremultiplyData_Planar8" => premultiply_planar::<u8, BYTES, false>,
        "PremultiplyData_PlanarF" => premultiply_planar::<f32, UNIT, false>,
        "UnpremultiplyData_ARGB8888" => premultiply::<u8, BYTES, FIRST, true>,
        "UnpremultiplyData_RGBA8888" => premultiply::<u8, BYTES, LAST, true>,
        "UnpremultiplyData_ARGB16U" => premultiply::<u16, WORDS, FIRST, true>,
        "UnpremultiplyData_RGBA16U" => premultiply::<u16, WORDS, LAST, true>,
        "UnpremultiplyData_ARGBFFFF" => premultiply::<f32, UNIT, FIRST, true>,
        "UnpremultiplyData_RGBAFFFF" => premultiply::<f32, UNIT, LAST, true>,
        "UnpremultiplyData_ARGB16F" => premultiply::<Half, UNIT, FIRST, true>,
        "UnpremultiplyData_RGBA16F" => premultiply::<Half, UNIT, LAST, true>,
        "UnpremultiplyData_Planar8" => premultiply_planar::<u8, BYTES, true>,
        "UnpremultiplyData_PlanarF" => premultiply_planar::<f32, UNIT, true>,
        "ClipToAlpha_ARGB8888" => clip_to_alpha::<u8, BYTES, FIRST>,
        "ClipToAlpha_RGBA8888" => clip_to_alpha::<u8, BYTES, LAST>,
        "ClipToAlpha_ARGBFFFF" => clip_to_alpha::<f32, UNIT, FIRST>,
        "ClipToAlpha_RGBAFFFF" => clip_to_alpha::<f32, UNIT, LAST>,
        "ClipToAlpha_Planar8" => clip_planar_to_alpha::<u8, BYTES>,
        "ClipToAlpha_PlanarF" => clip_planar_to_alpha::<f32, UNIT>,
        "Flatten_ARGB8888ToRGB888" => flatten::<u8, BYTES, FIRST, false, false>,
        "Flatten_RGBA8888ToRGB888" => flatten::<u8, BYTES, LAST, false, false>,
        "Flatten_BGRA8888ToRGB888" => flatten::<u8, BYTES, LAST, true, false>,
        "Flatten_ARGBFFFFToRGBFFF" => flatten::<f32, UNIT, FIRST, false, false>,
        "Flatten_RGBAFFFFToRGBFFF" => flatten::<f32, UNIT, LAST, false, false>,
        "Flatten_BGRAFFFFToRGBFFF" => flatten::<f32, UNIT, LAST, true, false>,
        "Flatten_ARGB8888" => flatten::<u8, BYTES, FIRST, false, true>,
        "Flatten_ARGBFFFF" => flatten::<f32, UNIT, FIRST, false, true>,
        "Flatten_RGBA8888" => flatten::<u8, BYTES, LAST, false, true>,
        "Flatten_RGBAFFFF" => flatten::<f32, UNIT, LAST, false, true>,
    );
}
