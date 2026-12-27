//! vImage tone curves: gamma functions and piecewise gamma, polynomial and rational transforms.
//!
//! Used by `super::register`. Uses `super` for buffers, `super::handles` and `loader::symbols`.
//!
//! 8-bit samples stand for 0 to 1 and 16Q12 samples for their value over 4096 on the way through.
//!
//! Main parts, in order: the gamma kinds, the sample kinds, mapping an image, the gamma, piecewise
//! polynomial and rational entry points, and `register`.

use super::{status, Buffer, INVALID_PARAMETER, NULL_POINTER_ARGUMENT, ROI_LARGER_THAN_INPUT};
use crate::loader::symbols::Registry;

/// Most segments (as a power of two) a piecewise curve may have.
const MOST_SEGMENTS_LOG2: u32 = 8;

/// What `vImageCreateGammaFunction` remembers.
struct Gamma {
    exponent: f32,
    kind: i32,
}

impl Gamma {
    /// The curve on a magnitude; the sign is kept by the caller.
    fn curve(&self, value: f32) -> f32 {
        match self.kind {
            2 => value.powf(5.0 / 9.0),
            3 => value.powf(9.0 / 5.0),
            4 => value.powf(5.0 / 11.0),
            5 => value.powf(11.0 / 5.0),
            6 if value <= 0.003_130_8 => value * 12.92,
            6 => 1.055 * value.powf(1.0 / 2.4) - 0.055,
            7 if value <= 0.040_45 => value / 12.92,
            7 => ((value + 0.055) / 1.055).powf(2.4),
            8 => value.powf(11.0 / 9.0),
            9 => value.powf(9.0 / 11.0),
            10 if value < 0.018 => value * 4.5,
            10 => 1.099 * value.powf(0.45) - 0.099,
            11 if value < 0.081 => value / 4.5,
            11 => ((value + 0.099) / 1.099).powf(1.0 / 0.45),
            _ => value.powf(self.exponent),
        }
    }

    fn apply(&self, value: f32) -> f32 {
        self.curve(value.abs()).copysign(value)
    }
}

/// A sample kind as a fraction.
trait Level: Copy {
    fn fraction(self) -> f32;
    fn from_fraction(fraction: f32) -> Self;
}

impl Level for u8 {
    fn fraction(self) -> f32 {
        f32::from(self) / 255.0
    }
    fn from_fraction(fraction: f32) -> u8 {
        (fraction.clamp(0.0, 1.0) * 255.0 + 0.5) as u8
    }
}

impl Level for i16 {
    fn fraction(self) -> f32 {
        f32::from(self) / 4096.0
    }
    fn from_fraction(fraction: f32) -> i16 {
        (fraction * 4096.0).round() as i16
    }
}

impl Level for f32 {
    fn fraction(self) -> f32 {
        self
    }
    fn from_fraction(fraction: f32) -> f32 {
        fraction
    }
}

unsafe fn map_levels<S: Level, T: Level>(
    source: *const Buffer,
    target: *const Buffer,
    curve: impl Fn(f32) -> f32,
) -> Result<(), isize> {
    let source = Buffer::read(source, size_of::<S>())?;
    let target = Buffer::read(target, size_of::<T>())?;
    if target.width > source.width || target.height > source.height {
        return Err(ROI_LARGER_THAN_INPUT);
    }
    for y in 0..target.height {
        for x in 0..target.width {
            target.set(x, y, T::from_fraction(curve(source.get::<S>(x, y).fraction())));
        }
    }
    Ok(())
}

extern "C" fn create_gamma(exponent: f32, kind: i32, _flags: u32) -> *mut Gamma {
    Box::into_raw(Box::new(Gamma { exponent, kind }))
}

unsafe extern "C" fn destroy_gamma(gamma: *mut Gamma) {
    if !gamma.is_null() {
        drop(Box::from_raw(gamma));
    }
}

unsafe extern "C" fn gamma<S: Level, T: Level>(
    source: *const Buffer,
    target: *const Buffer,
    function: *const Gamma,
    flags: u32,
) -> isize {
    status(flags, || {
        let function = function.as_ref().ok_or(NULL_POINTER_ARGUMENT)?;
        map_levels::<S, T>(source, target, |value| function.apply(value))
    })
}

/// A linear part below `boundary` and `(c0 x + c1)^exponent + c2` from it on.
unsafe extern "C" fn piecewise_gamma<S: Level, T: Level, const SYMMETRIC: bool>(
    source: *const Buffer,
    target: *const Buffer,
    power: *const [f32; 3],
    exponent: f32,
    linear: *const [f32; 2],
    boundary: S,
    flags: u32,
) -> isize {
    status(flags, || {
        if power.is_null() || linear.is_null() {
            return Err(NULL_POINTER_ARGUMENT);
        }
        let (power, linear) = (power.read_unaligned(), linear.read_unaligned());
        let boundary = boundary.fraction();
        map_levels::<S, T>(source, target, |value| {
            let magnitude = if SYMMETRIC { value.abs() } else { value };
            let result = if magnitude < boundary {
                linear[0] * magnitude + linear[1]
            } else {
                (power[0] * magnitude + power[1]).max(0.0).powf(exponent) + power[2]
            };
            if SYMMETRIC && value < 0.0 {
                -result
            } else {
                result
            }
        })
    })
}

/// Coefficient lists, lowest power first, one per segment.
struct Segments {
    boundaries: Vec<f32>,
    top: Vec<Vec<f32>>,
    bottom: Vec<Vec<f32>>,
}

impl Segments {
    unsafe fn read(
        top: *const *const f32,
        bottom: *const *const f32,
        boundaries: *const f32,
        (top_order, bottom_order): (u32, u32),
        log2: u32,
    ) -> Result<Segments, isize> {
        if top.is_null() || boundaries.is_null() {
            return Err(NULL_POINTER_ARGUMENT);
        }
        if log2 > MOST_SEGMENTS_LOG2 || top_order > 64 || bottom_order > 64 {
            return Err(INVALID_PARAMETER);
        }
        let count = 1usize << log2;
        let lists = |lists: *const *const f32, order: u32| {
            (0..count)
                .map(|segment| {
                    if lists.is_null() {
                        return Ok(vec![1.0]);
                    }
                    let list = lists.add(segment).read_unaligned();
                    if list.is_null() {
                        return Err(NULL_POINTER_ARGUMENT);
                    }
                    Ok((0..=order as usize)
                        .map(|index| list.add(index).read_unaligned())
                        .collect())
                })
                .collect::<Result<Vec<Vec<f32>>, isize>>()
        };
        Ok(Segments {
            boundaries: (0..=count)
                .map(|index| boundaries.add(index).read_unaligned())
                .collect(),
            top: lists(top, top_order)?,
            bottom: lists(bottom, bottom_order)?,
        })
    }

    fn evaluate(&self, value: f32) -> f32 {
        let count = self.top.len();
        let held = value.max(self.boundaries[0]).min(self.boundaries[count]);
        let segment = self.boundaries[1..count].partition_point(|&edge| edge <= held);
        let polynomial = |list: &[f32]| {
            list.iter()
                .rev()
                .fold(0.0, |sum, &coefficient| sum * held + coefficient)
        };
        polynomial(&self.top[segment]) / polynomial(&self.bottom[segment])
    }
}

unsafe extern "C" fn polynomial<S: Level, T: Level, const SYMMETRIC: bool>(
    source: *const Buffer,
    target: *const Buffer,
    coefficients: *const *const f32,
    boundaries: *const f32,
    order: u32,
    log2_segments: u32,
    flags: u32,
) -> isize {
    status(flags, || {
        let segments = Segments::read(coefficients, std::ptr::null(), boundaries, (order, 0), log2_segments)?;
        map_levels::<S, T>(source, target, |value| {
            if SYMMETRIC {
                segments.evaluate(value.abs()).copysign(value)
            } else {
                segments.evaluate(value)
            }
        })
    })
}

unsafe extern "C" fn rational(
    source: *const Buffer,
    target: *const Buffer,
    top: *const *const f32,
    bottom: *const *const f32,
    boundaries: *const f32,
    top_order: u32,
    bottom_order: u32,
    log2_segments: u32,
    flags: u32,
) -> isize {
    status(flags, || {
        if bottom.is_null() {
            return Err(NULL_POINTER_ARGUMENT);
        }
        let segments = Segments::read(top, bottom, boundaries, (top_order, bottom_order), log2_segments)?;
        map_levels::<f32, f32>(source, target, |value| segments.evaluate(value))
    })
}

/// Registers the tone curve functions.
pub(super) fn register(registry: &mut Registry) {
    macro_rules! named {
        ($($name:literal => $function:expr),* $(,)?) => {$(
            registry.function(concat!("vImage", $name), $function as usize);
        )*};
    }
    named!(
        "CreateGammaFunction" => create_gamma, "DestroyGammaFunction" => destroy_gamma,
        "Gamma_Planar8toPlanarF" => gamma::<u8, f32>, "Gamma_PlanarFtoPlanar8" => gamma::<f32, u8>,
        "Gamma_PlanarF" => gamma::<f32, f32>,
        "PiecewiseGamma_Planar8" => piecewise_gamma::<u8, u8, false>,
        "PiecewiseGamma_PlanarF" => piecewise_gamma::<f32, f32, false>,
        "PiecewiseGamma_Planar8toPlanarF" => piecewise_gamma::<u8, f32, false>,
        "PiecewiseGamma_PlanarFtoPlanar8" => piecewise_gamma::<f32, u8, false>,
        "PiecewiseGamma_Planar16Q12toPlanar8" => piecewise_gamma::<i16, u8, false>,
        "PiecewiseGamma_Planar8toPlanar16Q12" => piecewise_gamma::<u8, i16, false>,
        "SymmetricPiecewiseGamma_PlanarF" => piecewise_gamma::<f32, f32, true>,
        "SymmetricPiecewiseGamma_Planar16Q12" => piecewise_gamma::<i16, i16, true>,
        "PiecewisePolynomial_PlanarF" => polynomial::<f32, f32, false>,
        "PiecewisePolynomial_Planar8toPlanarF" => polynomial::<u8, f32, false>,
        "PiecewisePolynomial_PlanarFtoPlanar8" => polynomial::<f32, u8, false>,
        "SymmetricPiecewisePolynomial_PlanarF" => polynomial::<f32, f32, true>,
        "PiecewiseRational_PlanarF" => rational,
    );
}
