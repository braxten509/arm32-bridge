//! Which of a player's scores a leaderboard shows, and how a score is written.
//!
//! Used by `super::{leaderboards, pages}`. Uses `super::bundled` for a board's order, format and rounds,
//! `super::store` for the scores, and `NSNumberFormatter`.
//!
//! A board nothing describes ranks the higher score first. There is only this phone's player, so the
//! player with a score is first of one.
//!
//! Main parts, in order: the time scopes, `round`, `shown`, and `formatted`.

use super::bundled::{Board, Recurrence};
use super::store::Score;
use crate::apple_objects::runtime;

/// `GKLeaderboardTimeScope`.
pub(super) const TODAY: isize = 0;
pub(super) const WEEK: isize = 1;
pub(super) const ALL_TIME: isize = 2;

const DAY_SECONDS: f64 = 86_400.0;
/// `NSNumberFormatterDecimalStyle`.
const DECIMAL_STYLE: usize = 1;

/// The beginning of the round a recurring board is in at `now`, or of the one so many rounds earlier.
pub(super) fn round(recurrence: Recurrence, now: f64, earlier: i64) -> f64 {
    let passed = ((now - recurrence.start) / recurrence.every).floor().max(0.0);
    recurrence.start + (passed - earlier as f64) * recurrence.every
}

/// The score a board shows for a time scope: the best one in it, or on some boards the last.
///
/// A recurring board takes only scores of the round that began at `of_round`.
pub(super) fn shown(
    scores: &[Score],
    board: Option<&Board>,
    scope: isize,
    now: f64,
    of_round: Option<f64>,
) -> Option<Score> {
    let since = match scope {
        TODAY => now - DAY_SECONDS,
        WEEK => now - 7.0 * DAY_SECONDS,
        _ => f64::MIN,
    };
    let duration = board.and_then(|board| board.recurrence).map(|rounds| rounds.duration);
    let counts = |score: &&Score| {
        let in_round = of_round
            .zip(duration)
            .is_none_or(|(start, duration)| score.date >= start && score.date < start + duration);
        score.date >= since && in_round
    };
    let mut counted = scores.iter().filter(counts).copied();
    if board.is_some_and(|board| board.latest) {
        return counted.next_back();
    }
    let ascending = board.is_some_and(|board| board.ascending);
    let first = counted.next()?;
    // Of two equal ones the earlier stays.
    Some(counted.fold(first, |best, score| {
        let better = if ascending {
            score.value < best.value
        } else {
            score.value > best.value
        };
        if better {
            score
        } else {
            best
        }
    }))
}

/// A number with so many places after the point, written as the player's region writes it.
fn decimal(value: i64, places: u32) -> String {
    let scale = 10i64.pow(places);
    let whole = runtime::send(
        runtime::class_named("NSNumber"),
        "numberWithLongLong:",
        &[(value / scale) as usize],
    );
    let written = runtime::send(
        runtime::class_named("NSNumberFormatter"),
        "localizedStringFromNumber:numberStyle:",
        &[whole, DECIMAL_STYLE],
    );
    let mut written = super::words(written);
    if value < 0 && value / scale == 0 {
        written.insert(0, '-');
    }
    if places > 0 {
        let width = places as usize;
        written.push_str(&format!(".{:0width$}", (value % scale).unsigned_abs()));
    }
    written
}

/// Hours, minutes and seconds, leaving out what is zero in front.
fn time(seconds: u64) -> String {
    let (hours, minutes, seconds) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    if hours > 0 {
        format!("{hours}:{minutes:02}:{seconds:02}")
    } else {
        format!("{minutes}:{seconds:02}")
    }
}

/// A score as its board writes it. Sends messages, so no lock may be held.
pub(super) fn formatted(board: Option<&Board>, value: i64) -> String {
    let format = board.map_or("", |board| board.format.as_str());
    let sign = if value < 0 { "-" } else { "" };
    let size = value.unsigned_abs();
    let money = |symbol: &str| {
        let places = if format.ends_with("DECIMAL") { 2 } else { 0 };
        format!("{symbol}{}", decimal(value, places))
    };
    let mut written = match format {
        "DECIMAL_POINT_1_PLACE" => decimal(value, 1),
        "DECIMAL_POINT_2_PLACE" => decimal(value, 2),
        "DECIMAL_POINT_3_PLACE" => decimal(value, 3),
        "ELAPSED_TIME_CENTISECOND" => format!("{sign}{}.{:02}", time(size / 100), size % 100),
        "ELAPSED_TIME_SECOND" => format!("{sign}{}", time(size)),
        "ELAPSED_TIME_MINUTE" => format!("{sign}{}:{:02}", size / 3600, size / 60 % 60),
        _ if format.starts_with("MONEY_POUND") => money("£"),
        _ if format.starts_with("MONEY_DOLLAR") => money("$"),
        _ if format.starts_with("MONEY_EURO") => money("€"),
        _ if format.starts_with("MONEY_FRANC") => money("CHF "),
        _ if format.starts_with("MONEY_KRONER") => money("kr "),
        _ if format.starts_with("MONEY_YEN") => money("¥"),
        _ => decimal(value, 0),
    };
    if let Some(board) = board {
        let suffix = if value == 1 && !board.suffix_of_one.is_empty() {
            &board.suffix_of_one
        } else {
            &board.suffix
        };
        written.push_str(suffix);
    }
    written
}
