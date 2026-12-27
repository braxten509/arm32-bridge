//! Foundation `NSDate` and Core Foundation `CFAbsoluteTimeGetCurrent` stand-ins.
//!
//! Used by `super::register`, `crate::fw::{foundation, plist, runloop}`, and sibling
//! `services` modules (`store_kit`, `system`, `unavailable`) for Apple reference timestamps.
//!
//! Uses `crate::apple::shared::object`, `crate::apple_objects::runtime`,
//! `crate::apple::core_data::{dates, string}`, and `crate::loader::symbols::Registry`.
//!
//! Main parts, in order: epoch and distant-date constants, public timestamp helpers
//! (`now_since_2001`, `date`, `date_from_unix_seconds`, `date_value`), `register`, and Objective-C
//! `NSDate` methods.

use crate::apple::core_data::dates::apple_gregorian_from_days;
use crate::apple::core_data::string;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::loader::symbols::Registry;

const PAYLOAD_OFFSET: usize = 8;
const SINCE_1970: f64 = 978_307_200.0;
const SECONDS_PER_DAY: i64 = 86_400;
const SECONDS_PER_HOUR: i64 = 3600;
const SECONDS_PER_MINUTE: i64 = 60;
const NANOSECONDS_PER_SECOND: f64 = 1e9;
const DISTANT_FUTURE_SECONDS: f64 = 63_113_904_000.0;
const DISTANT_PAST_SECONDS: f64 = -63_114_076_800.0;

/// Returns the current wall-clock time in seconds since Apple's 2001-01-01 reference date.
pub fn now_since_2001() -> f64 {
    let mut clock_time = libc::timespec { tv_sec: 0, tv_nsec: 0 };
    unsafe { libc::clock_gettime(libc::CLOCK_REALTIME, &mut clock_time) };
    clock_time.tv_sec as f64 + clock_time.tv_nsec as f64 / NANOSECONDS_PER_SECOND - SINCE_1970
}

/// Allocates a new `NSDate` storing `seconds` since Apple's 2001-01-01 reference date.
pub fn date(seconds: f64) -> Id {
    let object = runtime::alloc_instance(runtime::class_named("NSDate"));
    unsafe { *((object + PAYLOAD_OFFSET) as *mut f64) = seconds };
    object
}

/// Allocates a new `NSDate` for `seconds` since 1970 (Unix time).
pub fn date_from_unix_seconds(seconds: f64) -> Id {
    date(seconds - SINCE_1970)
}

/// Reads an `NSDate`'s stored seconds since Apple's 2001-01-01 reference date.
pub fn date_value(object: Id) -> f64 {
    unsafe { *((object + PAYLOAD_OFFSET) as *const f64) }
}

/// Registers `NSDate` methods and `CFAbsoluteTimeGetCurrent`.
pub(super) fn register(registry: &mut Registry) {
    let date_class = define_class("NSDate", "NSObject", 16);
    class_methods(
        date_class,
        &[
            ("date", date_now as usize),
            ("dateWithTimeIntervalSinceNow:", date_since_now as usize),
            ("dateWithTimeIntervalSince1970:", date_since_1970 as usize),
            ("dateWithTimeIntervalSinceReferenceDate:", date_since_reference as usize),
            ("distantFuture", date_distant_future as usize),
            ("distantPast", date_distant_past as usize),
            ("timeIntervalSinceReferenceDate", date_reference_now as usize),
        ],
    );
    methods(
        date_class,
        &[
            ("init", date_init as usize),
            ("initWithTimeIntervalSince1970:", date_init_since_1970 as usize),
            ("initWithTimeIntervalSinceNow:", date_init_since_now as usize),
            (
                "initWithTimeIntervalSinceReferenceDate:",
                date_init_since_reference as usize,
            ),
            ("initWithTimeInterval:sinceDate:", date_init_since_date as usize),
            ("timeIntervalSince1970", date_interval_1970 as usize),
            ("timeIntervalSinceReferenceDate", date_interval_reference as usize),
            ("timeIntervalSinceNow", date_interval_now as usize),
            ("timeIntervalSinceDate:", date_interval_since as usize),
            ("dateByAddingTimeInterval:", date_by_adding as usize),
            ("addTimeInterval:", date_by_adding as usize),
            ("compare:", date_compare as usize),
            ("earlierDate:", date_earlier as usize),
            ("laterDate:", date_later as usize),
            ("isEqual:", date_is_equal as usize),
            ("hash", date_hash as usize),
            ("isEqualToDate:", date_is_equal as usize),
            ("description", date_description as usize),
            ("descriptionWithLocale:", date_description_with_locale as usize),
        ],
    );
    registry.function("CFAbsoluteTimeGetCurrent", absolute_time_get_current as usize);
}

// ----- NSDate: { isa, seconds since 2001-01-01 } -----

extern "C" fn date_now(_: Class, _: Sel) -> Id {
    date(now_since_2001())
}

extern "C" fn date_init(this: Id, _: Sel) -> Id {
    unsafe { *((this + PAYLOAD_OFFSET) as *mut f64) = now_since_2001() };
    this
}

extern "C" fn date_init_since_1970(this: Id, _: Sel, seconds: f64) -> Id {
    unsafe { *((this + PAYLOAD_OFFSET) as *mut f64) = seconds - SINCE_1970 };
    this
}

extern "C" fn date_init_since_now(this: Id, _: Sel, offset: f64) -> Id {
    unsafe { *((this + PAYLOAD_OFFSET) as *mut f64) = now_since_2001() + offset };
    this
}

extern "C" fn date_init_since_reference(this: Id, _: Sel, seconds: f64) -> Id {
    unsafe { *((this + PAYLOAD_OFFSET) as *mut f64) = seconds };
    this
}

extern "C" fn date_init_since_date(this: Id, _: Sel, seconds: f64, other: Id) -> Id {
    let base = if other == 0 {
        now_since_2001()
    } else {
        date_value(other)
    };
    unsafe { *((this + PAYLOAD_OFFSET) as *mut f64) = base + seconds };
    this
}

extern "C" fn date_since_now(_: Class, _: Sel, offset: f64) -> Id {
    date(now_since_2001() + offset)
}

extern "C" fn date_since_1970(_: Class, _: Sel, seconds: f64) -> Id {
    date(seconds - SINCE_1970)
}

extern "C" fn date_since_reference(_: Class, _: Sel, seconds: f64) -> Id {
    date(seconds)
}

extern "C" fn date_distant_future(_: Class, _: Sel) -> Id {
    date(DISTANT_FUTURE_SECONDS)
}

extern "C" fn date_distant_past(_: Class, _: Sel) -> Id {
    date(DISTANT_PAST_SECONDS)
}

extern "C" fn date_interval_1970(this: Id, _: Sel) -> f64 {
    date_value(this) + SINCE_1970
}

extern "C" fn date_interval_reference(this: Id, _: Sel) -> f64 {
    date_value(this)
}

extern "C" fn date_interval_now(this: Id, _: Sel) -> f64 {
    date_value(this) - now_since_2001()
}

extern "C" fn date_interval_since(this: Id, _: Sel, other: Id) -> f64 {
    date_value(this) - date_value(other)
}

extern "C" fn date_reference_now(_: Class, _: Sel) -> f64 {
    now_since_2001()
}

extern "C" fn date_by_adding(this: Id, _: Sel, seconds: f64) -> Id {
    date(date_value(this) + seconds)
}

extern "C" fn date_compare(this: Id, _: Sel, other: Id) -> isize {
    let (first, second) = (date_value(this), date_value(other));
    if first < second {
        -1
    } else if first > second {
        1
    } else {
        0
    }
}

extern "C" fn date_is_equal(this: Id, _: Sel, other: Id) -> bool {
    other != 0 && date_value(this) == date_value(other)
}

/// The whole seconds, as Apple's.
extern "C" fn date_hash(this: Id, _: Sel) -> usize {
    date_value(this).floor() as i64 as usize
}

extern "C" fn date_earlier(this: Id, _: Sel, other: Id) -> Id {
    if other == 0 || date_value(this) <= date_value(other) {
        this
    } else {
        other
    }
}

extern "C" fn date_later(this: Id, _: Sel, other: Id) -> Id {
    if other == 0 || date_value(this) >= date_value(other) {
        this
    } else {
        other
    }
}

/// The moment at Greenwich, like `2024-12-24 11:30:45 +0000`.
extern "C" fn date_description(this: Id, _: Sel) -> Id {
    let unix = (date_value(this) + SINCE_1970).floor() as i64;
    let (year, month, day) = apple_gregorian_from_days(unix.div_euclid(SECONDS_PER_DAY));
    let second = unix.rem_euclid(SECONDS_PER_DAY);
    string::make(&format!(
        "{year:04}-{month:02}-{day:02} {:02}:{:02}:{:02} +0000",
        second / SECONDS_PER_HOUR,
        second / SECONDS_PER_MINUTE % SECONDS_PER_MINUTE,
        second % SECONDS_PER_MINUTE
    ))
}

extern "C" fn date_description_with_locale(this: Id, selector: Sel, _locale: Id) -> Id {
    date_description(this, selector)
}

extern "C" fn absolute_time_get_current() -> f64 {
    now_since_2001()
}
