//! Unit tests for calendar math, DST component differences, and `NSDateFormatter` formatting/parsing.
//!
//! Run under `cargo test` alongside `super`. Uses `super`, `apple_objects::runtime`, and
//! `loader::run`.
//!
//! Main parts, in order: `Moment` test helper and test cases covering date pattern formatting,
//! strict/lenient date parsing and two-digit year windows, and calendar/DST arithmetic.

use super::component_math::{
    add_components, DAY, HOUR, MINUTE, MONTH, SECOND, SLOTS, UNIT_DAY, UNIT_HOUR, UNIT_MINUTE, UNIT_MONTH, UNIT_SECOND,
    UNIT_YEAR, YEAR,
};
use super::date_formatter::{formatter_set_time_zone, formatter_two_digit_start};
use super::parse_pattern::{default_two_digit_start, wall_from_parsed};
use super::{
    add_months, cal_date, cal_wall, components_of, date_seconds, days_from_civil, difference, format_date, parse_date,
    resolve_wall, style_pattern, week_of_year, weekday_of, Kind, Moment, SINCE_1970, UNDEFINED,
};
use crate::apple_objects::runtime;
use crate::loader::run;

fn moment(wall: f64, offset: i64, zone: &str) -> Moment {
    Moment {
        kind: Kind::Gregorian,
        wall,
        offset,
        zone_short: zone.into(),
        first_weekday: 1,
        min_days: 1,
        am: "AM".into(),
        pm: "PM".into(),
    }
}

#[test]
fn date_patterns_format_like_ios() {
    // 2026-10-21 14:05:09.250 wall clock, six hours behind GMT.
    let wall = cal_wall(Kind::Gregorian, 1, 2026, 10, 21, 14, 5, 9, 250_000_000);
    let sample_moment = moment(wall, -6 * 3600, "MDT");
    assert_eq!(
        format_date("yyyy-MM-dd'T'HH:mm:ss'Z'Z", &sample_moment),
        "2026-10-21T14:05:09Z-0600"
    );
    assert_eq!(
        format_date(&style_pattern(2, 1), &sample_moment),
        "Oct 21, 2026, 2:05 PM"
    );
    assert_eq!(
        format_date(&style_pattern(4, 3), &sample_moment),
        "Wednesday, October 21, 2026 at 2:05:09 PM MDT"
    );
    assert_eq!(
        format_date("EEE d MMM yy h:mm:ss.SSS a ZZZZZ 'o''clock' w", &sample_moment),
        "Wed 21 Oct 26 2:05:09.250 PM -06:00 o'clock 43"
    );
    // Era years of the calendars built on Gregorian.
    let japanese = Moment {
        kind: Kind::Japanese,
        ..moment(wall, 0, "GMT")
    };
    assert_eq!(format_date("G y", &japanese), "Reiwa 8");
    let buddhist = Moment {
        kind: Kind::Buddhist,
        ..moment(wall, 0, "GMT")
    };
    assert_eq!(format_date("y G", &buddhist), "2569 BE");
    let islamic = Moment {
        kind: Kind::IslamicCivil,
        ..moment(cal_wall(Kind::Gregorian, 1, 1970, 1, 1, 0, 0, 0, 0), 0, "GMT")
    };
    assert_eq!(format_date("d M y", &islamic), "22 10 1389");
}

#[test]
fn date_strings_parse_back() {
    let parsed = parse_date(
        "yyyy-MM-dd'T'HH:mm:ssZZZZZ",
        "2013-02-28T23:59:01+05:30",
        Kind::Gregorian,
        "AM",
        "PM",
        1,
        1949,
    )
    .unwrap();
    assert_eq!(
        (
            parsed.year,
            parsed.month,
            parsed.day,
            parsed.hour,
            parsed.minute,
            parsed.second
        ),
        (Some(2013), Some(2), Some(28), Some(23), Some(59), Some(1))
    );
    assert_eq!(parsed.offset, Some(5 * 3600 + 30 * 60));
    let parsed = parse_date(
        "MMM d, yy h:mm a",
        "jan 5, 98 12:30 am",
        Kind::Gregorian,
        "AM",
        "PM",
        1,
        1949,
    )
    .unwrap();
    assert_eq!(
        (parsed.year, parsed.month, parsed.day, parsed.hour),
        (Some(1998), Some(1), Some(5), Some(0))
    );
    let parsed = parse_date("yyyyMMddHHmm", "202610211405", Kind::Gregorian, "AM", "PM", 1, 1949).unwrap();
    assert_eq!(
        (parsed.year, parsed.month, parsed.day, parsed.hour, parsed.minute),
        (Some(2026), Some(10), Some(21), Some(14), Some(5))
    );
    assert_eq!(
        parse_date("yyyy-MM-dd", "2026-10-21 extra", Kind::Gregorian, "AM", "PM", 1, 1949),
        None
    );
    let base = components_of(
        Kind::Gregorian,
        cal_wall(Kind::Gregorian, 1, 2000, 1, 1, 0, 0, 0, 0),
        1,
        1,
    );
    let read = |pattern: &str, text: &str, first_weekday: i64, min_days: i64, lenient: bool| {
        let parsed = parse_date(pattern, text, Kind::Gregorian, "AM", "PM", first_weekday, 1949)?;
        let wall = wall_from_parsed(
            &parsed,
            Kind::Gregorian,
            first_weekday,
            min_days,
            &base,
            false,
            lenient,
            default_two_digit_start(),
        )?;
        let date = cal_date(Kind::Gregorian, wall);
        Some((date.year, date.month, date.day))
    };
    // Strict formatters reject dates that don't exist; lenient ones roll over.
    assert_eq!(read("yyyy-MM-dd", "2025-02-29", 1, 1, false), None);
    assert_eq!(read("yyyy-MM-dd", "2025-02-29", 1, 1, true), Some((2025, 3, 1)));
    assert_eq!(read("yyyy-MM-dd h:mm", "2025-02-28 13:00", 1, 1, false), None);
    // ISO week dates and days of the year.
    // (ISO weeks start Monday, so e=5 is Friday, 2027-01-01, still in 2026's week 53.)
    assert_eq!(read("YYYY-'W'ww-e", "2026-W53-5", 2, 4, false), Some((2027, 1, 1)));
    assert_eq!(read("YYYY-'W'ww-e", "2026-W01-1", 2, 4, false), Some((2025, 12, 29)));
    assert_eq!(read("yyyy-DDD", "2024-060", 1, 1, false), Some((2024, 2, 29)));
    // Two-digit years from 1949-12-31: 50 is 1950, 49 is 2049 except on Dec 31.
    assert_eq!(read("MM/dd/yy", "01/02/50", 1, 1, false), Some((1950, 1, 2)));
    assert_eq!(read("MM/dd/yy", "01/02/49", 1, 1, false), Some((2049, 1, 2)));
    assert_eq!(read("MM/dd/yy", "12/31/49", 1, 1, false), Some((1949, 12, 31)));
    // YYYY with a month and day still names the year.
    assert_eq!(read("YYYY-MM-dd", "2015-12-30", 1, 1, false), Some((2015, 12, 30)));
    // u is the astronomical year: 0 is 1 BC, -1 is 2 BC.
    assert_eq!(read("uuuu-MM-dd", "0000-03-01", 1, 1, false), Some((1, 3, 1)));
    assert_eq!(read("u-MM-dd", "-1-03-01", 1, 1, false), Some((2, 3, 1)));
    // D counts days of the calendar's own year.
    let parsed = parse_date("y-DDD", "1445-030", Kind::IslamicCivil, "AM", "PM", 1, 1949).unwrap();
    let wall = wall_from_parsed(
        &parsed,
        Kind::IslamicCivil,
        1,
        1,
        &base,
        false,
        false,
        default_two_digit_start(),
    )
    .expect("a real Islamic day");
    let date = cal_date(Kind::IslamicCivil, wall);
    assert_eq!((date.year, date.month, date.day), (1445, 1, 30));
    // twoDigitStartDate is 1949-12-31 on the formatter's own clock.
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(run::setup);
    let formatter_object = runtime::send(
        runtime::alloc_instance(runtime::class_named("NSDateFormatter")),
        "init",
        &[],
    );
    let zone = runtime::send(
        runtime::class_named("NSTimeZone"),
        "timeZoneForSecondsFromGMT:",
        &[(-7 * 3600) as usize],
    );
    formatter_set_time_zone(formatter_object, 0, zone);
    let start = date_seconds(formatter_two_digit_start(formatter_object, 0)) + SINCE_1970;
    assert_eq!(start, default_two_digit_start() + 7.0 * 3600.0);
}

#[test]
fn calendar_math_matches_ios() {
    let jan_31 = cal_wall(Kind::Gregorian, 1, 2024, 1, 31, 10, 0, 0, 0);
    let feb = cal_date(Kind::Gregorian, add_months(Kind::Gregorian, jan_31, 1));
    assert_eq!((feb.year, feb.month, feb.day, feb.hour), (2024, 2, 29, 10));
    let later = cal_wall(Kind::Gregorian, 1, 2025, 3, 1, 9, 30, 15, 0);
    let units = UNIT_YEAR | UNIT_MONTH | UNIT_DAY | UNIT_HOUR | UNIT_MINUTE | UNIT_SECOND;
    let utc = |_: f64| 0;
    let delta = difference(Kind::Gregorian, units, jan_31, later, &utc);
    assert_eq!(
        (
            delta[YEAR],
            delta[MONTH],
            delta[DAY],
            delta[HOUR],
            delta[MINUTE],
            delta[SECOND]
        ),
        (1, 1, 0, 23, 30, 15)
    );
    let back = difference(Kind::Gregorian, UNIT_DAY, later, jan_31, &utc);
    assert_eq!(back[DAY], -394);
    // A US zone that springs forward at 2025-03-09 10:00 GMT (02:00 -08:00).
    let change = cal_wall(Kind::Gregorian, 1, 2025, 3, 9, 10, 0, 0, 0);
    let pacific = move |unix: f64| if unix < change { -8 * 3600 } else { -7 * 3600 };
    let noon_before = cal_wall(Kind::Gregorian, 1, 2025, 3, 8, 20, 0, 0, 0);
    let noon_after = noon_before + 23.0 * 3600.0;
    assert_eq!(
        difference(Kind::Gregorian, UNIT_HOUR, noon_before, noon_after, &pacific)[HOUR],
        23
    );
    let delta = difference(Kind::Gregorian, UNIT_DAY | UNIT_HOUR, noon_before, noon_after, &pacific);
    assert_eq!((delta[DAY], delta[HOUR]), (1, 0));
    let mut one_hour = [UNDEFINED; SLOTS];
    one_hour[HOUR] = 1;
    // 01:30 -08:00 plus an hour is 03:30 -07:00, not the skipped 02:30.
    let half_past_one = change - 1800.0;
    assert_eq!(
        add_components(Kind::Gregorian, half_past_one, &one_hour, &pacific),
        change + 1800.0
    );
    let mut one_day = [UNDEFINED; SLOTS];
    one_day[DAY] = 1;
    assert_eq!(
        add_components(Kind::Gregorian, noon_before, &one_day, &pacific),
        noon_after
    );
    // 02:30 that night doesn't exist on the clock: read as 03:30 daylight time.
    let skipped = cal_wall(Kind::Gregorian, 1, 2025, 3, 9, 2, 30, 0, 0);
    assert_eq!(resolve_wall(skipped, &pacific), change + 1800.0);
    // 2027-01-01 is a Friday: US weeks put it in week 1, ISO in 2026's week 53.
    let day = days_from_civil(2027, 1, 1);
    assert_eq!(weekday_of(day), 6);
    assert_eq!(week_of_year(day, 1, 1), (1, 2027));
    assert_eq!(week_of_year(day, 2, 4), (53, 2026));
    assert_eq!(week_of_year(days_from_civil(2026, 12, 28), 1, 1), (1, 2027));
}
