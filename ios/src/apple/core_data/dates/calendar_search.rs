//! Finding the next or previous date that has the wanted year, day, weekday, hour and so on.
//!
//! Used by `super::calendar_queries` for `nextDateAfterDate:` and its relatives. Uses
//! `super::{calendar_math, component_math, time_zone}`. Everything here is plain numbers, with
//! times in seconds since 1970.
//!
//! The largest wanted unit sets the period that is searched: a wanted day is looked for once in
//! every month, a wanted hour once in every day. Units that are not wanted take their first value.
//!
//! Main parts, in order: the options, `Search` with `next`, days, times of day, and clock changes.

use super::calendar_math::{
    add_months, cal_date, cal_wall, split_wall, wall_of, week_of_year, week_one_start, weekday_of, Kind,
    NANOS_PER_SECOND, SECONDS_PER_DAY, SECONDS_PER_HOUR, SECONDS_PER_MINUTE,
};
use super::component_math::{
    components_of, DAY, ERA, HOUR, MINUTE, MONTH, NANOSECOND, QUARTER, SECOND, SLOTS, WEEK, WEEKDAY, WEEKDAY_ORDINAL,
    WEEK_OF_MONTH, WEEK_OF_YEAR, YEAR, YEAR_FOR_WEEK,
};
use super::time_zone::resolve_wall;
use super::UNDEFINED;

// NSCalendarOptions bits.
const MATCH_STRICTLY: u64 = 1 << 1;
pub(super) const SEARCH_BACKWARDS: u64 = 1 << 2;
const MATCH_PREVIOUS_KEEPING_TIME: u64 = 1 << 8;
const MATCH_NEXT_KEEPING_TIME: u64 = 1 << 9;
pub(super) const MATCH_NEXT_TIME: u64 = 1 << 10;
const MATCH_LAST: u64 = 1 << 13;

const MONTHS_PER_YEAR: i64 = 12;
const DAYS_PER_WEEK: i64 = 7;
/// How many years a date without a wanted year is looked for: no weekday and day pair is rarer.
const YEARS_SEARCHED: i64 = 100;
/// Seconds: a time this close to the wanted one is that time.
const SAME_MOMENT: f64 = 1e-6;
/// How far a wanted year may lie from the start.
const FARTHEST_YEAR: i64 = 10_000;
/// The least and greatest value of each unit that can match.
const LIMITS: [(usize, i64, i64); 11] = [
    (MONTH, 1, 13),
    (DAY, 1, 31),
    (HOUR, 0, 23),
    (MINUTE, 0, 59),
    (SECOND, 0, 59),
    (NANOSECOND, 0, NANOS_PER_SECOND - 1),
    (WEEKDAY, 1, 7),
    (WEEKDAY_ORDINAL, 1, 5),
    (QUARTER, 1, 4),
    (WEEK_OF_MONTH, 0, 6),
    (WEEK_OF_YEAR, 1, 53),
];
const DATE_SLOTS: [usize; 11] = [
    ERA,
    YEAR,
    MONTH,
    DAY,
    WEEKDAY,
    WEEKDAY_ORDINAL,
    QUARTER,
    WEEK_OF_MONTH,
    WEEK_OF_YEAR,
    YEAR_FOR_WEEK,
    WEEK,
];

/// What is looked for, and the calendar it is looked for in.
pub(super) struct Search<'a> {
    pub(super) kind: Kind,
    pub(super) first_weekday: i64,
    pub(super) min_days: i64,
    /// Seconds east of GMT at a moment.
    pub(super) offset: &'a dyn Fn(f64) -> i64,
    pub(super) wanted: [i64; SLOTS],
    pub(super) options: u64,
    /// The date asked about; units a near match keeps come from it.
    pub(super) start: f64,
}

/// A stretch of time whose matching days are looked at together.
#[derive(Clone, Copy)]
enum Period {
    Year,
    WeekYear,
    Month,
    Week,
    Day,
    /// An hour, a minute or a second, by its length.
    Clock(i64),
}

/// Where to look in a period: day by day, or at the one moment it can have.
enum Days {
    Match(f64, bool),
    Range(i64, i64),
}

impl Search<'_> {
    /// The first match after `from` (before it, when searching backwards), and whether it is exact.
    pub(super) fn next(&self, from: f64) -> Option<(f64, bool)> {
        if !self.can_match() || !from.is_finite() {
            return None;
        }
        let period = self.period()?;
        let backwards = self.options & SEARCH_BACKWARDS != 0;
        let count = match period {
            Period::Year if self.wants(&[YEAR]) => FARTHEST_YEAR,
            Period::WeekYear if self.wants(&[YEAR_FOR_WEEK]) => FARTHEST_YEAR,
            Period::Year | Period::WeekYear => YEARS_SEARCHED,
            _ => YEARS_SEARCHED * MONTHS_PER_YEAR,
        };
        // A year without an era means the era the date is in: going back ends at the year 1.
        let date = cal_date(self.kind, from + (self.offset)(from) as f64);
        let has_two_eras = matches!(self.kind, Kind::Gregorian | Kind::Iso8601);
        let count = if backwards
            && has_two_eras
            && date.era == 1
            && self.wants(&[YEAR, YEAR_FOR_WEEK])
            && !self.wants(&[ERA])
        {
            count.min(date.year)
        } else {
            count
        };
        let passed = |found: f64| if backwards { found < from } else { found > from };
        let from_day = split_wall(from + (self.offset)(from) as f64).0;
        let from_matches_day = self.day_matches(from_day);
        let skip_current_period = backwards && !self.wants(&[HOUR, MINUTE, SECOND, NANOSECOND]) && from_matches_day;
        let first_step = if skip_current_period { 1 } else { -1 };
        let year_with_day_only = self.wants(&[YEAR]) && !self.wants(&[MONTH, QUARTER]) && self.wants(&[DAY]);
        // Going back for a weekday, the period the date is in gives its latest one.
        let latest_weekday = backwards && !from_matches_day && self.wants(&[WEEKDAY, WEEKDAY_ORDINAL]);
        // A near match may lie just past its own period, so the one behind is looked at too.
        (first_step..count).find_map(|step| {
            let offset = if backwards { -step } else { step };
            let (first, end) = match self.days_of(period, from, offset)? {
                Days::Match(found, exact) => return passed(found).then_some((found, exact)),
                Days::Range(first, end) => (first, end),
            };
            if step == 0 && year_with_day_only && from_matches_day {
                return None;
            }
            let found = if step == 0 && (year_with_day_only || latest_weekday) {
                if backwards {
                    (first..end)
                        .rev()
                        .filter(|&day| self.day_matches(day))
                        .find_map(|day| self.at_time(day).filter(|&(found, _)| passed(found)))
                } else {
                    (first..end)
                        .filter(|&day| self.day_matches(day))
                        .find_map(|day| self.at_time(day).filter(|&(found, _)| passed(found)))
                }
            } else {
                // Of several matching days in a period, Apple's calendar only ever finds the first.
                match (first..end).find(|&day| self.day_matches(day)) {
                    Some(day) => self.at_time(day),
                    None => self.near_missing_day(first),
                }
            };
            found.filter(|&(found, _)| passed(found))
        })
    }

    /// The moment a day has the wanted time, by the same rules for skipped and repeated hours.
    pub(super) fn on_day(&self, day: i64) -> Option<(f64, bool)> {
        self.can_match().then(|| self.at_time(day)).flatten()
    }

    fn given(&self, slot: usize) -> Option<i64> {
        Some(self.wanted[slot]).filter(|&value| value != UNDEFINED)
    }

    fn wants(&self, slots: &[usize]) -> bool {
        slots.iter().any(|&slot| self.given(slot).is_some())
    }

    fn can_match(&self) -> bool {
        LIMITS
            .iter()
            .all(|&(slot, least, most)| self.given(slot).is_none_or(|value| (least..=most).contains(&value)))
    }

    fn period(&self) -> Option<Period> {
        Some(if self.wants(&[WEEK_OF_YEAR, YEAR_FOR_WEEK, WEEK]) {
            Period::WeekYear
        } else if self.wants(&[ERA, YEAR, QUARTER, MONTH]) {
            Period::Year
        } else if self.wants(&[WEEK_OF_MONTH, WEEKDAY_ORDINAL, DAY]) {
            Period::Month
        } else if self.wants(&[WEEKDAY]) {
            Period::Week
        } else if self.wants(&[HOUR]) {
            Period::Day
        } else if self.wants(&[MINUTE]) {
            Period::Clock(SECONDS_PER_HOUR)
        } else if self.wants(&[SECOND]) {
            Period::Clock(SECONDS_PER_MINUTE)
        } else if self.wants(&[NANOSECOND]) {
            Period::Clock(1)
        } else {
            return None;
        })
    }

    /// The days of the period `step` periods away from the one `from` is in, or the one match there.
    fn days_of(&self, period: Period, from: f64, step: i64) -> Option<Days> {
        let wall = from + (self.offset)(from) as f64;
        let date = cal_date(self.kind, wall);
        let months_from = |start: f64, length: i64| {
            let first = add_months(self.kind, start, step * length);
            (split_wall(first).0, split_wall(add_months(self.kind, first, length)).0)
        };
        let (first, end) = match period {
            Period::Clock(length) => {
                let into = wall.rem_euclid(length as f64);
                let found = from - into + (step * length) as f64 + self.within_clock_period(length);
                return Some(Days::Match(found, true));
            }
            Period::Day => {
                return self
                    .at_time(date.days + step)
                    .map(|(found, exact)| Days::Match(found, exact))
            }
            Period::Week => {
                let first = date.days - (weekday_of(date.days) - self.first_weekday).rem_euclid(DAYS_PER_WEEK);
                (first + step * DAYS_PER_WEEK, first + (step + 1) * DAYS_PER_WEEK)
            }
            Period::Month => {
                let start = cal_wall(self.kind, date.era, date.year, date.month, 1, 0, 0, 0, 0);
                months_from(start, 1)
            }
            Period::Year => {
                let start = cal_wall(self.kind, date.era, date.year, 1, 1, 0, 0, 0, 0);
                months_from(start, MONTHS_PER_YEAR)
            }
            Period::WeekYear => {
                let year = week_of_year(date.days, self.first_weekday, self.min_days).1 + step;
                let start = |year| week_one_start(year, self.first_weekday, self.min_days);
                (start(year), start(year + 1))
            }
        };
        // Whole years that can't match are passed over at once.
        for (slot, day) in [(YEAR, end - 1), (YEAR_FOR_WEEK, first)] {
            if self
                .given(slot)
                .is_some_and(|value| self.day_parts(day)[slot].abs_diff(value) > 1)
            {
                return None;
            }
        }
        Some(Days::Range(first, end))
    }

    fn day_parts(&self, day: i64) -> [i64; SLOTS] {
        components_of(self.kind, wall_of(day, 0, 0, 0, 0), self.first_weekday, self.min_days)
    }

    fn day_matches(&self, day: i64) -> bool {
        let parts = self.day_parts(day);
        DATE_SLOTS
            .iter()
            .all(|&slot| self.given(slot).is_none_or(|value| value == parts[slot]))
    }

    /// A day the wanted month is too short for (31 April), as the options want it.
    fn near_missing_day(&self, first: i64) -> Option<(f64, bool)> {
        let day = self.given(DAY)?;
        if self.options & MATCH_STRICTLY != 0
            || self.wants(&[
                WEEKDAY,
                WEEKDAY_ORDINAL,
                WEEK_OF_MONTH,
                WEEK_OF_YEAR,
                YEAR_FOR_WEEK,
                WEEK,
            ])
        {
            return None;
        }
        let start = cal_date(self.kind, wall_of(first, 0, 0, 0, 0));
        if self.given(YEAR).is_some_and(|year| year != start.year)
            || self.given(ERA).is_some_and(|era| era != start.era)
        {
            return None;
        }
        let month = match self.given(MONTH) {
            Some(month) => month,
            // The period is the month itself.
            None if !self.wants(&[ERA, YEAR, QUARTER]) => start.month,
            None => return None,
        };
        let month_start = cal_wall(self.kind, start.era, start.year, month, 1, 0, 0, 0, 0);
        let next_month = split_wall(add_months(self.kind, month_start, 1)).0;
        if day <= next_month - split_wall(month_start).0 {
            return None;
        }
        let moment = if self.options & MATCH_NEXT_KEEPING_TIME != 0 {
            self.keeping_time(next_month)
        } else if self.options & MATCH_PREVIOUS_KEEPING_TIME != 0 {
            self.keeping_time(next_month - 1)
        } else {
            self.first_moment(next_month)
        };
        Some((moment, false))
    }

    /// The wanted time on `day`, with the rest of the time of the date asked about.
    fn keeping_time(&self, day: i64) -> f64 {
        let (_, hour, minute, second, nanosecond) = split_wall(self.start + (self.offset)(self.start) as f64);
        let wall = wall_of(
            day,
            self.given(HOUR).unwrap_or(hour),
            self.given(MINUTE).unwrap_or(minute),
            self.given(SECOND).unwrap_or(second),
            self.given(NANOSECOND).unwrap_or(nanosecond),
        );
        resolve_wall(wall, self.offset)
    }

    /// Midnight, or where the clock starts on a day that has none.
    fn first_moment(&self, day: i64) -> f64 {
        let wall = wall_of(day, 0, 0, 0, 0);
        let found = resolve_wall(wall, self.offset);
        if found + (self.offset)(found) as f64 == wall {
            found
        } else {
            self.clock_change(wall)
        }
    }

    /// The wanted part of an hour, a minute or a second, in seconds.
    fn within_clock_period(&self, length: i64) -> f64 {
        let part = |slot: usize| self.given(slot).unwrap_or(0) as f64;
        let minutes = if length == SECONDS_PER_HOUR { part(MINUTE) } else { 0.0 };
        minutes * SECONDS_PER_MINUTE as f64 + part(SECOND) + part(NANOSECOND) / NANOS_PER_SECOND as f64
    }

    /// The wanted time on a day; what is not wanted is zero.
    fn at_time(&self, day: i64) -> Option<(f64, bool)> {
        if !self.wants(&[HOUR, MINUTE, SECOND, NANOSECOND]) {
            return Some((self.first_moment(day), true));
        }
        let part = |slot: usize| self.given(slot).unwrap_or(0);
        let wall = wall_of(day, part(HOUR), part(MINUTE), part(SECOND), part(NANOSECOND));
        let exists = |moment: f64| (moment + (self.offset)(moment) as f64 - wall).abs() < SAME_MOMENT;
        let after_change = wall - (self.offset)(wall + SECONDS_PER_DAY as f64) as f64;
        let first = resolve_wall(wall, self.offset);
        if self.options & MATCH_LAST != 0 && exists(after_change) {
            return Some((after_change.max(first), true));
        }
        if exists(first) {
            return Some((first, true));
        }
        // The clock skipped this time.
        if self.options & MATCH_STRICTLY != 0 {
            None
        } else if self.options & MATCH_NEXT_KEEPING_TIME != 0 {
            Some((first, false))
        } else if self.options & MATCH_PREVIOUS_KEEPING_TIME != 0 {
            Some((after_change, false))
        } else {
            Some((self.clock_change(wall), false))
        }
    }

    /// The moment the clock jumped over `wall`.
    fn clock_change(&self, wall: f64) -> f64 {
        let mut before = wall - (self.offset)(wall + SECONDS_PER_DAY as f64) as f64;
        let mut after = wall - (self.offset)(wall - SECONDS_PER_DAY as f64) as f64;
        let old = (self.offset)(before);
        while after - before > 1.0 {
            let middle = ((before + after) / 2.0).floor();
            // So far away that whole seconds can't be told apart.
            if middle <= before || middle >= after {
                break;
            }
            if (self.offset)(middle) == old {
                before = middle;
            } else {
                after = middle;
            }
        }
        after
    }
}
