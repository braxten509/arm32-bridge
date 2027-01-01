//! UTS #35 date-pattern tokenizer, symbol tables, style patterns, and date formatting.
//!
//! Used by `super` (re-exporting `Moment`, `format_date`, `style_pattern`), `super::date_formatter`,
//! and `super::parse_pattern`. Uses `super::calendar_math`, `super::log_once`, and
//! `services::system::time_zone` for the names of zones.
//!
//! Main parts, in order: month/weekday/style tables, `Token` and `Moment` types, public
//! `format_date` and `style_pattern`, and shared tokenizer and symbol-lookup helpers.

use super::calendar_math::{
    cal_date, days_from_apple_gregorian, days_from_civil, week_of_month, week_of_year, weekday_of, Kind, JAPANESE_ERAS,
    JULIAN_UNIX_EPOCH, SECONDS_PER_HOUR, SECONDS_PER_MINUTE,
};
use super::format_symbols::{
    localized_am_pm, localized_day_period_short, localized_era_name, localized_flexible_day_period,
    localized_month_name, localized_quarter_name, localized_weekday_name,
};
use super::log_once;
use super::zone_names::short_offset;
use crate::apple::core_data::language_data;
use crate::apple::core_data::system_version::newer_rules;
use crate::apple::services::system::time_zone as zones;
use crate::apple_objects::runtime::Id;

pub(super) const MONTHS: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];

const ISLAMIC_MONTHS: [&str; 12] = [
    "Muharram",
    "Safar",
    "Rabiʻ I",
    "Rabiʻ II",
    "Jumada I",
    "Jumada II",
    "Rajab",
    "Shaʻban",
    "Ramadan",
    "Shawwal",
    "Dhuʻl-Qiʻdah",
    "Dhuʻl-Hijjah",
];

pub(super) const WEEKDAYS: [&str; 7] = [
    "Sunday",
    "Monday",
    "Tuesday",
    "Wednesday",
    "Thursday",
    "Friday",
    "Saturday",
];

const DATE_STYLES: [&str; 5] = ["", "M/d/yy", "MMM d, y", "MMMM d, y", "EEEE, MMMM d, y"];
const TIME_STYLES: [&str; 5] = ["", "h:mm a", "h:mm:ss a", "h:mm:ss a z", "h:mm:ss a zzzz"];

const NOON: i64 = 12;
const MILLISECONDS_PER_SECOND: i64 = 1000;
const NANOSECONDS_PER_MILLISECOND: i64 = 1_000_000;
/// `NSTimeZoneNameStyleGeneric` and `NSTimeZoneNameStyleShortGeneric`.
const GENERIC_NAME: isize = 4;
const SHORT_GENERIC_NAME: isize = 5;

#[derive(Debug, PartialEq)]
pub(super) enum Token {
    Field(char, usize),
    Text(String),
}

/// Everything a date-format pattern needs to render one moment.
pub struct Moment {
    pub kind: Kind,
    /// Wall-clock seconds since 1970 in the formatter's zone.
    pub wall: f64,
    /// Seconds east of GMT.
    pub offset: i64,
    /// The formatter's `NSTimeZone`, or `None` to name the zone by `offset` alone.
    pub zone: Option<Id>,
    pub first_weekday: i64,
    pub min_days: i64,
    pub am: String,
    pub pm: String,
}

/// Formats `moment` according to UTS #35 `pattern` using English POSIX rules.
pub fn format_date(pattern: &str, moment: &Moment) -> String {
    format_date_localized(pattern, moment, "en_US_POSIX", "gregorian", None, None)
}

/// Formats `moment` according to UTS #35 `pattern` in `locale_id` and `calendar_name`.
pub(crate) fn format_date_localized(
    pattern: &str,
    moment: &Moment,
    locale_id: &str,
    calendar_name: &str,
    custom_am: Option<&str>,
    custom_pm: Option<&str>,
) -> String {
    let mut date = cal_date(moment.kind, moment.wall);
    // Apple works in whole milliseconds and leaves out anything smaller.
    let milliseconds = (moment.wall * MILLISECONDS_PER_SECOND as f64).floor() as i64;
    date.nanosecond = milliseconds.rem_euclid(MILLISECONDS_PER_SECOND) * NANOSECONDS_PER_MILLISECOND;
    let weekday = weekday_of(date.days);
    let posix = locale_id.is_empty() || language_data::is_posix_locale(locale_id);
    let token_list = tokens(pattern);
    let needs_symbols = token_list.iter().any(|token| match token {
        Token::Field(letter, width) => {
            matches!(letter, 'G' | 'E' | 'a' | 'b' | 'B')
                || (matches!(letter, 'M' | 'L' | 'Q' | 'q' | 'e' | 'c') && *width >= 3)
        }
        Token::Text(_) => false,
    });
    let cal_data =
        (!posix && needs_symbols).then(|| language_data::dates::calendar_date_data(locale_id, calendar_name));
    let ascii_english = locale_id.eq_ignore_ascii_case("en_US") || locale_id.eq_ignore_ascii_case("en-US");
    let number_data = (!posix && !ascii_english).then(|| language_data::numbers::number_locale_data(locale_id));
    let locale_digits = |text: String| -> String {
        match &number_data {
            Some(data) => language_data::numbers::to_locale_digits(&text, &data.digits),
            None => text,
        }
    };
    let mut output = String::new();
    for token in token_list {
        let (letter, width) = match token {
            Token::Text(text) => {
                output.push_str(&text);
                continue;
            }
            Token::Field(letter, width) => (letter, width),
        };
        let text = match letter {
            'G' => localized_era_name(cal_data.as_deref(), moment.kind, date.era, width),
            'y' if width == 2 => locale_digits(pad(date.year.rem_euclid(100), 2)),
            'y' => locale_digits(pad(date.year, width)),
            'Y' => {
                let year = week_of_year(date.days, moment.first_weekday, moment.min_days).1
                    + (date.year - date.gregorian_year);
                locale_digits(if width == 2 {
                    pad(year.rem_euclid(100), 2)
                } else {
                    pad(year, width)
                })
            }
            'u' | 'r' => locale_digits(pad(date.gregorian_year, width)),
            'Q' | 'q' => {
                let quarter = (date.month - 1) / 3 + 1;
                match width {
                    1 | 2 => locale_digits(pad(quarter, width)),
                    _ => localized_quarter_name(cal_data.as_deref(), quarter, letter == 'q', width),
                }
            }
            'M' | 'L' => match width {
                1 | 2 => locale_digits(pad(date.month, width)),
                _ => localized_month_name(
                    cal_data.as_deref(),
                    moment.kind,
                    date.year,
                    date.month,
                    letter == 'L',
                    width,
                ),
            },
            'd' => locale_digits(pad(date.day, width)),
            'D' => {
                let jan_first = if moment.kind == Kind::Iso8601 {
                    days_from_civil(date.gregorian_year, 1, 1)
                } else {
                    days_from_apple_gregorian(date.gregorian_year, 1, 1)
                };
                locale_digits(pad(date.days - jan_first + 1, width))
            }
            'F' => locale_digits(pad((date.day - 1) / 7 + 1, width)),
            'g' => locale_digits(pad(date.days + JULIAN_UNIX_EPOCH, width)),
            'w' => locale_digits(pad(
                week_of_year(date.days, moment.first_weekday, moment.min_days).0,
                width,
            )),
            'W' => locale_digits(pad(week_of_month(&date, moment.first_weekday, moment.min_days), width)),
            'E' => localized_weekday_name(cal_data.as_deref(), weekday, false, width),
            'e' | 'c' if width <= 2 => locale_digits(pad((weekday - moment.first_weekday).rem_euclid(7) + 1, width)),
            'e' | 'c' => localized_weekday_name(cal_data.as_deref(), weekday, letter == 'c', width),
            'a' => localized_am_pm(
                cal_data.as_deref(),
                date.hour >= NOON,
                width,
                custom_am.unwrap_or(&moment.am),
                custom_pm.unwrap_or(&moment.pm),
                custom_am.is_some(),
                custom_pm.is_some(),
            ),
            'b' => localized_day_period_short(cal_data.as_deref(), date.hour, date.minute, date.second, width, moment),
            'B' => localized_flexible_day_period(cal_data.as_deref(), locale_id, date.hour, date.minute, width),
            'h' => locale_digits(pad(if date.hour % 12 == 0 { 12 } else { date.hour % 12 }, width)),
            'H' => locale_digits(pad(date.hour, width)),
            'K' => locale_digits(pad(date.hour % 12, width)),
            'k' => locale_digits(pad(if date.hour == 0 { 24 } else { date.hour }, width)),
            'm' => locale_digits(pad(date.minute, width)),
            's' => locale_digits(pad(date.second, width)),
            'S' => {
                let digits = format!("{:09}", date.nanosecond);
                let mut text: String = digits.chars().take(width).collect();
                while text.len() < width {
                    text.push('0');
                }
                locale_digits(text)
            }
            'A' => locale_digits(pad(
                ((date.hour * 60 + date.minute) * 60 + date.second) * 1000 + date.nanosecond / 1_000_000,
                width,
            )),
            'z' | 'v' | 'V' => localized_zone_text_for(moment, locale_id, posix, letter, width),
            'Z' => match width {
                1..=3 => iso_offset(moment.offset, false, true),
                4 if !posix => {
                    let tz_data = language_data::names::time_zone_locale_data(locale_id);
                    language_data::names::format_localized_gmt_offset(locale_id, &tz_data, moment.offset, false)
                }
                4 => gmt_written_out(moment.offset),
                _ => {
                    if moment.offset == 0 {
                        "Z".into()
                    } else {
                        iso_offset(moment.offset, true, true)
                    }
                }
            },
            'O' if !posix => {
                let tz_data = language_data::names::time_zone_locale_data(locale_id);
                language_data::names::format_localized_gmt_offset(locale_id, &tz_data, moment.offset, width == 1)
            }
            'O' if width == 1 => short_offset(moment.offset),
            'O' => gmt_long(moment.offset),
            'X' | 'x' => {
                if letter == 'X' && moment.offset == 0 {
                    "Z".into()
                } else {
                    match width {
                        1 => iso_offset(moment.offset, false, false),
                        2 | 4 => iso_offset(moment.offset, false, true),
                        _ => iso_offset(moment.offset, true, true),
                    }
                }
            }
            _ => {
                log_once(format!(
                    "NSDateFormatter: pattern letter {letter} not known; shown as is"
                ));
                letter.to_string().repeat(width)
            }
        };
        output.push_str(&text);
    }
    output
}

fn localized_zone_text_for(moment: &Moment, locale_id: &str, posix: bool, letter: char, width: usize) -> String {
    if posix {
        return zone_text(moment, letter, width);
    }
    let short_width = width <= 3;
    let Some(zone) = moment.zone else {
        let tz_data = language_data::names::time_zone_locale_data(locale_id);
        return language_data::names::format_localized_gmt_offset(locale_id, &tz_data, moment.offset, short_width);
    };
    let iana_name = zones::canonical_name_of(zone);
    if letter == 'V' {
        return match width {
            1 => {
                let raw = zones::name_of(zone);
                if matches!(raw.as_str(), "GMT" | "UTC" | "Etc/GMT" | "Etc/UTC") {
                    "gmt".into()
                } else {
                    raw.to_ascii_lowercase()
                }
            }
            2 => zones::name_of(zone),
            3 => language_data::names::localized_exemplar_city(locale_id, &iana_name),
            _ => language_data::names::localized_location_zone(locale_id, &iana_name, moment.offset),
        };
    }
    let unix = moment.wall - moment.offset as f64;
    let is_daylight = zones::is_daylight_at(zone, unix);
    language_data::names::localized_zone_text(
        locale_id,
        &iana_name,
        moment.offset,
        is_daylight,
        letter == 'v',
        short_width,
    )
}

/// Writes the zone as the letters `z`, `v` and `V` ask.
fn zone_text(moment: &Moment, letter: char, width: usize) -> String {
    let long = width >= 4;
    let Some(zone) = moment.zone else {
        return if long {
            gmt_long(moment.offset)
        } else {
            short_offset(moment.offset)
        };
    };
    let unix = moment.wall - moment.offset as f64;
    match (letter, width) {
        ('z', ..=3) if newer_rules() && unix < 0.0 && zones::name_of(zone) == "GMT" => "GMT+0".into(),
        ('z', ..=3) => zones::letters_at(zone, unix),
        ('z', _) => {
            if unix < 0.0 && zones::name_of(zone) == "GMT" {
                gmt_written_out(0)
            } else {
                zones::long_name_at(zone, unix)
            }
        }
        ('v', ..=3) => zones::styled_name_at(zone, unix, SHORT_GENERIC_NAME),
        ('v', _) => zones::styled_name_at(zone, unix, GENERIC_NAME),
        (_, 1) => {
            let name = zones::name_of(zone);
            if matches!(name.as_str(), "GMT" | "UTC" | "Etc/GMT" | "Etc/UTC") {
                "gmt".into()
            } else {
                name.to_ascii_lowercase()
            }
        }
        (_, 2) => zones::name_of(zone),
        _ => {
            let name = zones::name_of(zone);
            match (name.rsplit_once('/'), long) {
                (Some((_, city)), false) => city.replace('_', " "),
                (Some((_, city)), true) => format!("{} Time", city.replace('_', " ")),
                (None, false) if newer_rules() => "Unknown Location".into(),
                (None, false) => "Unknown City".into(),
                (None, true) => gmt_written_out(moment.offset),
            }
        }
    }
}

/// Returns the English UTS #35 pattern string for `date_style` and `time_style`.
pub fn style_pattern(date_style: i64, time_style: i64) -> String {
    let date = DATE_STYLES.get(date_style as usize).copied().unwrap_or("");
    let time = TIME_STYLES.get(time_style as usize).copied().unwrap_or("");
    match (date.is_empty(), time.is_empty()) {
        (false, false) if date_style >= 2 => format!("{date} 'at' {time}"),
        (false, false) => format!("{date}, {time}"),
        (false, true) => date.to_string(),
        _ => time.to_string(),
    }
}

pub(super) fn month_name(kind: Kind, month: i64, width: usize) -> String {
    let is_islamic = matches!(kind, Kind::IslamicCivil | Kind::IslamicTabular | Kind::IslamicUmmAlQura);
    let index = (month - 1).clamp(0, 11) as usize;
    let full = if is_islamic {
        ISLAMIC_MONTHS[index]
    } else {
        MONTHS[index]
    };
    match width {
        3 if is_islamic => full.to_string(),
        3 => full.chars().take(3).collect(),
        5 => full.chars().take(1).collect(),
        _ => full.to_string(),
    }
}

pub(super) fn weekday_name(weekday: i64, width: usize) -> String {
    let full = WEEKDAYS[(weekday - 1).clamp(0, 6) as usize];
    match width {
        4 => full.to_string(),
        5 => full.chars().take(1).collect(),
        6 => full.chars().take(2).collect(),
        _ => full.chars().take(3).collect(),
    }
}

pub(super) fn era_name(kind: Kind, era: i64, width: usize) -> String {
    let (short, long) = match kind {
        Kind::Buddhist => ("BE", "Buddhist Era"),
        Kind::IslamicCivil | Kind::IslamicTabular | Kind::IslamicUmmAlQura => ("AH", "Anno Hegirae"),
        Kind::RepublicOfChina => {
            if era == 0 {
                ("Before R.O.C.", "Before R.O.C.")
            } else {
                ("Minguo", "Minguo")
            }
        }
        Kind::Japanese => {
            let name = JAPANESE_ERAS
                .iter()
                .find(|entry| entry.3 == era)
                .map(|entry| entry.4)
                .unwrap_or("Meiji");
            (name, name)
        }
        _ => {
            if era == 0 {
                ("BC", "Before Christ")
            } else {
                ("AD", "Anno Domini")
            }
        }
    };
    match width {
        4 => long.to_string(),
        5 => short.chars().take(1).collect(),
        _ => short.to_string(),
    }
}

/// Like `gmt_long`, but iOS 26 and later write the zero offset out too where a zone is named.
fn gmt_written_out(offset: i64) -> String {
    if offset == 0 && newer_rules() {
        "GMT+00:00".into()
    } else {
        gmt_long(offset)
    }
}

/// Formats `offset` seconds east of GMT as `"GMT"` or `"GMT-08:00"`.
pub(super) fn gmt_long(offset: i64) -> String {
    if offset == 0 {
        "GMT".into()
    } else {
        format!("GMT{}", iso_offset(offset, true, true))
    }
}

pub(super) fn tokens(pattern: &str) -> Vec<Token> {
    let chars: Vec<char> = pattern.chars().collect();
    let mut output: Vec<Token> = Vec::new();
    let push_text = |output: &mut Vec<Token>, text: &str| {
        if let Some(Token::Text(last)) = output.last_mut() {
            last.push_str(text);
        } else if !text.is_empty() {
            output.push(Token::Text(text.to_string()));
        }
    };
    let mut i = 0;
    while i < chars.len() {
        let character = chars[i];
        if character == '\'' {
            if chars.get(i + 1) == Some(&'\'') {
                push_text(&mut output, "'");
                i += 2;
                continue;
            }
            i += 1;
            let mut text = String::new();
            while i < chars.len() {
                if chars[i] == '\'' {
                    if chars.get(i + 1) == Some(&'\'') {
                        text.push('\'');
                        i += 2;
                        continue;
                    }
                    i += 1;
                    break;
                }
                text.push(chars[i]);
                i += 1;
            }
            push_text(&mut output, &text);
        } else if character.is_ascii_alphabetic() {
            let start = i;
            while i < chars.len() && chars[i] == character {
                i += 1;
            }
            output.push(Token::Field(character, i - start));
        } else {
            push_text(&mut output, &character.to_string());
            i += 1;
        }
    }
    output
}

fn pad(value: i64, width: usize) -> String {
    if value < 0 {
        format!("-{:0width$}", -value)
    } else {
        format!("{value:0width$}")
    }
}

/// Formats `offset` seconds east of GMT as `"+0530"` or `"+05:30"` (omitting seconds).
fn iso_offset(offset: i64, colon: bool, always_minutes: bool) -> String {
    let sign = if offset < 0 { '-' } else { '+' };
    let (hours, minutes) = (
        offset.abs() / SECONDS_PER_HOUR,
        offset.abs() / SECONDS_PER_MINUTE % SECONDS_PER_MINUTE,
    );
    if !always_minutes && minutes == 0 {
        format!("{sign}{hours:02}")
    } else if colon {
        format!("{sign}{hours:02}:{minutes:02}")
    } else {
        format!("{sign}{hours:02}{minutes:02}")
    }
}
