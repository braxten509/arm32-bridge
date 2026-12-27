//! Finds the parts of a person's name in plain text: title, first, middle and last names, and letters after it.
//!
//! Used by `super::names`. Uses `super::names::writing_of_letter`.
//!
//! Apple weighs how often each word is a first or a last name. This follows rules instead: titles, letters
//! after a name, small words that start a last name, and usual double first names.
//!
//! Main parts, in order: the word lists, `NameParts`, `read`, names without spaces, and names in words.

use super::names::{writing_of_letter, Writing};

const TITLES: [&str; 37] = [
    "mr",
    "mrs",
    "ms",
    "miss",
    "dr",
    "doctor",
    "prof",
    "professor",
    "sir",
    "rev",
    "reverend",
    "fr",
    "father",
    "capt",
    "sgt",
    "lt",
    "col",
    "gen",
    "maj",
    "hon",
    "president",
    "herr",
    "frau",
    "mme",
    "mlle",
    "m",
    "sr",
    "sra",
    "srta",
    "don",
    "gov",
    "coach",
    "monsieur",
    "madame",
    "cpl",
    "cmdr",
    "pres",
];
/// Titles that only count with a full stop, since they also are initials or first names.
const TITLES_WITH_STOP: [&str; 2] = ["m", "sr"];
const LETTERS_AFTER: [&str; 34] = [
    "jr", "sr", "junior", "senior", "ii", "iii", "iv", "phd", "md", "esq", "dds", "rn", "cpa", "mba", "ma", "ba",
    "bsc", "msc", "jd", "llb", "llm", "llp", "dvm", "do", "pe", "edd", "dphil", "dmd", "od", "bs", "ms", "dc",
    "pharmd", "mph",
];
/// Small words that belong to the last name after them.
const FAMILY_STARTS: [&str; 36] = [
    "van", "von", "der", "den", "de", "del", "della", "di", "da", "das", "dos", "do", "du", "le", "la", "los", "las",
    "el", "ibn", "ben", "ten", "af", "saint", "san", "mac", "in", "dal", "dalla", "delle", "lo", "vander", "vanden",
    "vom", "zum", "zur", "degli",
];
/// Names that commonly start a double first name, like the "Mary" of "Mary Ann".
const FIRST_OF_DOUBLE_NAMES: [&str; 15] = [
    "mary", "ann", "anna", "anne", "jean", "jo", "billy", "bobby", "sarah", "josé", "jose", "juan", "luis", "maria",
    "maría",
];
/// Names that usually come second in a double first name, like the "Ann" of "Mary Ann".
const SECOND_FIRST_NAMES: [&str; 20] = [
    "ann", "anne", "paul", "marie", "lou", "jo", "jane", "beth", "lynn", "rose", "grace", "sue", "kay", "luc",
    "pierre", "claude", "maria", "carlos", "antonio", "philippe",
];
const HAN_FAMILIES: [&str; 36] = [
    "欧阳", "歐陽", "司马", "司馬", "诸葛", "諸葛", "上官", "司徒", "东方", "東方", "夏侯", "皇甫", "尉迟", "尉遲",
    "公孙", "公孫", "慕容", "令狐", "宇文", "长孙", "長孫", "端木", "南宫", "南宮", "申屠", "闻人", "聞人", "轩辕",
    "軒轅", "独孤", "獨孤", "西门", "西門", "百里", "呼延", "东郭",
];
const HANGUL_FAMILIES: [&str; 9] = ["남궁", "황보", "제갈", "사공", "선우", "서문", "독고", "동방", "망절"];
/// The longest name without spaces whose first letter is taken as the last name.
const LONGEST_SIMPLE_NAME: usize = 3;

/// The parts of a name; an empty text for a part that is not there.
#[derive(Default)]
pub(super) struct NameParts {
    pub(super) prefix: String,
    pub(super) given: String,
    pub(super) middle: String,
    pub(super) family: String,
    pub(super) suffix: String,
    pub(super) nickname: String,
}

/// The parts of the name in `text`; `None` without a name, or in letters Apple does not read either.
pub(super) fn read(text: &str) -> Option<NameParts> {
    let writing = text.chars().find_map(writing_of_letter)?;
    let (before, after) = text.split_once(',').unwrap_or((text, ""));
    let (first, second) = (words_of(before), words_of(after));
    match writing {
        Writing::Han | Writing::Hiragana | Writing::Katakana | Writing::Hangul => Some(east_asian(&first, writing)),
        Writing::Alphabet if text.chars().find(|letter| letter.is_alphabetic()).is_some_and(is_latin) => {
            Some(in_words(first, second))
        }
        _ => None,
    }
}

fn is_latin(letter: char) -> bool {
    matches!(u32::from(letter), 0x41..=0x24F | 0x1E00..=0x1EFF | 0x2C60..=0x2C7F | 0xA720..=0xA7FF)
}

/// The words with a letter in them, without what stands in round brackets.
fn words_of(text: &str) -> Vec<String> {
    let mut depth = 0;
    let outside: String = text
        .chars()
        .filter(|&letter| {
            match letter {
                '(' => depth += 1,
                ')' => depth -= 1,
                _ => return depth <= 0,
            }
            false
        })
        .collect();
    let edge = |letter: char| !letter.is_alphanumeric() && !".'’\"“”".contains(letter);
    outside
        .split(|letter: char| letter.is_whitespace() || matches!(letter, ',' | '\u{30FB}'))
        .map(|word| word.trim_matches(edge).to_string())
        .filter(|word| word.chars().any(char::is_alphabetic))
        .collect()
}

fn east_asian(words: &[String], writing: Writing) -> NameParts {
    let mut parts = NameParts::default();
    if let [family, given @ ..] = words {
        if !given.is_empty() {
            parts.family = family.clone();
            parts.given = given.join(" ");
            return parts;
        }
    }
    let name = words.first().map_or("", |word| word.as_str());
    let length = name.chars().count();
    let compound = HAN_FAMILIES
        .iter()
        .chain(&HANGUL_FAMILIES)
        .find(|family| name.starts_with(**family) && length > family.chars().count());
    let family = match compound {
        Some(family) => family.len(),
        None if matches!(writing, Writing::Han | Writing::Hangul) && (2..=LONGEST_SIMPLE_NAME).contains(&length) => {
            name.chars().next().map_or(0, char::len_utf8)
        }
        None => 0,
    };
    parts.family = name[..family].into();
    parts.given = name[family..].into();
    parts
}

fn plain(word: &str) -> String {
    word.chars()
        .filter(|letter| letter.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

fn is_title(word: &str) -> bool {
    let plain = plain(word);
    let needs_stop = TITLES_WITH_STOP.contains(&plain.as_str());
    TITLES.contains(&plain.as_str()) && (!needs_stop || word.ends_with('.'))
}

fn comes_after(word: &str) -> bool {
    LETTERS_AFTER.contains(&plain(word).as_str())
}

/// A name in Latin letters. With words after a comma, the last name comes first.
fn in_words(mut words: Vec<String>, mut after: Vec<String>) -> NameParts {
    let mut parts = NameParts::default();
    let mut suffix = Vec::new();
    while !after.is_empty() && after.last().is_some_and(|word| comes_after(word)) {
        suffix.extend(after.pop());
    }
    let last_first = !after.is_empty();
    let names = if last_first { &mut after } else { &mut words };
    if !last_first && names.len() > 1 && is_title(&names[0]) {
        parts.prefix = names.remove(0);
    }
    while suffix.is_empty() && names.len() > 1 && names.last().is_some_and(|word| comes_after(word)) {
        suffix.extend(names.pop());
    }
    suffix.reverse();
    parts.suffix = suffix.join(" ");
    if last_first {
        parts.family = words.join(" ");
        (parts.given, parts.middle) = first_names(&after);
        return parts;
    }
    let formal = !parts.prefix.is_empty() || !parts.suffix.is_empty();
    match &words[..] {
        [] => {}
        [only] if formal || comes_after(only) || only.starts_with("O'") || only.starts_with("O’") => {
            parts.family = only.clone()
        }
        [only] => parts.given = only.clone(),
        _ => {
            let last = words.len() - 1;
            let start = (1..last)
                .find(|&at| FAMILY_STARTS.contains(&words[at].to_lowercase().as_str()))
                .unwrap_or(last);
            parts.family = words[start..].join(" ");
            (parts.given, parts.middle) = first_names(&words[..start]);
        }
    }
    parts
}

/// First and middle names: usual pairs and "Ann and Bob" stay together.
fn first_names(words: &[String]) -> (String, String) {
    let starts_pair = |word: &String| FIRST_OF_DOUBLE_NAMES.contains(&word.to_lowercase().as_str());
    let joins = |word: &String| SECOND_FIRST_NAMES.contains(&word.to_lowercase().as_str());
    let together = match words {
        [_, and, _, ..] if and == "and" => 3,
        [first, second, ..] if starts_pair(first) && joins(second) => 2,
        _ => words.len().min(1),
    };
    (words[..together].join(" "), words[together..].join(" "))
}
