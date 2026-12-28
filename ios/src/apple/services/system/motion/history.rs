//! The step counts seen, kept by each game, so that it can ask about a time gone by.
//!
//! Used by `super::phone`. Android counts steps since the phone started and keeps no history; the count at
//! known times does, also across the time the game was closed.
//!
//! A sample says which start of the phone it is of (Android's boot count) and how long after that start it
//! was taken, so that setting the clock neither looks like a restart nor shifts the samples against each
//! other. The file is written whole beside the old one and put in its place, now and then and when counting
//! ends, not with every step.
//!
//! Main parts, in order: a sample, the file, hearing one, and the steps between two times.

use std::io::Write;
use std::sync::{Mutex, MutexGuard};

use crate::apple::core_data::foundation::bundle;
use crate::apple::services::phone_services::News;

/// Seconds from 1970 to 2001.
const TO_2001: f64 = 978_307_200.0;
/// How many samples are kept, and how close together at most.
const MOST: usize = 2000;
const APART: f64 = 300.0;
/// Seconds of counting that may be lost when the app is ended with no warning.
const WRITTEN_EVERY: f64 = 60.0;

/// The count at a time.
#[derive(Clone, Copy)]
struct Sample {
    /// The clock's time, in seconds since 2001.
    time: f64,
    total: i64,
    /// Which start of the phone the count runs from.
    boot: i64,
    /// Seconds after that start.
    up: f64,
}

#[derive(Default)]
struct History {
    samples: Vec<Sample>,
    /// The `up` of the newest sample on disk, and whether there are newer ones.
    written_up: f64,
    is_changed: bool,
}

/// `None` until read, and for as long as the file can't be read: it is then never written over.
static HISTORY: Mutex<Option<History>> = Mutex::new(None);

fn file() -> String {
    format!("{}/Library/Preferences/gamebridge-steps.txt", bundle::home())
}

fn history() -> MutexGuard<'static, Option<History>> {
    let mut history = HISTORY.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if history.is_none() {
        *history = read();
    }
    history
}

fn read() -> Option<History> {
    let text = match std::fs::read_to_string(file()) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(error) => {
            crate::log!("motion: the step counts can't be read: {error}");
            return None;
        }
    };
    let sample = |line: &str| {
        let mut parts = line.split(',');
        Some(Sample {
            time: parts.next()?.parse().ok()?,
            total: parts.next()?.parse().ok()?,
            boot: parts.next()?.parse().ok()?,
            up: parts.next()?.parse().ok()?,
        })
    };
    let samples: Vec<Sample> = text.lines().filter_map(sample).collect();
    Some(History {
        written_up: samples.last().map_or(0.0, |sample| sample.up),
        samples,
        is_changed: false,
    })
}

fn write(history: &mut History) {
    let text: String = history
        .samples
        .iter()
        .map(|sample| format!("{},{},{},{}\n", sample.time, sample.total, sample.boot, sample.up))
        .collect();
    let path = file();
    let part = format!("{path}.part");
    let written = std::fs::File::create(&part)
        .and_then(|mut file| file.write_all(text.as_bytes()).and_then(|()| file.sync_all()))
        .and_then(|()| std::fs::rename(&part, &path));
    match written {
        Ok(()) => {
            history.written_up = history.samples.last().map_or(0.0, |sample| sample.up);
            history.is_changed = false;
        }
        Err(problem) => crate::log!("motion: the step counts can't be kept: {problem}"),
    }
}

/// Puts on disk what is only in memory.
pub(super) fn flush() {
    if let Some(history) = history().as_mut().filter(|history| history.is_changed) {
        write(history);
    }
}

/// News of the count: the total, the clock's time and the time since the phone started (both in
/// milliseconds, the first since 1970), and the boot count.
pub(super) fn heard(news: &News) {
    let word = |place: usize| news.words.get(place).and_then(|word| word.parse::<i64>().ok());
    let (Some(total), Some(time), Some(up), Some(boot)) = (word(0), word(1), word(2), word(3)) else {
        return;
    };
    keep(Sample {
        time: time as f64 / 1000.0 - TO_2001,
        total,
        boot,
        up: up as f64 / 1000.0,
    });
}

fn keep(new: Sample) {
    let mut guard = history();
    let Some(history) = guard.as_mut() else {
        return;
    };
    let list = &mut history.samples;
    // The newest is replaced while it is close to the one before it.
    let close = match list.as_slice() {
        [.., before, last] => last.up - before.up < APART && last.boot == new.boot && before.boot == new.boot,
        _ => false,
    };
    if close {
        list.pop();
    }
    let is_new_start = list.last().is_none_or(|last| last.boot != new.boot);
    list.push(new);
    if list.len() > MOST {
        list.remove(0);
    }
    history.is_changed = true;
    if is_new_start || new.up - history.written_up >= WRITTEN_EVERY {
        write(history);
    }
}

/// The newest count, 0 before any.
pub(super) fn latest() -> i64 {
    history()
        .as_ref()
        .and_then(|history| history.samples.last())
        .map_or(0, |sample| sample.total)
}

/// Steps between two times, as far as the counts seen can tell.
pub(super) fn between(from: f64, to: f64) -> i64 {
    let guard = history();
    let list = guard.as_ref().map_or(&[][..], |history| &history.samples[..]);
    let mut steps = 0;
    // One start of the phone after another.
    for run in list.chunk_by(|one, other| one.boot == other.boot) {
        let Some(newest) = run.last() else {
            continue;
        };
        // Each sample's time by the clock as it is at the newest one.
        let at = |sample: &Sample| newest.time - (newest.up - sample.up);
        let Some(end) = run.iter().rev().find(|sample| (from..=to).contains(&at(sample))) else {
            continue;
        };
        let base = if newest.time - newest.up >= from {
            // The phone started inside the span: all it counted is of the span.
            0
        } else {
            let before = run.iter().rev().find(|sample| at(sample) <= from);
            before.or_else(|| run.first()).map_or(end.total, |sample| sample.total)
        };
        steps += (end.total - base).max(0);
    }
    steps
}
