//! The rest of the `CMTime` functions: extremes, products, ranges as clocks, and texts.
//!
//! Used by `super::register`. Uses `super::time` for exact sums and comparisons, and
//! `crate::apple::core_data::{collections, string}` for the text and dictionary forms.
//!
//! Main parts, in order: `register`, picking and multiplying, moving times between ranges,
//! texts, and dictionaries. The answers follow what Apple's own functions gave when measured.

use super::time::{
    combine, compare_times, greatest_common_divisor, infinity, rescale, time_from_dictionary, time_range_get_end,
    CmTime, CmTimeRange, MAX_TIMESCALE, ROUND_HALF_AWAY, TIME_INDEFINITE, TIME_NEGATIVE_INFINITY,
    TIME_POSITIVE_INFINITY, TIME_ROUNDED, TIME_VALID,
};
use crate::apple::core_data::{collections, string};
use crate::apple::shared::counted;
use crate::apple_objects::runtime::Id;
use crate::loader::symbols::{leak, Registry};

/// Registers the functions.
pub(super) fn register(registry: &mut Registry) {
    for (name, function) in [
        ("CMTimeAbsoluteValue", absolute as usize),
        ("CMTimeMaximum", later as usize),
        ("CMTimeMinimum", earlier as usize),
        ("CMTimeMultiply", times as usize),
        ("CMTimeMultiplyByRatio", times_ratio as usize),
        ("CMTimeClampToRange", clamped as usize),
        ("CMTimeFoldIntoRange", folded as usize),
        ("CMTimeMapTimeFromRangeToRange", mapped as usize),
        ("CMTimeMapDurationFromRangeToRange", mapped_length as usize),
        ("CMTimeCopyDescription", time_words as usize),
        ("CMTimeRangeCopyDescription", range_words as usize),
        ("CMTimeShow", show_time as usize),
        ("CMTimeRangeShow", show_range as usize),
        ("CMTimeCopyAsDictionary", time_as_dictionary as usize),
        ("CMTimeRangeCopyAsDictionary", range_as_dictionary as usize),
        ("CMTimeRangeMakeFromDictionary", range_from_dictionary as usize),
    ] {
        registry.function(name, function);
    }
    registry.data("kCMTimeRangeInvalid", leak(CmTimeRange::default()));
    registry.data("kCMTimeMappingInvalid", leak([CmTimeRange::default(); 2]));
    registry.data("kCMTimingInfoInvalid", leak([CmTime::INVALID; 3]));
}

fn is_valid(time: &CmTime) -> bool {
    time.flags & TIME_VALID != 0
}

extern "C" fn absolute(time: CmTime) -> CmTime {
    if time.flags & TIME_NEGATIVE_INFINITY != 0 {
        return CmTime::POSITIVE_INFINITY;
    }
    CmTime {
        value: time.value.saturating_abs(),
        ..time
    }
}

extern "C" fn later(first: CmTime, second: CmTime) -> CmTime {
    if compare_times(&first, &second) >= 0 {
        first
    } else {
        second
    }
}

extern "C" fn earlier(first: CmTime, second: CmTime) -> CmTime {
    if compare_times(&first, &second) <= 0 {
        first
    } else {
        second
    }
}

/// `time` times `top / bottom`, exact while the time scale allows it.
fn scaled(time: &CmTime, top: i64, bottom: i64) -> CmTime {
    if !is_valid(time) || bottom == 0 {
        return CmTime::INVALID;
    }
    if !time.is_numeric() {
        let infinite = time.flags & (TIME_POSITIVE_INFINITY | TIME_NEGATIVE_INFINITY) != 0;
        return match (infinite, top) {
            (true, 0) => CmTime::INVALID,
            (true, _) => infinity((time.flags & TIME_POSITIVE_INFINITY != 0) == ((top > 0) == (bottom > 0))),
            _ => *time,
        };
    }
    let common = greatest_common_divisor(top, bottom).abs().max(1);
    let sign = i128::from(bottom.signum());
    let value = i128::from(time.value) * i128::from(top / common) * sign;
    let scale = i128::from(time.timescale) * i128::from((bottom / common).unsigned_abs());
    let mut wanted = scale.min(i128::from(MAX_TIMESCALE));
    loop {
        let (kept, rounded) = match i64::try_from(scale) {
            Ok(from) => rescale(value, from, wanted as i64, ROUND_HALF_AWAY),
            Err(_) => return CmTime::INVALID,
        };
        if let Ok(kept) = i64::try_from(kept) {
            let flags = if rounded { TIME_ROUNDED } else { 0 };
            return CmTime {
                value: kept,
                timescale: wanted as i32,
                flags: time.flags | flags,
                epoch: time.epoch,
            };
        }
        if wanted == 1 {
            return infinity(kept > 0);
        }
        wanted /= 2;
    }
}

extern "C" fn times(time: CmTime, by: i32) -> CmTime {
    scaled(&time, i64::from(by), 1)
}

extern "C" fn times_ratio(time: CmTime, top: i32, bottom: i32) -> CmTime {
    scaled(&time, i64::from(top), i64::from(bottom))
}

extern "C" fn clamped(time: CmTime, range: CmTimeRange) -> CmTime {
    if !is_valid(&time) || !is_valid(&range.start) || !is_valid(&range.duration) {
        return CmTime::INVALID;
    }
    earlier(later(time, range.start), time_range_get_end(range))
}

/// The place in the range that is a whole number of its lengths away.
extern "C" fn folded(time: CmTime, range: CmTimeRange) -> CmTime {
    let past = combine(&time, &range.start, true);
    let length = range.duration;
    if !past.is_numeric() || !length.is_numeric() || length.value <= 0 {
        return CmTime::INVALID;
    }
    let top = i128::from(past.value) * i128::from(length.timescale);
    let bottom = i128::from(length.value) * i128::from(past.timescale);
    let Ok(rounds) = i32::try_from(top.div_euclid(bottom)) else {
        return CmTime::INVALID;
    };
    let rest = combine(&past, &times(length, rounds), true);
    combine(&range.start, &rest, false)
}

extern "C" fn mapped_length(time: CmTime, from: CmTimeRange, to: CmTimeRange) -> CmTime {
    let (old, new) = (from.duration, to.duration);
    if !old.is_numeric() || !new.is_numeric() || old.value == 0 {
        return CmTime::INVALID;
    }
    if compare_times(&old, &new) == 0 {
        return time;
    }
    let tops = [new.value, i64::from(old.timescale)];
    let bottoms = [old.value, i64::from(new.timescale)];
    // Shortened crosswise first, so that ordinary numbers stay small.
    let across = greatest_common_divisor(tops[0], bottoms[0]).abs().max(1);
    let down = greatest_common_divisor(tops[1], bottoms[1]).abs().max(1);
    let top = (tops[0] / across).checked_mul(tops[1] / down);
    let bottom = (bottoms[0] / across).checked_mul(bottoms[1] / down);
    match (top, bottom) {
        (Some(top), Some(bottom)) => scaled(&time, top, bottom),
        _ => CmTime::INVALID,
    }
}

extern "C" fn mapped(time: CmTime, from: CmTimeRange, to: CmTimeRange) -> CmTime {
    let past = combine(&time, &from.start, true);
    combine(&mapped_length(past, from, to), &to.start, false)
}

fn time_text(time: &CmTime) -> String {
    if !is_valid(time) {
        "{INVALID}".into()
    } else if time.flags & TIME_POSITIVE_INFINITY != 0 {
        "{+INFINITY}".into()
    } else if time.flags & TIME_NEGATIVE_INFINITY != 0 {
        "{-INFINITY}".into()
    } else if time.flags & TIME_INDEFINITE != 0 {
        "{INDEFINITE}".into()
    } else {
        let rounded = if time.flags & TIME_ROUNDED != 0 {
            ", rounded"
        } else {
            ""
        };
        let seconds = time.seconds();
        format!("{{{}/{} = {seconds:.3}{rounded}}}", time.value, time.timescale)
    }
}

fn range_text(range: &CmTimeRange) -> String {
    format!("{{{}, {}}}", time_text(&range.start), time_text(&range.duration))
}

extern "C" fn time_words(_allocator: usize, time: CmTime) -> Id {
    string::make(&time_text(&time))
}

extern "C" fn range_words(_allocator: usize, range: CmTimeRange) -> Id {
    string::make(&range_text(&range))
}

extern "C" fn show_time(time: CmTime) {
    eprintln!("{}", time_text(&time));
}

extern "C" fn show_range(range: CmTimeRange) {
    eprintln!("{}", range_text(&range));
}

extern "C" fn time_as_dictionary(time: CmTime, _allocator: usize) -> Id {
    let parts = [
        ("value", time.value),
        ("timescale", i64::from(time.timescale)),
        ("epoch", time.epoch),
        ("flags", i64::from(time.flags)),
    ];
    dictionary_of(parts.map(|(name, number)| (name, collections::number_int(number))))
}

/// A dictionary of values that are given up to it.
fn dictionary_of<const COUNT: usize>(parts: [(&str, Id); COUNT]) -> Id {
    let pairs = parts.map(|(name, value)| (string::make(name), value));
    let dictionary = collections::dictionary_from(&pairs);
    for (name, value) in pairs {
        counted::release(name);
        counted::release(value);
    }
    dictionary
}

extern "C" fn range_as_dictionary(range: CmTimeRange, allocator: usize) -> Id {
    dictionary_of([
        ("start", time_as_dictionary(range.start, allocator)),
        ("duration", time_as_dictionary(range.duration, allocator)),
    ])
}

extern "C" fn range_from_dictionary(dictionary: Id) -> CmTimeRange {
    if dictionary == 0 || !collections::is_dictionary(dictionary) {
        return CmTimeRange::default();
    }
    let part = |name: &str| time_from_dictionary(collections::dictionary_named(dictionary, name));
    CmTimeRange {
        start: part("start"),
        duration: part("duration"),
    }
}
