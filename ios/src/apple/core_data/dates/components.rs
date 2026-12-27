//! `NSDateComponents` Objective-C class state, slot accessors, and registration.
//!
//! Used by `super::register` and `super::calendar` to pack and unpack decomposed calendar fields.
//! Uses `super::calendar`, `super::component_math`, `super::UNDEFINED`, `apple::shared::object`,
//! and `apple_objects::runtime`.
//!
//! Main parts, in order: instance layout constants, `Components` state struct, `register` and
//! internal constructors, the `component!` accessor macro, and Objective-C methods.

use super::calendar::{calendar_current, calendar_date_from_components};
use super::component_math::{
    DAY, ERA, HOUR, MINUTE, MONTH, NANOSECOND, QUARTER, SECOND, SLOTS, WEEK, WEEKDAY, WEEKDAY_ORDINAL, WEEK_OF_MONTH,
    WEEK_OF_YEAR, YEAR, YEAR_FOR_WEEK,
};
use super::UNDEFINED;
use crate::apple::core_data::string;
use crate::apple::shared::object::{define_class, methods};
use crate::apple_objects::runtime::{self, Id, Sel};

const COMPONENTS_INSTANCE_SIZE: usize = 16;
const COMPONENTS_SLOT_OFFSET: usize = 8;

pub(super) struct Components {
    pub(super) values: [i64; SLOTS],
    pub(super) calendar: Id,
    pub(super) zone: Id,
    pub(super) leap_month: bool,
}

/// Registers the `NSDateComponents` class and all component getters, setters, and `-date`/`-copyWithZone:`.
pub(super) fn register() {
    let class = define_class("NSDateComponents", "NSObject", COMPONENTS_INSTANCE_SIZE);
    methods(
        class,
        &[
            ("init", component_init as usize),
            ("era", component_era as usize),
            ("setEra:", component_set_era as usize),
            ("year", component_year as usize),
            ("setYear:", component_set_year as usize),
            ("month", component_month as usize),
            ("setMonth:", component_set_month as usize),
            ("day", component_day as usize),
            ("setDay:", component_set_day as usize),
            ("hour", component_hour as usize),
            ("setHour:", component_set_hour as usize),
            ("minute", component_minute as usize),
            ("setMinute:", component_set_minute as usize),
            ("second", component_second as usize),
            ("setSecond:", component_set_second as usize),
            ("nanosecond", component_nanosecond as usize),
            ("setNanosecond:", component_set_nanosecond as usize),
            ("weekday", component_weekday as usize),
            ("setWeekday:", component_set_weekday as usize),
            ("weekdayOrdinal", component_weekday_ordinal as usize),
            ("setWeekdayOrdinal:", component_set_weekday_ordinal as usize),
            ("quarter", component_quarter as usize),
            ("setQuarter:", component_set_quarter as usize),
            ("weekOfMonth", component_week_of_month as usize),
            ("setWeekOfMonth:", component_set_week_of_month as usize),
            ("weekOfYear", component_week_of_year as usize),
            ("setWeekOfYear:", component_set_week_of_year as usize),
            ("yearForWeekOfYear", component_year_for_week as usize),
            ("setYearForWeekOfYear:", component_set_year_for_week as usize),
            ("week", component_week as usize),
            ("setWeek:", component_set_week as usize),
            ("calendar", component_calendar as usize),
            ("setCalendar:", component_set_calendar as usize),
            ("timeZone", component_time_zone as usize),
            ("setTimeZone:", component_set_time_zone as usize),
            ("isLeapMonth", component_leap_month as usize),
            ("setLeapMonth:", component_set_leap_month as usize),
            ("date", component_date as usize),
            ("description", component_description as usize),
            ("copyWithZone:", component_copy as usize),
        ],
    );
}

pub(super) fn components(this: Id) -> &'static mut Components {
    unsafe {
        let slot = (this + COMPONENTS_SLOT_OFFSET) as *mut *mut Components;
        if (*slot).is_null() {
            *slot = Box::into_raw(Box::new(Components {
                values: [UNDEFINED; SLOTS],
                calendar: 0,
                zone: 0,
                leap_month: false,
            }));
        }
        &mut **slot
    }
}

pub(super) fn make_components(values: [i64; SLOTS]) -> Id {
    let object = runtime::alloc_instance(runtime::class_named("NSDateComponents"));
    components(object).values = values;
    object
}

macro_rules! component {
    ($get:ident, $set:ident, $slot:expr) => {
        extern "C" fn $get(this: Id, _: Sel) -> isize {
            components(this).values[$slot] as isize
        }
        extern "C" fn $set(this: Id, _: Sel, value: isize) {
            components(this).values[$slot] = value as i64;
        }
    };
}

component!(component_era, component_set_era, ERA);
component!(component_year, component_set_year, YEAR);
component!(component_month, component_set_month, MONTH);
component!(component_day, component_set_day, DAY);
component!(component_hour, component_set_hour, HOUR);
component!(component_minute, component_set_minute, MINUTE);
component!(component_second, component_set_second, SECOND);
component!(component_nanosecond, component_set_nanosecond, NANOSECOND);
component!(component_weekday, component_set_weekday, WEEKDAY);
component!(
    component_weekday_ordinal,
    component_set_weekday_ordinal,
    WEEKDAY_ORDINAL
);
component!(component_quarter, component_set_quarter, QUARTER);
component!(component_week_of_month, component_set_week_of_month, WEEK_OF_MONTH);
component!(component_week_of_year, component_set_week_of_year, WEEK_OF_YEAR);
component!(component_year_for_week, component_set_year_for_week, YEAR_FOR_WEEK);
component!(component_week, component_set_week, WEEK);

extern "C" fn component_init(this: Id, _: Sel) -> Id {
    components(this);
    this
}

extern "C" fn component_calendar(this: Id, _: Sel) -> Id {
    components(this).calendar
}

extern "C" fn component_set_calendar(this: Id, _: Sel, value: Id) {
    components(this).calendar = value;
}

extern "C" fn component_time_zone(this: Id, _: Sel) -> Id {
    components(this).zone
}

extern "C" fn component_set_time_zone(this: Id, _: Sel, value: Id) {
    components(this).zone = value;
}

extern "C" fn component_leap_month(this: Id, _: Sel) -> bool {
    components(this).leap_month
}

extern "C" fn component_set_leap_month(this: Id, _: Sel, value: u8) {
    components(this).leap_month = value != 0;
}

extern "C" fn component_date(this: Id, _: Sel) -> Id {
    let state = components(this);
    let calendar_object = if state.calendar != 0 {
        state.calendar
    } else {
        calendar_current(runtime::class_named("NSCalendar"), 0)
    };
    calendar_date_from_components(calendar_object, 0, this)
}

extern "C" fn component_description(this: Id, _: Sel) -> Id {
    let state = components(this);
    let mut lines = Vec::new();
    let labeled: [(&str, usize); 14] = [
        ("Era", ERA),
        ("Calendar Year", YEAR),
        ("Month", MONTH),
        ("Day", DAY),
        ("Hour", HOUR),
        ("Minute", MINUTE),
        ("Second", SECOND),
        ("Nanosecond", NANOSECOND),
        ("Quarter", QUARTER),
        ("Year for Week of Year", YEAR_FOR_WEEK),
        ("Week of Year", WEEK_OF_YEAR),
        ("Week of Month", WEEK_OF_MONTH),
        ("Weekday", WEEKDAY),
        ("Weekday Ordinal", WEEKDAY_ORDINAL),
    ];
    for (label, slot) in labeled {
        let value = state.values[slot];
        if value != UNDEFINED {
            lines.push(format!("    {label}: {value}"));
        }
    }
    if state.leap_month {
        lines.push("    Leap month: yes".into());
    }
    if lines.is_empty() {
        string::make(&format!("<NSDateComponents: {this:#x}> {{}}"))
    } else {
        string::make(&format!("<NSDateComponents: {this:#x}> {{\n{}", lines.join("\n")))
    }
}

extern "C" fn component_copy(this: Id, _: Sel, _zone: usize) -> Id {
    let source = components(this);
    let copy = make_components(source.values);
    let destination = components(copy);
    destination.calendar = source.calendar;
    destination.zone = source.zone;
    destination.leap_month = source.leap_month;
    copy
}
