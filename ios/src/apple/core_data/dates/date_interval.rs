//! Foundation `NSDateInterval`: a start date and a length of time.
//!
//! Used by `super::register`. Uses `super::date_seconds`, `crate::apple::services::extras`
//! (making dates), `crate::apple::shared::{counted, object, properties}`, and
//! `crate::apple_objects::runtime`.
//!
//! Main parts, in order: property keys, `register`, construction, accessors, comparisons with
//! other intervals and dates, and copying and coding.

use super::date_seconds;
use crate::apple::core_data::{collections, string};
use crate::apple::services::extras;
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

const INSTANCE_SIZE: usize = 8;
const BOOL_MASK: usize = 0xFF;
const START: &str = "intervalStart";
const DURATION: &str = "intervalDuration";

/// Registers `NSDateInterval`.
pub(super) fn register() {
    let class = define_class("NSDateInterval", "NSObject", INSTANCE_SIZE);
    class_methods(class, &[("supportsSecureCoding", supports_coding as usize)]);
    methods(
        class,
        &[
            ("init", init as usize),
            ("initWithStartDate:duration:", init_with_duration as usize),
            ("initWithStartDate:endDate:", init_with_end as usize),
            ("startDate", start_date as usize),
            ("endDate", end_date as usize),
            ("duration", duration as usize),
            ("compare:", compare as usize),
            ("isEqualToDateInterval:", is_equal as usize),
            ("isEqual:", is_equal as usize),
            ("hash", hash as usize),
            ("intersectsDateInterval:", intersects as usize),
            ("intersectionWithDateInterval:", intersection as usize),
            ("containsDate:", contains as usize),
            ("description", describe as usize),
            ("copyWithZone:", copy as usize),
            ("encodeWithCoder:", encode as usize),
            ("initWithCoder:", decode as usize),
        ],
    );
}

/// The interval's start and end in seconds since 2001.
fn bounds(this: Id) -> (f64, f64) {
    let start = property_get(this, START).map_or(0.0, |date| date_seconds(date as Id));
    let length = property_get(this, DURATION).map_or(0.0, f64::from_bits);
    (start, start + length)
}

fn store(this: Id, start: f64, length: f64) -> Id {
    property_set_object(this, START, extras::date(start));
    property_set(this, DURATION, length.to_bits());
    this
}

fn invalid(reason: &str) -> Id {
    collections::raise_named("NSInvalidArgumentException", format!("NSDateInterval: {reason}"));
    0
}

extern "C" fn init(this: Id, _: Sel) -> Id {
    store(this, extras::now_since_2001(), 0.0)
}

extern "C" fn init_with_duration(this: Id, _: Sel, start: Id, length: f64) -> Id {
    if start == 0 {
        return invalid("the start date can't be nil");
    }
    if length < 0.0 {
        return invalid("the duration can't be negative");
    }
    store(this, date_seconds(start), length)
}

extern "C" fn init_with_end(this: Id, _: Sel, start: Id, end: Id) -> Id {
    if start == 0 || end == 0 {
        return invalid("the dates can't be nil");
    }
    let (start, end) = (date_seconds(start), date_seconds(end));
    if end < start {
        return invalid("the end date can't be before the start date");
    }
    store(this, start, end - start)
}

extern "C" fn supports_coding(_: Class, _: Sel) -> bool {
    true
}

extern "C" fn start_date(this: Id, _: Sel) -> Id {
    property_get(this, START).unwrap_or(0) as Id
}

extern "C" fn end_date(this: Id, _: Sel) -> Id {
    runtime::send(extras::date(bounds(this).1), "autorelease", &[])
}

extern "C" fn duration(this: Id, _: Sel) -> f64 {
    property_get(this, DURATION).map_or(0.0, f64::from_bits)
}

/// Orders by start date, then by duration.
extern "C" fn compare(this: Id, selector: Sel, other: Id) -> isize {
    let (mine, theirs) = (
        (bounds(this).0, duration(this, selector)),
        (bounds(other).0, duration(other, selector)),
    );
    mine.partial_cmp(&theirs).map_or(0, |order| order as isize)
}

extern "C" fn is_equal(this: Id, selector: Sel, other: Id) -> bool {
    let class = runtime::class_named("NSDateInterval");
    other != 0
        && runtime::send(other, "isKindOfClass:", &[class]) & BOOL_MASK != 0
        && bounds(this).0 == bounds(other).0
        && duration(this, selector) == duration(other, selector)
}

extern "C" fn hash(this: Id, selector: Sel) -> usize {
    (bounds(this).0.to_bits() ^ duration(this, selector).to_bits().rotate_left(32)) as usize
}

/// The shared part of two intervals; touching ends count, as on Apple.
fn overlap(first: Id, second: Id) -> Option<(f64, f64)> {
    let (first, second) = (bounds(first), bounds(second));
    let (start, end) = (first.0.max(second.0), first.1.min(second.1));
    (start <= end).then_some((start, end))
}

extern "C" fn intersects(this: Id, _: Sel, other: Id) -> bool {
    other != 0 && overlap(this, other).is_some()
}

extern "C" fn intersection(this: Id, _: Sel, other: Id) -> Id {
    if other == 0 {
        return 0;
    }
    match overlap(this, other) {
        Some((start, end)) => {
            let shared = runtime::alloc_instance(runtime::class_named("NSDateInterval"));
            runtime::send(store(shared, start, end - start), "autorelease", &[])
        }
        None => 0,
    }
}

extern "C" fn contains(this: Id, _: Sel, date: Id) -> bool {
    if date == 0 {
        return false;
    }
    let (start, end) = bounds(this);
    let moment = date_seconds(date);
    moment >= start && moment <= end
}

extern "C" fn describe(this: Id, selector: Sel) -> Id {
    let date_text = |date: Id| string::describe(date);
    string::make(&format!(
        "(Start Date) {} + (Duration) {:.6} seconds = (End Date) {}",
        date_text(start_date(this, selector)),
        duration(this, selector),
        date_text(end_date(this, selector)),
    ))
}

/// Intervals are immutable, so a copy is the same object.
extern "C" fn copy(this: Id, _: Sel, _zone: usize) -> Id {
    counted::retain(this)
}

extern "C" fn encode(this: Id, selector: Sel, coder: Id) {
    for (key, date) in [
        ("NS.startDate", start_date(this, selector)),
        ("NS.endDate", end_date(this, selector)),
    ] {
        runtime::send(coder, "encodeObject:forKey:", &[date, string::make(key)]);
    }
}

extern "C" fn decode(this: Id, selector: Sel, coder: Id) -> Id {
    let read = |key: &str| runtime::send(coder, "decodeObjectForKey:", &[string::make(key)]);
    let (start, end) = (read("NS.startDate"), read("NS.endDate"));
    if start == 0 || end == 0 {
        return 0;
    }
    init_with_end(this, selector, start, end)
}
