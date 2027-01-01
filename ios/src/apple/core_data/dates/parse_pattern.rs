//! UTS #35 date-string parsing and wall-clock resolution for `NSDateFormatter`.
//!
//! Used by `super` (re-exporting `Parsed` and `parse_date`), `super::date_formatter`, and unit
//! tests. Uses `super::{calendar_math, component_math, format_pattern}` and `super::UNDEFINED`.
//!
//! Main parts, in order: zone abbreviation table, `Parsed` struct, public `parse_date`, internal
//! `default_two_digit_start` and `wall_from_parsed`, and private token-reading helpers.

use super::calendar_math::{cal_date, cal_wall, cal_wall_checked, split_wall, Kind};
use super::component_math::{
    components_of, wall_from_components_checked, DAY, ERA, HOUR, MINUTE, MONTH, NANOSECOND, SECOND, SLOTS, WEEKDAY,
    WEEK_OF_YEAR, YEAR, YEAR_FOR_WEEK,
};
use super::format_pattern::{tokens, Token};
use super::parse_candidates::{
    am_pm_candidates, day_period_candidates, era_candidates, month_candidates, quarter_candidates, read_zone_localized,
    weekday_candidates, ZoneMatch,
};
use super::UNDEFINED;
use crate::apple::core_data::language_data;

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
    /// IANA zone identifier parsed from `VV` or an exemplar city (`VVV`).
    pub zone_id: Option<String>,
    /// CLDR metazone identifier parsed from a generic zone name (`v`/`vvvv`).
    pub generic_metazone: Option<String>,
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

/// Parses `text` according to UTS #35 `pattern` in English, returning `None` on mismatch.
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
    parse_date_localized(
        pattern,
        text,
        kind,
        "en_US_POSIX",
        "gregorian",
        am,
        pm,
        first_weekday,
        start_year,
    )
}

/// Parses `text` according to UTS #35 `pattern` using `locale_id` and `calendar_name` symbols.
#[allow(clippy::too_many_arguments)]
pub(crate) fn parse_date_localized(
    pattern: &str,
    text: &str,
    kind: Kind,
    locale_id: &str,
    calendar_name: &str,
    am: &str,
    pm: &str,
    first_weekday: i64,
    start_year: i64,
) -> Option<Parsed> {
    parse_date_localized_inner(
        pattern,
        text,
        kind,
        locale_id,
        calendar_name,
        am,
        pm,
        first_weekday,
        start_year,
        true,
    )
    .map(|(parsed, _)| parsed)
}

/// Parses a leading prefix of `text` according to UTS #35 `pattern`, returning `(Parsed, utf16_units_used)`.
#[allow(clippy::too_many_arguments)]
pub(crate) fn parse_date_localized_prefix(
    pattern: &str,
    text: &str,
    kind: Kind,
    locale_id: &str,
    calendar_name: &str,
    am: &str,
    pm: &str,
    first_weekday: i64,
    start_year: i64,
) -> Option<(Parsed, usize)> {
    parse_date_localized_inner(
        pattern,
        text,
        kind,
        locale_id,
        calendar_name,
        am,
        pm,
        first_weekday,
        start_year,
        false,
    )
}

#[allow(clippy::too_many_arguments)]
fn parse_date_localized_inner(
    pattern: &str,
    text: &str,
    kind: Kind,
    locale_id: &str,
    calendar_name: &str,
    am: &str,
    pm: &str,
    first_weekday: i64,
    start_year: i64,
    require_full: bool,
) -> Option<(Parsed, usize)> {
    let posix = locale_id.is_empty() || language_data::is_posix_locale(locale_id);
    let input: Vec<char> = text.chars().collect();
    let list = tokens(pattern);
    let needs_symbols = list.iter().any(|token| match token {
        Token::Field(letter, width) => {
            matches!(letter, 'G' | 'E' | 'a' | 'b' | 'B')
                || (matches!(letter, 'M' | 'L' | 'Q' | 'q' | 'e' | 'c') && *width >= 3)
        }
        Token::Text(_) => false,
    });
    let needs_zone = list
        .iter()
        .any(|token| matches!(token, Token::Field('Z' | 'z' | 'X' | 'x' | 'O' | 'v' | 'V', _)));
    let cal_data =
        (!posix && needs_symbols).then(|| language_data::dates::calendar_date_data(locale_id, calendar_name));
    let tz_data = (!posix && needs_zone).then(|| language_data::names::time_zone_locale_data(locale_id));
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
                    if is_bidi_mark(wanted) {
                        if input.get(position) == Some(&wanted) {
                            position += 1;
                        }
                        continue;
                    }
                    skip_bidi_marks(&input, &mut position);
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
                skip_bidi_marks(&input, &mut position);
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
                    let negative = matches!(letter, 'y' | 'u')
                        && input
                            .get(position)
                            .is_some_and(|&character| character == '-' || character == '\u{2212}');
                    if negative {
                        position += 1;
                    }
                    let (value, digits) = read_digits(&input, &mut position, max_width)?;
                    let value = if negative { value.checked_neg()? } else { value };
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
                                start_year.checked_add(value.checked_sub(start_year)?.rem_euclid(100))?
                            } else {
                                value
                            };
                            if *letter == 'Y' {
                                parsed.year_for_week = Some(year);
                            } else if *letter == 'u' && matches!(kind, Kind::Gregorian | Kind::Iso8601) {
                                // The astronomical year: 0 is 1 BC, -1 is 2 BC.
                                parsed.era = Some(if year > 0 { 1 } else { 0 });
                                parsed.year = Some(if year > 0 { year } else { 1i64.checked_sub(year)? });
                            } else {
                                parsed.year = Some(year);
                            }
                        }
                        'M' | 'L' => parsed.month = Some(value),
                        'd' => parsed.day = Some(value),
                        'D' => parsed.day_of_year = Some(value),
                        'w' => parsed.week = Some(value),
                        'e' | 'c' => {
                            parsed.weekday =
                                Some((value.checked_sub(1)?.checked_add(first_weekday - 1)?).rem_euclid(7) + 1);
                        }
                        'H' | 'k' => parsed.hour = Some(if *letter == 'k' && value == 24 { 0 } else { value }),
                        'h' | 'K' => {
                            parsed.hour = Some(value % 12);
                            parsed.twelve_hour = true;
                        }
                        'm' => parsed.minute = Some(value),
                        's' => parsed.second = Some(value),
                        'S' => {
                            let nano = if digits > 18 {
                                0
                            } else if digits > 9 {
                                value / 10i64.pow(digits as u32 - 9)
                            } else {
                                value.saturating_mul(10i64.pow(9 - digits as u32))
                            };
                            parsed.nanosecond = Some(nano);
                        }
                        _ => {}
                    }
                    continue;
                }
                match letter {
                    'M' | 'L' => {
                        let pairs = month_candidates(cal_data.as_deref(), kind);
                        parsed.month = Some(read_labeled_name(&input, &mut position, &pairs)?);
                    }
                    'E' | 'e' | 'c' => {
                        let pairs = weekday_candidates(cal_data.as_deref());
                        parsed.weekday = Some(read_labeled_name(&input, &mut position, &pairs)?);
                    }
                    'a' => {
                        let pairs = am_pm_candidates(cal_data.as_deref(), am, pm);
                        parsed.pm = Some(read_labeled_name(&input, &mut position, &pairs)? == 1);
                    }
                    'b' | 'B' => {
                        let pairs = day_period_candidates(cal_data.as_deref(), am, pm);
                        let period_id = read_labeled_name(&input, &mut position, &pairs)?;
                        if matches!(period_id, 1 | 3 | 6 | 7 | 8 | 9) {
                            parsed.pm = Some(true);
                        } else if matches!(period_id, 0 | 2 | 4 | 5) {
                            parsed.pm = Some(false);
                        }
                    }
                    'G' => {
                        let pairs = era_candidates(cal_data.as_deref(), kind);
                        parsed.era = Some(read_labeled_name(&input, &mut position, &pairs)?);
                    }
                    'Z' | 'z' | 'X' | 'x' | 'O' | 'v' | 'V' => {
                        match read_zone_localized(&input, &mut position, *letter, width, tz_data.as_deref())? {
                            ZoneMatch::FixedOffset(offset) => parsed.offset = Some(offset),
                            ZoneMatch::IanaZone(zone_id) => parsed.zone_id = Some(zone_id),
                            ZoneMatch::GenericMetazone(metazone) => parsed.generic_metazone = Some(metazone),
                        }
                    }
                    'Q' | 'q' => {
                        let pairs = quarter_candidates(cal_data.as_deref());
                        if read_labeled_name(&input, &mut position, &pairs).is_none() {
                            while position < input.len() && !input[position].is_whitespace() {
                                position += 1;
                            }
                        }
                    }
                    _ => return None,
                }
            }
        }
    }
    skip_bidi_marks(&input, &mut position);
    if require_full && position != input.len() {
        return None;
    }
    if parsed.twelve_hour && parsed.pm == Some(true) {
        parsed.hour = parsed.hour.map(|hour| hour + 12);
    }
    let consumed_utf16: usize = input[..position].iter().map(|character| character.len_utf16()).sum();
    Some((parsed, consumed_utf16))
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
pub(crate) fn wall_from_parsed(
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
    if parsed.hour.is_some_and(|value| !(0..24).contains(&value))
        || parsed.minute.is_some_and(|value| !(0..60).contains(&value))
        || parsed.second.is_some_and(|value| !(0..60).contains(&value))
    {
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
    let build = |shift: i64| -> Option<f64> {
        let year = match named_year {
            Some(year) => year.checked_add(shift)?,
            None => base[YEAR],
        };
        if no_date && (parsed.week.is_some() || parsed.year_for_week.is_some()) {
            let mut values = [UNDEFINED; SLOTS];
            values[ERA] = era;
            values[YEAR_FOR_WEEK] = match parsed.year_for_week {
                Some(week_year) => week_year.checked_add(shift)?,
                None => year,
            };
            values[WEEK_OF_YEAR] = parsed.week.unwrap_or(1);
            values[WEEKDAY] = parsed.weekday.unwrap_or(first_weekday);
            values[HOUR] = hour;
            values[MINUTE] = minute;
            values[SECOND] = second;
            values[NANOSECOND] = nanosecond;
            return wall_from_components_checked(kind, &values, false, first_weekday, min_days, era);
        }
        if no_date {
            if let Some(day) = parsed.day_of_year {
                return cal_wall_checked(kind, era, year, 1, day, hour, minute, second, nanosecond);
            }
        }
        cal_wall_checked(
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
    let mut wall = build(0)?;
    if parsed.two_digit_year && wall < two_digit_start {
        shift = 100;
        wall = build(shift)?;
    }
    if !lenient {
        let got = components_of(kind, wall, first_weekday, min_days);
        let date = cal_date(kind, wall);
        // The day of the calendar's own year.
        let year_start = split_wall(cal_wall_checked(kind, date.era, date.year, 1, 1, 0, 0, 0, 0)?).0;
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

pub(super) fn is_bidi_mark(character: char) -> bool {
    matches!(character, '\u{200E}' | '\u{200F}' | '\u{061C}')
}

pub(super) fn skip_bidi_marks(input: &[char], position: &mut usize) {
    while *position < input.len() && is_bidi_mark(input[*position]) {
        *position += 1;
    }
}

/// Reads the longest case-insensitive match from labeled `(name, value)` pairs.
pub(super) fn read_labeled_name(input: &[char], position: &mut usize, candidates: &[(String, i64)]) -> Option<i64> {
    let mut best: Option<(i64, usize)> = None;
    for (name, value) in candidates {
        let name_chars: Vec<char> = name.chars().collect();
        if name_chars.is_empty() || *position + name_chars.len() > input.len() {
            continue;
        }
        let matches = input[*position..*position + name_chars.len()]
            .iter()
            .zip(&name_chars)
            .all(|(input_char, name_char)| {
                (input_char.is_whitespace() && name_char.is_whitespace())
                    || input_char.to_lowercase().eq(name_char.to_lowercase())
            });
        if matches && best.map(|(_, length)| name_chars.len() > length).unwrap_or(true) {
            best = Some((*value, name_chars.len()));
        }
    }
    let (value, length) = best?;
    *position += length;
    Some(value)
}

pub(super) fn read_digits(input: &[char], position: &mut usize, max_width: usize) -> Option<(i64, usize)> {
    let start = *position;
    let mut value = 0i64;
    while *position < input.len() && *position - start < max_width {
        let Some(digit) = language_data::numbers::unicode_digit_to_ascii(input[*position]) else {
            break;
        };
        value = value.checked_mul(10)?.checked_add(i64::from(digit as u8 - b'0'))?;
        *position += 1;
    }
    if *position == start {
        return None;
    }
    Some((value, *position - start))
}
