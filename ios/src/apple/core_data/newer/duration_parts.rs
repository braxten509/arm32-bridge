//! Splits a span of time into years, months, weeks, days, hours, minutes and seconds.
//!
//! Used by `super::durations`. Uses `core_data::{collections, dates}`.
//!
//! Every rule here was measured on Apple's simulator: with no units chosen all of them count, only as many
//! as `maximumUnitCount` are told, and a largest unit that is only just one may go into the next.
//!
//! Main parts, in order: `Span`, counting it, leaving out the smallest units, and `parts_of`.

use super::durations::{Manner, POSITIONAL, UNITS, WEEK_OF_YEAR};
use crate::apple::core_data::collections::raise_named;
use crate::apple::core_data::dates::{time_after, units_between};

/// Where units are in `UNITS`.
const MONTH: usize = 1;
const WEEK: usize = 2;
const DAY: usize = 3;
const HOUR: usize = 4;

/// How many of each unit, by the unit's place in `UNITS`.
type Parts = Vec<(usize, i64)>;

struct Span<'manner> {
    manner: &'manner Manner,
    is_back: bool,
    /// The places of the units that are told, and whether weeks of the year are counted besides them.
    places: Vec<usize>,
    counts_year_weeks: bool,
}

impl Span<'_> {
    /// Counts the units up to `end`, in seconds since 2001.
    fn count(&self, end: f64) -> Parts {
        let mut units: Vec<u64> = self.places.iter().map(|&place| UNITS[place].bit as u64).collect();
        if self.counts_year_weeks {
            units.push(WEEK_OF_YEAR as u64);
        }
        let found = units_between(self.manner.calendar, &units, self.manner.start, end);
        let sizes = found.into_iter().map(i64::abs);
        self.places.iter().copied().zip(sizes).collect()
    }

    /// Where the span ends when it is as long as `parts`.
    fn end_of(&self, parts: &Parts) -> f64 {
        let sign = if self.is_back { -1 } else { 1 };
        let amounts: Vec<_> = parts
            .iter()
            .map(|&(place, count)| (UNITS[place].bit as u64, sign * count))
            .collect();
        time_after(self.manner.calendar, &amounts, self.manner.start)
    }

    /// Leaves out the smallest units when there are more than the game wants to be told.
    fn shorten(&mut self, mut parts: Parts) -> Parts {
        let filled: Vec<usize> = (0..parts.len()).filter(|&index| parts[index].1 != 0).collect();
        let most = self.manner.most;
        if most == 0 || filled.len() <= most {
            return parts;
        }
        let last = filled[most - 1];
        let rounds_up = parts
            .get(last + 1)
            .is_some_and(|&(place, count)| count >= half_of(place, parts[last].0));
        parts.truncate(last + 1);
        if rounds_up {
            parts[last].1 += 1;
            // Sixty minutes are an hour, and so on.
            let end = self.end_of(&parts);
            self.places.truncate(last + 1);
            parts = self.count(end);
            let told = parts.iter().rposition(|part| part.1 != 0).unwrap_or(last);
            parts.truncate(told + 1);
        }
        parts
    }
}

/// From how many on a left out unit makes one more of the unit before it.
fn half_of(place: usize, before: usize) -> i64 {
    match place {
        MONTH => 7,
        WEEK => 3,
        DAY if before == WEEK => 4,
        DAY => 15,
        HOUR => 12,
        _ => 30,
    }
}

/// Whether a single larger unit goes into the next one, of which there are `count` besides.
fn collapses_into(place: usize, count: i64) -> bool {
    match place {
        MONTH => (1..=2).contains(&count),
        WEEK => count == 1,
        DAY => false,
        HOUR => count <= 2 || count >= 22,
        _ => count <= 5 || (55..60).contains(&count),
    }
}

/// How many of each told unit `seconds` has, or `None` when no unit is allowed that can be told.
pub(super) fn parts_of(seconds: f64, manner: &Manner) -> Option<Parts> {
    let is_allowed = |place: &usize| manner.allowed == 0 || manner.allowed & UNITS[*place].bit != 0;
    let places: Vec<usize> = (0..UNITS.len()).filter(is_allowed).collect();
    let (first, last) = (*places.first()?, *places.last()?);
    if manner.style == POSITIONAL && last - first + 1 != places.len() {
        raise_named(
            "NSInvalidArgumentException",
            "Specifying positional units with gaps is ambiguous, and therefore unsupported".to_string(),
        );
        return None;
    }
    let mut span = Span {
        manner,
        is_back: seconds < 0.0,
        places,
        counts_year_weeks: manner.allowed & WEEK_OF_YEAR != 0,
    };
    let end = manner.start + seconds;
    let mut parts = span.count(end);
    if manner.collapses {
        let largest = parts.iter().position(|part| part.1 != 0);
        let single = largest.filter(|&index| parts[index].1 == 1);
        let next = single.and_then(|index| parts.get(index + 1));
        if next.is_some_and(|&(place, count)| collapses_into(place, count)) {
            span.places.drain(..=single.unwrap_or(0));
            parts = span.count(end);
        }
    }
    Some(span.shorten(parts))
}
