//! UTS #35 date-string parsing and wall-clock resolution for `NSDateFormatter`.
//!
//! Used by `super` (re-exporting `Parsed` and `parse_date`), `super::date_formatter`, and unit
//! tests. Uses `super::{calendar_math, component_math, format_pattern}` and `super::UNDEFINED`.
//!
//! Main parts, in order: zone abbreviation table, `Parsed` struct, public `parse_date`, internal
//! `default_two_digit_start` and `wall_from_parsed`, and private token-reading helpers.

use super::calendar_math::{cal_date, cal_wall, split_wall, Kind, JAPANESE_ERAS, SECONDS_PER_HOUR, SECONDS_PER_MINUTE};
use super::component_math::{
    components_of, wall_from_components, DAY, ERA, HOUR, MINUTE, MONTH, NANOSECOND, SECOND, SLOTS, WEEKDAY,
    WEEK_OF_YEAR, YEAR, YEAR_FOR_WEEK,
};
use super::format_pattern::{era_name, month_name, tokens, weekday_name, Token};
use super::UNDEFINED;

const ZONE_ABBREVIATIONS: [(&str, i64); 14] = [
    ("UTC", 0),
    ("GMT", 0),
    ("UT", 0),
    ("Z", 0),
    ("EST", -5),
    ("EDT", -4),
    ("CST", -6),
    ("CDT", -5),
    ("MST", -7),
    ("MDT", -6),
    ("PST", -8),
    ("PDT", -7),
    ("BST", 1),
    ("CET", 1),
];

/// Parsed date and time fields produced by [`parse_date`].
#[derive(Default, Debug, PartialEq)]
pub struct Parsed {
    pub era: Option<i64>,
    pub year: Option<i64>,
    pub month: Option<i64>,
    pub day: Option<i64>,
    pub hour: Option<i64>,
    pub minute: Option<i64>,
    pub second: Option<i64>,
    pub nanosecond: Option<i64>,
    /// `Some(true)` for PM.
    pub pm: Option<bool>,
    pub twelve_hour: bool,
    pub offset: Option<i64>,
    /// `Y`: the year its weeks belong to.
    pub year_for_week: Option<i64>,
    /// `w`: week of the year.
    pub week: Option<i64>,
    /// `E`, `e`, `c`: `1 = Sunday` through `7 = Saturday`.
    pub weekday: Option<i64>,
    /// `D`: day of the year.
    pub day_of_year: Option<i64>,
    /// Whether the year came from a two-digit field mapped relative to `twoDigitStartDate`.
    pub two_digit_year: bool,
    /// Whether any parsed field exceeded its valid range (rejected when non-lenient).
    pub out_of_range: bool,
}

/// Parses `text` according to UTS #35 `pattern`, returning `None` if the full string does not match.
///
/// Two-digit years land in the century beginning at `start_year`, and numeric `e`/`c` weekday
/// fields count from `first_weekday`.
#[allow(clippy::too_many_arguments)]
pub fn parse_date(
    pattern: &str,
    text: &str,
    kind: Kind,
    am: &str,
    pm: &str,
    first_weekday: i64,
    start_year: i64,
) -> Option<Parsed> {
    let input: Vec<char> = text.chars().collect();
    let list = tokens(pattern);
    // Apple passes over spaces before the date.
    let mut position = if pattern.starts_with(char::is_whitespace) {
        0
    } else {
        input.iter().take_while(|character| character.is_whitespace()).count()
    };
    let mut parsed = Parsed::default();
    for (index, token) in list.iter().enumerate() {
        match token {
            Token::Text(literal) => {
                for wanted in literal.chars() {
                    if wanted.is_whitespace() {
                        if position >= input.len() || !input[position].is_whitespace() {
                            return None;
                        }
                        while position < input.len() && input[position].is_whitespace() {
                            position += 1;
                        }
                    } else {
                        let got = *input.get(position)?;
                        // A dash may stand where the pattern has a slash.
                        let same = got.to_lowercase().eq(wanted.to_lowercase()) || (wanted, got) == ('/', '-');
                        if !same {
                            return None;
                        }
                        position += 1;
                    }
                }
            }
            Token::Field(letter, width) => {
                let width = *width;
                let adjacent = list.get(index + 1).map(is_numeric_field).unwrap_or(false);
                if is_numeric_field(token) {
                    let max_width = if !adjacent {
                        usize::MAX
                    } else if matches!(letter, 'y' | 'Y' | 'u') && width != 2 {
                        4
                    } else {
                        width
                    };
                    let negative = matches!(letter, 'y' | 'u') && input.get(position) == Some(&'-');
                    if negative {
                        position += 1;
                    }
                    let (value, digits) = read_digits(&input, &mut position, max_width)?;
                    let value = if negative { -value } else { value };
                    let mut check = |range: std::ops::RangeInclusive<i64>| {
                        if !range.contains(&value) {
                            parsed.out_of_range = true;
                        }
                    };
                    match letter {
                        'h' => check(1..=12),
                        'K' => check(0..=11),
                        'k' => check(1..=24),
                        'e' | 'c' => check(1..=7),
                        'w' => check(1..=53),
                        'D' => check(1..=366),
                        _ => {}
                    }
                    match letter {
                        'y' | 'Y' | 'u' => {
                            let year = if width == 2 && digits == 2 && *letter != 'u' {
                                parsed.two_digit_year = true;
                                start_year + (value - start_year).rem_euclid(100)
                            } else {
                                value
                            };
                            if *letter == 'Y' {
                                parsed.year_for_week = Some(year);
                            } else if *letter == 'u' && matches!(kind, Kind::Gregorian | Kind::Iso8601 | Kind::Other) {
                                // The astronomical year: 0 is 1 BC, -1 is 2 BC.
                                parsed.era = Some(if year > 0 { 1 } else { 0 });
                                parsed.year = Some(if year > 0 { year } else { 1 - year });
                            } else {
                                parsed.year = Some(year);
                            }
                        }
                        'M' | 'L' => parsed.month = Some(value),
                        'd' => parsed.day = Some(value),
                        'D' => parsed.day_of_year = Some(value),
                        'w' => parsed.week = Some(value),
                        'e' | 'c' => parsed.weekday = Some((value - 1 + first_weekday - 1).rem_euclid(7) + 1),
                        'H' | 'k' => parsed.hour = Some(if *letter == 'k' && value == 24 { 0 } else { value }),
                        'h' | 'K' => {
                            parsed.hour = Some(value % 12);
                            parsed.twelve_hour = true;
                        }
                        'm' => parsed.minute = Some(value),
                        's' => parsed.second = Some(value),
                        'S' => {
                            let scale = 10i64.pow(9u32.saturating_sub(digits as u32));
                            parsed.nanosecond = Some(if digits > 9 {
                                value / 10i64.pow(digits as u32 - 9)
                            } else {
                                value * scale
                            });
                        }
                        _ => {}
                    }
                    continue;
                }
                match letter {
                    'M' | 'L' => {
                        let mut names: Vec<String> = (1..=12).map(|month| month_name(kind, month, 4)).collect();
                        names.extend((1..=12).map(|month| month_name(kind, month, 3)));
                        parsed.month = Some(read_name(&input, &mut position, &names)? as i64 % 12 + 1);
                    }
                    'E' | 'e' | 'c' => {
                        let mut names: Vec<String> = (1..=7).map(|weekday| weekday_name(weekday, 4)).collect();
                        names.extend((1..=7).map(|weekday| weekday_name(weekday, 3)));
                        parsed.weekday = Some(read_name(&input, &mut position, &names)? as i64 % 7 + 1);
                    }
                    'a' => {
                        let names = [am.to_string(), pm.to_string(), "a.m.".into(), "p.m.".into()];
                        parsed.pm = Some(read_name(&input, &mut position, &names)? % 2 == 1);
                    }
                    'G' => {
                        let eras: Vec<i64> = match kind {
                            Kind::Japanese => JAPANESE_ERAS.iter().map(|entry| entry.3).collect(),
                            _ => vec![0, 1],
                        };
                        let mut names: Vec<String> = eras.iter().map(|&era| era_name(kind, era, 4)).collect();
                        names.extend(eras.iter().map(|&era| era_name(kind, era, 3)));
                        parsed.era = Some(eras[read_name(&input, &mut position, &names)? % eras.len()]);
                    }
                    'Z' | 'z' | 'X' | 'x' | 'O' | 'v' | 'V' => parsed.offset = Some(read_zone(&input, &mut position)?),
                    'Q' | 'q' => {
                        // "Q1" or "1st quarter": read and ignore.
                        while position < input.len() && !input[position].is_whitespace() {
                            position += 1;
                        }
                    }
                    _ => return None,
                }
            }
        }
    }
    if position != input.len() {
        return None;
    }
    if parsed.twelve_hour && parsed.pm == Some(true) {
        parsed.hour = parsed.hour.map(|hour| hour + 12);
    }
    Some(parsed)
}

/// Returns the default `twoDigitStartDate` wall time (`1949-12-31 00:00:00`).
pub(super) fn default_two_digit_start() -> f64 {
    cal_wall(Kind::Gregorian, 1, 1949, 12, 31, 0, 0, 0, 0)
}

/// Resolves parsed fields into a wall-clock timestamp, validating strict dates when not lenient.
///
/// Missing fields default to `base` (or midnight when `keep_time` is `false`). Day-of-year (`D`)
/// and week dates (`Y`, `w`, `e`) take effect when neither month nor day was given.
#[allow(clippy::too_many_arguments)]
pub(super) fn wall_from_parsed(
    parsed: &Parsed,
    kind: Kind,
    first_weekday: i64,
    min_days: i64,
    base: &[i64; SLOTS],
    keep_time: bool,
    lenient: bool,
    two_digit_start: f64,
) -> Option<f64> {
    if !lenient && parsed.out_of_range {
        return None;
    }
    let time = |field: Option<i64>, slot: usize| field.unwrap_or(if keep_time { base[slot] } else { 0 });
    let (hour, minute, second, nanosecond) = (
        time(parsed.hour, HOUR),
        time(parsed.minute, MINUTE),
        time(parsed.second, SECOND),
        parsed.nanosecond.unwrap_or(0),
    );
    let era = parsed.era.unwrap_or(base[ERA]);
    let no_date = parsed.month.is_none() && parsed.day.is_none();
    // With a month or day, a week-based year (YYYY) names the year too.
    let named_year = if no_date {
        parsed.year
    } else {
        parsed.year.or(parsed.year_for_week)
    };
    let build = |shift: i64| -> f64 {
        let year = named_year.map(|year| year + shift).unwrap_or(base[YEAR]);
        if no_date && (parsed.week.is_some() || parsed.year_for_week.is_some()) {
            let mut values = [UNDEFINED; SLOTS];
            values[ERA] = era;
            values[YEAR_FOR_WEEK] = parsed.year_for_week.map(|year| year + shift).unwrap_or(year);
            values[WEEK_OF_YEAR] = parsed.week.unwrap_or(1);
            values[WEEKDAY] = parsed.weekday.unwrap_or(first_weekday);
            values[HOUR] = hour;
            values[MINUTE] = minute;
            values[SECOND] = second;
            values[NANOSECOND] = nanosecond;
            return wall_from_components(kind, &values, first_weekday, min_days, era);
        }
        if no_date {
            if let Some(day) = parsed.day_of_year {
                return cal_wall(kind, era, year, 1, day, hour, minute, second, nanosecond);
            }
        }
        cal_wall(
            kind,
            era,
            year,
            parsed.month.unwrap_or(base[MONTH]),
            parsed.day.unwrap_or(base[DAY]),
            hour,
            minute,
            second,
            nanosecond,
        )
    };
    let mut shift = 0;
    let mut wall = build(0);
    if parsed.two_digit_year && wall < two_digit_start {
        shift = 100;
        wall = build(shift);
    }
    if !lenient {
        let got = components_of(kind, wall, first_weekday, min_days);
        let date = cal_date(kind, wall);
        // The day of the calendar's own year.
        let year_start = split_wall(cal_wall(kind, date.era, date.year, 1, 1, 0, 0, 0, 0)).0;
        let fields = [
            (named_year.map(|year| year + shift), date.year),
            (parsed.month, date.month),
            (parsed.day, date.day),
            (parsed.hour, date.hour),
            (parsed.minute, date.minute),
            (parsed.second, date.second),
            (
                if no_date { parsed.day_of_year } else { None },
                date.days - year_start + 1,
            ),
            (if no_date { parsed.week } else { None }, got[WEEK_OF_YEAR]),
            (
                if no_date {
                    parsed.year_for_week.map(|year| year + shift)
                } else {
                    None
                },
                got[YEAR_FOR_WEEK],
            ),
        ];
        if fields
            .iter()
            .any(|(given, real)| given.is_some_and(|given_value| given_value != *real))
        {
            return None;
        }
    }
    Some(wall)
}

fn is_numeric_field(token: &Token) -> bool {
    match token {
        Token::Field(letter, width) => match letter {
            'y' | 'Y' | 'u' | 'd' | 'D' | 'F' | 'H' | 'h' | 'K' | 'k' | 'm' | 's' | 'S' | 'w' | 'W' | 'A' | 'g' => true,
            'M' | 'L' | 'Q' | 'q' | 'e' | 'c' => *width <= 2,
            _ => false,
        },
        Token::Text(_) => false,
    }
}

/// Reads the longest case-insensitive match from `names` starting at `*position`.
fn read_name(input: &[char], position: &mut usize, names: &[String]) -> Option<usize> {
    let mut best: Option<(usize, usize)> = None;
    for (index, name) in names.iter().enumerate() {
        let name: Vec<char> = name.chars().collect();
        if name.is_empty() || *position + name.len() > input.len() {
            continue;
        }
        let matches = input[*position..*position + name.len()]
            .iter()
            .zip(&name)
            .all(|(input_char, name_char)| input_char.to_lowercase().eq(name_char.to_lowercase()));
        if matches && best.map(|(_, length)| name.len() > length).unwrap_or(true) {
            best = Some((index, name.len()));
        }
    }
    let (index, length) = best?;
    *position += length;
    Some(index)
}

fn read_digits(input: &[char], position: &mut usize, max_width: usize) -> Option<(i64, usize)> {
    let start = *position;
    while *position < input.len() && *position - start < max_width && input[*position].is_ascii_digit() {
        *position += 1;
    }
    if *position == start {
        return None;
    }
    let text: String = input[start..*position].iter().collect();
    Some((text.parse().ok()?, *position - start))
}

/// Parses an offset or zone abbreviation (`+05:30`, `+0530`, `Z`, `GMT+5`, `UTC-08:00`, `PST`).
fn read_zone(input: &[char], position: &mut usize) -> Option<i64> {
    let rest: String = input[*position..].iter().collect();
    for prefix in ["GMT", "UTC", "UT"] {
        if rest.starts_with(prefix) {
            *position += prefix.len();
            if *position < input.len() && (input[*position] == '+' || input[*position] == '-') {
                return read_signed_offset(input, position);
            }
            return Some(0);
        }
    }
    if *position < input.len() && (input[*position] == '+' || input[*position] == '-') {
        return read_signed_offset(input, position);
    }
    let names: Vec<String> = ZONE_ABBREVIATIONS.iter().map(|(name, _)| name.to_string()).collect();
    let index = read_name(input, position, &names)?;
    Some(ZONE_ABBREVIATIONS[index].1 * SECONDS_PER_HOUR)
}

fn read_signed_offset(input: &[char], position: &mut usize) -> Option<i64> {
    let sign = if input[*position] == '-' { -1 } else { 1 };
    *position += 1;
    let (first, digits) = read_digits(input, position, 4)?;
    let (hours, mut minutes) = match digits {
        1 | 2 => (first, 0),
        3 => (first / 100, first % 100),
        _ => (first / 100, first % 100),
    };
    if digits <= 2 && *position < input.len() && input[*position] == ':' {
        *position += 1;
        minutes = read_digits(input, position, 2)?.0;
    }
    Some(sign * (hours * SECONDS_PER_HOUR + minutes * SECONDS_PER_MINUTE))
}
