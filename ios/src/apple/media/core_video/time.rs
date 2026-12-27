//! CoreMedia `CMTime` and `CMTimeRange` arithmetic, comparison, scaling, and C entry points.
//!
//! Used by `super::{mod, samples, core_video_tests}` and `super::super::video_assets`. Uses
//! `crate::loader::symbols` to register `CMTime*` and `CMTimeRange*` functions and constants.
//!
//! Main parts, in order: flag and rounding constants, `CmTime` and `CmTimeRange` types, public
//! conversion and comparison functions, `register`, module-internal arithmetic, and C wrappers.

use crate::apple::core_data::{collections, string};
use crate::apple_objects::runtime::Id;
use crate::loader::symbols::{leak, Registry};

pub const TIME_VALID: u32 = 1;
pub const TIME_ROUNDED: u32 = 2;
pub const TIME_POSITIVE_INFINITY: u32 = 4;
pub const TIME_NEGATIVE_INFINITY: u32 = 8;
pub const TIME_INDEFINITE: u32 = 16;

/// `CMTimeRoundingMethod` values; 0 and unknown values default to half away from zero.
pub(super) const ROUND_HALF_AWAY: u32 = 1;
const ROUND_TOWARD_ZERO: u32 = 2;
const ROUND_AWAY_FROM_ZERO: u32 = 3;
const ROUND_QUICKTIME: u32 = 4;
const ROUND_UP: u32 = 5;
const ROUND_DOWN: u32 = 6;

/// Largest timescale a `CMTime` supports (`kCMTimeMaxTimescale`).
pub(super) const MAX_TIMESCALE: i64 = i32::MAX as i64;
/// `CMTimeMultiplyByFloat64` doubles a coarser timescale until it reaches this.
const FLOAT_PRODUCT_TIMESCALE: i64 = 65_536;
/// Largest whole number a double holds without gaps (`2^53`).
const EXACT_WHOLE_DOUBLE: f64 = 9_007_199_254_740_992.0;
/// Exact `2^63` boundary: first float strictly past `i64::MAX` and equal to `-i64::MIN`.
const I64_OVERFLOW_BOUND: f64 = 9_223_372_036_854_775_808.0;

/// `CMTime` ABI layout (24 bytes; passed and returned through memory on arm64).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct CmTime {
    pub value: i64,
    pub timescale: i32,
    pub flags: u32,
    pub epoch: i64,
}

impl CmTime {
    pub const INVALID: CmTime = CmTime {
        value: 0,
        timescale: 0,
        flags: 0,
        epoch: 0,
    };

    pub const POSITIVE_INFINITY: CmTime = CmTime {
        value: 0,
        timescale: 0,
        flags: TIME_VALID | TIME_POSITIVE_INFINITY,
        epoch: 0,
    };

    pub const NEGATIVE_INFINITY: CmTime = CmTime {
        value: 0,
        timescale: 0,
        flags: TIME_VALID | TIME_NEGATIVE_INFINITY,
        epoch: 0,
    };

    pub const INDEFINITE: CmTime = CmTime {
        value: 0,
        timescale: 0,
        flags: TIME_VALID | TIME_INDEFINITE,
        epoch: 0,
    };

    pub fn new(value: i64, timescale: i32) -> CmTime {
        if timescale <= 0 {
            return CmTime::INVALID;
        }
        CmTime {
            value,
            timescale,
            flags: TIME_VALID,
            epoch: 0,
        }
    }

    /// Reports whether this time is valid, finite, and has a positive timescale.
    pub fn is_numeric(&self) -> bool {
        self.flags & TIME_VALID != 0
            && self.flags & (TIME_POSITIVE_INFINITY | TIME_NEGATIVE_INFINITY | TIME_INDEFINITE) == 0
            && self.timescale > 0
    }

    /// Converts this time to floating-point seconds, matching `CMTimeGetSeconds`.
    pub fn seconds(&self) -> f64 {
        if self.flags & TIME_VALID == 0 || self.flags & TIME_INDEFINITE != 0 {
            f64::NAN
        } else if self.flags & TIME_POSITIVE_INFINITY != 0 {
            f64::INFINITY
        } else if self.flags & TIME_NEGATIVE_INFINITY != 0 {
            f64::NEG_INFINITY
        } else if self.timescale <= 0 {
            f64::NAN
        } else {
            self.value as f64 / self.timescale as f64
        }
    }

    /// Reports whether the valid flag is set on a numeric time with a non-positive timescale.
    fn is_broken(&self) -> bool {
        self.flags & TIME_VALID != 0
            && self.flags & (TIME_POSITIVE_INFINITY | TIME_NEGATIVE_INFINITY | TIME_INDEFINITE) == 0
            && self.timescale <= 0
    }
}

/// `CMTimeRange` ABI layout (48 bytes).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct CmTimeRange {
    pub start: CmTime,
    pub duration: CmTime,
}

/// `CMTimeMapping` ABI layout (96 bytes).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct CmTimeMapping {
    pub source: CmTimeRange,
    pub target: CmTimeRange,
}

/// Converts floating-point `seconds` to a `CmTime` in `timescale`, matching `CMTimeMakeWithSeconds`.
///
/// If the value does not fit in `i64`, `timescale` is halved until it fits; past timescale 1 the
/// result becomes positive or negative infinity. `NaN` returns `CmTime::INVALID`.
pub fn time_from_seconds(seconds: f64, timescale: i32) -> CmTime {
    if seconds.is_nan() || timescale <= 0 {
        return CmTime::INVALID;
    }
    if seconds.is_infinite() {
        return infinity(seconds > 0.0);
    }
    let mut scale = timescale;
    loop {
        let exact = seconds * scale as f64;
        if exact.round() < I64_OVERFLOW_BOUND && exact.round() >= -I64_OVERFLOW_BOUND {
            let value = exact.round() as i64;
            let rounded = value as f64 / scale as f64 != seconds;
            return CmTime {
                value,
                timescale: scale,
                flags: TIME_VALID | if rounded { TIME_ROUNDED } else { 0 },
                epoch: 0,
            };
        }
        if scale == 1 {
            return infinity(seconds > 0.0);
        }
        scale /= 2;
    }
}

/// Orders two `CmTime` values like `CMTimeCompare`.
///
/// Order is negative infinity < numeric times < indefinite < positive infinity < invalid.
/// Numeric times compare by epoch first, then exact rational value.
pub fn compare_times(first: &CmTime, second: &CmTime) -> i32 {
    fn rank(time: &CmTime) -> i32 {
        if time.flags & TIME_VALID == 0 || time.is_broken() {
            4
        } else if time.flags & TIME_NEGATIVE_INFINITY != 0 {
            0
        } else if time.flags & TIME_POSITIVE_INFINITY != 0 {
            3
        } else if time.flags & TIME_INDEFINITE != 0 {
            2
        } else {
            1
        }
    }
    let (first_rank, second_rank) = (rank(first), rank(second));
    if first_rank != second_rank || first_rank != 1 {
        return (first_rank - second_rank).signum();
    }
    if first.epoch != second.epoch {
        return if first.epoch < second.epoch { -1 } else { 1 };
    }
    let left = first.value as i128 * second.timescale as i128;
    let right = second.value as i128 * first.timescale as i128;
    left.cmp(&right) as i32
}

/// Registers CoreMedia `CMTime*` and `CMTimeRange*` C functions and exported constants.
pub(super) fn register(registry: &mut Registry) {
    registry.function("CMTimeMake", time_make as usize);
    registry.function("CMTimeMakeWithSeconds", time_make_with_seconds as usize);
    registry.function("CMTimeMakeWithEpoch", time_make_with_epoch as usize);
    registry.function("CMTimeCompare", time_compare as usize);
    registry.function("CMTimeAdd", time_add as usize);
    registry.function("CMTimeSubtract", time_subtract as usize);
    registry.function("CMTimeConvertScale", time_convert_scale as usize);
    registry.function("CMTimeRangeMake", time_range_make as usize);
    registry.function("CMTimeRangeGetEnd", time_range_get_end as usize);
    registry.function("CMTimeRangeGetIntersection", time_range_get_intersection as usize);
    registry.function("CMTimeRangeGetUnion", time_range_get_union as usize);
    registry.function("CMTimeRangeFromTimeToTime", time_range_from_time_to_time as usize);
    registry.function("CMTimeRangeContainsTime", time_range_contains_time as usize);
    registry.function("CMTimeRangeContainsTimeRange", time_range_contains_range as usize);
    registry.function("CMTimeRangeEqual", time_range_equal as usize);
    registry.function("CMTimeMultiplyByFloat64", time_multiply_by_float as usize);
    registry.function("CMTimeMakeFromDictionary", time_from_dictionary as usize);
    registry.data("kCMTimeInvalid", leak(CmTime::INVALID));
    registry.data(
        "kCMTimeIndefinite",
        leak(CmTime {
            flags: TIME_VALID | TIME_INDEFINITE,
            ..CmTime::INVALID
        }),
    );
    registry.data(
        "kCMTimePositiveInfinity",
        leak(CmTime {
            flags: TIME_VALID | TIME_POSITIVE_INFINITY,
            ..CmTime::INVALID
        }),
    );
    registry.data(
        "kCMTimeNegativeInfinity",
        leak(CmTime {
            flags: TIME_VALID | TIME_NEGATIVE_INFINITY,
            ..CmTime::INVALID
        }),
    );
    registry.data(
        "kCMTimeRangeZero",
        leak(CmTimeRange {
            start: CmTime::new(0, 1),
            duration: CmTime::new(0, 1),
        }),
    );
}

/// Adds or subtracts two `CmTime` values, matching `CMTimeAdd` and `CMTimeSubtract`.
///
/// Numeric times combine exactly in the least common multiple of their timescales and round once
/// into `kCMTimeMaxTimescale` if finer; overflowing sums halve the timescale before turning
/// infinite. Invalid inputs yield invalid, infinities beat indefinite, and opposite infinities
/// cancel to invalid.
///
/// Adding a duration (epoch 0) preserves a timestamp's epoch, subtracting two timestamps in the
/// same epoch yields a duration (epoch 0), and differing non-zero epochs yield invalid.
pub(crate) fn combine(first: &CmTime, second: &CmTime, negate: bool) -> CmTime {
    let valid = |time: &CmTime| time.flags & TIME_VALID != 0 && !time.is_broken();
    if !valid(first) || !valid(second) {
        return CmTime::INVALID;
    }
    // +1 / -1 / 0 for each side's infinity (second's flipped when subtracting).
    let sign = |time: &CmTime| {
        if time.flags & TIME_POSITIVE_INFINITY != 0 {
            1
        } else if time.flags & TIME_NEGATIVE_INFINITY != 0 {
            -1
        } else {
            0
        }
    };
    let (first_sign, second_sign) = (sign(first), if negate { -sign(second) } else { sign(second) });
    if first_sign != 0 || second_sign != 0 {
        return if first_sign != 0 && second_sign != 0 && first_sign != second_sign {
            CmTime::INVALID
        } else {
            infinity(first_sign + second_sign > 0)
        };
    }
    if (first.flags | second.flags) & TIME_INDEFINITE != 0 {
        return CmTime::INDEFINITE;
    }
    let epoch = match (first.epoch, second.epoch) {
        (left_epoch, right_epoch) if left_epoch == right_epoch => {
            if negate {
                0
            } else {
                left_epoch
            }
        }
        (left_epoch, 0) => left_epoch,
        (0, right_epoch) if !negate => right_epoch,
        _ => return CmTime::INVALID,
    };
    let (first_scale, second_scale) = (first.timescale as i64, second.timescale as i64);
    let common = first_scale / greatest_common_divisor(first_scale, second_scale) * second_scale;
    let (first_value, second_value) = (
        first.value as i128 * (common / first_scale) as i128,
        second.value as i128 * (common / second_scale) as i128,
    );
    let exact = if negate {
        first_value - second_value
    } else {
        first_value + second_value
    };
    let scale = common.min(MAX_TIMESCALE);
    let (sum, rounded) = rescale(exact, common, scale, ROUND_HALF_AWAY);
    fitted(
        sum,
        scale,
        rounded || (first.flags | second.flags) & TIME_ROUNDED != 0,
        epoch,
    )
}

/// Converts `time` to `timescale` using `method`, setting `TIME_ROUNDED` when inexact.
pub(super) extern "C" fn time_convert_scale(time: CmTime, timescale: i32, method: u32) -> CmTime {
    if time.is_broken() || timescale <= 0 {
        return CmTime::INVALID;
    }
    if !time.is_numeric() {
        return time;
    }
    let (value, rounded) = rescale(time.value as i128, time.timescale as i64, timescale as i64, method);
    if value > i64::MAX as i128 || value < i64::MIN as i128 {
        return CmTime {
            epoch: time.epoch,
            ..infinity(value > 0)
        };
    }
    let flags = TIME_VALID
        | if rounded || time.flags & TIME_ROUNDED != 0 {
            TIME_ROUNDED
        } else {
            0
        };
    CmTime {
        value: value as i64,
        timescale,
        flags,
        epoch: time.epoch,
    }
}

pub(super) fn infinity(positive: bool) -> CmTime {
    if positive {
        CmTime::POSITIVE_INFINITY
    } else {
        CmTime::NEGATIVE_INFINITY
    }
}

pub(super) fn greatest_common_divisor(first: i64, second: i64) -> i64 {
    if second == 0 {
        first
    } else {
        greatest_common_divisor(second, first % second)
    }
}

/// Computes `value * to / from` rounded by `method`, returning `(result, was_rounded)`.
pub(super) fn rescale(value: i128, from: i64, to: i64, method: u32) -> (i128, bool) {
    let wide = value * to as i128;
    let (whole, remainder) = (wide / from as i128, wide % from as i128);
    if remainder == 0 {
        return (whole, false);
    }
    let negative = wide < 0;
    let away = match method {
        ROUND_TOWARD_ZERO => false,
        ROUND_AWAY_FROM_ZERO => true,
        ROUND_UP => !negative,
        ROUND_DOWN => negative,
        // QuickTime: away from zero to a finer timescale, toward zero to a coarser one,
        // while a negative time never rounds up to 0.
        ROUND_QUICKTIME => to > from || (negative && whole == 0),
        _ => remainder.abs() * 2 >= from as i128,
    };
    (
        if away {
            whole + if negative { -1 } else { 1 }
        } else {
            whole
        },
        true,
    )
}

/// Fits `value` in `scale` into an `i64` by halving `scale`, turning infinite past scale 1.
fn fitted(mut value: i128, mut scale: i64, mut rounded: bool, epoch: i64) -> CmTime {
    while value > i64::MAX as i128 || value < i64::MIN as i128 {
        if scale == 1 {
            return infinity(value > 0);
        }
        let next = scale / 2;
        let wide = value * next as i128;
        let remainder = wide % scale as i128;
        value = wide / scale as i128
            + if remainder.abs() * 2 >= scale as i128 {
                remainder.signum()
            } else {
                0
            };
        rounded |= remainder != 0;
        scale = next;
    }
    CmTime {
        value: value as i64,
        timescale: scale as i32,
        flags: TIME_VALID | if rounded { TIME_ROUNDED } else { 0 },
        epoch,
    }
}

extern "C" fn time_make(value: i64, timescale: i32) -> CmTime {
    CmTime::new(value, timescale)
}

extern "C" fn time_make_with_seconds(seconds: f64, timescale: i32) -> CmTime {
    time_from_seconds(seconds, timescale)
}

extern "C" fn time_make_with_epoch(value: i64, timescale: i32, epoch: i64) -> CmTime {
    CmTime {
        epoch,
        ..CmTime::new(value, timescale)
    }
}

extern "C" fn time_compare(first: CmTime, second: CmTime) -> i32 {
    compare_times(&first, &second)
}

extern "C" fn time_add(first: CmTime, second: CmTime) -> CmTime {
    combine(&first, &second, false)
}

extern "C" fn time_subtract(first: CmTime, second: CmTime) -> CmTime {
    combine(&first, &second, true)
}

extern "C" fn time_range_make(start: CmTime, duration: CmTime) -> CmTimeRange {
    CmTimeRange { start, duration }
}

pub(super) extern "C" fn time_range_get_end(range: CmTimeRange) -> CmTime {
    combine(&range.start, &range.duration, false)
}

/// The part both ranges cover. An invalid range gives `kCMTimeRangeInvalid` (all
/// zeros); ranges with a gap between them give `kCMTimeRangeZero`; ranges that
/// only touch give an empty range at that time.
extern "C" fn time_range_get_intersection(first: CmTimeRange, second: CmTimeRange) -> CmTimeRange {
    if !range_is_valid(&first) || !range_is_valid(&second) {
        return CmTimeRange::default();
    }
    let start = if compare_times(&first.start, &second.start) >= 0 {
        first.start
    } else {
        second.start
    };
    let (first_end, second_end) = (time_range_get_end(first), time_range_get_end(second));
    let end = if compare_times(&first_end, &second_end) <= 0 {
        first_end
    } else {
        second_end
    };
    let other_epoch = epochs_differ(&first.start, &second.start) || epochs_differ(&start, &end);
    if other_epoch || compare_times(&end, &start) < 0 {
        return CmTimeRange {
            start: CmTime::new(0, 1),
            duration: CmTime::new(0, 1),
        };
    }
    CmTimeRange {
        start,
        duration: combine(&end, &start, true),
    }
}

/// The smallest range covering both; `kCMTimeRangeInvalid` if either is invalid or their
/// times belong to different epochs.
extern "C" fn time_range_get_union(first: CmTimeRange, second: CmTimeRange) -> CmTimeRange {
    if !range_is_valid(&first) || !range_is_valid(&second) || epochs_differ(&first.start, &second.start) {
        return CmTimeRange::default();
    }
    let start = if compare_times(&first.start, &second.start) <= 0 {
        first.start
    } else {
        second.start
    };
    let (first_end, second_end) = (time_range_get_end(first), time_range_get_end(second));
    let end = if compare_times(&first_end, &second_end) >= 0 {
        first_end
    } else {
        second_end
    };
    CmTimeRange {
        start,
        duration: combine(&end, &start, true),
    }
}

/// The range from `start` up to `end`; an end before the start gives a negative duration.
extern "C" fn time_range_from_time_to_time(start: CmTime, end: CmTime) -> CmTimeRange {
    CmTimeRange {
        start,
        duration: combine(&end, &start, true),
    }
}

/// Whether `time` is in the range: its start is, its end is not.
extern "C" fn time_range_contains_time(range: CmTimeRange, time: CmTime) -> u8 {
    let inside = range_is_valid(&range)
        && time.flags & TIME_VALID != 0
        && compare_times(&time, &range.start) >= 0
        && compare_times(&time, &time_range_get_end(range)) < 0;
    u8::from(inside)
}

/// Whether all of `other` lies within `range`.
extern "C" fn time_range_contains_range(range: CmTimeRange, other: CmTimeRange) -> u8 {
    let inside = range_is_valid(&range)
        && range_is_valid(&other)
        && compare_times(&other.start, &range.start) >= 0
        && compare_times(&time_range_get_end(other), &time_range_get_end(range)) <= 0;
    u8::from(inside)
}

extern "C" fn time_range_equal(first: CmTimeRange, second: CmTimeRange) -> u8 {
    u8::from(compare_times(&first.start, &second.start) == 0 && compare_times(&first.duration, &second.duration) == 0)
}

/// The product keeps the timescale, doubled until it is at least 65536; a value too big for
/// 64 bits halves it again, and past timescale 1 the answer is infinite.
extern "C" fn time_multiply_by_float(time: CmTime, multiplier: f64) -> CmTime {
    if time.flags & TIME_VALID == 0 || time.is_broken() || multiplier.is_nan() {
        return CmTime::INVALID;
    }
    if time.flags & TIME_INDEFINITE != 0 {
        return time;
    }
    let infinite_time = time.flags & (TIME_POSITIVE_INFINITY | TIME_NEGATIVE_INFINITY) != 0;
    if infinite_time || multiplier.is_infinite() {
        let negative_time = time.flags & TIME_NEGATIVE_INFINITY != 0 || (!infinite_time && time.value < 0);
        if multiplier == 0.0 || (!infinite_time && time.value == 0) {
            return CmTime::INVALID;
        }
        return infinity(negative_time == (multiplier < 0.0));
    }
    let mut scale = time.timescale as i64;
    while scale < FLOAT_PRODUCT_TIMESCALE && scale * 2 <= MAX_TIMESCALE {
        scale *= 2;
    }
    let was_rounded = time.flags & TIME_ROUNDED != 0;
    loop {
        // Exact for whole multipliers; otherwise in floating point.
        let (value, rounded) = if multiplier.fract() == 0.0 && multiplier.abs() < EXACT_WHOLE_DOUBLE {
            let wide = time.value as i128 * multiplier as i128;
            rescale(wide, time.timescale as i64, scale, ROUND_HALF_AWAY)
        } else {
            let exact = time.value as f64 * multiplier * (scale as f64 / time.timescale as f64);
            (exact.round() as i128, exact.round() != exact)
        };
        if value >= i64::MIN as i128 && value <= i64::MAX as i128 {
            return CmTime {
                value: value as i64,
                timescale: scale as i32,
                flags: TIME_VALID | if rounded || was_rounded { TIME_ROUNDED } else { 0 },
                epoch: time.epoch,
            };
        }
        if scale == 1 {
            return infinity(value > 0);
        }
        scale /= 2;
    }
}

/// Reads the `CFDictionary` form of a time; anything missing gives `kCMTimeInvalid`.
pub(super) extern "C" fn time_from_dictionary(dictionary: Id) -> CmTime {
    if dictionary == 0 || !collections::is_dictionary(dictionary) {
        return CmTime::INVALID;
    }
    let number = |name: &str| {
        collections::dictionary_pairs(dictionary)
            .into_iter()
            .find(|&(key, _)| string::is_string(key) && string::get(key) == name)
            .map(|(_, value)| value)
            .filter(|&value| collections::is_number(value))
            .map(collections::number_as_i64)
    };
    match (number("value"), number("timescale"), number("epoch"), number("flags")) {
        (Some(value), Some(timescale), Some(epoch), Some(flags)) => CmTime {
            value,
            timescale: timescale as i32,
            flags: flags as u32,
            epoch,
        },
        _ => CmTime::INVALID,
    }
}

/// `CMTIMERANGE_IS_VALID`, plus times that claim to be numbers but have no scale.
fn range_is_valid(range: &CmTimeRange) -> bool {
    range.start.flags & range.duration.flags & TIME_VALID != 0
        && range.duration.epoch == 0
        && range.duration.value >= 0
        && !range.start.is_broken()
        && !range.duration.is_broken()
}

fn epochs_differ(first: &CmTime, second: &CmTime) -> bool {
    first.is_numeric() && second.is_numeric() && first.epoch != second.epoch
}
