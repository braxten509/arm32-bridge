//! vImage geometry: reflecting, rotating, scaling and warping images.
//!
//! Used by `super::register`. Uses `super` for buffers, `super::resampling` and `loader::symbols`.
//!
//! Warps, rotations and shears measure positions from the lower left corner with y going up, so a
//! positive angle turns the picture counterclockwise.
//!
//! Main parts, in order: reflecting and quarter turns, sampling, scaling, warping and rotating, and
//! `register`, which also lists `super::shearing`'s entry points.

use super::resampling::Filter;
use super::shearing::{perspective_between, shear_chunky, shear_planar};
use super::{
    detached, status, Buffer, Half, Plane, Sample, BACKGROUND_COLOR_FILL, EDGE_EXTEND, INVALID_EDGE_STYLE,
    INVALID_PARAMETER, NULL_POINTER_ARGUMENT, ROI_LARGER_THAN_INPUT,
};
use crate::loader::symbols::Registry;

/// Copies with the columns (`ACROSS`) or the rows reversed. `N` is the pixel size in bytes.
extern "C" fn reflect<const BYTES: usize, const ACROSS: bool>(
    source: *const Buffer,
    target: *const Buffer,
    flags: u32,
) -> isize {
    status(flags, || unsafe {
        let source = Buffer::read(source, BYTES)?;
        let target = Buffer::read(target, BYTES)?;
        if target.width > source.width || target.height > source.height {
            return Err(ROI_LARGER_THAN_INPUT);
        }
        let mut copy = Vec::new();
        let source = detached(source, &target, source.width * BYTES, &mut copy);
        for y in 0..target.height {
            for x in 0..target.width {
                let (from_x, from_y) = if ACROSS {
                    (target.width - 1 - x, y)
                } else {
                    (x, target.height - 1 - y)
                };
                target.set::<[u8; BYTES]>(x, y, source.get(from_x, from_y));
            }
        }
        Ok(())
    })
}

/// Turns by `turns` quarter circles counterclockwise, centered, with `back` where nothing lands.
unsafe fn quarter_turns<P: Copy>(
    source: *const Buffer,
    target: *const Buffer,
    turns: u8,
    back: P,
    flags: u32,
) -> isize {
    status(flags, || {
        let source = Buffer::read(source, size_of::<P>())?;
        let target = Buffer::read(target, size_of::<P>())?;
        if turns > 3 {
            return Err(INVALID_PARAMETER);
        }
        let mut copy = Vec::new();
        let source = detached(source, &target, source.width * size_of::<P>(), &mut copy);
        let (width, height) = if turns.is_multiple_of(2) {
            (source.width, source.height)
        } else {
            (source.height, source.width)
        };
        let left = (target.width as isize - width as isize).div_euclid(2);
        let top = (target.height as isize - height as isize).div_euclid(2);
        for y in 0..target.height {
            for x in 0..target.width {
                let (column, row) = (x as isize - left, y as isize - top);
                if column < 0 || row < 0 || column >= width as isize || row >= height as isize {
                    target.set(x, y, back);
                    continue;
                }
                let (column, row) = (column as usize, row as usize);
                let (from_x, from_y) = match turns {
                    0 => (column, row),
                    1 => (source.width - 1 - row, column),
                    2 => (source.width - 1 - column, source.height - 1 - row),
                    _ => (row, source.height - 1 - column),
                };
                target.set::<P>(x, y, source.get(from_x, from_y));
            }
        }
        Ok(())
    })
}

extern "C" fn rotate90_planar<P: Copy>(
    source: *const Buffer,
    target: *const Buffer,
    turns: u8,
    back: P,
    flags: u32,
) -> isize {
    unsafe { quarter_turns(source, target, turns, back, flags) }
}

extern "C" fn rotate90_chunky<P: Copy>(
    source: *const Buffer,
    target: *const Buffer,
    turns: u8,
    back: *const P,
    flags: u32,
) -> isize {
    if back.is_null() {
        return NULL_POINTER_ARGUMENT;
    }
    unsafe { quarter_turns(source, target, turns, back.read_unaligned(), flags) }
}

/// Adds the pixel at (`x`, `y`), or what stands for it outside the image, times `weight`.
#[inline(always)]
pub(super) fn add_pixel(total: &mut [f32], source: &Plane, x: isize, y: isize, weight: f32, back: Option<&[f32]>) {
    let inside = x >= 0 && y >= 0 && (x as usize) < source.width && (y as usize) < source.height;
    let pixel = match back {
        Some(back) if !inside => back,
        _ => source.pixel(
            x.clamp(0, source.width as isize - 1) as usize,
            y.clamp(0, source.height as isize - 1) as usize,
        ),
    };
    for (sum, value) in total.iter_mut().zip(pixel) {
        *sum += value * weight;
    }
}

/// The source value at a point, filtered along both axes.
fn sample_point(
    total: &mut [f32],
    source: &Plane,
    (x, y): (f32, f32),
    filter: &Filter,
    weights: &mut [Vec<f32>; 2],
    back: Option<&[f32]>,
) {
    total.fill(0.0);
    let first_x = filter.weights(x, &mut weights[0]);
    let first_y = filter.weights(y, &mut weights[1]);
    for (row, &down) in weights[1].iter().enumerate() {
        for (column, &across) in weights[0].iter().enumerate() {
            add_pixel(
                total,
                source,
                first_x + column as isize,
                first_y + row as isize,
                across * down,
                back,
            );
        }
    }
}

/// Resizes along x (`ACROSS`) or y to `length` with edges repeated.
fn resize_axis<const ACROSS: bool>(source: &Plane, length: usize, flags: u32) -> Plane {
    let (width, height) = if ACROSS {
        (length, source.height)
    } else {
        (source.width, length)
    };
    let mut made = Plane::zero(width, height, source.channels);
    let old = if ACROSS { source.width } else { source.height };
    let scale = length as f32 / old as f32;
    let filter = Filter::lanczos(scale, flags);
    let mut weights = Vec::new();
    for place in 0..length {
        let first = filter.weights((place as f32 + 0.5) / scale - 0.5, &mut weights);
        for other in 0..if ACROSS { height } else { width } {
            let (x, y) = if ACROSS { (place, other) } else { (other, place) };
            for (step, &weight) in weights.iter().enumerate() {
                let index = first + step as isize;
                let (from_x, from_y) = if ACROSS {
                    (index, other as isize)
                } else {
                    (other as isize, index)
                };
                add_pixel(made.pixel_mut(x, y), source, from_x, from_y, weight, None);
            }
        }
    }
    made
}

extern "C" fn scale<S: Sample, const CHANNELS: usize>(
    source: *const Buffer,
    target: *const Buffer,
    _temporary: usize,
    flags: u32,
) -> isize {
    status(flags, || unsafe {
        let source = Buffer::read(source, size_of::<[S; CHANNELS]>())?;
        let target = Buffer::read(target, size_of::<[S; CHANNELS]>())?;
        if source.width == 0 || source.height == 0 || target.width == 0 || target.height == 0 {
            return Err(INVALID_PARAMETER);
        }
        let plane = Plane::read::<S>(&source, CHANNELS);
        let narrow = resize_axis::<true>(&plane, target.width, flags);
        resize_axis::<false>(&narrow, target.height, flags).write::<S>(&target);
        Ok(())
    })
}

/// Exactly one of the background and edge flags says what lies outside the source.
pub(super) fn outside(flags: u32) -> Result<bool, isize> {
    match (flags & BACKGROUND_COLOR_FILL != 0, flags & EDGE_EXTEND != 0) {
        (true, false) => Ok(true),
        (false, true) => Ok(false),
        _ => Err(INVALID_EDGE_STYLE),
    }
}

/// How a warp finds each destination pixel's source point.
enum Mapping {
    /// `[a, b, c, d, tx, ty]` from source to destination.
    Affine([f64; 6]),
    /// `[a, b, c, d, tx, ty, vx, vy, v]` from source to destination.
    Perspective([f64; 9]),
}

impl Mapping {
    /// The same transform turned around, as `[x, y, w]` rows.
    fn inverse(&self) -> Option<[[f64; 3]; 3]> {
        let rows = match *self {
            Mapping::Affine([a, b, c, d, tx, ty]) => [[a, c, tx], [b, d, ty], [0.0, 0.0, 1.0]],
            Mapping::Perspective([a, b, c, d, tx, ty, vx, vy, v]) => [[a, c, tx], [b, d, ty], [vx, vy, v]],
        };
        let cofactor = |row: usize, column: usize| {
            let keep = |skip: usize| [(skip + 1) % 3, (skip + 2) % 3];
            let ([first_row, second_row], [first_column, second_column]) = (keep(row), keep(column));
            rows[first_row][first_column] * rows[second_row][second_column]
                - rows[first_row][second_column] * rows[second_row][first_column]
        };
        let determinant: f64 = (0..3).map(|column| rows[0][column] * cofactor(0, column)).sum();
        (determinant.abs() > 1.0e-12)
            .then(|| std::array::from_fn(|row| std::array::from_fn(|column| cofactor(column, row) / determinant)))
    }
}

/// Fills `target` by looking each of its pixels up in `source` through `mapping`.
fn warp_plane(source: &Plane, target: &mut Plane, mapping: &Mapping, back: Option<&[f32]>, flags: u32, nearest: bool) {
    let Some(inverse) = mapping.inverse() else {
        if let Some(back) = back {
            for pixel in target.values.chunks_exact_mut(target.channels) {
                pixel.copy_from_slice(back);
            }
        }
        return;
    };
    let filter = Filter::lanczos(1.0, flags);
    let mut weights = [Vec::new(), Vec::new()];
    let (source_height, height) = (source.height as f64, target.height as f64);
    for y in 0..target.height {
        for x in 0..target.width {
            let (across, up) = (x as f64 + 0.5, height - y as f64 - 0.5);
            let [from_x, from_y, weight] = inverse.map(|row| row[0] * across + row[1] * up + row[2]);
            let column = from_x / weight - 0.5;
            let row = source_height - from_y / weight - 0.5;
            let mut point = (column as f32, row as f32);
            if nearest {
                point = (point.0.round(), point.1.round());
            }
            sample_point(target.pixel_mut(x, y), source, point, &filter, &mut weights, back);
        }
    }
}

/// Reads both images, warps and writes; `back` is the background in channel values.
unsafe fn warp<S: Sample>(
    source: *const Buffer,
    target: *const Buffer,
    channels: usize,
    back: &[f32],
    flags: u32,
    nearest: bool,
    mapping: impl FnOnce((f64, f64), (f64, f64)) -> Mapping,
) -> Result<(), isize> {
    let size = size_of::<S>() * channels;
    let source = Buffer::read(source, size)?;
    let target = Buffer::read(target, size)?;
    if source.width == 0 || source.height == 0 {
        return Err(INVALID_PARAMETER);
    }
    let fill = outside(flags)?;
    let plane = Plane::read::<S>(&source, channels);
    let mut made = Plane::zero(target.width, target.height, channels);
    let mapping = mapping(
        (source.width as f64, source.height as f64),
        (target.width as f64, target.height as f64),
    );
    warp_plane(&plane, &mut made, &mapping, fill.then_some(back), flags, nearest);
    made.write::<S>(&target);
    Ok(())
}

/// The `vImage_AffineTransform` of `T` floats a program passes.
unsafe fn affine<T: Copy + Into<f64>>(transform: *const [T; 6]) -> Result<[f64; 6], isize> {
    if transform.is_null() {
        return Err(NULL_POINTER_ARGUMENT);
    }
    Ok(transform.read_unaligned().map(Into::into))
}

pub(super) fn back_values<S: Sample, const CHANNELS: usize>(back: [S; CHANNELS]) -> [f32; CHANNELS] {
    back.map(Sample::value)
}

/// Rotation by `angle` about the centers.
fn turned(angle: f32) -> impl FnOnce((f64, f64), (f64, f64)) -> Mapping {
    let (sine, cosine) = f64::from(angle).sin_cos();
    move |source, target| {
        let (x, y) = (source.0 / 2.0, source.1 / 2.0);
        Mapping::Affine([
            cosine,
            sine,
            -sine,
            cosine,
            target.0 / 2.0 - (cosine * x - sine * y),
            target.1 / 2.0 - (sine * x + cosine * y),
        ])
    }
}

/// The warp and rotate entry points of a one-channel format, whose background comes by value.
macro_rules! planar_warps {
    ($affine:ident, $rotate:ident, $perspective:ident) => {
        extern "C" fn $affine<S: Sample, T: Copy + Into<f64>>(
            source: *const Buffer,
            target: *const Buffer,
            _temporary: usize,
            transform: *const [T; 6],
            back: S,
            flags: u32,
        ) -> isize {
            status(flags, || unsafe {
                let matrix = affine(transform)?;
                warp::<S>(source, target, 1, &[back.value()], flags, false, |_, _| {
                    Mapping::Affine(matrix)
                })
            })
        }

        extern "C" fn $rotate<S: Sample>(
            source: *const Buffer,
            target: *const Buffer,
            _temporary: usize,
            angle: f32,
            back: S,
            flags: u32,
        ) -> isize {
            status(flags, || unsafe {
                warp::<S>(source, target, 1, &[back.value()], flags, false, turned(angle))
            })
        }

        extern "C" fn $perspective<S: Sample>(
            source: *const Buffer,
            target: *const Buffer,
            _temporary: usize,
            transform: *const [f32; 9],
            interpolation: u32,
            back: S,
            flags: u32,
        ) -> isize {
            status(flags, || unsafe {
                if transform.is_null() {
                    return Err(NULL_POINTER_ARGUMENT);
                }
                let matrix = transform.read_unaligned().map(f64::from);
                let nearest = interpolation == 0;
                warp::<S>(source, target, 1, &[back.value()], flags, nearest, |_, _| {
                    Mapping::Perspective(matrix)
                })
            })
        }
    };
}

planar_warps!(affine_planar, rotate_planar, perspective_planar);

extern "C" fn affine_chunky<S: Sample, const CHANNELS: usize, T: Copy + Into<f64>>(
    source: *const Buffer,
    target: *const Buffer,
    _temporary: usize,
    transform: *const [T; 6],
    back: *const [S; CHANNELS],
    flags: u32,
) -> isize {
    status(flags, || unsafe {
        if back.is_null() {
            return Err(NULL_POINTER_ARGUMENT);
        }
        let (matrix, back) = (affine(transform)?, back_values(back.read_unaligned()));
        warp::<S>(source, target, CHANNELS, &back, flags, false, |_, _| {
            Mapping::Affine(matrix)
        })
    })
}

extern "C" fn rotate_chunky<S: Sample, const CHANNELS: usize>(
    source: *const Buffer,
    target: *const Buffer,
    _temporary: usize,
    angle: f32,
    back: *const [S; CHANNELS],
    flags: u32,
) -> isize {
    status(flags, || unsafe {
        if back.is_null() {
            return Err(NULL_POINTER_ARGUMENT);
        }
        let back = back_values(back.read_unaligned());
        warp::<S>(source, target, CHANNELS, &back, flags, false, turned(angle))
    })
}

extern "C" fn perspective_chunky<S: Sample, const CHANNELS: usize>(
    source: *const Buffer,
    target: *const Buffer,
    _temporary: usize,
    transform: *const [f32; 9],
    interpolation: u32,
    back: *const [S; CHANNELS],
    flags: u32,
) -> isize {
    status(flags, || unsafe {
        if back.is_null() || transform.is_null() {
            return Err(NULL_POINTER_ARGUMENT);
        }
        let matrix = transform.read_unaligned().map(f64::from);
        let back = back_values(back.read_unaligned());
        let nearest = interpolation == 0;
        warp::<S>(source, target, CHANNELS, &back, flags, nearest, |_, _| {
            Mapping::Perspective(matrix)
        })
    })
}

fn register_planar<S: Sample>(registry: &mut Registry, name: &str) {
    let bytes = size_of::<S>();
    let mut add = |prefix: &str, function: usize| registry.function(&format!("vImage{prefix}_{name}"), function);
    add("HorizontalShear", shear_planar::<S, f32, true> as usize);
    add("VerticalShear", shear_planar::<S, f32, false> as usize);
    add("HorizontalShearD", shear_planar::<S, f64, true> as usize);
    add("VerticalShearD", shear_planar::<S, f64, false> as usize);
    add("Scale", scale::<S, 1> as usize);
    add("AffineWarp", affine_planar::<S, f32> as usize);
    add("AffineWarpD", affine_planar::<S, f64> as usize);
    add("AffineWarpCG", affine_planar::<S, f64> as usize);
    add("Rotate", rotate_planar::<S> as usize);
    add("PerspectiveWarp", perspective_planar::<S> as usize);
    add(
        "Rotate90",
        match bytes {
            1 => rotate90_planar::<u8> as usize,
            2 => rotate90_planar::<u16> as usize,
            _ => rotate90_planar::<f32> as usize,
        },
    );
    add(
        "HorizontalReflect",
        match bytes {
            1 => reflect::<1, true> as usize,
            2 => reflect::<2, true> as usize,
            _ => reflect::<4, true> as usize,
        },
    );
    add(
        "VerticalReflect",
        match bytes {
            1 => reflect::<1, false> as usize,
            2 => reflect::<2, false> as usize,
            _ => reflect::<4, false> as usize,
        },
    );
}

/// `N` is the pixel's size in bytes, `C` its channel count.
fn register_chunky<S: Sample, const CHANNELS: usize, const BYTES: usize>(registry: &mut Registry, name: &str) {
    let mut add = |prefix: &str, function: usize| registry.function(&format!("vImage{prefix}_{name}"), function);
    add("HorizontalShear", shear_chunky::<S, CHANNELS, f32, true> as usize);
    add("VerticalShear", shear_chunky::<S, CHANNELS, f32, false> as usize);
    add("HorizontalShearD", shear_chunky::<S, CHANNELS, f64, true> as usize);
    add("VerticalShearD", shear_chunky::<S, CHANNELS, f64, false> as usize);
    add("Scale", scale::<S, CHANNELS> as usize);
    add("AffineWarp", affine_chunky::<S, CHANNELS, f32> as usize);
    add("AffineWarpD", affine_chunky::<S, CHANNELS, f64> as usize);
    add("AffineWarpCG", affine_chunky::<S, CHANNELS, f64> as usize);
    add("Rotate", rotate_chunky::<S, CHANNELS> as usize);
    add("PerspectiveWarp", perspective_chunky::<S, CHANNELS> as usize);
    add("Rotate90", rotate90_chunky::<[u8; BYTES]> as usize);
    add("HorizontalReflect", reflect::<BYTES, true> as usize);
    add("VerticalReflect", reflect::<BYTES, false> as usize);
}

/// Registers the geometry functions for every pixel format.
pub(super) fn register(registry: &mut Registry) {
    register_planar::<u8>(registry, "Planar8");
    register_planar::<u16>(registry, "Planar16U");
    register_planar::<i16>(registry, "Planar16S");
    register_planar::<Half>(registry, "Planar16F");
    register_planar::<f32>(registry, "PlanarF");
    register_chunky::<u8, 4, 4>(registry, "ARGB8888");
    register_chunky::<u16, 4, 8>(registry, "ARGB16U");
    register_chunky::<i16, 4, 8>(registry, "ARGB16S");
    register_chunky::<Half, 4, 8>(registry, "ARGB16F");
    register_chunky::<f32, 4, 16>(registry, "ARGBFFFF");
    register_chunky::<u8, 2, 2>(registry, "CbCr8");
    register_chunky::<u16, 2, 4>(registry, "CbCr16U");
    register_chunky::<i16, 2, 4>(registry, "CbCr16S");
    register_chunky::<Half, 2, 4>(registry, "CbCr16F");
    registry.function("vImageGetPerspectiveWarp", perspective_between as usize);
}
