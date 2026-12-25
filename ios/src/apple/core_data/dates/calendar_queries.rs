//! `NSCalendar`'s questions about dates: the next matching one, weekends, comparing by a unit.
//!
//! Used by `super::register`; Swift's `Calendar` leans on these for daily rewards and the like.
//! Uses `super::calendar_search` for the searching, and `super::{calendar, components}`.
//!
//! Main parts, in order: `register`, searching, setting parts of a date, comparing, weekends,
//! reading parts, `NSDateComponents` checks, and names of months and days.

use super::super::string;
use super::calendar::{calendar, calendar_components_from_date, calendar_copy, wall_in, Calendar};
use super::calendar_math::{split_wall, wall_of, week_of_year, weekday_of, SECONDS_PER_DAY};
use super::calendar_search::{Search, MATCH_NEXT_TIME, SEARCH_BACKWARDS};
use super::component_math::{
    components_of, DAY, ERA, HOUR, MINUTE, MONTH, NANOSECOND, SECOND, SLOTS, UNIT_DAY, UNIT_ERA, UNIT_HOUR,
    UNIT_MINUTE, UNIT_MONTH, UNIT_QUARTER, UNIT_SECOND, UNIT_SLOTS, UNIT_WEEK, UNIT_WEEKDAY, UNIT_WEEKDAY_ORDINAL,
    UNIT_WEEK_OF_MONTH, UNIT_WEEK_OF_YEAR, UNIT_YEAR, UNIT_YEAR_FOR_WEEK, WEEKDAY, WEEKDAY_ORDINAL, WEEK_OF_MONTH,
    WEEK_OF_YEAR, YEAR, YEAR_FOR_WEEK,
};
use super::components::{components, make_components};
use super::time_zone::{date_seconds, unix_to_wall, wall_to_unix, zone_offset};
use super::{SINCE_1970, UNDEFINED};
use crate::apple::services::extras;
use crate::apple::shared::object::methods;
use crate::apple_objects::runtime::{self, Id, Sel};
use crate::apple_system::mach::BlockHeader;

const DAYS_PER_WEEK: i64 = 7;
const FRIDAY: i64 = 6;
const SATURDAY: i64 = 7;
const SUNDAY: i64 = 1;
/// First and last weekend day where they are not Saturday and Sunday (Unicode's public list).
const WEEKENDS: [(&str, i64, i64); 17] = [
    ("AF", 5, FRIDAY),
    ("BH", FRIDAY, SATURDAY),
    ("DZ", FRIDAY, SATURDAY),
    ("EG", FRIDAY, SATURDAY),
    ("IL", FRIDAY, SATURDAY),
    ("IN", SUNDAY, SUNDAY),
    ("IQ", FRIDAY, SATURDAY),
    ("IR", FRIDAY, FRIDAY),
    ("JO", FRIDAY, SATURDAY),
    ("KW", FRIDAY, SATURDAY),
    ("LY", FRIDAY, SATURDAY),
    ("OM", FRIDAY, SATURDAY),
    ("QA", FRIDAY, SATURDAY),
    ("SA", FRIDAY, SATURDAY),
    ("SD", FRIDAY, SATURDAY),
    ("UG", SUNDAY, SUNDAY),
    ("YE", FRIDAY, SATURDAY),
];
/// The names a date formatter of the same place knows too.
const NAMES: [&str; 20] = [
    "eraSymbols",
    "longEraSymbols",
    "monthSymbols",
    "shortMonthSymbols",
    "veryShortMonthSymbols",
    "standaloneMonthSymbols",
    "shortStandaloneMonthSymbols",
    "veryShortStandaloneMonthSymbols",
    "weekdaySymbols",
    "shortWeekdaySymbols",
    "veryShortWeekdaySymbols",
    "standaloneWeekdaySymbols",
    "shortStandaloneWeekdaySymbols",
    "veryShortStandaloneWeekdaySymbols",
    "quarterSymbols",
    "shortQuarterSymbols",
    "standaloneQuarterSymbols",
    "shortStandaloneQuarterSymbols",
    "AMSymbol",
    "PMSymbol",
];

/// Adds these methods to `NSCalendar` and `NSDateComponents`.
pub(super) fn register() {
    let calendar_class = runtime::class_named("NSCalendar");
    methods(
        calendar_class,
        &[
            ("nextDateAfterDate:matchingComponents:options:", next_matching as usize),
            ("nextDateAfterDate:matchingUnit:value:options:", next_with_unit as usize),
            (
                "nextDateAfterDate:matchingHour:minute:second:options:",
                next_at_time as usize,
            ),
            (
                "enumerateDatesStartingAfterDate:matchingComponents:options:usingBlock:",
                each_matching as usize,
            ),
            ("dateBySettingUnit:value:ofDate:options:", with_unit_set as usize),
            (
                "dateBySettingHour:minute:second:ofDate:options:",
                with_time_set as usize,
            ),
            ("compareDate:toDate:toUnitGranularity:", compare_by_unit as usize),
            ("isDate:equalToDate:toUnitGranularity:", equal_by_unit as usize),
            ("date:matchesComponents:", matches_components as usize),
            ("isDateInTomorrow:", is_tomorrow as usize),
            ("isDateInYesterday:", is_yesterday as usize),
            ("isDateInWeekend:", is_weekend as usize),
            (
                "rangeOfWeekendStartDate:interval:containingDate:",
                weekend_around as usize,
            ),
            (
                "nextWeekendStartDate:interval:options:afterDate:",
                next_weekend as usize,
            ),
            ("componentsInTimeZone:fromDate:", components_in_zone as usize),
            (
                "components:fromDateComponents:toDateComponents:options:",
                between_components as usize,
            ),
            ("getEra:year:month:day:fromDate:", get_date_parts as usize),
            (
                "getEra:yearForWeekOfYear:weekOfYear:weekday:fromDate:",
                get_week_parts as usize,
            ),
            ("getHour:minute:second:nanosecond:fromDate:", get_time_parts as usize),
            (
                "dateWithEra:year:month:day:hour:minute:second:nanosecond:",
                date_with_parts as usize,
            ),
            (
                "dateWithEra:yearForWeekOfYear:weekOfYear:weekday:hour:minute:second:nanosecond:",
                date_with_week_parts as usize,
            ),
            ("isEqual:", is_equal as usize),
            ("hash", hash as usize),
        ],
    );
    methods(calendar_class, &NAMES.map(|name| (name, name_from_formatter as usize)));
    methods(
        runtime::class_named("NSDateComponents"),
        &[
            ("valueForComponent:", value_for_component as usize),
            ("setValue:forComponent:", set_value_for_component as usize),
            ("isValidDate", is_valid as usize),
            ("isValidDateInCalendar:", is_valid_in as usize),
        ],
    );
}

fn unix_of(date: Id) -> f64 {
    date_seconds(date) + SINCE_1970
}

fn date_at(unix: f64) -> Id {
    extras::date(unix - SINCE_1970)
}

fn slot_of(unit: u64) -> Option<usize> {
    UNIT_SLOTS
        .iter()
        .find(|(known, _)| *known == unit)
        .map(|&(_, slot)| slot)
}

fn searching<T>(this: Id, wanted: [i64; SLOTS], options: u64, start: f64, work: impl FnOnce(Search) -> T) -> T {
    let state = calendar(this);
    let zone = state.zone;
    work(Search {
        kind: state.kind,
        first_weekday: state.first_weekday,
        min_days: state.min_days,
        offset: &|unix| zone_offset(zone, unix),
        wanted,
        options,
        start,
    })
}

fn next_date(this: Id, date: Id, wanted: [i64; SLOTS], options: u64) -> Id {
    if date == 0 {
        return 0;
    }
    let start = unix_of(date);
    searching(this, wanted, options, start, |search| search.next(start)).map_or(0, |(found, _)| date_at(found))
}

extern "C" fn next_matching(this: Id, _: Sel, date: Id, wanted: Id, options: u64) -> Id {
    if wanted == 0 {
        return 0;
    }
    next_date(this, date, components(wanted).values, options)
}

extern "C" fn next_with_unit(this: Id, _: Sel, date: Id, unit: u64, value: isize, options: u64) -> Id {
    let Some(slot) = slot_of(unit) else { return 0 };
    let mut wanted = [UNDEFINED; SLOTS];
    wanted[slot] = value as i64;
    next_date(this, date, wanted, options)
}

fn time_wanted(hour: isize, minute: isize, second: isize) -> [i64; SLOTS] {
    let mut wanted = [UNDEFINED; SLOTS];
    (wanted[HOUR], wanted[MINUTE], wanted[SECOND]) = (hour as i64, minute as i64, second as i64);
    wanted
}

extern "C" fn next_at_time(this: Id, _: Sel, date: Id, hour: isize, minute: isize, second: isize, options: u64) -> Id {
    next_date(this, date, time_wanted(hour, minute, second), options)
}

/// Calls the block with each match in turn, until it asks to stop or there are no more.
extern "C" fn each_matching(this: Id, _: Sel, date: Id, wanted: Id, options: u64, block: usize) {
    if date == 0 || wanted == 0 || block == 0 {
        return;
    }
    let invoke: extern "C" fn(usize, Id, bool, *mut u8) =
        unsafe { std::mem::transmute((*(block as *const BlockHeader)).invoke) };
    let start = unix_of(date);
    let mut stop = 0u8;
    searching(this, components(wanted).values, options, start, |search| {
        let mut from = start;
        while let Some((found, exact)) = search.next(from) {
            invoke(block, date_at(found), exact, &mut stop);
            if stop != 0 {
                break;
            }
            from = found;
        }
    });
}

/// The date itself if it has the value already, else the next that has.
extern "C" fn with_unit_set(this: Id, selector: Sel, unit: u64, value: isize, date: Id, options: u64) -> Id {
    let Some(slot) = slot_of(unit).filter(|_| date != 0) else {
        return 0;
    };
    if parts(calendar(this), wall_in(this, date))[slot] == value as i64 {
        return date;
    }
    let options = if options == 0 { MATCH_NEXT_TIME } else { options };
    next_with_unit(this, selector, date, unit, value, options)
}

extern "C" fn with_time_set(this: Id, _: Sel, hour: isize, minute: isize, second: isize, date: Id, options: u64) -> Id {
    if date == 0 {
        return 0;
    }
    let day = split_wall(wall_in(this, date)).0;
    let wanted = time_wanted(hour, minute, second);
    let found = searching(this, wanted, options, unix_of(date), |search| search.on_day(day));
    found.map_or(0, |(found, _)| date_at(found))
}

fn parts(state: &Calendar, wall: f64) -> [i64; SLOTS] {
    components_of(state.kind, wall, state.first_weekday, state.min_days)
}

/// What two dates must share to be the same as far as `unit` goes, largest part first.
fn down_to(state: &Calendar, wall: f64, unit: u64) -> [i64; 3] {
    let values = parts(state, wall);
    let (day, hour, minute, second, _) = split_wall(wall);
    match unit {
        UNIT_ERA => [values[ERA], 0, 0],
        UNIT_YEAR => [values[ERA], values[YEAR], 0],
        UNIT_MONTH => [values[ERA], values[YEAR], values[MONTH]],
        UNIT_WEEK_OF_MONTH => [values[YEAR], values[MONTH], values[WEEK_OF_MONTH]],
        UNIT_WEEKDAY_ORDINAL => [values[YEAR], values[MONTH], values[WEEKDAY_ORDINAL]],
        UNIT_WEEK | UNIT_WEEK_OF_YEAR => {
            let (week, year) = week_of_year(day, state.first_weekday, state.min_days);
            [year, week, 0]
        }
        UNIT_YEAR_FOR_WEEK => [values[YEAR_FOR_WEEK], 0, 0],
        UNIT_DAY | UNIT_WEEKDAY | UNIT_QUARTER => [day, 0, 0],
        UNIT_HOUR => [day, hour, 0],
        UNIT_MINUTE => [day, hour, minute],
        UNIT_SECOND => [wall_of(day, hour, minute, second, 0) as i64, 0, 0],
        // Nanoseconds compare the whole date, as on an iPhone.
        _ => {
            let whole = wall.floor();
            [whole as i64, ((wall - whole) * 1e9) as i64, 0]
        }
    }
}

extern "C" fn compare_by_unit(this: Id, _: Sel, first: Id, second: Id, unit: u64) -> isize {
    if first == 0 || second == 0 {
        return 0;
    }
    let state = calendar(this);
    let [first, second] = [first, second].map(|date| down_to(state, wall_in(this, date), unit));
    first.cmp(&second) as isize
}

extern "C" fn equal_by_unit(this: Id, selector: Sel, first: Id, second: Id, unit: u64) -> bool {
    first != 0 && second != 0 && compare_by_unit(this, selector, first, second, unit) == 0
}

extern "C" fn matches_components(this: Id, _: Sel, date: Id, wanted: Id) -> bool {
    if date == 0 || wanted == 0 {
        return false;
    }
    let values = parts(calendar(this), wall_in(this, date));
    let mut pairs = components(wanted).values.into_iter().zip(values);
    pairs.all(|(wanted, value)| wanted == UNDEFINED || wanted == value)
}

/// How many days `date` lies after today.
fn days_from_today(this: Id, date: Id) -> i64 {
    let day = |unix: f64| split_wall(unix_to_wall(calendar(this).zone, unix)).0;
    day(unix_of(date)) - day(extras::now_since_2001() + SINCE_1970)
}

extern "C" fn is_tomorrow(this: Id, _: Sel, date: Id) -> bool {
    date != 0 && days_from_today(this, date) == 1
}

extern "C" fn is_yesterday(this: Id, _: Sel, date: Id) -> bool {
    date != 0 && days_from_today(this, date) == -1
}

/// The first weekend day and the number of them, where the calendar's language is spoken.
fn weekend(this: Id) -> (i64, i64) {
    let locale = runtime::send(this, "locale", &[]);
    let region = string::get(runtime::send(locale, "countryCode", &[]));
    let known = WEEKENDS.iter().find(|(name, ..)| *name == region);
    let (first, last) = known.map_or((SATURDAY, SUNDAY), |&(_, first, last)| (first, last));
    (first, (last - first).rem_euclid(DAYS_PER_WEEK) + 1)
}

/// How far into the weekend a day is, or nothing on a working day.
fn weekend_day(this: Id, day: i64) -> Option<i64> {
    let (first, length) = weekend(this);
    Some((weekday_of(day) - first).rem_euclid(DAYS_PER_WEEK)).filter(|&into| into < length)
}

fn write_weekend(this: Id, first_day: i64, start_out: *mut Id, interval_out: *mut f64) {
    let zone = calendar(this).zone;
    let start_of = |day: i64| wall_to_unix(zone, (day * SECONDS_PER_DAY) as f64);
    let (start, end) = (start_of(first_day), start_of(first_day + weekend(this).1));
    unsafe {
        if !start_out.is_null() {
            *start_out = date_at(start);
        }
        if !interval_out.is_null() {
            *interval_out = end - start;
        }
    }
}

extern "C" fn is_weekend(this: Id, _: Sel, date: Id) -> bool {
    date != 0 && weekend_day(this, split_wall(wall_in(this, date)).0).is_some()
}

extern "C" fn weekend_around(this: Id, _: Sel, start_out: *mut Id, interval_out: *mut f64, date: Id) -> bool {
    if date == 0 {
        return false;
    }
    let day = split_wall(wall_in(this, date)).0;
    let Some(into) = weekend_day(this, day) else {
        return false;
    };
    write_weekend(this, day - into, start_out, interval_out);
    true
}

/// The weekend that starts after the date, or the last one that ended before it.
extern "C" fn next_weekend(
    this: Id,
    _: Sel,
    start_out: *mut Id,
    interval_out: *mut f64,
    options: u64,
    date: Id,
) -> bool {
    if date == 0 {
        return false;
    }
    let day = split_wall(wall_in(this, date)).0;
    let ahead = if options & SEARCH_BACKWARDS != 0 {
        // From within a weekend, the one a week before.
        let past = weekend_day(this, day).map_or(0, |into| into + 1);
        (past..past + DAYS_PER_WEEK)
            .map(|back| -back)
            .find(|&back| weekend_day(this, day + back) == Some(0))
    } else {
        (1..=DAYS_PER_WEEK).find(|&ahead| weekend_day(this, day + ahead) == Some(0))
    };
    let Some(ahead) = ahead else { return false };
    write_weekend(this, day + ahead, start_out, interval_out);
    true
}

extern "C" fn components_in_zone(this: Id, selector: Sel, zone: Id, date: Id) -> Id {
    if date == 0 {
        return 0;
    }
    let other = calendar_copy(this, selector, 0);
    if zone != 0 {
        calendar(other).zone = zone;
    }
    let every_unit = UNIT_SLOTS.iter().fold(0, |units, (unit, _)| units | unit);
    let result = calendar_components_from_date(other, selector, every_unit, date);
    (components(result).calendar, components(result).zone) = (other, zone);
    result
}

extern "C" fn between_components(this: Id, _: Sel, units: u64, from: Id, to: Id, options: u64) -> Id {
    if from == 0 || to == 0 {
        return 0;
    }
    let [from, to] = [from, to].map(|given| runtime::send(this, "dateFromComponents:", &[given]));
    runtime::send(
        this,
        "components:fromDate:toDate:options:",
        &[units as usize, from, to, options as usize],
    )
}

/// Writes four parts of a date; any may be left out.
fn write_parts(this: Id, date: Id, slots: [usize; 4], outputs: [*mut isize; 4]) {
    if date == 0 {
        return;
    }
    let values = parts(calendar(this), wall_in(this, date));
    for (slot, output) in slots.into_iter().zip(outputs) {
        if !output.is_null() {
            unsafe { *output = values[slot] as isize };
        }
    }
}

extern "C" fn get_date_parts(
    this: Id,
    _: Sel,
    era: *mut isize,
    year: *mut isize,
    month: *mut isize,
    day: *mut isize,
    date: Id,
) {
    write_parts(this, date, [ERA, YEAR, MONTH, DAY], [era, year, month, day]);
}

extern "C" fn get_week_parts(
    this: Id,
    _: Sel,
    era: *mut isize,
    year: *mut isize,
    week: *mut isize,
    weekday: *mut isize,
    date: Id,
) {
    write_parts(
        this,
        date,
        [ERA, YEAR_FOR_WEEK, WEEK_OF_YEAR, WEEKDAY],
        [era, year, week, weekday],
    );
}

extern "C" fn get_time_parts(
    this: Id,
    _: Sel,
    hour: *mut isize,
    minute: *mut isize,
    second: *mut isize,
    nanosecond: *mut isize,
    date: Id,
) {
    write_parts(
        this,
        date,
        [HOUR, MINUTE, SECOND, NANOSECOND],
        [hour, minute, second, nanosecond],
    );
}

fn date_from_parts(this: Id, slots: [usize; 8], given: [isize; 8]) -> Id {
    let mut values = [UNDEFINED; SLOTS];
    for (slot, value) in slots.into_iter().zip(given) {
        values[slot] = value as i64;
    }
    runtime::send(this, "dateFromComponents:", &[make_components(values)])
}

#[allow(clippy::too_many_arguments)]
extern "C" fn date_with_parts(
    this: Id,
    _: Sel,
    era: isize,
    year: isize,
    month: isize,
    day: isize,
    hour: isize,
    minute: isize,
    second: isize,
    nanosecond: isize,
) -> Id {
    date_from_parts(
        this,
        [ERA, YEAR, MONTH, DAY, HOUR, MINUTE, SECOND, NANOSECOND],
        [era, year, month, day, hour, minute, second, nanosecond],
    )
}

#[allow(clippy::too_many_arguments)]
extern "C" fn date_with_week_parts(
    this: Id,
    _: Sel,
    era: isize,
    year: isize,
    week: isize,
    weekday: isize,
    hour: isize,
    minute: isize,
    second: isize,
    nanosecond: isize,
) -> Id {
    date_from_parts(
        this,
        [
            ERA,
            YEAR_FOR_WEEK,
            WEEK_OF_YEAR,
            WEEKDAY,
            HOUR,
            MINUTE,
            SECOND,
            NANOSECOND,
        ],
        [era, year, week, weekday, hour, minute, second, nanosecond],
    )
}

/// Calendars with the same settings are equal.
extern "C" fn is_equal(this: Id, _: Sel, other: Id) -> bool {
    if this == other {
        return true;
    }
    let class = runtime::class_named("NSCalendar");
    if other == 0 || runtime::send(other, "isKindOfClass:", &[class]) & 1 == 0 {
        return false;
    }
    let same_object = |name: &str| {
        let [first, second] = [this, other].map(|object| runtime::send(object, name, &[]));
        first == second || runtime::send(first, "isEqual:", &[second]) & 1 != 0
    };
    let (first, second) = (calendar(this), calendar(other));
    first.identifier == second.identifier
        && first.first_weekday == second.first_weekday
        && first.min_days == second.min_days
        && same_object("timeZone")
        && (first.locale == second.locale || same_object("locale"))
}

extern "C" fn hash(this: Id, _: Sel) -> usize {
    calendar(this)
        .identifier
        .bytes()
        .fold(0, |sum, byte| sum * 31 + usize::from(byte))
}

/// Month and day names come from a date formatter with the calendar's language.
extern "C" fn name_from_formatter(this: Id, selector: Sel) -> Id {
    let name = runtime::lock().sel_name(selector);
    let formatter = runtime::send(runtime::class_named("NSDateFormatter"), "new", &[]);
    runtime::send(formatter, "setLocale:", &[runtime::send(this, "locale", &[])]);
    let names = runtime::send(formatter, &name, &[]);
    let names = runtime::send(runtime::send(names, "retain", &[]), "autorelease", &[]);
    runtime::send(formatter, "release", &[]);
    names
}

extern "C" fn value_for_component(this: Id, _: Sel, unit: u64) -> isize {
    slot_of(unit).map_or(UNDEFINED, |slot| components(this).values[slot]) as isize
}

extern "C" fn set_value_for_component(this: Id, _: Sel, value: isize, unit: u64) {
    if let Some(slot) = slot_of(unit) {
        components(this).values[slot] = value as i64;
    }
}

extern "C" fn is_valid(this: Id, selector: Sel) -> bool {
    is_valid_in(this, selector, components(this).calendar)
}

/// Whether there is a date with exactly these parts.
extern "C" fn is_valid_in(this: Id, _: Sel, calendar_object: Id) -> bool {
    if calendar_object == 0 {
        return false;
    }
    let date = runtime::send(calendar_object, "dateFromComponents:", &[this]);
    let zone = components(this).zone;
    let checked = if zone == 0 {
        calendar_object
    } else {
        let copy = calendar_copy(calendar_object, 0, 0);
        calendar(copy).zone = zone;
        copy
    };
    date != 0 && runtime::send(checked, "date:matchesComponents:", &[date, this]) & 1 != 0
}
