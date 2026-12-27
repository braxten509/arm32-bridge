//! The English word lists: whether a word is spelled right, what was meant, and how a beginning goes on.
//!
//! Used by `super`. Uses the `spellbook` library, `core_data::string`, `english_words.txt` (from SCOWL, see
//! `license.txt`) and `english_endings.txt`.
//!
//! Main parts, in order: the languages, reading a word list, looking words up, how unlike two words are, and going on
//! from a beginning.

use std::sync::OnceLock;

use spellbook::Dictionary;

use crate::apple::core_data::string;
use crate::apple::shared::counted;
use crate::apple_objects::runtime;

/// A word a line, with its endings after a slash; after a tab the letters of the only languages that have it.
const WORDS: &str = include_str!("english_words.txt");
/// The endings and beginnings words take, and which letters are often mixed up, as Hunspell writes them.
const ENDINGS: &str = include_str!("english_endings.txt");
/// The longest part an ending takes away from its word.
const LONGEST_CUT: usize = 2;
const MOST_COMPLETIONS: usize = 30;

/// A kind of English with its own word list.
pub(super) struct Language {
    pub(super) name: &'static str,
    letter: char,
    read: OnceLock<Option<Dictionary>>,
}

static LANGUAGES: [Language; 4] = [
    language("en_US", 'U'),
    language("en_GB", 'B'),
    language("en_AU", 'A'),
    language("en_CA", 'C'),
];

const fn language(name: &'static str, letter: char) -> Language {
    Language {
        name,
        letter,
        read: OnceLock::new(),
    }
}

pub(super) fn languages() -> impl Iterator<Item = &'static Language> {
    LANGUAGES.iter()
}

/// The word list for a name such as "en_US", "en-GB" or "en"; other places' English is taken as British.
pub(super) fn language_named(name: &str) -> Option<&'static Language> {
    let name = name.replace('-', "_");
    let mut parts = name.split('_');
    if !parts.next()?.eq_ignore_ascii_case("en") {
        return None;
    }
    let Some(place) = parts.next_back() else {
        return LANGUAGES.first();
    };
    let is_wanted = |language: &&Language| language.name[3..].eq_ignore_ascii_case(place);
    LANGUAGES.iter().find(is_wanted).or(LANGUAGES.get(1))
}

impl Language {
    /// Its words, each with the names of its endings.
    fn entries(&self) -> impl Iterator<Item = &'static str> + '_ {
        WORDS.lines().filter_map(|line| match line.split_once('\t') {
            Some((entry, letters)) => letters.contains(self.letter).then_some(entry),
            None => Some(line),
        })
    }

    /// Read when it is first asked for.
    fn dictionary(&self) -> Option<&Dictionary> {
        let read = || {
            let entries: Vec<&str> = self.entries().collect();
            let list = format!("{}\n{}\n", entries.len(), entries.join("\n"));
            Dictionary::new(ENDINGS, &list).ok()
        };
        self.read.get_or_init(read).as_ref()
    }

    /// Letters with marks, as in "naïve", are also right where the list has the word without them.
    pub(super) fn knows(&self, word: &str) -> bool {
        if matches!(word.to_ascii_lowercase().as_str(), "ok" | "lol") {
            return true;
        }
        self.dictionary().is_none_or(|words| {
            words.check(word)
                || (word.chars().count() <= 3 && words.check(&word.to_uppercase()))
                || (!word.is_ascii() && words.check(&without_marks(word)))
        })
    }

    /// Words that may have been meant, the likeliest first, excluding the input word itself.
    pub(super) fn guesses(&self, word: &str) -> Vec<String> {
        let mut found = Vec::new();
        if let Some(words) = self.dictionary() {
            words.suggest(word, &mut found);
        }
        found.retain(|guess| !guess.eq_ignore_ascii_case(word));
        // What the library finds, with the nearest words first.
        found.sort_by_key(|guess| strangeness(word, guess));
        found
    }

    /// Words that begin with `part`, which is in small letters: the shortest first, then by the alphabet.
    pub(super) fn completions(&self, part: &str) -> Vec<String> {
        let mut found: Vec<String> = Vec::new();
        for entry in self.entries() {
            let (word, names) = entry.split_once('/').unwrap_or((entry, ""));
            let small = word.to_lowercase();
            let cut = small.char_indices().rev().nth(LONGEST_CUT - 1).map_or(0, |(at, _)| at);
            if small.starts_with(part) {
                found.push(word.to_string());
            } else if !part.starts_with(&small[..cut]) || cut == 0 {
                continue;
            }
            let longer = endings().iter().filter(|ending| names.contains(ending.name));
            let made = longer.filter_map(|ending| ending.put_on(word));
            found.extend(made.filter(|made| made.to_lowercase().starts_with(part)));
        }
        found.retain(|word| word.to_lowercase() != part && !word.contains('\''));
        // Names come after other words.
        found.sort_by_key(|word| {
            let is_name = word.starts_with(char::is_uppercase);
            (is_name, word.chars().count(), word.clone())
        });
        found.dedup();
        found.truncate(MOST_COMPLETIONS);
        found
    }
}

fn without_marks(word: &str) -> String {
    let object = string::make(word);
    // `NSDiacriticInsensitiveSearch`
    let plain = runtime::send(object, "stringByFoldingWithOptions:locale:", &[128, 0]);
    let plain = string::get(plain);
    counted::release(object);
    plain
}

/// How unlike two words are: every letter left out, put in, changed or swapped with the next counts, one that
/// is only missing its double counts less, and another first letter counts more.
fn strangeness(typed: &str, guess: &str) -> usize {
    const STEP: usize = 4;
    const DOUBLE: usize = 2;
    let typed: Vec<char> = typed.to_lowercase().chars().collect();
    let guess: Vec<char> = guess.to_lowercase().chars().collect();
    let mut costs = vec![vec![0; guess.len() + 1]; typed.len() + 1];
    for (from, row) in costs.iter_mut().enumerate() {
        row[0] = from * STEP;
    }
    for (to, cell) in costs[0].iter_mut().enumerate().skip(1) {
        *cell = to * STEP;
    }
    for from in 1..=typed.len() {
        for to in 1..=guess.len() {
            let (old, new) = (typed[from - 1], guess[to - 1]);
            let is_double = to > 1 && guess[to - 2] == new;
            let mut least = costs[from - 1][to - 1] + if old == new { 0 } else { STEP };
            least = least.min(costs[from - 1][to] + STEP);
            least = least.min(costs[from][to - 1] + if is_double { DOUBLE } else { STEP });
            if from > 1 && to > 1 && old == guess[to - 2] && typed[from - 2] == new {
                least = least.min(costs[from - 2][to - 2] + STEP);
            }
            costs[from][to] = least;
        }
    }
    let other_start = usize::from(typed.first() != guess.first());
    costs[typed.len()][guess.len()] + other_start
}

/// One way a word gets longer at its end.
struct Ending {
    name: char,
    cut: &'static str,
    added: &'static str,
    /// What the word must end with: letters, or lists of letters in brackets.
    after: &'static str,
}

fn endings() -> &'static [Ending] {
    static READ: OnceLock<Vec<Ending>> = OnceLock::new();
    let nothing_for_zero = |part: &'static str| if part == "0" { "" } else { part };
    READ.get_or_init(|| {
        let lines = ENDINGS.lines().filter_map(|line| line.strip_prefix("SFX "));
        let read = lines.filter_map(|line| {
            // The first line of each name has only three parts.
            let mut parts = line.split_whitespace();
            Some(Ending {
                name: parts.next()?.chars().next()?,
                cut: nothing_for_zero(parts.next()?),
                added: nothing_for_zero(parts.next()?),
                after: parts.next()?,
            })
        });
        read.collect()
    })
}

impl Ending {
    fn put_on(&self, word: &str) -> Option<String> {
        let kept = word.strip_suffix(self.cut)?;
        self.fits(word).then(|| format!("{kept}{}", self.added))
    }

    /// Looks at the word's last letters from the back.
    fn fits(&self, word: &str) -> bool {
        let mut letters = word.chars().rev();
        let mut left = self.after;
        while let Some(last) = left.chars().next_back() {
            if last == '.' {
                left = &left[..left.len() - 1];
                if letters.next().is_none() {
                    return false;
                }
                continue;
            }
            let start = if last == ']' { left.rfind('[') } else { None };
            let start = start.unwrap_or(left.len() - last.len_utf8());
            let list = left[start..].trim_matches(['[', ']']);
            let Some(letter) = letters.next() else {
                return false;
            };
            let is_there = match list.strip_prefix('^') {
                Some(others) => !others.contains(letter),
                None => list.contains(letter),
            };
            if !is_there {
                return false;
            }
            left = &left[..start];
        }
        true
    }
}
