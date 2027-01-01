//! The world's time zones, read from the host's own time zone database.
//!
//! Used by `services::system::time_zone` (`NSTimeZone`). Has no Objective-C dependencies.
//!
//! Linux keeps one "TZif" file per zone in `/usr/share/zoneinfo`; Android keeps the same files
//! joined into one `tzdata` file with an index. Each file lists every past change of the clocks and
//! ends with a short rule for the years after them.
//!
//! Main parts, in order: `ZoneData` and `Period`, finding and naming zones, reading a TZif file,
//! and the yearly rule.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use super::calendar_math::{civil_from_days, days_from_civil, SECONDS_PER_DAY, SECONDS_PER_HOUR};

const ANDROID_FILES: [&str; 2] = [
    "/apex/com.android.tzdata/etc/tz/tzdata",
    "/system/usr/share/zoneinfo/tzdata",
];
const LINUX_FOLDER: &str = "/usr/share/zoneinfo";
const LINUX_LIST: &str = "/usr/share/zoneinfo/tzdata.zi";

/// Android's index: `tzdata…\0`, then the places of the index and the data, then the entries.
const ANDROID_INDEX_AT: usize = 12;
const ANDROID_DATA_AT: usize = 16;
const ANDROID_NAME_LENGTH: usize = 40;
const ANDROID_ENTRY_LENGTH: usize = 52;

const HEADER_LENGTH: usize = 44;
const COUNTS_AT: usize = 20;
const TYPE_LENGTH: usize = 6;
/// When a yearly rule names no hour, the clocks change at 02:00.
const DEFAULT_CHANGE: i64 = 2 * SECONDS_PER_HOUR;
/// Yearly rules are followed this many seconds from 1970, about 30 million years, and no farther.
const FARTHEST_MOMENT: u64 = 1_000_000_000_000_000;

/// What the clocks show during one stretch of time.
#[derive(Clone, Debug, PartialEq)]
pub struct Period {
    /// Seconds east of GMT.
    pub offset: i64,
    pub daylight: bool,
    pub letters: String,
}

/// One zone's changes, oldest first, and the rule for the years after the last one.
#[derive(Debug)]
pub struct ZoneData {
    /// What was used before the first change.
    first: Period,
    changes: Vec<(i64, Period)>,
    rule: Option<YearlyRule>,
}

#[derive(Debug)]
struct YearlyRule {
    standard: Period,
    /// Summer time and when it starts and ends, for zones that have it.
    daylight: Option<(Period, ChangeDay, ChangeDay)>,
}

/// The day and second of a year's change: "the second Sunday of March at 02:00".
#[derive(Clone, Copy, Debug)]
struct ChangeDay {
    day: DayOfYear,
    seconds: i64,
}

#[derive(Clone, Copy, Debug)]
enum DayOfYear {
    /// `Mm.w.d`: month, week (5 is the last one), weekday (0 is Sunday).
    Weekday(i64, i64, i64),
    /// `Jn`: 1 to 365, never counting a leap day.
    WithoutLeapDay(i64),
    /// `n`: 0 to 365, counting a leap day.
    Counted(i64),
}

impl ZoneData {
    /// What the clocks show at a Unix time.
    pub fn at(&self, unix: i64) -> Period {
        let after = self.changes.partition_point(|&(when, _)| when <= unix);
        if after == self.changes.len() {
            if let Some(rule) = &self.rule {
                return rule.at(unix);
            }
        }
        match after.checked_sub(1) {
            Some(index) => self.changes[index].1.clone(),
            None => self.first.clone(),
        }
    }

    /// The first change after a Unix time that switches summer time on or off.
    pub fn next_change(&self, unix: i64) -> Option<i64> {
        let mut daylight = self.at(unix).daylight;
        let after = self.changes.partition_point(|&(when, _)| when <= unix);
        for (when, period) in &self.changes[after..] {
            if period.daylight != daylight {
                return Some(*when);
            }
            daylight = period.daylight;
        }
        let last = self.changes.last().map_or(unix, |&(when, _)| when.max(unix));
        self.rule.as_ref()?.next_change(last)
    }

    /// The usual and summer clocks in use around a Unix time, the summer one only where it exists.
    pub fn standard_and_daylight(&self, unix: i64) -> (Period, Option<Period>) {
        let now = self.at(unix);
        let other = self
            .next_change(unix)
            .map(|when| self.at(when))
            .filter(|other| other.daylight != now.daylight);
        if now.daylight {
            (other.unwrap_or_else(|| now.clone()), Some(now))
        } else {
            (now, other)
        }
    }
}

/// The zone of this name, kept for the rest of the run once read.
pub fn zone(name: &str) -> Option<&'static ZoneData> {
    static KNOWN: Mutex<Option<HashMap<String, Option<&'static ZoneData>>>> = Mutex::new(None);
    let mut known = KNOWN.lock().unwrap();
    let known = known.get_or_insert_with(HashMap::new);
    if let Some(&found) = known.get(name) {
        return found;
    }
    let found = file_of(name)
        .and_then(|file| parse(&file))
        .map(|zone| &*Box::leak(Box::new(zone)));
    known.insert(name.to_string(), found);
    found
}

/// Returns the raw TZif bytes of `name` (in TZif version 1/2 form Mono reads), synthesizing a fat
/// TZif2 representation when a host file is slim or version 3.
pub fn raw_tzif(name: &str) -> Option<Vec<u8>> {
    let raw = file_of(name)?;
    if is_mono_readable_tzif(&raw) {
        return Some(raw);
    }
    let parsed = parse(&raw)?;
    Some(encode_tzif(&parsed))
}

/// Parses raw TZif bytes supplied to `initWithName:data:` / `timeZoneWithName:data:`.
pub fn parse_tzif(bytes: &[u8]) -> Option<ZoneData> {
    parse(bytes)
}

/// Builds a valid TZif version 2 blob for a fixed-offset GMT zone (e.g. `GMT`, `GMT+0530`).
pub fn encode_fixed_tzif(offset: i64, letters: &str) -> Vec<u8> {
    let abbreviation = if letters.is_empty() { "GMT" } else { letters };
    let data = ZoneData {
        first: Period {
            offset,
            daylight: false,
            letters: abbreviation.to_string(),
        },
        changes: Vec::new(),
        rule: None,
    };
    encode_tzif(&data)
}

/// True when `raw` is a TZif v1/v2 blob with a populated 32-bit section (or no transitions at all).
fn is_mono_readable_tzif(raw: &[u8]) -> bool {
    if !raw.starts_with(b"TZif") {
        return false;
    }
    let Some(&version) = raw.get(4) else {
        return false;
    };
    if !matches!(version, 0 | b'2') {
        return false;
    }
    let Some([_, _, _, version_one_changes, version_one_types, _]) = counts(raw) else {
        return false;
    };
    if version_one_types == 0 {
        return false;
    }
    if version_one_changes > 0 {
        return true;
    }
    // Zero v1 transitions is fine only when the v2 block also has no transitions and no DST rule.
    let Some(second) = part_length(raw, 4) else {
        return false;
    };
    if version == b'2' && raw.get(second..).is_some_and(|part| part.starts_with(b"TZif")) {
        let part = &raw[second..];
        if counts(part).is_some_and(|part_counts| part_counts[3] > 0) {
            return false;
        }
        if let Some(end) = part_length(part, 8) {
            let footer = std::str::from_utf8(part.get(end..).unwrap_or(&[])).unwrap_or("");
            if footer.contains(',') {
                return false;
            }
        }
    }
    true
}

/// Serializes `zone` into a fat TZif version 2 binary (both 32-bit v1 and 64-bit v2 sections + POSIX footer).
fn encode_tzif(zone: &ZoneData) -> Vec<u8> {
    let mut transitions = zone.changes.clone();
    if let Some(rule) = &zone.rule {
        if let Some((summer, ..)) = &rule.daylight {
            let last_year = transitions
                .last()
                .map(|&(when, _)| civil_from_days(when.div_euclid(SECONDS_PER_DAY)).0 + 1)
                .unwrap_or(1970);
            for year in last_year..=2037 {
                if let Some((start, end)) = rule.changes_in(year) {
                    if start < end {
                        transitions.push((start, summer.clone()));
                        transitions.push((end, rule.standard.clone()));
                    } else {
                        transitions.push((end, rule.standard.clone()));
                        transitions.push((start, summer.clone()));
                    }
                }
            }
            transitions.sort_by_key(|&(when, _)| when);
            transitions.dedup_by_key(|entry| entry.0);
        }
    }
    let mut types: Vec<Period> = Vec::new();
    let mut add_type = |period: &Period| -> u8 {
        if let Some(position) = types.iter().position(|existing| existing == period) {
            return position as u8;
        }
        let index = types.len();
        types.push(period.clone());
        index as u8
    };
    add_type(&zone.first);
    let indexed: Vec<(i64, u8)> = transitions
        .iter()
        .map(|(when, period)| (*when, add_type(period)))
        .collect();
    let mut abbreviations: Vec<u8> = Vec::new();
    let mut type_abbr_offsets: Vec<u8> = Vec::with_capacity(types.len());
    for period in &types {
        let offset = abbreviations.len().min(u8::MAX as usize) as u8;
        type_abbr_offsets.push(offset);
        let text = if period.letters.is_empty() {
            "GMT"
        } else {
            &period.letters
        };
        abbreviations.extend_from_slice(text.as_bytes());
        abbreviations.push(0);
    }
    let version_one_transitions: Vec<(i64, u8)> = indexed
        .iter()
        .copied()
        .filter(|&(when, _)| (i32::MIN as i64..=i32::MAX as i64).contains(&when))
        .collect();
    let mut out = Vec::new();
    write_tzif_section(
        &mut out,
        b'2',
        4,
        &version_one_transitions,
        &types,
        &type_abbr_offsets,
        &abbreviations,
    );
    write_tzif_section(&mut out, b'2', 8, &indexed, &types, &type_abbr_offsets, &abbreviations);
    out.push(b'\n');
    let footer = posix_footer(zone);
    out.extend_from_slice(footer.as_bytes());
    out.push(b'\n');
    out
}

fn write_tzif_section(
    out: &mut Vec<u8>,
    version: u8,
    time_bytes: usize,
    transitions: &[(i64, u8)],
    types: &[Period],
    abbr_offsets: &[u8],
    abbreviations: &[u8],
) {
    out.extend_from_slice(b"TZif");
    out.push(version);
    out.extend_from_slice(&[0u8; 15]);
    let counts = [
        0u32,
        0u32,
        0u32,
        transitions.len() as u32,
        types.len() as u32,
        abbreviations.len() as u32,
    ];
    for count in counts {
        out.extend_from_slice(&count.to_be_bytes());
    }
    for &(when, _) in transitions {
        if time_bytes == 8 {
            out.extend_from_slice(&when.to_be_bytes());
        } else {
            out.extend_from_slice(&(when as i32).to_be_bytes());
        }
    }
    for &(_, kind) in transitions {
        out.push(kind);
    }
    for (period, &abbr_index) in types.iter().zip(abbr_offsets.iter()) {
        out.extend_from_slice(&(period.offset as i32).to_be_bytes());
        out.push(u8::from(period.daylight));
        out.push(abbr_index);
    }
    out.extend_from_slice(abbreviations);
}

fn posix_footer(zone: &ZoneData) -> String {
    let base = zone.rule.as_ref().map(|rule| &rule.standard).unwrap_or(&zone.first);
    let label = if base.letters.is_empty() { "GMT" } else { &base.letters };
    let quoted = if label.bytes().all(|byte| byte.is_ascii_alphabetic()) {
        label.to_string()
    } else {
        format!("<{label}>")
    };
    let west = -base.offset;
    let sign = if west < 0 { "-" } else { "" };
    let abs = west.abs();
    let hours = abs / SECONDS_PER_HOUR;
    let minutes = (abs % SECONDS_PER_HOUR) / 60;
    let seconds = abs % 60;
    if seconds != 0 {
        format!("{quoted}{sign}{hours}:{minutes:02}:{seconds:02}")
    } else if minutes != 0 {
        format!("{quoted}{sign}{hours}:{minutes:02}")
    } else {
        format!("{quoted}{sign}{hours}")
    }
}

/// The name of every zone the host knows, in order.
pub fn names() -> Vec<String> {
    let mut names: Vec<String> = match android_file() {
        Some(file) => android_entries(file).map(|(name, _)| name.to_string()).collect(),
        None => std::fs::read_to_string(LINUX_LIST)
            .unwrap_or_default()
            .lines()
            .filter_map(|line| line.strip_prefix("Z ")?.split(' ').next().map(String::from))
            .collect(),
    };
    names.retain(|name| name.contains('/') && !name.starts_with("Etc/") || name == "GMT");
    names.sort();
    names
}

fn file_of(name: &str) -> Option<Vec<u8>> {
    let plain = |character: char| character.is_ascii_alphanumeric() || matches!(character, '/' | '_' | '-' | '+');
    if name.is_empty() || name.starts_with('/') || !name.chars().all(plain) {
        return None;
    }
    match android_file() {
        Some(file) => android_entries(file)
            .find(|&(known, _)| known == name)
            .map(|(_, data)| data.to_vec()),
        None => std::fs::read(format!("{LINUX_FOLDER}/{name}")).ok(),
    }
}

/// The release of the rules, like `2024a`: Android writes it after "tzdata", Linux after "# version ".
pub(crate) fn version() -> String {
    let named = match android_file() {
        Some(file) => file
            .get("tzdata".len()..ANDROID_INDEX_AT)
            .map(|bytes| String::from_utf8_lossy(bytes).into_owned()),
        None => std::fs::read_to_string(LINUX_LIST)
            .ok()
            .and_then(|list| Some(list.lines().next()?.strip_prefix("# version ")?.to_string())),
    };
    named.unwrap_or_default().trim_end_matches('\0').to_string()
}

fn android_file() -> Option<&'static [u8]> {
    static FILE: OnceLock<Option<Vec<u8>>> = OnceLock::new();
    FILE.get_or_init(|| {
        std::env::var(crate::apple::services::zone_folder::TZDATA_OVERRIDE_VARIABLE)
            .ok()
            .map(|path| path.trim().to_string())
            .filter(|path| !path.is_empty())
            .and_then(|path| std::fs::read(path).ok())
            .or_else(|| ANDROID_FILES.iter().find_map(|path| std::fs::read(path).ok()))
    })
    .as_deref()
}

/// The names and TZif files inside Android's joined file.
fn android_entries(file: &'static [u8]) -> impl Iterator<Item = (&'static str, &'static [u8])> {
    let index_start = number(file, ANDROID_INDEX_AT).unwrap_or(0) as usize;
    let data_start = number(file, ANDROID_DATA_AT).unwrap_or(0) as usize;
    let index = file.get(index_start..data_start).unwrap_or(&[]);
    index.chunks_exact(ANDROID_ENTRY_LENGTH).filter_map(move |entry| {
        let name = entry[..ANDROID_NAME_LENGTH].split(|&byte| byte == 0).next()?;
        let place = |at: usize| usize::try_from(number(entry, at)?).ok();
        let start = data_start.checked_add(place(ANDROID_NAME_LENGTH)?)?;
        let end = start.checked_add(place(ANDROID_NAME_LENGTH + 4)?)?;
        Some((std::str::from_utf8(name).ok()?, file.get(start..end)?))
    })
}

/// The big-endian 32-bit number at a place.
fn number(bytes: &[u8], at: usize) -> Option<i32> {
    Some(i32::from_be_bytes(bytes.get(at..at + 4)?.try_into().ok()?))
}

fn long_number(bytes: &[u8], at: usize) -> Option<i64> {
    Some(i64::from_be_bytes(bytes.get(at..at + 8)?.try_into().ok()?))
}

/// Reads a TZif file. From version 2 on, a second part repeats everything with 64-bit times.
fn parse(file: &[u8]) -> Option<ZoneData> {
    if !file.starts_with(b"TZif") {
        return None;
    }
    let second = part_length(file, 4)?;
    if file.get(4)? >= &b'2' && file.get(second..)?.starts_with(b"TZif") {
        let part = &file[second..];
        let footer = part.get(part_length(part, 8)?..)?;
        return parse_part(part, 8, footer);
    }
    parse_part(file, 4, &[])
}

/// The six counts of a part's header, in the order they are written: standard and GMT markers,
/// leap seconds, changes, period types, and letters.
fn counts(part: &[u8]) -> Option<[usize; 6]> {
    let mut counts = [0; 6];
    for (index, count) in counts.iter_mut().enumerate() {
        *count = usize::try_from(number(part, COUNTS_AT + index * 4)?).ok()?;
    }
    Some(counts)
}

fn part_length(part: &[u8], time_length: usize) -> Option<usize> {
    let [gmt_marks, standard_marks, leaps, changes, types, letters] = counts(part)?;
    let changes = changes * (time_length + 1);
    Some(
        HEADER_LENGTH
            + changes
            + types * TYPE_LENGTH
            + letters
            + leaps * (time_length + 4)
            + standard_marks
            + gmt_marks,
    )
}

fn parse_part(part: &[u8], time_length: usize, footer: &[u8]) -> Option<ZoneData> {
    let [_, _, _, change_count, type_count, letter_count] = counts(part)?;
    let kinds_at = HEADER_LENGTH + change_count * time_length;
    let types_at = kinds_at + change_count;
    let letters_at = types_at + type_count * TYPE_LENGTH;
    let letters = part.get(letters_at..letters_at + letter_count)?;
    let mut types = Vec::with_capacity(type_count);
    for index in 0..type_count {
        let at = types_at + index * TYPE_LENGTH;
        let from = letters.get(*part.get(at + 5)? as usize..)?;
        types.push(Period {
            offset: number(part, at)? as i64,
            daylight: *part.get(at + 4)? != 0,
            letters: String::from_utf8_lossy(from.split(|&byte| byte == 0).next()?).into_owned(),
        });
    }
    let mut changes = Vec::with_capacity(change_count);
    for index in 0..change_count {
        let at = HEADER_LENGTH + index * time_length;
        let when = if time_length == 8 {
            long_number(part, at)?
        } else {
            number(part, at)? as i64
        };
        changes.push((when, types.get(*part.get(kinds_at + index)? as usize)?.clone()));
    }
    raise_summer(&mut changes);
    let footer = std::str::from_utf8(footer).unwrap_or("").trim_matches('\n');
    Some(ZoneData {
        first: types.first()?.clone(),
        changes,
        rule: YearlyRule::parse(footer),
    })
}

/// Makes summer the time with the later clock everywhere, as Apple's calendars have it.
///
/// The system's files call Ireland's and Morocco's winter "summer time with an earlier clock".
fn raise_summer(changes: &mut [(i64, Period)]) {
    let turned: Vec<bool> = changes
        .windows(2)
        .map(|pair| !pair[0].1.daylight && pair[1].1.daylight && pair[1].1.offset < pair[0].1.offset)
        .collect();
    for (index, _) in turned.iter().enumerate().filter(|(_, turned)| **turned) {
        changes[index].1.daylight = true;
        changes[index + 1].1.daylight = false;
    }
}

impl YearlyRule {
    /// Reads a rule like `EST5EDT,M3.2.0,M11.1.0`, whose offsets count hours west of GMT.
    fn parse(text: &str) -> Option<YearlyRule> {
        let (letters, rest) = take_letters(text)?;
        let (west, rest) = take_time(rest)?;
        let standard = Period {
            offset: -west,
            daylight: false,
            letters,
        };
        let Some((letters, rest)) = take_letters(rest) else {
            return Some(YearlyRule {
                standard,
                daylight: None,
            });
        };
        let (west, rest) = take_time(rest).unwrap_or((west - SECONDS_PER_HOUR, rest));
        let mut days = rest.trim_start_matches(',').split(',').map(ChangeDay::parse);
        let (start, end) = (days.next()??, days.next()??);
        let summer = Period {
            offset: -west,
            daylight: true,
            letters,
        };
        if summer.offset < standard.offset {
            // Written the other way around; see `raise_summer`.
            return Some(YearlyRule {
                standard: Period {
                    daylight: false,
                    ..summer
                },
                daylight: Some((
                    Period {
                        daylight: true,
                        ..standard
                    },
                    end,
                    start,
                )),
            });
        }
        Some(YearlyRule {
            standard,
            daylight: Some((summer, start, end)),
        })
    }

    /// When summer time starts and ends in a year, as Unix times.
    fn changes_in(&self, year: i64) -> Option<(i64, i64)> {
        let (summer, start, end) = self.daylight.as_ref()?;
        Some((
            start.wall_time(year) - self.standard.offset,
            end.wall_time(year) - summer.offset,
        ))
    }

    fn at(&self, unix: i64) -> Period {
        if unix.unsigned_abs() > FARTHEST_MOMENT {
            return self.standard.clone();
        }
        let year = civil_from_days(unix.div_euclid(SECONDS_PER_DAY)).0;
        let Some((summer, ..)) = &self.daylight else {
            return self.standard.clone();
        };
        let (start, end) = self.changes_in(year).unwrap_or((0, 0));
        // South of the equator summer time runs over the new year.
        let in_summer = if start < end {
            (start..end).contains(&unix)
        } else {
            !(end..start).contains(&unix)
        };
        if in_summer {
            summer.clone()
        } else {
            self.standard.clone()
        }
    }

    fn next_change(&self, unix: i64) -> Option<i64> {
        if unix.unsigned_abs() > FARTHEST_MOMENT {
            return None;
        }
        let year = civil_from_days(unix.div_euclid(SECONDS_PER_DAY)).0;
        (year..=year + 1)
            .filter_map(|year| self.changes_in(year))
            .flat_map(|(start, end)| [start, end])
            .filter(|&when| when > unix)
            .min()
    }
}

impl ChangeDay {
    fn parse(text: &str) -> Option<ChangeDay> {
        let (day, time) = text.split_once('/').unwrap_or((text, ""));
        let seconds = take_time(time).map_or(DEFAULT_CHANGE, |(seconds, _)| seconds);
        let day = if let Some(rest) = day.strip_prefix('M') {
            let mut parts = rest.split('.').map(|part| part.parse::<i64>().ok());
            let (month, week, weekday) = (parts.next()??, parts.next()??, parts.next()??);
            if !(1..=12).contains(&month) || !(1..=5).contains(&week) || !(0..=6).contains(&weekday) {
                return None;
            }
            DayOfYear::Weekday(month, week, weekday)
        } else if let Some(rest) = day.strip_prefix('J') {
            DayOfYear::WithoutLeapDay(rest.parse().ok()?)
        } else {
            DayOfYear::Counted(day.parse().ok()?)
        };
        Some(ChangeDay { day, seconds })
    }

    /// Wall-clock seconds since 1970 of the change in a year.
    fn wall_time(&self, year: i64) -> i64 {
        let days = match self.day {
            DayOfYear::Counted(day) => days_from_civil(year, 1, 1) + day,
            DayOfYear::WithoutLeapDay(day) => {
                let leap_day = i64::from(days_from_civil(year, 3, 1) - days_from_civil(year, 2, 1) == 29);
                let past_february = i64::from(day >= 60);
                days_from_civil(year, 1, 1) + day - 1 + leap_day * past_february
            }
            DayOfYear::Weekday(month, week, weekday) => {
                let first = days_from_civil(year, month, 1);
                let next_month = if month == 12 {
                    days_from_civil(year + 1, 1, 1)
                } else {
                    days_from_civil(year, month + 1, 1)
                };
                // 1970-01-01 was a Thursday, weekday 4.
                let first_weekday = (first + 4).rem_euclid(7);
                let mut day = first + (weekday - first_weekday).rem_euclid(7) + (week - 1) * 7;
                while day >= next_month {
                    day -= 7;
                }
                day
            }
        };
        days * SECONDS_PER_DAY + self.seconds
    }
}

/// Takes a zone's letters off the front: `EST`, or `<+0330>` in angle brackets.
fn take_letters(text: &str) -> Option<(String, &str)> {
    if let Some(rest) = text.strip_prefix('<') {
        let (letters, rest) = rest.split_once('>')?;
        return Some((letters.to_string(), rest));
    }
    let end = text
        .find(|character: char| !character.is_ascii_alphabetic())
        .unwrap_or(text.len());
    (end > 0).then(|| (text[..end].to_string(), &text[end..]))
}

/// Takes `[+-]hours[:minutes[:seconds]]` off the front, in seconds.
fn take_time(text: &str) -> Option<(i64, &str)> {
    let negative = text.starts_with('-');
    let rest = text.strip_prefix(['+', '-']).unwrap_or(text);
    let end = rest
        .find(|character: char| !character.is_ascii_digit() && character != ':')
        .unwrap_or(rest.len());
    if end == 0 {
        return None;
    }
    let mut total = 0;
    let mut unit = SECONDS_PER_HOUR;
    for part in rest[..end].split(':') {
        total += i64::from(part.parse::<i32>().ok()?) * unit;
        unit /= 60;
    }
    Some((if negative { -total } else { total }, &rest[end..]))
}
