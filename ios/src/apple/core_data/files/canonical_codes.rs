//! Tidies up the names of languages and places: "zh_hans_cn" is "zh_CN", "English" is "en".
//!
//! Used by `super::{locale, locale_identifiers}`. Reads `canonical_codes.tsv` (measured on an iPhone 18.5)
//! and uses `language_data::split_locale` for the words after an "@".
//!
//! A name holds a language, maybe a script, and maybe a region. An underscore before the region makes it a
//! place ("zh_CN"), a hyphen a language ("zh-Hans-CN"), and each is kept as it was written.
//!
//! Main parts, in order: `Tables`, `Tidied` and how it is read, and the two ways to write it.

use std::collections::HashMap;
use std::sync::OnceLock;

use crate::apple::core_data::language_data;

const ROWS: &str = include_str!("canonical_codes.tsv");

#[derive(Default)]
struct Tables {
    languages: HashMap<&'static str, &'static str>,
    usual_scripts: HashMap<&'static str, &'static str>,
    names: HashMap<&'static str, &'static str>,
    tags: Vec<(&'static str, &'static str)>,
}

fn tables() -> &'static Tables {
    static TABLES: OnceLock<Tables> = OnceLock::new();
    TABLES.get_or_init(|| {
        let mut tables = Tables::default();
        for row in ROWS.lines().filter(|row| !row.starts_with('#')) {
            let mut words = row.split('\t');
            let (Some(kind), Some(from), Some(into)) = (words.next(), words.next(), words.next()) else {
                continue;
            };
            match kind {
                "language" => drop(tables.languages.insert(from, into)),
                "script" => drop(tables.usual_scripts.insert(from, into)),
                "name" => drop(tables.names.insert(from, into)),
                _ => tables.tags.push((from, into)),
            }
        }
        // "zh-min-nan" goes before a shorter tag it begins with.
        tables.tags.sort_by_key(|(tag, _)| std::cmp::Reverse(tag.len()));
        tables
    })
}

/// A name taken apart, with all codes as the phone writes them.
#[derive(Default)]
struct Tidied {
    language: String,
    script: Option<String>,
    /// What stands before the region, and the region.
    region: Option<(char, String)>,
    /// Everything after that, with what stands before it.
    rest: String,
}

fn is_separator(letter: char) -> bool {
    matches!(letter, '-' | '_')
}

/// The word after the separator that `text` begins with, and what follows it.
fn next_word(text: &str) -> Option<(char, &str, &str)> {
    let separator = text.chars().next().filter(|&letter| is_separator(letter))?;
    let after = &text[1..];
    let end = after
        .find(|letter: char| !letter.is_ascii_alphanumeric())
        .unwrap_or(after.len());
    Some((separator, &after[..end], &after[end..]))
}

fn with_capital(word: &str) -> String {
    let (first, others) = word.split_at(1);
    first.to_ascii_uppercase() + &others.to_ascii_lowercase()
}

fn is_region(word: &str) -> bool {
    word.len() == 2 && word.bytes().all(|letter| letter.is_ascii_alphabetic())
        || word.len() == 3 && word.bytes().all(|letter| letter.is_ascii_digit())
}

/// Regions that have another code now.
fn region_now(language: &str, region: String) -> String {
    match (language, region.as_str()) {
        ("cs", "CS") => "CZ",
        (_, "CS" | "YU") => "RS",
        (_, "UK") => "GB",
        (_, "TP") => "TL",
        _ => return region,
    }
    .to_string()
}

/// A registered tag at the start of `base`, such as "zh-min-nan", replaced by its language.
fn without_tag(base: &str) -> Option<String> {
    let small = base.to_ascii_lowercase();
    tables().tags.iter().find_map(|(tag, language)| {
        let after = small.strip_prefix(tag)?;
        (after.is_empty() || after.starts_with('-')).then(|| language.to_string() + &base[tag.len()..])
    })
}

impl Tidied {
    fn read(base: &str) -> Tidied {
        let end = base
            .find(|letter: char| !letter.is_ascii_alphabetic())
            .unwrap_or(base.len());
        let small = base[..end].to_ascii_lowercase();
        let known = tables().languages.get(small.as_str());
        let mut found = Tidied {
            language: known.map_or(small, |code| code.to_string()),
            ..Tidied::default()
        };
        let mut left = &base[end..];
        if let Some((_, word, after)) = next_word(left) {
            if word.len() == 4 && word.bytes().all(|letter| letter.is_ascii_alphabetic()) {
                let script = with_capital(word);
                let is_usual = tables().usual_scripts.get(found.language.as_str()) == Some(&script.as_str());
                found.script = (!is_usual).then_some(script);
                left = after;
            }
        }
        if let Some((separator, word, after)) = next_word(left).filter(|(_, word, _)| is_region(word)) {
            let region = region_now(&found.language, word.to_ascii_uppercase());
            found.region = Some((separator, region));
            left = after;
        }
        found.settle_old_serbian();
        found.rest = found.read_rest(left);
        found
    }

    /// Serbo-Croatian of a country is the country's own language now.
    fn settle_old_serbian(&mut self) {
        let region = self.region.as_ref().map(|(_, region)| region.as_str());
        if self.language == "sh" && self.script.is_none() {
            match region {
                Some("RS") => self.language = "sr".to_string(),
                Some("HR") => self.language = "hr".to_string(),
                _ => {}
            }
        }
    }

    /// Variants: capitals after a place, small letters after a language.
    fn read_rest(&self, left: &str) -> String {
        let Some((separator, word, after)) = next_word(left).filter(|(_, word, _)| !word.is_empty()) else {
            return left.to_string();
        };
        // The usual German spelling of its time.
        if self.language == "de" && word == "1901" {
            return after.to_string();
        }
        match (&self.region, separator) {
            (Some(('_', _)), '_') => left.to_ascii_uppercase(),
            (Some(('_', _)), _) => left.to_string(),
            _ => left.replace('_', "-").to_ascii_lowercase(),
        }
    }

    /// Whether the script is the one everybody expects in the region.
    fn has_script_of_region(&self) -> bool {
        match (self.script.as_deref(), &self.region) {
            (Some("Hans"), Some(('_', region))) => matches!(region.as_str(), "CN" | "SG"),
            (Some("Hant"), Some(('_', region))) => matches!(region.as_str(), "TW" | "HK" | "MO"),
            _ => false,
        }
    }

    fn written(&self, tells_script: bool) -> String {
        let script = self.script.as_ref().filter(|_| tells_script);
        let mut text = self.language.clone();
        if let Some(script) = script {
            text = text + "-" + script;
        }
        if let Some((separator, region)) = &self.region {
            text.push(*separator);
            text.push_str(region);
        }
        text + &self.rest
    }

    fn as_language(&self) -> String {
        let is_whole = self.rest.is_empty() && self.script.is_none() && self.language == "zh";
        match &self.region {
            Some(('_', region)) if is_whole && region == "CN" => "zh-Hans".to_string(),
            Some(('_', region)) if is_whole && region == "TW" => "zh-Hant".to_string(),
            Some(('_', region)) => {
                let rest = if self.language == "en" && region == "US" && self.rest == "_POSIX" {
                    "-POSIX"
                } else {
                    ""
                };
                let script = self.script.iter().map(|script| format!("-{script}"));
                format!("{}{}-{region}{rest}", self.language, script.collect::<String>())
            }
            None if self.rest.starts_with("__") => self.language.clone(),
            _ => self.written(true),
        }
    }
}

/// The words after an "@", in order.
fn keywords(raw: &str) -> String {
    let mut found = language_data::split_locale(raw).keywords;
    if found.is_empty() {
        return String::new();
    }
    found.sort();
    let pairs: Vec<String> = found.into_iter().map(|(key, value)| format!("{key}={value}")).collect();
    format!("@{}", pairs.join(";"))
}

fn tidied(raw: &str, write: impl Fn(&Tidied) -> String) -> String {
    if !raw.is_ascii() {
        return String::new();
    }
    let base = raw.split('@').next().unwrap_or(raw);
    if let Some(code) = tables().names.get(base) {
        return code.to_string();
    }
    let replaced = without_tag(base);
    write(&Tidied::read(replaced.as_deref().unwrap_or(base))) + &keywords(raw)
}

/// `+canonicalLocaleIdentifierFromString:`, which is also what a new locale calls itself.
pub(super) fn canonical_locale(raw: &str) -> String {
    tidied(raw, |name| name.written(!name.has_script_of_region()))
}

/// `+canonicalLanguageIdentifierFromString:`
pub(super) fn canonical_language(raw: &str) -> String {
    tidied(raw, Tidied::as_language)
}
