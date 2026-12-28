//! What the player has done in one game, kept as files in the game's own container.
//!
//! Used by `super::{achievements, leaderboards, saved_games, activities, pages}`. Uses
//! `core_data::plist` for the files' format and `core_data::foundation` for where the container is.
//!
//! Every change is written at once, to a new file that then takes the old one's place. A file that can't
//! be read is set aside as `.damaged`, and its part starts empty.
//!
//! Main parts, in order: the records, `change` and `look`, the folder, reading and writing lists, and
//! the records' own forms in them.

use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

use crate::apple::core_data::foundation;
use crate::apple::core_data::plist::{self, Value};

const FOLDER: &str = "Library/Application Support/gamebridge-game-center";
const ACHIEVEMENTS: &str = "achievements.plist";
const SCORES: &str = "scores.plist";
/// So many scores of one board are kept before old ones that are no record are let go.
const MOST_SCORES: usize = 500;
/// Scores this young are never let go: the time scopes and a recurring board's last round need them.
const KEPT_SECONDS: f64 = 62.0 * 24.0 * 60.0 * 60.0;

/// How far the player is with one achievement.
#[derive(Clone, PartialEq)]
pub(super) struct Progress {
    pub identifier: String,
    pub percent: f64,
    /// When it was last reported, in seconds since 2001.
    pub date: f64,
}

#[derive(Clone, Copy, PartialEq)]
pub(super) struct Score {
    pub value: i64,
    pub context: u64,
    pub date: f64,
}

#[derive(Clone, Default)]
pub(super) struct Record {
    /// In the order they were first reported.
    pub achievements: Vec<Progress>,
    /// Each board's scores, oldest first.
    pub boards: Vec<(String, Vec<Score>)>,
    pub default_board: Option<String>,
}

impl Record {
    pub(super) fn progress(&self, identifier: &str) -> Option<&Progress> {
        self.achievements.iter().find(|known| known.identifier == identifier)
    }

    pub(super) fn scores(&self, board: &str) -> &[Score] {
        let found = self.boards.iter().find(|(name, _)| name == board);
        found.map_or(&[], |(_, scores)| scores)
    }

    /// Takes in a report; how far it is never goes down. Says whether this report completed it.
    pub(super) fn report(&mut self, identifier: &str, percent: f64, date: f64) -> bool {
        let percent = if percent.is_nan() {
            0.0
        } else {
            percent.clamp(0.0, 100.0)
        };
        let place = self
            .achievements
            .iter()
            .position(|known| known.identifier == identifier);
        let place = place.unwrap_or_else(|| {
            self.achievements.push(Progress {
                identifier: identifier.to_string(),
                percent: 0.0,
                date,
            });
            self.achievements.len() - 1
        });
        let known = &mut self.achievements[place];
        let completes = known.percent < 100.0 && percent >= 100.0;
        known.percent = known.percent.max(percent);
        known.date = date;
        completes
    }

    pub(super) fn submit(&mut self, board: &str, score: Score) {
        let place = self.boards.iter().position(|(name, _)| name == board);
        let place = place.unwrap_or_else(|| {
            self.boards.push((board.to_string(), Vec::new()));
            self.boards.len() - 1
        });
        let scores = &mut self.boards[place].1;
        scores.push(score);
        if scores.len() > MOST_SCORES {
            thin(scores, score.date);
        }
    }
}

/// Lets old scores go, but never the highest or the lowest, one of which is the player's record.
fn thin(scores: &mut Vec<Score>, now: f64) {
    let highest = scores.iter().map(|score| score.value).max();
    let lowest = scores.iter().map(|score| score.value).min();
    scores
        .retain(|score| now - score.date < KEPT_SECONDS || Some(score.value) == highest || Some(score.value) == lowest);
    if scores.len() > MOST_SCORES {
        let over = scores.len() - MOST_SCORES;
        let mut left = over;
        scores.retain(|score| {
            let record = Some(score.value) == highest || Some(score.value) == lowest;
            let goes = left > 0 && !record;
            left -= usize::from(goes);
            !goes
        });
    }
}

static RECORD: Mutex<Option<Record>> = Mutex::new(None);

/// Reads the record. Nothing may be sent to an object while `read` runs.
pub(super) fn look<Answer>(read: impl FnOnce(&Record) -> Answer) -> Answer {
    let mut record = RECORD.lock().unwrap_or_else(PoisonError::into_inner);
    read(record.get_or_insert_with(load))
}

/// Changes the record once the change is written; when it can't be, nothing changes. Nothing may be sent
/// to an object while `edit` runs.
pub(super) fn change<Answer>(edit: impl FnOnce(&mut Record) -> Answer) -> io::Result<Answer> {
    let mut record = RECORD.lock().unwrap_or_else(PoisonError::into_inner);
    let record = record.get_or_insert_with(load);
    let mut changed = record.clone();
    let answer = edit(&mut changed);
    if let Err(error) = save(record, &changed) {
        crate::log!("Game Center: can't save: {error}");
        return Err(error);
    }
    *record = changed;
    Ok(answer)
}

pub(super) fn folder() -> PathBuf {
    Path::new(&foundation::home()).join(FOLDER)
}

/// The property list in a file: none if there is no file, or if it can't be read and was set aside.
pub(super) fn read(path: &Path) -> Option<Value> {
    let bytes = std::fs::read(path).ok()?;
    let value = plist::parse(&bytes).filter(|value| matches!(value, Value::Dict(_)));
    if value.is_none() {
        set_aside(path);
    }
    value
}

pub(super) fn set_aside(path: &Path) {
    let mut aside = path.as_os_str().to_owned();
    aside.push(".damaged");
    crate::log!("Game Center: a saved file can't be read; it is kept beside as .damaged");
    let _ = std::fs::rename(path, aside);
}

/// Writes a file so that it holds either all the old bytes or all the new ones.
pub(super) fn replace(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let parent = path.parent().ok_or(io::ErrorKind::InvalidInput)?;
    std::fs::create_dir_all(parent)?;
    let mut unfinished = path.as_os_str().to_owned();
    unfinished.push(".new");
    std::fs::write(&unfinished, bytes)?;
    std::fs::rename(&unfinished, path)
}

fn entries(value: Option<&Value>) -> &[Value] {
    match value {
        Some(Value::Array(entries)) => entries,
        _ => &[],
    }
}

pub(super) fn word(value: Option<&Value>) -> Option<&str> {
    match value {
        Some(Value::String(word)) => Some(word),
        _ => None,
    }
}

pub(super) fn number(value: Option<&Value>) -> f64 {
    match value {
        Some(Value::Real(number) | Value::Date(number)) => *number,
        Some(Value::Integer(number)) => *number as f64,
        Some(Value::Unsigned(number)) => *number as f64,
        _ => 0.0,
    }
}

fn whole(value: Option<&Value>) -> i64 {
    match value {
        Some(Value::Integer(number)) => *number,
        Some(Value::Unsigned(number)) => *number as i64,
        _ => 0,
    }
}

fn load() -> Record {
    let mut record = Record::default();
    let folder = folder();
    let achievements = read(&folder.join(ACHIEVEMENTS));
    for entry in entries(achievements.as_ref().and_then(|list| list.get("achievements"))) {
        if let Some(identifier) = word(entry.get("identifier")) {
            record.achievements.push(Progress {
                identifier: identifier.to_string(),
                percent: number(entry.get("percent")),
                date: number(entry.get("date")),
            });
        }
    }
    let scores = read(&folder.join(SCORES));
    if let Some(list) = &scores {
        record.default_board = word(list.get("default")).map(String::from);
    }
    for board in entries(scores.as_ref().and_then(|list| list.get("boards"))) {
        let Some(identifier) = word(board.get("identifier")) else {
            continue;
        };
        let scores = entries(board.get("scores"))
            .iter()
            .map(|entry| Score {
                value: whole(entry.get("value")),
                // Kept with its bits as a signed number, which a list holds whole.
                context: whole(entry.get("context")) as u64,
                date: number(entry.get("date")),
            })
            .collect();
        record.boards.push((identifier.to_string(), scores));
    }
    record
}

pub(super) fn dictionary(entries: Vec<(&str, Value)>) -> Value {
    Value::Dict(
        entries
            .into_iter()
            .map(|(key, value)| (key.to_string(), value))
            .collect(),
    )
}

/// Writes the files that differ. A change touches only one of them, so it is written whole or not at all.
fn save(before: &Record, record: &Record) -> io::Result<()> {
    let folder = folder();
    if before.achievements != record.achievements {
        replace(&folder.join(ACHIEVEMENTS), &achievement_list(record))?;
    }
    if before.boards != record.boards || before.default_board != record.default_board {
        replace(&folder.join(SCORES), &score_list(record))?;
    }
    Ok(())
}

fn achievement_list(record: &Record) -> Vec<u8> {
    let achievements = record
        .achievements
        .iter()
        .map(|known| {
            dictionary(vec![
                ("identifier", Value::String(known.identifier.clone())),
                ("percent", Value::Real(known.percent)),
                ("date", Value::Real(known.date)),
            ])
        })
        .collect();
    plist::to_binary(&dictionary(vec![("achievements", Value::Array(achievements))]))
}

fn score_list(record: &Record) -> Vec<u8> {
    let boards = record
        .boards
        .iter()
        .map(|(identifier, scores)| {
            let scores = scores
                .iter()
                .map(|score| {
                    dictionary(vec![
                        ("value", Value::Integer(score.value)),
                        ("context", Value::Integer(score.context as i64)),
                        ("date", Value::Real(score.date)),
                    ])
                })
                .collect();
            dictionary(vec![
                ("identifier", Value::String(identifier.clone())),
                ("scores", Value::Array(scores)),
            ])
        })
        .collect();
    let mut list = vec![("boards", Value::Array(boards))];
    if let Some(board) = &record.default_board {
        list.push(("default", Value::String(board.clone())));
    }
    plist::to_binary(&dictionary(list))
}
