//! What a game brings along about its achievements and leaderboards: titles, points, order and pictures.
//!
//! Used by `super::{achievements, leaderboards, activities, pages, scores}`. Uses `core_data::plist`,
//! `NSJSONSerialization` for JSON files, and the loaded app's folder.
//!
//! Apple keeps these words on its server. Some games ship them too: a `.gamekit` or `.gkbundle` folder,
//! or `GameCenterResources` of Xcode 16 and later, with JSON or property lists inside.
//!
//! Apple has not published the layout of those files. So every list and table in them is looked through,
//! for the field names of Apple's App Store Connect interface: `vendorIdentifier`, `points`,
//! `showBeforeEarned`, `scoreSortType`, `defaultFormatter`, `recurrenceStartDate`, `localizations`,
//! and the like. What nothing describes is named after its identifier.
//!
//! Main parts, in order: what is described, `definitions` and `name_of`, finding and reading the files,
//! walking them, and reading dates and lengths of time.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use crate::apple::core_data::plist::{self, Value};
use crate::apple::core_data::{collections, string};
use crate::apple_objects::runtime::{self, Id};
use crate::loader;

/// How deep the app's folder is searched for such bundles, and then each bundle for files.
const SEARCH_DEPTH: usize = 4;
/// Files larger than this are not Game Center's.
const LARGEST_FILE: u64 = 4 << 20;
/// Days from 1970-01-01 to 2001-01-01, where Apple's dates begin.
const DAYS_TO_2001: i64 = 11_323;
const DAY_SECONDS: f64 = 86_400.0;

#[derive(Clone, Default)]
pub(super) struct Achievement {
    pub identifier: String,
    pub title: String,
    pub before: String,
    pub after: String,
    pub points: i64,
    pub hidden: bool,
    pub replayable: bool,
    pub image: Option<PathBuf>,
}

/// When a recurring leaderboard starts anew.
#[derive(Clone, Copy)]
pub(super) struct Recurrence {
    /// Seconds since 2001 at which the first round began.
    pub start: f64,
    /// How long a round takes scores.
    pub duration: f64,
    /// From one round's beginning to the next one's.
    pub every: f64,
}

#[derive(Clone, Default)]
pub(super) struct Board {
    pub identifier: String,
    pub title: String,
    /// Lower is better.
    pub ascending: bool,
    /// The last score counts, not the best.
    pub latest: bool,
    pub format: String,
    pub suffix: String,
    pub suffix_of_one: String,
    pub recurrence: Option<Recurrence>,
    pub image: Option<PathBuf>,
}

#[derive(Clone, Default)]
pub(super) struct BoardSet {
    pub identifier: String,
    pub title: String,
    pub boards: Vec<String>,
}

#[derive(Clone, Default)]
pub(super) struct Activity {
    pub identifier: String,
    pub title: String,
    pub details: String,
    pub fewest_players: i64,
    pub most_players: i64,
}

#[derive(Default)]
pub(super) struct Definitions {
    pub achievements: Vec<Achievement>,
    pub boards: Vec<Board>,
    pub sets: Vec<BoardSet>,
    pub activities: Vec<Activity>,
}

impl Definitions {
    pub(super) fn achievement(&self, identifier: &str) -> Option<&Achievement> {
        self.achievements.iter().find(|known| known.identifier == identifier)
    }

    pub(super) fn board(&self, identifier: &str) -> Option<&Board> {
        self.boards.iter().find(|known| known.identifier == identifier)
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Sort {
    Achievement,
    Board,
    Set,
    Activity,
}

/// What the game brings, read the first time it is asked for. Not to be called while a lock is held.
pub(super) fn definitions() -> &'static Definitions {
    static DEFINITIONS: OnceLock<Definitions> = OnceLock::new();
    DEFINITIONS.get_or_init(|| {
        let mut found = Definitions::default();
        let Some(app) = loader::try_app_folder() else {
            return found;
        };
        let language = preferred_language();
        for bundle in bundles(Path::new(&app), SEARCH_DEPTH) {
            for file in files(&bundle, SEARCH_DEPTH) {
                if let Some(value) = read(&file) {
                    let folder = file.parent().unwrap_or(&bundle);
                    walk(&value, None, folder, &language, &mut found);
                }
            }
        }
        found
    })
}

/// A name for what nothing describes, made from its identifier: "com.maker.game.first_win" is "First Win".
pub(super) fn name_of(identifier: &str) -> String {
    let last = identifier
        .rsplit('.')
        .find(|part| !part.is_empty())
        .unwrap_or(identifier);
    let mut words = String::new();
    let mut small_before = false;
    let mut starts = true;
    for letter in last.chars() {
        if letter == '_' || letter == '-' || letter == ' ' {
            starts = true;
            small_before = false;
            continue;
        }
        if (starts || (small_before && letter.is_uppercase())) && !words.is_empty() {
            words.push(' ');
        }
        if starts {
            words.extend(letter.to_uppercase());
        } else {
            words.push(letter);
        }
        starts = false;
        small_before = letter.is_lowercase();
    }
    words
}

fn preferred_language() -> String {
    let languages = runtime::send(runtime::class_named("NSLocale"), "preferredLanguages", &[]);
    let first = super::items(languages).first().copied().unwrap_or(0);
    let language = super::words(first);
    if language.is_empty() {
        "en".to_string()
    } else {
        language
    }
}

fn is_bundle(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    name.ends_with(".gamekit") || name.ends_with(".gkbundle") || name.contains("gamecenterresources")
}

fn entries_of(folder: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(folder) else {
        return Vec::new();
    };
    let mut paths: Vec<PathBuf> = entries.flatten().map(|entry| entry.path()).collect();
    paths.sort();
    paths
}

fn bundles(folder: &Path, depth: usize) -> Vec<PathBuf> {
    let mut found = Vec::new();
    for path in entries_of(folder) {
        let name = path.file_name().and_then(|name| name.to_str()).unwrap_or_default();
        if is_bundle(name) {
            found.push(path);
        } else if depth > 1 && path.is_dir() {
            found.extend(bundles(&path, depth - 1));
        }
    }
    found
}

fn files(path: &Path, depth: usize) -> Vec<PathBuf> {
    if path.is_file() {
        return vec![path.to_path_buf()];
    }
    let mut found = Vec::new();
    for entry in entries_of(path) {
        if entry.is_dir() {
            if depth > 1 {
                found.extend(files(&entry, depth - 1));
            }
            continue;
        }
        let ending = entry.extension().and_then(|ending| ending.to_str()).unwrap_or_default();
        if ["json", "plist", "gamekit"].contains(&ending) {
            found.push(entry);
        }
    }
    found
}

fn read(path: &Path) -> Option<Value> {
    if std::fs::metadata(path).ok()?.len() > LARGEST_FILE {
        return None;
    }
    let bytes = std::fs::read(path).ok()?;
    let first = bytes.iter().find(|byte| !byte.is_ascii_whitespace())?;
    if !matches!(first, b'{' | b'[') {
        return plist::parse(&bytes);
    }
    let data = runtime::send(
        runtime::class_named("NSData"),
        "dataWithBytes:length:",
        &[bytes.as_ptr() as usize, bytes.len()],
    );
    let object = runtime::send(
        runtime::class_named("NSJSONSerialization"),
        "JSONObjectWithData:options:error:",
        &[data, 0, 0],
    );
    // Braces may also be an old-style property list.
    value_of(object, SEARCH_DEPTH * 4).or_else(|| plist::parse(&bytes))
}

fn value_of(object: Id, depth: usize) -> Option<Value> {
    if object == 0 || depth == 0 {
        return None;
    }
    if collections::is_dictionary(object) {
        let pairs = collections::dictionary_pairs(object);
        let entries = pairs.into_iter().filter_map(|(key, value)| {
            let value = value_of(value, depth - 1)?;
            Some((super::words(key), value))
        });
        return Some(Value::Dict(entries.collect()));
    }
    if collections::is_array(object) {
        let entries = collections::array_items(object).into_iter();
        return Some(Value::Array(
            entries.filter_map(|entry| value_of(entry, depth - 1)).collect(),
        ));
    }
    if string::is_string(object) {
        return Some(Value::String(string::get(object)));
    }
    let number = runtime::class_named("NSNumber") as usize;
    (runtime::send(object, "isKindOfClass:", &[number]) & 0xFF != 0)
        .then(|| Value::Integer(runtime::send(object, "longLongValue", &[]) as i64))
}

fn first_word<'a>(table: &'a Value, keys: &[&str]) -> Option<&'a str> {
    keys.iter().find_map(|key| match table.get(key) {
        Some(Value::String(word)) if !word.is_empty() => Some(word.as_str()),
        _ => None,
    })
}

fn first_number(table: &Value, keys: &[&str]) -> Option<i64> {
    keys.iter().find_map(|key| match table.get(key) {
        Some(Value::Integer(number)) => Some(*number),
        Some(Value::Unsigned(number)) => Some(*number as i64),
        Some(Value::Real(number)) => Some(*number as i64),
        Some(Value::Bool(flag)) => Some(i64::from(*flag)),
        Some(Value::String(word)) => word.parse().ok(),
        _ => None,
    })
}

fn identifier_in(table: &Value) -> Option<&str> {
    const KEYS: [&str; 6] = [
        "vendorIdentifier",
        "vendorID",
        "achievementID",
        "leaderboardID",
        "identifier",
        "id",
    ];
    let attributes = table.get("attributes");
    attributes
        .and_then(|attributes| first_word(attributes, &KEYS[..2]))
        .or_else(|| first_word(table, &KEYS))
}

fn sort_named(key: &str) -> Option<Sort> {
    let key = key.to_ascii_lowercase();
    if key.contains("localization") {
        None
    } else if key.contains("leaderboardset") {
        Some(Sort::Set)
    } else if key.contains("leaderboard") {
        Some(Sort::Board)
    } else if key.contains("achievement") {
        Some(Sort::Achievement)
    } else if key.contains("activit") {
        Some(Sort::Activity)
    } else {
        None
    }
}

fn walk(value: &Value, sort: Option<Sort>, folder: &Path, language: &str, found: &mut Definitions) {
    let entries = match value {
        Value::Array(entries) => {
            for entry in entries {
                walk(entry, sort, folder, language, found);
            }
            return;
        }
        Value::Dict(entries) => entries,
        _ => return,
    };
    let identifier = identifier_in(value);
    let kind = first_word(value, &["type", "kind"]);
    // A localization has an identifier of its own, which names nothing a game knows.
    let localization = kind.is_some_and(|kind| kind.to_ascii_lowercase().contains("localization"));
    if let Some(identifier) = identifier.filter(|_| !localization) {
        let typed = kind.and_then(sort_named);
        let has = |key: &str| value.get(key).or_else(|| value.get("attributes")?.get(key)).is_some();
        let guessed = if has("points") || has("showBeforeEarned") || has("achievedDescription") {
            Some(Sort::Achievement)
        } else if has("scoreSortType") || has("defaultFormatter") || has("recurrenceDuration") {
            Some(Sort::Board)
        } else {
            None
        };
        if let Some(sort) = typed.or(sort).or(guessed) {
            describe(value, identifier, sort, folder, language, found);
        }
    }
    // What a described thing holds inside is its own; only a list's holder passes its sort on.
    let passed_on = sort.filter(|_| identifier.is_none());
    for (key, entry) in entries {
        // A set's boards are only named there; they are described on their own.
        let inside_set = sort == Some(Sort::Set) && sort_named(key) == Some(Sort::Board);
        if !inside_set && key != "localizations" {
            walk(entry, sort_named(key).or(passed_on), folder, language, found);
        }
    }
}

/// The words in the player's language, else in English, else the first there are.
fn localized<'a>(attributes: &'a Value, language: &str) -> Option<&'a Value> {
    let mut known: Vec<(String, &Value)> = Vec::new();
    match attributes.get("localizations")? {
        Value::Array(entries) => {
            for entry in entries {
                let entry = entry.get("attributes").unwrap_or(entry);
                let locale = first_word(entry, &["locale", "language"]).unwrap_or_default();
                known.push((locale.to_string(), entry));
            }
        }
        Value::Dict(entries) => known.extend(entries.iter().map(|(locale, entry)| (locale.clone(), entry))),
        _ => return None,
    }
    let base = |locale: &str| locale.split(['-', '_']).next().unwrap_or_default().to_ascii_lowercase();
    let exact = known.iter().find(|(locale, _)| locale.eq_ignore_ascii_case(language));
    let near = || known.iter().find(|(locale, _)| base(locale) == base(language));
    let english = || known.iter().find(|(locale, _)| base(locale) == "en");
    exact
        .or_else(near)
        .or_else(english)
        .or_else(|| known.first())
        .map(|&(_, entry)| entry)
}

fn describe(table: &Value, identifier: &str, sort: Sort, folder: &Path, language: &str, found: &mut Definitions) {
    let attributes = table.get("attributes").unwrap_or(table);
    let words = localized(attributes, language).unwrap_or(attributes);
    let word = |keys: &[&str]| {
        first_word(words, keys)
            .or_else(|| first_word(attributes, keys))
            .unwrap_or_default()
    };
    let title = first_word(words, &["name", "title", "displayName"])
        .or_else(|| first_word(attributes, &["name", "title", "displayName", "referenceName"]))
        .map_or_else(|| name_of(identifier), String::from);
    let identifier = identifier.to_string();
    let image = first_word(words, &["image", "imageName", "imageFileName"])
        .or_else(|| first_word(attributes, &["image", "imageName", "imageFileName"]))
        .map(|name| folder.join(name))
        .filter(|path| path.is_file());
    let number = |keys: &[&str]| first_number(attributes, keys).unwrap_or(0);
    let details = &["description", "details"];
    match sort {
        Sort::Achievement if found.achievement(&identifier).is_none() => {
            let before = word(&[
                "beforeEarnedDescription",
                "unachievedDescription",
                "preEarnedDescription",
            ]);
            let after = word(&["afterEarnedDescription", "achievedDescription", "earnedDescription"]);
            let shown_before = first_number(attributes, &["showBeforeEarned"]).map(|shown| shown != 0);
            found.achievements.push(Achievement {
                identifier,
                title,
                before: if before.is_empty() { word(details) } else { before }.to_string(),
                after: if after.is_empty() { word(details) } else { after }.to_string(),
                points: number(&["points", "maximumPoints"]),
                hidden: shown_before == Some(false) || number(&["hidden", "isHidden"]) != 0,
                replayable: number(&["repeatable", "replayable"]) != 0,
                image,
            });
        }
        Sort::Board if found.board(&identifier).is_none() => {
            let order = word(&["scoreSortType", "sortOrder"]).to_ascii_lowercase();
            let start = first_word(attributes, &["recurrenceStartDate", "startDate"]).and_then(date_of);
            let duration = first_word(attributes, &["recurrenceDuration", "duration"]).and_then(seconds_of);
            let rule = first_word(attributes, &["recurrenceRule"]).and_then(seconds_between);
            let recurrence = start.zip(duration.or(rule)).map(|(start, duration)| Recurrence {
                start,
                duration,
                every: rule.unwrap_or(duration).max(1.0),
            });
            found.boards.push(Board {
                identifier,
                title,
                ascending: order.starts_with("asc") || order.contains("low"),
                latest: word(&["submissionType"]).eq_ignore_ascii_case("MOST_RECENT_SCORE"),
                format: word(&["defaultFormatter", "formatter"]).to_ascii_uppercase(),
                suffix: word(&["formatterSuffix", "suffix"]).to_string(),
                suffix_of_one: word(&["formatterSuffixSingular", "suffixSingular"]).to_string(),
                recurrence,
                image,
            });
        }
        Sort::Set if found.sets.iter().all(|known| known.identifier != identifier) => {
            let mut boards = Vec::new();
            for key in ["leaderboards", "leaderboardIdentifiers", "leaderboardIDs"] {
                if let Some(Value::Array(members)) = attributes.get(key).or_else(|| table.get(key)) {
                    boards.extend(members.iter().filter_map(|member| match member {
                        Value::String(name) => Some(name.clone()),
                        other => identifier_in(other).map(String::from),
                    }));
                }
            }
            found.sets.push(BoardSet {
                identifier,
                title,
                boards,
            });
        }
        Sort::Activity if found.activities.iter().all(|known| known.identifier != identifier) => {
            found.activities.push(Activity {
                identifier,
                title,
                details: word(details).to_string(),
                fewest_players: number(&["minPlayers", "minimumPlayersCount"]),
                most_players: number(&["maxPlayers", "maximumPlayersCount"]),
            });
        }
        _ => {}
    }
}

/// Days from 1970 to a day of the calendar.
fn days_to(year: i64, month: i64, day: i64) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let of_era = year - era * 400;
    let month_from_march = (month + 9) % 12;
    let of_year = (153 * month_from_march + 2) / 5 + day - 1;
    let day_of_era = of_era * 365 + of_era / 4 - of_era / 100 + of_year;
    era * 146_097 + day_of_era - 719_468
}

/// An ISO 8601 date and time in UTC, such as "2024-03-01T12:00:00Z", as seconds since 2001.
fn date_of(written: &str) -> Option<f64> {
    let numbers: Vec<i64> = written
        .split(['-', 'T', ':', 'Z', '.', '+'])
        .map_while(|part| part.parse().ok())
        .collect();
    let [year, month, day, ..] = numbers[..] else {
        return None;
    };
    let part = |place: usize| numbers.get(place).copied().unwrap_or(0) as f64;
    let days = days_to(year, month, day) - DAYS_TO_2001;
    Some(days as f64 * DAY_SECONDS + part(3) * 3600.0 + part(4) * 60.0 + part(5))
}

/// An ISO 8601 length of time, such as "P1D" or "PT12H", in seconds.
fn seconds_of(written: &str) -> Option<f64> {
    let mut total = 0.0;
    let mut number = 0.0;
    let mut in_time = false;
    for letter in written.strip_prefix('P')?.chars() {
        if let Some(digit) = letter.to_digit(10) {
            number = number * 10.0 + f64::from(digit);
            continue;
        }
        let unit = match (letter, in_time) {
            ('T', _) => {
                in_time = true;
                continue;
            }
            ('Y', false) => 365.0 * DAY_SECONDS,
            ('M', false) => 30.0 * DAY_SECONDS,
            ('W', false) => 7.0 * DAY_SECONDS,
            ('D', false) => DAY_SECONDS,
            ('H', true) => 3600.0,
            ('M', true) => 60.0,
            ('S', true) => 1.0,
            _ => return None,
        };
        total += number * unit;
        number = 0.0;
    }
    (total > 0.0).then_some(total)
}

/// From one round to the next by a calendar rule such as "FREQ=DAILY;INTERVAL=2".
fn seconds_between(rule: &str) -> Option<f64> {
    let part = |name: &str| {
        rule.split(';')
            .find_map(|part| part.trim().strip_prefix(name)?.strip_prefix('='))
    };
    let unit = match part("FREQ")? {
        "MINUTELY" => 60.0,
        "HOURLY" => 3600.0,
        "DAILY" => DAY_SECONDS,
        "WEEKLY" => 7.0 * DAY_SECONDS,
        "MONTHLY" => 30.0 * DAY_SECONDS,
        "YEARLY" => 365.0 * DAY_SECONDS,
        _ => return None,
    };
    let interval: f64 = part("INTERVAL")
        .and_then(|interval| interval.parse().ok())
        .unwrap_or(1.0);
    Some(unit * interval.max(1.0))
}
