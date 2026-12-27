//! Script detection, language scoring, lexical/name/lemma/sentiment tagging, and token vectors.
//!
//! Used by `super::{engine, tagger, linguistic_tagger, recognizer, contextual}`. Uses
//! `unicode_script::UnicodeScript`.
//!
//! Main parts, in order: `detect_script`, `detect_languages`, `tag_for_token`, lemmatization and
//! sentiment helpers, and `deterministic_token_vector`.

use super::engine::{TextToken, TokenKind};
use std::collections::HashMap;
use unicode_script::{Script, UnicodeScript};

/// Returns the dominant ISO 15924 script code for `input`.
pub(super) fn detect_script(input: &str) -> &'static str {
    let mut counts: HashMap<&'static str, usize> = HashMap::new();
    let mut has_kana = false;
    for character in input.chars() {
        if !character.is_alphabetic() {
            continue;
        }
        let script = character.script();
        if matches!(script, Script::Hiragana | Script::Katakana) {
            has_kana = true;
        }
        let code = match script {
            Script::Latin => "Latn",
            Script::Cyrillic => "Cyrl",
            Script::Greek => "Grek",
            Script::Arabic => "Arab",
            Script::Hebrew => "Hebr",
            Script::Devanagari => "Deva",
            Script::Bengali => "Beng",
            Script::Tamil => "Taml",
            Script::Telugu => "Telu",
            Script::Kannada => "Knda",
            Script::Malayalam => "Mlym",
            Script::Gujarati => "Gujr",
            Script::Gurmukhi => "Guru",
            Script::Oriya => "Orya",
            Script::Sinhala => "Sinh",
            Script::Thai => "Thai",
            Script::Lao => "Laoo",
            Script::Khmer => "Khmr",
            Script::Myanmar => "Mymr",
            Script::Tibetan => "Tibt",
            Script::Georgian => "Geor",
            Script::Armenian => "Armn",
            Script::Ethiopic => "Ethi",
            Script::Cherokee => "Cher",
            Script::Hangul => "Kore",
            Script::Hiragana | Script::Katakana => "Jpan",
            Script::Han => "Hans",
            _ => continue,
        };
        *counts.entry(code).or_insert(0) += 1;
    }
    if has_kana {
        return "Jpan";
    }
    counts
        .into_iter()
        .max_by_key(|&(_, count)| count)
        .map_or("Zyyy", |(code, _)| code)
}

/// Scores candidate BCP-47 languages for `input`, applying optional hints and constraints.
pub(super) fn detect_languages(
    input: &str,
    hints: &HashMap<String, f64>,
    constraints: &[String],
) -> Vec<(String, f64)> {
    let mut scores: HashMap<String, f64> = HashMap::new();
    match detect_script(input) {
        "Jpan" => {
            scores.insert("ja".to_string(), 10.0);
        }
        "Kore" => {
            scores.insert("ko".to_string(), 10.0);
        }
        "Hans" => {
            scores.insert("zh-Hans".to_string(), 9.0);
            scores.insert("zh-Hant".to_string(), 2.0);
        }
        "Grek" => {
            scores.insert("el".to_string(), 10.0);
        }
        "Hebr" => {
            scores.insert("he".to_string(), 10.0);
        }
        "Arab" => {
            if input
                .chars()
                .any(|character| matches!(character, 'پ' | 'چ' | 'ژ' | 'گ'))
            {
                scores.insert("fa".to_string(), 9.0);
                scores.insert("ar".to_string(), 2.0);
            } else {
                scores.insert("ar".to_string(), 9.0);
                scores.insert("fa".to_string(), 1.0);
            }
        }
        "Deva" => {
            scores.insert("hi".to_string(), 10.0);
        }
        "Thai" => {
            scores.insert("th".to_string(), 10.0);
        }
        "Beng" => {
            scores.insert("bn".to_string(), 10.0);
        }
        "Taml" => {
            scores.insert("ta".to_string(), 10.0);
        }
        "Cyrl" => {
            if input
                .chars()
                .any(|character| matches!(character, 'ї' | 'є' | 'ґ' | 'і'))
            {
                scores.insert("uk".to_string(), 10.0);
                scores.insert("ru".to_string(), 2.0);
            } else {
                scores.insert("ru".to_string(), 9.0);
                scores.insert("bg".to_string(), 1.5);
                scores.insert("uk".to_string(), 1.0);
            }
        }
        "Latn" => score_latin_languages(input, &mut scores),
        _ => {}
    }

    for (language, weight) in hints {
        if *weight > 0.0 {
            *scores.entry(language.clone()).or_insert(0.0) += weight * 3.0;
        }
    }
    if !constraints.is_empty() {
        scores.retain(|language, _| constraints.iter().any(|allowed| allowed == language));
        if scores.is_empty() {
            for allowed in constraints {
                scores.insert(allowed.clone(), 1.0);
            }
        }
    }
    let total: f64 = scores.values().sum();
    if total <= 0.0 {
        return Vec::new();
    }
    let mut ranked: Vec<(String, f64)> = scores
        .into_iter()
        .map(|(language, value)| (language, value / total))
        .collect();
    ranked.sort_by(|left, right| {
        right
            .1
            .total_cmp(&left.1)
            .then_with(|| (right.0 == "en").cmp(&(left.0 == "en")))
            .then_with(|| left.0.cmp(&right.0))
    });
    ranked
}

fn score_latin_languages(input: &str, scores: &mut HashMap<String, f64>) {
    const LEXICONS: &[(&str, &[&str])] = &[
        (
            "en",
            &[
                "the", "and", "is", "in", "to", "of", "for", "with", "that", "this", "are", "was", "were", "be",
                "been", "have", "has", "had", "you", "they", "their", "from", "will", "would", "can", "could", "about",
                "into", "over", "after", "great", "good", "hello", "world",
            ],
        ),
        (
            "es",
            &[
                "el", "la", "los", "las", "de", "que", "y", "en", "por", "para", "con", "una", "hola", "mundo", "como",
                "esta", "espanol", "prueba", "pero", "donde",
            ],
        ),
        (
            "fr",
            &[
                "le", "la", "les", "de", "des", "et", "est", "dans", "pour", "avec", "une", "bonjour", "monde", "vous",
                "nous", "pas", "suis", "je", "comment", "allez",
            ],
        ),
        (
            "de",
            &[
                "der", "die", "das", "und", "ist", "in", "zu", "den", "mit", "auf", "nicht", "ein", "eine", "hallo",
                "welt", "ich", "war", "waren", "sind", "ueber", "fuer", "auch", "noch", "aber",
            ],
        ),
        (
            "it",
            &[
                "il", "la", "lo", "che", "di", "per", "con", "una", "sono", "ciao", "mondo", "non", "nel", "della",
                "questo",
            ],
        ),
        (
            "pt",
            &[
                "o", "a", "os", "as", "de", "que", "e", "em", "para", "com", "uma", "nao", "ola", "mundo", "voce",
                "esta",
            ],
        ),
        (
            "nl",
            &[
                "de", "het", "een", "van", "en", "in", "op", "voor", "met", "niet", "zijn", "dat", "hallo", "wereld",
            ],
        ),
        (
            "sv",
            &[
                "och", "att", "det", "som", "for", "med", "inte", "har", "var", "hej", "varlden",
            ],
        ),
        (
            "tr",
            &["ve", "bir", "bu", "icin", "ile", "olarak", "daha", "merhaba", "dunya"],
        ),
        (
            "pl",
            &["i", "w", "na", "nie", "do", "sie", "jest", "ze", "to", "czesc", "swiat"],
        ),
    ];
    let lower = input.to_lowercase();
    for character in lower.chars() {
        match character {
            'ñ' | '¿' | '¡' => *scores.entry("es".to_string()).or_insert(0.0) += 4.0,
            'ß' | 'ä' | 'ö' | 'ü' => *scores.entry("de".to_string()).or_insert(0.0) += 3.0,
            'ç' | 'œ' | 'è' | 'ê' => *scores.entry("fr".to_string()).or_insert(0.0) += 2.5,
            'ã' | 'õ' => *scores.entry("pt".to_string()).or_insert(0.0) += 3.5,
            'ł' | 'ą' | 'ę' | 'ś' | 'ź' | 'ż' => *scores.entry("pl".to_string()).or_insert(0.0) += 4.0,
            'ğ' | 'ş' | 'ı' => *scores.entry("tr".to_string()).or_insert(0.0) += 4.0,
            'å' => *scores.entry("sv".to_string()).or_insert(0.0) += 3.0,
            _ => {}
        }
    }
    for word in lower.split(|character: char| !character.is_alphabetic()) {
        if word.is_empty() {
            continue;
        }
        let mut matched_languages = Vec::new();
        for &(language, vocabulary) in LEXICONS {
            if vocabulary.contains(&word) {
                matched_languages.push(language);
            }
        }
        let weight = if matched_languages.len() > 1 { 0.75 } else { 2.0 };
        for language in matched_languages {
            *scores.entry(language.to_string()).or_insert(0.0) += weight;
        }
        if word.len() >= 5 {
            if word.ends_with("ing") || word.ends_with("tion") || word.ends_with("ly") {
                *scores.entry("en".to_string()).or_insert(0.0) += 0.75;
            }
            if word.ends_with("ung") || word.ends_with("keit") || word.ends_with("heit") || word.contains("sch") {
                *scores.entry("de".to_string()).or_insert(0.0) += 0.75;
            }
            if word.ends_with("eau") || word.ends_with("eux") || word.ends_with("oir") {
                *scores.entry("fr".to_string()).or_insert(0.0) += 0.75;
            }
            if word.ends_with("ando") || word.ends_with("iendo") || word.ends_with("dad") {
                *scores.entry("es".to_string()).or_insert(0.0) += 0.75;
            }
        }
    }
    if scores.is_empty() && input.chars().any(char::is_alphabetic) {
        scores.insert("en".to_string(), 1.0);
    }
}

/// Computes the Natural Language tag string for `token` under `scheme`.
pub(super) fn tag_for_token(token: &TextToken, scheme: &str, language_override: Option<&str>) -> Option<String> {
    match scheme {
        "TokenType" => Some(
            match token.kind {
                TokenKind::Word => "Word",
                TokenKind::Punctuation => "Punctuation",
                TokenKind::Whitespace => "Whitespace",
                TokenKind::Other => "Other",
            }
            .to_string(),
        ),
        "Script" => Some(detect_script(&token.text).to_string()),
        "Language" => {
            if let Some(language) = language_override {
                return Some(language.to_string());
            }
            let ranked = detect_languages(&token.text, &HashMap::new(), &[]);
            Some(
                ranked
                    .first()
                    .map_or_else(|| "und".to_string(), |(code, _)| code.clone()),
            )
        }
        "Lemma" => (token.kind == TokenKind::Word).then(|| lemmatize(&token.text)),
        "Sentiment" => Some(format!("{:.2}", sentiment_score(&token.text))),
        "NameType" => name_type_tag(token).map(str::to_string),
        "NameTypeOrLexicalClass" => name_type_tag(token)
            .or_else(|| Some(lexical_class_tag(token)))
            .map(str::to_string),
        "LexicalClass" => Some(lexical_class_tag(token).to_string()),
        _ => None,
    }
}

fn name_type_tag(token: &TextToken) -> Option<&'static str> {
    if token.kind != TokenKind::Word {
        return None;
    }
    let first = token.text.chars().next()?;
    if !first.is_uppercase() || token.text.len() < 2 {
        return None;
    }
    let lower = token.text.to_lowercase();
    if matches!(
        lower.as_str(),
        "apple" | "google" | "microsoft" | "openai" | "meta" | "amazon" | "inc" | "corp" | "llc"
    ) {
        return Some("OrganizationName");
    }
    if matches!(
        lower.as_str(),
        "london" | "paris" | "tokyo" | "california" | "utah" | "america" | "europe" | "asia" | "earth"
    ) {
        return Some("PlaceName");
    }
    (!token.sentence_start).then_some("PersonalName")
}

fn lexical_class_tag(token: &TextToken) -> &'static str {
    match token.kind {
        TokenKind::Whitespace => {
            if token.text.contains('\n') {
                "ParagraphBreak"
            } else {
                "Whitespace"
            }
        }
        TokenKind::Punctuation => match token.text.as_str() {
            "." | "!" | "?" | "\u{3002}" | "\u{FF01}" | "\u{FF1F}" => "SentenceTerminator",
            "(" | "[" | "{" => "OpenParenthesis",
            ")" | "]" | "}" => "CloseParenthesis",
            "\"" | "\u{201C}" | "\u{2018}" => "OpenQuote",
            "\u{201D}" | "\u{2019}" => "CloseQuote",
            "-" | "\u{2013}" | "\u{2014}" => "Dash",
            _ => "Punctuation",
        },
        TokenKind::Other => "Other",
        TokenKind::Word => classify_word(&token.text),
    }
}

fn classify_word(word: &str) -> &'static str {
    if word.chars().all(|character| character.is_numeric() || character == '.') {
        return "Number";
    }
    let lower = word.to_lowercase();
    if matches!(
        lower.as_str(),
        "i" | "you"
            | "he"
            | "she"
            | "it"
            | "we"
            | "they"
            | "me"
            | "him"
            | "her"
            | "us"
            | "them"
            | "my"
            | "your"
            | "his"
            | "its"
            | "our"
            | "their"
            | "who"
            | "whom"
            | "whose"
    ) {
        "Pronoun"
    } else if matches!(
        lower.as_str(),
        "a" | "an" | "the" | "this" | "that" | "these" | "those" | "some" | "any" | "each" | "every" | "all" | "both"
    ) {
        "Determiner"
    } else if matches!(
        lower.as_str(),
        "in" | "on"
            | "at"
            | "to"
            | "for"
            | "with"
            | "by"
            | "from"
            | "of"
            | "about"
            | "into"
            | "through"
            | "over"
            | "under"
            | "between"
            | "after"
            | "before"
    ) {
        "Preposition"
    } else if matches!(
        lower.as_str(),
        "and" | "or" | "but" | "nor" | "so" | "yet" | "because" | "although" | "while" | "if" | "unless" | "until"
    ) {
        "Conjunction"
    } else if matches!(
        lower.as_str(),
        "oh" | "wow" | "hey" | "ouch" | "alas" | "hello" | "hi" | "goodbye"
    ) {
        "Interjection"
    } else if (lower.ends_with("ly") && lower.len() > 4)
        || matches!(
            lower.as_str(),
            "not" | "never" | "always" | "often" | "very" | "here" | "there" | "now" | "then" | "soon" | "well"
        )
    {
        "Adverb"
    } else if matches!(
        lower.as_str(),
        "be" | "am"
            | "is"
            | "are"
            | "was"
            | "were"
            | "been"
            | "have"
            | "has"
            | "had"
            | "do"
            | "does"
            | "did"
            | "go"
            | "went"
            | "gone"
            | "run"
            | "walk"
            | "jump"
            | "play"
            | "make"
            | "made"
            | "take"
            | "took"
            | "see"
            | "saw"
            | "say"
            | "said"
            | "get"
            | "got"
            | "give"
            | "gave"
            | "can"
            | "will"
            | "would"
            | "should"
            | "could"
    ) || (lower.len() > 4 && (lower.ends_with("ing") || lower.ends_with("ed")))
    {
        "Verb"
    } else if (lower.len() > 4
        && (lower.ends_with("ful")
            || lower.ends_with("less")
            || lower.ends_with("ous")
            || lower.ends_with("ive")
            || lower.ends_with("able")
            || lower.ends_with("ible")))
        || matches!(
            lower.as_str(),
            "good"
                | "bad"
                | "big"
                | "small"
                | "fast"
                | "slow"
                | "happy"
                | "sad"
                | "red"
                | "blue"
                | "green"
                | "new"
                | "old"
                | "great"
                | "high"
                | "low"
        )
    {
        "Adjective"
    } else {
        "Noun"
    }
}

fn lemmatize(word: &str) -> String {
    let lower = word.to_lowercase();
    match lower.as_str() {
        "am" | "is" | "are" | "was" | "were" | "been" | "being" => return "be".to_string(),
        "has" | "had" | "having" => return "have".to_string(),
        "does" | "did" | "done" | "doing" => return "do".to_string(),
        "went" | "gone" | "goes" | "going" => return "go".to_string(),
        "ran" | "running" => return "run".to_string(),
        "made" | "making" => return "make".to_string(),
        "better" | "best" => return "good".to_string(),
        "worse" | "worst" => return "bad".to_string(),
        "children" => return "child".to_string(),
        "mice" => return "mouse".to_string(),
        _ => {}
    }
    if lower.len() > 5 && lower.ends_with("ies") {
        format!("{}y", &lower[..lower.len() - 3])
    } else if lower.len() > 5 && lower.ends_with("ing") {
        lower[..lower.len() - 3].to_string()
    } else if lower.len() > 4
        && (lower.ends_with("ed") || lower.ends_with("ches") || lower.ends_with("shes") || lower.ends_with("xes"))
    {
        lower[..lower.len() - 2].to_string()
    } else if lower.len() > 3 && lower.ends_with('s') && !lower.ends_with("ss") {
        lower[..lower.len() - 1].to_string()
    } else {
        lower
    }
}

fn sentiment_score(text: &str) -> f64 {
    const POSITIVE: &[&str] = &[
        "good",
        "great",
        "awesome",
        "love",
        "happy",
        "excellent",
        "wonderful",
        "best",
        "nice",
        "amazing",
        "fun",
        "win",
    ];
    const NEGATIVE: &[&str] = &[
        "bad", "terrible", "hate", "sad", "awful", "worst", "horrible", "angry", "fail", "broken", "poor", "ugly",
    ];
    let mut score = 0.0f64;
    let mut matches = 0usize;
    for word in text.to_lowercase().split(|character: char| !character.is_alphabetic()) {
        if POSITIVE.contains(&word) {
            score += 1.0;
            matches += 1;
        } else if NEGATIVE.contains(&word) {
            score -= 1.0;
            matches += 1;
        }
    }
    if matches == 0 {
        0.0
    } else {
        (score / matches as f64).clamp(-1.0, 1.0)
    }
}

/// Computes a deterministic unit-normalized feature vector for `token` of length `dimension`.
pub(super) fn deterministic_token_vector(token: &str, dimension: usize) -> Vec<f64> {
    let mut values = vec![0.0f64; dimension];
    let lower = token.to_lowercase();
    let bytes = lower.as_bytes();
    for window in 1..=3 {
        if bytes.len() < window {
            continue;
        }
        for gram in bytes.windows(window) {
            let mut hash = 0x811C_9DC5u32;
            for &byte in gram {
                hash ^= u32::from(byte);
                hash = hash.wrapping_mul(0x0100_0193);
            }
            let slot = (hash as usize) % dimension;
            let sign = if (hash >> 31) == 0 { 1.0 } else { -1.0 };
            values[slot] += sign;
        }
    }
    let norm = values.iter().map(|value| value * value).sum::<f64>().sqrt();
    if norm > 0.0 {
        for value in &mut values {
            *value /= norm;
        }
    }
    values
}
