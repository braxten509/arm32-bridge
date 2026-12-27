//! Foundation `NSISO8601DateFormatter`: writes and reads ISO 8601 dates, chosen by option bits.
//!
//! Used by `super::register`. Uses `super::calendar_math` (days and dates), `super::time_zone`,
//! `crate::apple::services::extras` (dates), `crate::apple::shared::{object, properties}`, and
//! `crate::apple_objects::runtime`.
//!
//! Main parts, in order: the `NSISO8601DateFormatOptions` bits, `register`, writing, reading, and
//! the object methods.

use super::calendar_math::{
    apple_gregorian_from_days, days_from_apple_gregorian, SECONDS_PER_DAY, SECONDS_PER_HOUR, SECONDS_PER_MINUTE,
};
use super::{date_seconds, wall_to_unix, zone_offset, SINCE_1970};
use crate::apple::core_data::string;
use crate::apple::services::extras;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

const WITH_YEAR: usize = 1 << 0;
const WITH_MONTH: usize = 1 << 1;
const WITH_WEEK_OF_YEAR: usize = 1 << 2;
const WITH_DAY: usize = 1 << 4;
const WITH_TIME: usize = 1 << 5;
const WITH_TIME_ZONE: usize = 1 << 6;
const WITH_SPACE: usize = 1 << 7;
const WITH_DASH: usize = 1 << 8;
const WITH_COLON_IN_TIME: usize = 1 << 9;
const WITH_COLON_IN_TIME_ZONE: usize = 1 << 10;
const WITH_FRACTIONAL_SECONDS: usize = 1 << 11;
/// `NSISO8601DateFormatWithInternetDateTime`, the default.
const INTERNET_DATE_TIME: usize = WITH_YEAR
    | WITH_MONTH
    | WITH_DAY
    | WITH_DASH
    | WITH_TIME
    | WITH_TIME_ZONE
    | WITH_COLON_IN_TIME
    | WITH_COLON_IN_TIME_ZONE;

const INSTANCE_SIZE: usize = 8;
const OPTIONS: &str = "isoOptions";
const ZONE: &str = "isoTimeZone";
const MILLISECONDS: f64 = 1000.0;
const DAYS_PER_WEEK: i64 = 7;
/// Day 0 (1970-01-01) was a Thursday, the fourth day of an ISO week that starts on Monday.
const EPOCH_WEEKDAY_SHIFT: i64 = 3;
const ISO_THURSDAY: i64 = 4;
/// ISO week 1 is the week holding 4 January.
const WEEK_ONE_DAY: i64 = 4;
const MAXIMUM_YEAR_DIGITS: usize = 4;

/// Registers `NSISO8601DateFormatter`.
pub(super) fn register() {
    let class = define_class("NSISO8601DateFormatter", "NSFormatter", INSTANCE_SIZE);
    class_methods(
        class,
        &[
            ("stringFromDate:timeZone:formatOptions:", class_string as usize),
            ("supportsSecureCoding", supports_coding as usize),
        ],
    );
    methods(
        class,
        &[
            ("init", init as usize),
            ("timeZone", time_zone as usize),
            ("setTimeZone:", set_time_zone as usize),
            ("formatOptions", format_options as usize),
            ("setFormatOptions:", set_format_options as usize),
            ("stringFromDate:", string_from_date as usize),
            ("dateFromString:", date_from_string as usize),
            ("stringForObjectValue:", string_for_object as usize),
            ("getObjectValue:forString:errorDescription:", object_value as usize),
            ("copyWithZone:", copy as usize),
            ("encodeWithCoder:", encode as usize),
            ("initWithCoder:", decode as usize),
        ],
    );
}

/// The Monday-based weekday (1 to 7) of `days`.
fn iso_weekday(days: i64) -> i64 {
    (days + EPOCH_WEEKDAY_SHIFT).rem_euclid(DAYS_PER_WEEK) + 1
}

/// The first day (a Monday) of week 1 of `year`.
fn first_week_start(year: i64) -> i64 {
    let fourth = days_from_apple_gregorian(year, 1, WEEK_ONE_DAY);
    fourth - iso_weekday(fourth) + 1
}

/// The ISO week-based year and week of `days`: those of that week's Thursday.
fn week_of(days: i64) -> (i64, i64) {
    let thursday = days - iso_weekday(days) + ISO_THURSDAY;
    let year = apple_gregorian_from_days(thursday).0;
    (year, (thursday - first_week_start(year)) / DAYS_PER_WEEK + 1)
}

/// Writes the moment `unix` seconds in `zone` with the parts `options` asks for.
fn written(unix: f64, zone: Id, options: usize) -> String {
    let offset = zone_offset(zone, unix);
    // Rounded to the millisecond first so .9999 carries into the seconds.
    let total = if options & WITH_FRACTIONAL_SECONDS != 0 {
        ((unix + offset as f64) * MILLISECONDS).round() as i64
    } else {
        (unix + offset as f64).floor() as i64 * MILLISECONDS as i64
    };
    let seconds = total.div_euclid(MILLISECONDS as i64);
    let fraction = total.rem_euclid(MILLISECONDS as i64);
    let days = seconds.div_euclid(SECONDS_PER_DAY);
    let time = seconds.rem_euclid(SECONDS_PER_DAY);
    let (year, month, day) = apple_gregorian_from_days(days);
    let (week_year, week) = week_of(days);

    let mut date = Vec::new();
    if options & WITH_YEAR != 0 {
        let shown = if options & WITH_WEEK_OF_YEAR != 0 {
            week_year
        } else {
            year
        };
        date.push(format!("{shown:04}"));
    }
    if options & WITH_MONTH != 0 {
        date.push(format!("{month:02}"));
    }
    if options & WITH_WEEK_OF_YEAR != 0 {
        date.push(format!("W{week:02}"));
    }
    if options & WITH_DAY != 0 {
        date.push(if options & WITH_WEEK_OF_YEAR != 0 {
            format!("{:02}", iso_weekday(days))
        } else if options & WITH_MONTH != 0 {
            format!("{day:02}")
        } else {
            format!("{:03}", days - days_from_apple_gregorian(year, 1, 1) + 1)
        });
    }
    let mut text = date.join(if options & WITH_DASH != 0 { "-" } else { "" });
    if options & WITH_TIME != 0 {
        if !text.is_empty() {
            text.push(if options & WITH_SPACE != 0 { ' ' } else { 'T' });
        }
        let colon = if options & WITH_COLON_IN_TIME != 0 { ":" } else { "" };
        text.push_str(&format!(
            "{:02}{colon}{:02}{colon}{:02}",
            time / SECONDS_PER_HOUR,
            time / SECONDS_PER_MINUTE % SECONDS_PER_MINUTE,
            time % SECONDS_PER_MINUTE,
        ));
        if options & WITH_FRACTIONAL_SECONDS != 0 {
            text.push_str(&format!(".{fraction:03}"));
        }
    }
    if options & WITH_TIME_ZONE != 0 {
        if offset == 0 {
            text.push('Z');
        } else {
            let sign = if offset < 0 { '-' } else { '+' };
            let colon = if options & WITH_COLON_IN_TIME_ZONE != 0 {
                ":"
            } else {
                ""
            };
            text.push_str(&format!(
                "{sign}{:02}{colon}{:02}",
                offset.abs() / SECONDS_PER_HOUR,
                offset.abs() / SECONDS_PER_MINUTE % SECONDS_PER_MINUTE,
            ));
        }
    }
    text
}

/// A cursor over the text being read.
struct Reader<'a> {
    rest: &'a [u8],
}

impl Reader<'_> {
    fn take(&mut self, wanted: u8) -> bool {
        match self.rest.split_first() {
            Some((&first, rest)) if first == wanted => {
                self.rest = rest;
                true
            }
            _ => false,
        }
    }

    fn expect(&mut self, wanted: u8) -> Option<()> {
        self.take(wanted).then_some(())
    }

    /// Exactly `count` digits.
    fn number(&mut self, count: usize) -> Option<i64> {
        let digits = self.rest.get(..count)?;
        if !digits.iter().all(u8::is_ascii_digit) {
            return None;
        }
        self.rest = &self.rest[count..];
        Some(
            digits
                .iter()
                .fold(0, |total, &digit| total * 10 + i64::from(digit - b'0')),
        )
    }
}

/// Reads `text` as `options` lays it out, giving seconds since 1970; the whole text must match.
fn read(text: &str, zone: Id, options: usize) -> Option<f64> {
    let mut reader = Reader { rest: text.as_bytes() };
    let dash = options & WITH_DASH != 0;
    let (mut year, mut month, mut day, mut week) = (1970, 1, None, None);
    let mut started = false;
    let separator = |reader: &mut Reader, started: &mut bool| {
        let needed = dash && std::mem::replace(started, true);
        if needed {
            reader.expect(b'-')
        } else {
            Some(())
        }
    };
    if options & WITH_YEAR != 0 {
        separator(&mut reader, &mut started)?;
        year = reader.number(MAXIMUM_YEAR_DIGITS)?;
    }
    if options & WITH_MONTH != 0 {
        separator(&mut reader, &mut started)?;
        month = reader.number(2)?;
    }
    if options & WITH_WEEK_OF_YEAR != 0 {
        separator(&mut reader, &mut started)?;
        reader.expect(b'W')?;
        week = Some(reader.number(2)?);
    }
    if options & WITH_DAY != 0 {
        separator(&mut reader, &mut started)?;
        let ordinal = options & (WITH_MONTH | WITH_WEEK_OF_YEAR) == 0;
        day = Some(reader.number(if ordinal { 3 } else { 2 })?);
    }
    let in_range = |value: i64, low: i64, high: i64| (low..=high).contains(&value).then_some(value);
    let days = if let Some(week) = week {
        let week = in_range(week, 1, 53)?;
        let weekday = in_range(day.unwrap_or(1), 1, DAYS_PER_WEEK)?;
        first_week_start(year) + (week - 1) * DAYS_PER_WEEK + weekday - 1
    } else if options & WITH_MONTH == 0 {
        days_from_apple_gregorian(year, 1, 1) + in_range(day.unwrap_or(1), 1, 366)? - 1
    } else {
        let days = days_from_apple_gregorian(year, in_range(month, 1, 12)?, in_range(day.unwrap_or(1), 1, 31)?);
        // 30 February and the like do not exist.
        (apple_gregorian_from_days(days).1 == month).then_some(days)?
    };

    let mut wall = (days * SECONDS_PER_DAY) as f64;
    if options & WITH_TIME != 0 {
        if started {
            reader.expect(if options & WITH_SPACE != 0 { b' ' } else { b'T' })?;
        }
        let colon = options & WITH_COLON_IN_TIME != 0;
        let hour = in_range(reader.number(2)?, 0, 23)?;
        if colon {
            reader.expect(b':')?;
        }
        let minute = in_range(reader.number(2)?, 0, 59)?;
        if colon {
            reader.expect(b':')?;
        }
        let second = in_range(reader.number(2)?, 0, 60)?;
        wall += (hour * SECONDS_PER_HOUR + minute * SECONDS_PER_MINUTE + second) as f64;
        if options & WITH_FRACTIONAL_SECONDS != 0 {
            reader.expect(b'.')?;
            let mut place = 1.0;
            let mut any = false;
            while let Some(digit) = reader.number(1) {
                place /= 10.0;
                wall += digit as f64 * place;
                any = true;
            }
            any.then_some(())?;
        }
    }

    let unix = if options & WITH_TIME_ZONE != 0 {
        let offset = if reader.take(b'Z') {
            0
        } else {
            let sign = if reader.take(b'-') {
                -1
            } else {
                reader.expect(b'+')?;
                1
            };
            let hours = reader.number(2)?;
            let minutes = if reader.take(b':') {
                reader.number(2)?
            } else {
                reader.number(2).unwrap_or(0)
            };
            sign * (hours * SECONDS_PER_HOUR + minutes * SECONDS_PER_MINUTE)
        };
        wall - offset as f64
    } else {
        wall_to_unix(zone, wall)
    };
    reader.rest.is_empty().then_some(unix)
}

fn greenwich() -> Id {
    runtime::send(runtime::class_named("NSTimeZone"), "timeZoneForSecondsFromGMT:", &[0])
}

extern "C" fn init(this: Id, _: Sel) -> Id {
    property_set(this, OPTIONS, INTERNET_DATE_TIME as u64);
    property_set_object(this, ZONE, greenwich());
    this
}

extern "C" fn copy(this: Id, selector: Sel, _zone: usize) -> Id {
    let class = runtime::lock().class_of(this);
    let copied = runtime::alloc_instance(class);
    property_set(copied, OPTIONS, format_options(this, selector) as u64);
    property_set_object(copied, ZONE, time_zone(this, selector));
    copied
}

extern "C" fn supports_coding(_: Class, _: Sel) -> bool {
    true
}

extern "C" fn time_zone(this: Id, _: Sel) -> Id {
    property_get(this, ZONE).unwrap_or(0) as Id
}

/// Setting nil goes back to Greenwich time.
extern "C" fn set_time_zone(this: Id, _: Sel, zone: Id) {
    let zone = if zone == 0 { greenwich() } else { zone };
    property_set_object(this, ZONE, zone);
}

extern "C" fn format_options(this: Id, _: Sel) -> usize {
    property_get(this, OPTIONS).unwrap_or(INTERNET_DATE_TIME as u64) as usize
}

extern "C" fn set_format_options(this: Id, _: Sel, options: usize) {
    property_set(this, OPTIONS, options as u64);
}

fn autoreleased(text: &str) -> Id {
    runtime::send(string::make(text), "autorelease", &[])
}

extern "C" fn string_from_date(this: Id, selector: Sel, date: Id) -> Id {
    if date == 0 {
        return 0;
    }
    let unix = date_seconds(date) + SINCE_1970;
    autoreleased(&written(
        unix,
        time_zone(this, selector),
        format_options(this, selector),
    ))
}

extern "C" fn class_string(_: Class, _: Sel, date: Id, zone: Id, options: usize) -> Id {
    if date == 0 {
        return 0;
    }
    let zone = if zone == 0 { greenwich() } else { zone };
    autoreleased(&written(date_seconds(date) + SINCE_1970, zone, options))
}

extern "C" fn date_from_string(this: Id, selector: Sel, text: Id) -> Id {
    if text == 0 {
        return 0;
    }
    let zone = time_zone(this, selector);
    match read(&string::get(text), zone, format_options(this, selector)) {
        Some(unix) => runtime::send(extras::date(unix - SINCE_1970), "autorelease", &[]),
        None => 0,
    }
}

extern "C" fn string_for_object(this: Id, selector: Sel, object: Id) -> Id {
    let class = runtime::class_named("NSDate");
    if object == 0 || runtime::send(object, "isKindOfClass:", &[class]) & 0xFF == 0 {
        return 0;
    }
    string_from_date(this, selector, object)
}

unsafe extern "C" fn object_value(this: Id, selector: Sel, result: *mut Id, text: Id, error: *mut Id) -> bool {
    let date = date_from_string(this, selector, text);
    if date != 0 {
        if !result.is_null() {
            *result = date;
        }
    } else if !error.is_null() {
        *error = autoreleased("The value is not a valid ISO 8601 date.");
    }
    date != 0
}

extern "C" fn encode(this: Id, selector: Sel, coder: Id) {
    let options = format_options(this, selector);
    runtime::send(
        coder,
        "encodeInteger:forKey:",
        &[options, string::make("NS.formatOptions")],
    );
    let name = runtime::send(time_zone(this, selector), "name", &[]);
    runtime::send(coder, "encodeObject:forKey:", &[name, string::make("NS.timeZoneName")]);
}

extern "C" fn decode(this: Id, selector: Sel, coder: Id) -> Id {
    init(this, selector);
    if runtime::send(coder, "containsValueForKey:", &[string::make("NS.formatOptions")]) & 0xFF != 0 {
        let options = runtime::send(coder, "decodeIntegerForKey:", &[string::make("NS.formatOptions")]);
        set_format_options(this, selector, options);
    }
    let name = runtime::send(coder, "decodeObjectForKey:", &[string::make("NS.timeZoneName")]);
    if name != 0 {
        let zone = runtime::send(runtime::class_named("NSTimeZone"), "timeZoneWithName:", &[name]);
        set_time_zone(this, selector, zone);
    }
    this
}
