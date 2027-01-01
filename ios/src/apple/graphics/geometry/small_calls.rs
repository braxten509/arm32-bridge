//! Small geometry helpers of Core Graphics, Core Animation, AVFoundation, and UIKit.
//!
//! Used by `super::register`. Uses `super::{text, Point, Rect, Size, Transform, Transform3D}`,
//! `crate::apple::core_data::string`, and `crate::loader::symbols`.
//!
//! Main parts, in order: C layouts, `register`, transforms and their parts, fitting a shape into a
//! box, frame-rate ranges, texts of vectors, offsets, and insets, and text alignment numbers.
//! The answers follow what Apple's own functions gave when measured.

use super::text::{number_text, numbers, pair_text};
use super::{Rect, Size, Transform, Transform3D, IDENTITY_3D};
use crate::apple::core_data::string;
use crate::apple_objects::runtime::Id;
use crate::loader::symbols::{leak, Registry};
use std::f64::consts::PI;

/// Map points along each side of the whole world.
const MAP_SIDE: f64 = 268_435_456.0;
const ALIGNMENT_CENTER: isize = 1;
const ALIGNMENT_RIGHT: isize = 2;

/// `CGAffineTransformComponents`: a transform taken apart.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
struct Components {
    scale: Size,
    shear: f64,
    rotation: f64,
    translation: Pair,
}

/// Two numbers: a `CGVector` or a `UIOffset`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
struct Pair {
    first: f64,
    second: f64,
}

/// `NSDirectionalEdgeInsets`: top, leading, bottom, trailing.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
struct DirectionalInsets {
    top: f64,
    leading: f64,
    bottom: f64,
    trailing: f64,
}

/// `CAFrameRateRange`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct FrameRates {
    minimum: f32,
    maximum: f32,
    preferred: f32,
}

/// `UIFloatRange`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
struct FloatRange {
    minimum: f64,
    maximum: f64,
}

/// Swift's `CAFrameRateRange(minimum:maximum:preferred:)`.
const SWIFT_FRAME_RATES: &str = "$sSo16CAFrameRateRangeV10QuartzCoreE7minimum7maximum9preferredABSf_S2fSgtcfC";
/// Set above an optional `Float`'s own 32 bits when Swift passes none.
const SWIFT_NO_VALUE: u64 = 1 << 32;

/// Registers the helpers.
pub(super) fn register(registry: &mut Registry) {
    for (name, function) in [
        ("CATransform3DEqualToTransform", equal_transforms as usize),
        ("CATransform3DIsAffine", is_affine as usize),
        ("CGAffineTransformDecompose", take_apart as usize),
        ("CGAffineTransformMakeWithComponents", put_together as usize),
        ("AVMakeRectWithAspectRatioInsideRect", fit_inside as usize),
        ("CAFrameRateRangeMake", frame_rates as usize),
        (SWIFT_FRAME_RATES, swift_frame_rates as usize),
        ("CAFrameRateRangeIsEqualToRange", equal_frame_rates as usize),
        ("UIFloatRangeIsInfinite", float_range_is_infinite as usize),
        ("NSStringFromCGVector", text_of_pair as usize),
        ("NSStringFromUIOffset", text_of_pair as usize),
        ("CGVectorFromString", pair_of_text as usize),
        ("UIOffsetFromString", pair_of_text as usize),
        ("NSStringFromDirectionalEdgeInsets", text_of_insets as usize),
        ("NSDirectionalEdgeInsetsFromString", insets_of_text as usize),
        ("NSTextAlignmentToCTTextAlignment", to_core_text_alignment as usize),
        ("NSTextAlignmentFromCTTextAlignment", from_core_text_alignment as usize),
    ] {
        registry.function(name, function);
    }
    registry.data("NSDirectionalEdgeInsetsZero", leak(DirectionalInsets::default()));
    registry.data("CAFrameRateRangeDefault", leak(FrameRates::default()));
    let nowhere = Rect::new(f64::INFINITY, f64::INFINITY, 0.0, 0.0);
    registry.data("MKMapRectNull", leak(nowhere));
    registry.data("MKMapRectWorld", leak(Rect::new(0.0, 0.0, MAP_SIDE, MAP_SIDE)));
}

extern "C" fn equal_transforms(first: Transform3D, second: Transform3D) -> bool {
    first == second
}

/// Whether only the parts a flat transform has differ from the unchanged one.
extern "C" fn is_affine(transform: Transform3D) -> bool {
    const FLAT_PARTS: [usize; 6] = [0, 1, 4, 5, 12, 13];
    (0..16)
        .filter(|index| !FLAT_PARTS.contains(index))
        .all(|index| transform.0[index] == IDENTITY_3D.0[index])
}

/// A flip shows as a negative width and a turn that makes up for it.
extern "C" fn take_apart(transform: Transform) -> Components {
    let translation = Pair {
        first: transform.tx,
        second: transform.ty,
    };
    let determinant = transform.a * transform.d - transform.b * transform.c;
    let length = transform.a.hypot(transform.b);
    if length == 0.0 {
        return Components {
            translation,
            ..Components::default()
        };
    }
    let angle = transform.b.atan2(transform.a);
    let (width, rotation) = if determinant < 0.0 {
        (-length, angle - PI)
    } else {
        (length, angle)
    };
    let sign = width.signum();
    let along = transform.c * (sign * angle.cos()) + transform.d * (sign * angle.sin());
    let height = determinant / width;
    Components {
        scale: Size { width, height },
        shear: if height == 0.0 { 0.0 } else { along / height },
        rotation,
        translation,
    }
}

extern "C" fn put_together(parts: Components) -> Transform {
    let (sine, cosine) = parts.rotation.sin_cos();
    let Size { width, height } = parts.scale;
    Transform {
        a: width * cosine,
        b: width * sine,
        c: height * (parts.shear * cosine - sine),
        d: height * (parts.shear * sine + cosine),
        tx: parts.translation.first,
        ty: parts.translation.second,
    }
}

/// The biggest box of the wanted shape in the middle of `bounds`.
extern "C" fn fit_inside(shape: Size, bounds: Rect) -> Rect {
    let across = bounds.size.width / shape.width;
    let down = bounds.size.height / shape.height;
    let scale = across.min(down);
    let (width, height) = if scale.is_finite() {
        (shape.width * scale, shape.height * scale)
    } else {
        (0.0, 0.0)
    };
    Rect::new(
        bounds.origin.x + (bounds.size.width - width) / 2.0,
        bounds.origin.y + (bounds.size.height - height) / 2.0,
        width,
        height,
    )
}

extern "C" fn frame_rates(minimum: f32, maximum: f32, preferred: f32) -> FrameRates {
    FrameRates {
        minimum,
        maximum,
        preferred,
    }
}

extern "C" fn swift_frame_rates(minimum: f32, maximum: f32, preferred: u64) -> FrameRates {
    let preferred = if preferred & SWIFT_NO_VALUE == 0 {
        f32::from_bits(preferred as u32)
    } else {
        0.0
    };
    frame_rates(minimum, maximum, preferred)
}

extern "C" fn equal_frame_rates(first: FrameRates, second: FrameRates) -> bool {
    first == second
}

extern "C" fn float_range_is_infinite(range: FloatRange) -> bool {
    range.minimum == f64::NEG_INFINITY && range.maximum == f64::INFINITY
}

extern "C" fn text_of_pair(pair: Pair) -> Id {
    string::make(&pair_text(pair.first, pair.second))
}

extern "C" fn pair_of_text(text: Id) -> Pair {
    let [first, second] = numbers(&string::get(text));
    Pair { first, second }
}

extern "C" fn text_of_insets(insets: DirectionalInsets) -> Id {
    let parts = [insets.top, insets.leading, insets.bottom, insets.trailing].map(number_text);
    string::make(&format!("{{{}}}", parts.join(", ")))
}

extern "C" fn insets_of_text(text: Id) -> DirectionalInsets {
    let [top, leading, bottom, trailing] = numbers(&string::get(text));
    DirectionalInsets {
        top,
        leading,
        bottom,
        trailing,
    }
}

/// UIKit and Core Text swap the numbers of centered and right-aligned text.
fn other_alignment(alignment: isize) -> isize {
    match alignment {
        ALIGNMENT_CENTER => ALIGNMENT_RIGHT,
        ALIGNMENT_RIGHT => ALIGNMENT_CENTER,
        other => other,
    }
}

extern "C" fn to_core_text_alignment(alignment: isize) -> u8 {
    other_alignment(alignment) as u8
}

extern "C" fn from_core_text_alignment(alignment: u8) -> isize {
    other_alignment(alignment as isize)
}
