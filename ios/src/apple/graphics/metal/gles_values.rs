//! Small number conversions between Metal's packed pixels and plain floats.
//!
//! Used by `gles_samplers.rs` (level limits) and `gles_readback.rs` (pixels read from the graphics
//! chip as floats and stored as Metal's smaller types). Uses nothing else.
//!
//! Main parts, in order: `float_from_half`, `small_float` (half floats and the unsigned 11- and
//! 10-bit ones), and `half_from_float`.

const HALF_EXPONENT_BITS: u32 = 5;
const HALF_FRACTION_BITS: u32 = 10;
const FLOAT_FRACTION_BITS: u32 = 23;
/// The exponent offsets of 32-bit and small floats.
const FLOAT_BIAS: i32 = 127;
const SMALL_BIAS: i32 = 15;
const SMALL_INFINITE_EXPONENT: i32 = 31;

/// The number a half float stands for.
pub(super) fn float_from_half(bits: u16) -> f32 {
    let sign = if bits >> (HALF_EXPONENT_BITS + HALF_FRACTION_BITS) != 0 {
        -1.0
    } else {
        1.0
    };
    let exponent = i32::from(bits >> HALF_FRACTION_BITS) & SMALL_INFINITE_EXPONENT;
    let fraction = f32::from(bits & ((1 << HALF_FRACTION_BITS) - 1)) / (1 << HALF_FRACTION_BITS) as f32;
    let size = match exponent {
        0 => fraction * 2f32.powi(1 - SMALL_BIAS),
        SMALL_INFINITE_EXPONENT if fraction == 0.0 => f32::INFINITY,
        SMALL_INFINITE_EXPONENT => f32::NAN,
        _ => (1.0 + fraction) * 2f32.powi(exponent - SMALL_BIAS),
    };
    sign * size
}

/// The size of `value` as a float with 5 exponent bits and `fraction_bits`, rounded to the nearest.
pub(super) fn small_float(value: f32, fraction_bits: u32) -> u32 {
    let infinite = (SMALL_INFINITE_EXPONENT as u32) << fraction_bits;
    let bits = value.abs().to_bits();
    if value.is_nan() {
        return infinite | (1 << (fraction_bits - 1));
    }
    let exponent = (bits >> FLOAT_FRACTION_BITS) as i32 - FLOAT_BIAS + SMALL_BIAS;
    if exponent >= SMALL_INFINITE_EXPONENT {
        return infinite;
    }
    // Numbers too small for a full exponent keep fewer bits of their fraction.
    let (whole, dropped) = if exponent > 0 {
        let rebased = ((exponent as u32) << FLOAT_FRACTION_BITS) | (bits & ((1 << FLOAT_FRACTION_BITS) - 1));
        (rebased, FLOAT_FRACTION_BITS - fraction_bits)
    } else {
        let fraction = (bits & ((1 << FLOAT_FRACTION_BITS) - 1)) | (1 << FLOAT_FRACTION_BITS);
        (fraction, FLOAT_FRACTION_BITS - fraction_bits + (1 - exponent) as u32)
    };
    if dropped >= u32::BITS {
        return 0;
    }
    let kept = whole >> dropped;
    let rest = whole & ((1 << dropped) - 1);
    let half = 1 << (dropped - 1);
    kept + u32::from(rest > half || (rest == half && kept & 1 == 1))
}

/// The half float nearest to `value`.
pub(super) fn half_from_float(value: f32) -> u16 {
    let sign = u16::from(value.is_sign_negative()) << (HALF_EXPONENT_BITS + HALF_FRACTION_BITS);
    sign | small_float(value, HALF_FRACTION_BITS) as u16
}
