//! UTS #35 date-pattern tokenizer, symbol tables, style patterns, and date formatting.
//!
//! Used by `super` (re-exporting `Moment`, `format_date`, `style_pattern`), `super::date_formatter`,
//! and `super::parse_pattern`. Uses `super::calendar_math`, `super::log_once`, and
//! `services::system::time_zone` for the names of zones.
//!
//! Main parts, in order: month/weekday/style tables, `Token` and `Moment` types, public
//! `format_date` and `style_pattern`, and shared tokenizer and symbol-lookup helpers.

use super::calendar_math::{
    cal_date, days_from_civil, week_of_month, week_of_year, weekday_of, Kind, JAPANESE_ERAS, JULIAN_UNIX_EPOCH,
    SECONDS_PER_HOUR, SECONDS_PER_MINUTE,
};
use super::log_once;
use super::zone_names::short_offset;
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
const EVENING: i64 = 18;
const NIGHT: i64 = 21;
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

/// Formats `moment` according to UTS #35 `pattern`.
pub fn format_date(pattern: &str, moment: &Moment) -> String {
    let mut date = cal_date(moment.kind, moment.wall);
    // Apple works in whole milliseconds and leaves out anything smaller.
    let milliseconds = (moment.wall * MILLISECONDS_PER_SECOND as f64).floor() as i64;
    date.nanosecond = milliseconds.rem_euclid(MILLISECONDS_PER_SECOND) * NANOSECONDS_PER_MILLISECOND;
    let weekday = weekday_of(date.days);
    let mut output = String::new();
    for token in tokens(pattern) {
        let (letter, width) = match token {
            Token::Text(text) => {
                output.push_str(&text);
                continue;
            }
            Token::Field(letter, width) => (letter, width),
        };
        let text = match letter {
            'G' => era_name(moment.kind, date.era, width),
            'y' if width == 2 => pad(date.year.rem_euclid(100), 2),
            'y' => pad(date.year, width),
            'Y' => {
                let year = week_of_year(date.days, moment.first_weekday, moment.min_days).1
                    + (date.year - date.gregorian_year);
                if width == 2 {
                    pad(year.rem_euclid(100), 2)
                } else {
                    pad(year, width)
                }
            }
            'u' | 'r' => pad(date.gregorian_year, width),
            'Q' | 'q' => {
                let quarter = (date.month - 1) / 3 + 1;
                match width {
                    1 | 2 => pad(quarter, width),
                    3 => format!("Q{quarter}"),
                    _ => format!("{} quarter", ["1st", "2nd", "3rd", "4th"][(quarter - 1) as usize]),
                }
            }
            'M' | 'L' => match width {
                1 | 2 => pad(date.month, width),
                _ => month_name(moment.kind, date.month, width),
            },
            'd' => pad(date.day, width),
            'D' => pad(date.days - days_from_civil(date.gregorian_year, 1, 1) + 1, width),
            'F' => pad((date.day - 1) / 7 + 1, width),
            'g' => pad(date.days + JULIAN_UNIX_EPOCH, width),
            'w' => pad(week_of_year(date.days, moment.first_weekday, moment.min_days).0, width),
            'W' => pad(week_of_month(&date, moment.first_weekday, moment.min_days), width),
            'E' => weekday_name(weekday, width),
            'e' | 'c' if width <= 2 => pad((weekday - moment.first_weekday).rem_euclid(7) + 1, width),
            'e' | 'c' => weekday_name(weekday, width),
            'b' if date.hour == NOON && date.minute == 0 && date.second == 0 => "noon".into(),
            'a' | 'b' => {
                let half = if date.hour < NOON { &moment.am } else { &moment.pm };
                match width {
                    5 => half.chars().take(1).flat_map(char::to_lowercase).collect(),
                    _ => half.clone(),
                }
            }
            'B' => match date.hour {
                ..NOON => "in the morning",
                NOON..EVENING => "in the afternoon",
                EVENING..NIGHT => "in the evening",
                _ => "at night",
            }
            .into(),
            'h' => pad(if date.hour % 12 == 0 { 12 } else { date.hour % 12 }, width),
            'H' => pad(date.hour, width),
            'K' => pad(date.hour % 12, width),
            'k' => pad(if date.hour == 0 { 24 } else { date.hour }, width),
            'm' => pad(date.minute, width),
            's' => pad(date.second, width),
            'S' => {
                let digits = format!("{:09}", date.nanosecond);
                let mut text: String = digits.chars().take(width).collect();
                while text.len() < width {
                    text.push('0');
                }
                text
            }
            'A' => pad(
                ((date.hour * 60 + date.minute) * 60 + date.second) * 1000 + date.nanosecond / 1_000_000,
                width,
            ),
            'z' | 'v' | 'V' => zone_text(moment, letter, width),
            'Z' => match width {
                1..=3 => iso_offset(moment.offset, false, true),
                4 => gmt_long(moment.offset),
                _ => {
                    if moment.offset == 0 {
                        "Z".into()
                    } else {
                        iso_offset(moment.offset, true, true)
                    }
                }
            },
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
        ('z', ..=3) => zones::letters_at(zone, unix),
        ('z', _) => zones::long_name_at(zone, unix),
        ('v', ..=3) => zones::styled_name_at(zone, unix, SHORT_GENERIC_NAME),
        ('v', _) => zones::styled_name_at(zone, unix, GENERIC_NAME),
        (_, 1 | 2) => zones::name_of(zone),
        _ => {
            let name = zones::name_of(zone);
            match (name.rsplit_once('/'), long) {
                (Some((_, city)), false) => city.replace('_', " "),
                (Some((_, city)), true) => format!("{} Time", city.replace('_', " ")),
                (None, false) => "Unknown City".into(),
                (None, true) => gmt_long(moment.offset),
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
    let index = (month - 1).clamp(0, 11) as usize;
    let full = if kind == Kind::IslamicCivil {
        ISLAMIC_MONTHS[index]
    } else {
        MONTHS[index]
    };
    match width {
        3 if kind == Kind::IslamicCivil => full.to_string(),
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
        Kind::IslamicCivil => ("AH", "Anno Hegirae"),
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
