//! Pure-Rust UTF-16 tokenizer for word, sentence, paragraph, and document ranges.
//!
//! Used by `super::{tokenizer, tagger, linguistic_tagger, contextual, language_rules}`. Re-exports
//! language and tagging helpers from `super::language_rules`.
//!
//! Main parts, in order: token constants and types, `tokenize`/`token_range_at`/`token_range_for`,
//! word/sentence/paragraph splitters, and character classification.

pub(super) use super::language_rules::{detect_languages, detect_script, deterministic_token_vector, tag_for_token};
use super::TextRange;

pub(super) const UNIT_WORD: isize = 0;
pub(super) const UNIT_SENTENCE: isize = 1;
pub(super) const UNIT_PARAGRAPH: isize = 2;
pub(super) const UNIT_DOCUMENT: isize = 3;

pub(super) const ATTRIBUTE_NUMERIC: usize = 1 << 0;
pub(super) const ATTRIBUTE_SYMBOLIC: usize = 1 << 1;
pub(super) const ATTRIBUTE_EMOJI: usize = 1 << 2;

pub(super) const OPTION_OMIT_WORDS: usize = 1 << 0;
pub(super) const OPTION_OMIT_PUNCTUATION: usize = 1 << 1;
pub(super) const OPTION_OMIT_WHITESPACE: usize = 1 << 2;
pub(super) const OPTION_OMIT_OTHER: usize = 1 << 3;
pub(super) const OPTION_JOIN_NAMES: usize = 1 << 4;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum TokenKind {
    Word,
    Punctuation,
    Whitespace,
    Other,
}

#[derive(Clone, Debug)]
pub(super) struct TextToken {
    pub(super) range: TextRange,
    pub(super) text: String,
    pub(super) kind: TokenKind,
    pub(super) attributes: usize,
}

/// Returns the total number of UTF-16 code units in `input`.
pub(super) fn utf16_length(input: &str) -> usize {
    input.encode_utf16().count()
}

/// Tokenizes `input` into UTF-16 spans for the requested `NLTokenUnit`.
pub(super) fn tokenize(input: &str, unit: isize) -> Vec<TextToken> {
    if input.is_empty() {
        return Vec::new();
    }
    match unit {
        UNIT_DOCUMENT => vec![TextToken {
            range: TextRange {
                location: 0,
                length: utf16_length(input),
            },
            text: input.to_string(),
            kind: TokenKind::Word,
            attributes: attributes_for_text(input),
        }],
        UNIT_PARAGRAPH => split_paragraphs(input),
        UNIT_SENTENCE => split_sentences(input),
        _ => split_words(input),
    }
}

/// Tokenizes `input` for `NLTokenizer`, omitting whitespace and punctuation for word units.
pub(super) fn tokenize_visible(input: &str, unit: isize) -> Vec<TextToken> {
    let tokens = tokenize(input, unit);
    if unit == UNIT_WORD {
        tokens
            .into_iter()
            .filter(|token| matches!(token.kind, TokenKind::Word | TokenKind::Other))
            .collect()
    } else {
        tokens
    }
}

/// Finds the visible `NLTokenizer` token containing UTF-16 `index`.
pub(super) fn visible_token_range_at(input: &str, unit: isize, index: usize) -> TextRange {
    for token in tokenize_visible(input, unit) {
        if index >= token.range.location && index < token.range.end() {
            return token.range;
        }
    }
    TextRange::not_found()
}

/// Expands `query` to the smallest span of visible `NLTokenizer` tokens covering `query`.
pub(super) fn visible_token_range_for(input: &str, unit: isize, query: TextRange) -> TextRange {
    let tokens = tokenize_visible(input, unit);
    if tokens.is_empty() {
        return TextRange::not_found();
    }
    if query.length == 0 {
        return visible_token_range_at(input, unit, query.location);
    }
    let query_end = query.end();
    let mut start: Option<usize> = None;
    let mut end = 0usize;
    for token in &tokens {
        if token.range.end() > query.location && token.range.location < query_end {
            if start.is_none() {
                start = Some(token.range.location);
            }
            end = end.max(token.range.end());
        }
    }
    match start {
        Some(location) => TextRange {
            location,
            length: end.saturating_sub(location),
        },
        None => TextRange::not_found(),
    }
}

/// Finds the token containing UTF-16 `index`, or `TextRange::not_found()` if out of range.
pub(super) fn token_range_at(input: &str, unit: isize, index: usize) -> TextRange {
    for token in tokenize(input, unit) {
        if index >= token.range.location && index < token.range.end() {
            return token.range;
        }
    }
    TextRange::not_found()
}

/// Expands `query` to the smallest span of whole tokens covering `query`.
pub(super) fn token_range_for(input: &str, unit: isize, query: TextRange) -> TextRange {
    range_for_tokens(&tokenize(input, unit), query)
}

/// Merges common English abbreviations with a trailing period when tagging words.
pub(super) fn tokenize_for_tagger(input: &str, unit: isize) -> Vec<TextToken> {
    let tokens = tokenize(input, unit);
    if unit != 0 {
        return tokens;
    }
    let mut merged = Vec::with_capacity(tokens.len());
    let mut index = 0usize;
    while index < tokens.len() {
        let mut current = tokens[index].clone();
        if current.kind == TokenKind::Word
            && matches!(
                current.text.as_str(),
                "Inc" | "Corp" | "Ltd" | "Co" | "Dr" | "Mr" | "Mrs" | "Ms" | "Prof" | "Jr" | "Sr" | "St" | "vs" | "etc"
            )
            && index + 1 < tokens.len()
            && tokens[index + 1].kind == TokenKind::Punctuation
            && tokens[index + 1].text == "."
        {
            current.text.push('.');
            current.range.length = current.range.length.saturating_add(tokens[index + 1].range.length);
            index += 2;
        } else {
            index += 1;
        }
        merged.push(current);
    }
    merged
}

/// Finds the token containing UTF-16 `index` in a tagger's abbreviation-merged token stream.
pub(super) fn tagger_token_range_at(input: &str, unit: isize, index: usize) -> TextRange {
    range_at_tokens(&tokenize_for_tagger(input, unit), index)
}

/// Expands `query` to the smallest span of whole tagger tokens covering `query`.
pub(super) fn tagger_token_range_for(input: &str, unit: isize, query: TextRange) -> TextRange {
    range_for_tokens(&tokenize_for_tagger(input, unit), query)
}

fn range_at_tokens(tokens: &[TextToken], index: usize) -> TextRange {
    for token in tokens {
        if index >= token.range.location && index < token.range.end() {
            return token.range;
        }
    }
    TextRange::not_found()
}

fn range_for_tokens(tokens: &[TextToken], query: TextRange) -> TextRange {
    if tokens.is_empty() {
        return TextRange::not_found();
    }
    if query.length == 0 {
        return range_at_tokens(tokens, query.location);
    }
    let query_end = query.end();
    let mut start: Option<usize> = None;
    let mut end = 0usize;
    for token in tokens {
        if token.range.end() > query.location && token.range.location < query_end {
            if start.is_none() {
                start = Some(token.range.location);
            }
            end = end.max(token.range.end());
        }
    }
    match start {
        Some(location) => TextRange {
            location,
            length: end.saturating_sub(location),
        },
        None => TextRange::not_found(),
    }
}

/// Returns whether `token` should be skipped given `NLTaggerOptions` bit flags.
pub(super) fn should_omit(token: &TextToken, options: usize) -> bool {
    match token.kind {
        TokenKind::Word => options & OPTION_OMIT_WORDS != 0,
        TokenKind::Punctuation => options & OPTION_OMIT_PUNCTUATION != 0,
        TokenKind::Whitespace => options & OPTION_OMIT_WHITESPACE != 0,
        TokenKind::Other => options & OPTION_OMIT_OTHER != 0,
    }
}

fn split_words(input: &str) -> Vec<TextToken> {
    let mut characters = Vec::new();
    let mut utf16_offset = 0usize;
    for (byte_offset, character) in input.char_indices() {
        characters.push((byte_offset, utf16_offset, character));
        utf16_offset += character.len_utf16();
    }
    let mut tokens = Vec::new();
    let mut index = 0usize;
    while index < characters.len() {
        let (byte_start, utf16_start, first) = characters[index];
        let kind = classify_character(first);
        let mut end = index + 1;
        if !is_cjk_ideograph(first) && kind == TokenKind::Word {
            while end < characters.len() {
                let current = characters[end].2;
                if is_cjk_ideograph(current) {
                    break;
                }
                if classify_character(current) == TokenKind::Word {
                    end += 1;
                    continue;
                }
                if (current == '\'' || current == '\u{2019}')
                    && end + 1 < characters.len()
                    && classify_character(characters[end + 1].2) == TokenKind::Word
                {
                    end += 1;
                    continue;
                }
                break;
            }
        } else if kind == TokenKind::Whitespace {
            while end < characters.len()
                && classify_character(characters[end].2) == TokenKind::Whitespace
                && characters[end].2 != '\n'
            {
                end += 1;
            }
        }
        let byte_end = characters.get(end).map_or(input.len(), |item| item.0);
        let utf16_end = characters.get(end).map_or(utf16_offset, |item| item.1);
        let slice = &input[byte_start..byte_end];
        tokens.push(TextToken {
            range: TextRange {
                location: utf16_start,
                length: utf16_end.saturating_sub(utf16_start),
            },
            text: slice.to_string(),
            kind,
            attributes: attributes_for_text(slice),
        });
        index = end;
    }
    tokens
}

fn is_abbreviation(text: &str) -> bool {
    let trimmed = text.trim_end_matches('.');
    let word = trimmed.rsplit(|ch: char| !ch.is_alphabetic()).next().unwrap_or("");
    matches!(
        word,
        "Dr" | "Mr" | "Mrs" | "Ms" | "Prof" | "Sr" | "Jr" | "St" | "Inc" | "Ltd" | "vs" | "etc"
    )
}

fn split_sentences(input: &str) -> Vec<TextToken> {
    let mut tokens = Vec::new();
    let mut start_byte = 0usize;
    let mut start_utf16 = 0usize;
    let mut current_utf16 = 0usize;
    let mut characters = input.char_indices().peekable();
    while let Some((byte_index, character)) = characters.next() {
        current_utf16 += character.len_utf16();
        if matches!(
            character,
            '.' | '!' | '?' | '\u{3002}' | '\u{FF01}' | '\u{FF1F}' | '\n' | '\u{2029}'
        ) {
            if character == '.' && is_abbreviation(&input[start_byte..=byte_index]) {
                continue;
            }
            while let Some(&(_, next_character)) = characters.peek() {
                if matches!(next_character, ' ' | '\t' | '"' | ')') {
                    current_utf16 += next_character.len_utf16();
                    characters.next();
                } else {
                    break;
                }
            }
            if character != '\n' && character != '\u{2029}' {
                if let Some(&(_, next_character)) = characters.peek() {
                    if next_character == '\n' || next_character == '\u{2029}' {
                        current_utf16 += next_character.len_utf16();
                        characters.next();
                    }
                }
            }
            let end_byte = characters.peek().map_or(input.len(), |&(next_byte, _)| next_byte);
            let slice = &input[start_byte..end_byte];
            if !slice.is_empty() {
                tokens.push(TextToken {
                    range: TextRange {
                        location: start_utf16,
                        length: current_utf16.saturating_sub(start_utf16),
                    },
                    text: slice.to_string(),
                    kind: TokenKind::Word,
                    attributes: attributes_for_text(slice),
                });
            }
            start_byte = end_byte;
            start_utf16 = current_utf16;
        }
    }
    if start_byte < input.len() {
        let slice = &input[start_byte..];
        tokens.push(TextToken {
            range: TextRange {
                location: start_utf16,
                length: current_utf16.saturating_sub(start_utf16),
            },
            text: slice.to_string(),
            kind: TokenKind::Word,
            attributes: attributes_for_text(slice),
        });
    }
    tokens
}

fn split_paragraphs(input: &str) -> Vec<TextToken> {
    let mut tokens = Vec::new();
    let mut start_byte = 0usize;
    let mut start_utf16 = 0usize;
    let mut current_utf16 = 0usize;
    let mut characters = input.char_indices().peekable();
    while let Some((_, character)) = characters.next() {
        current_utf16 += character.len_utf16();
        if character == '\n' || character == '\u{2029}' {
            let end_byte = characters.peek().map_or(input.len(), |&(next_byte, _)| next_byte);
            let slice = &input[start_byte..end_byte];
            tokens.push(TextToken {
                range: TextRange {
                    location: start_utf16,
                    length: current_utf16.saturating_sub(start_utf16),
                },
                text: slice.to_string(),
                kind: TokenKind::Word,
                attributes: attributes_for_text(slice),
            });
            start_byte = end_byte;
            start_utf16 = current_utf16;
        }
    }
    if start_byte < input.len() {
        let slice = &input[start_byte..];
        tokens.push(TextToken {
            range: TextRange {
                location: start_utf16,
                length: current_utf16.saturating_sub(start_utf16),
            },
            text: slice.to_string(),
            kind: TokenKind::Word,
            attributes: attributes_for_text(slice),
        });
    }
    tokens
}

fn classify_character(character: char) -> TokenKind {
    if character.is_whitespace() {
        TokenKind::Whitespace
    } else if character.is_alphanumeric() {
        TokenKind::Word
    } else if is_punctuation(character) {
        TokenKind::Punctuation
    } else {
        TokenKind::Other
    }
}

fn is_punctuation(character: char) -> bool {
    character.is_ascii_punctuation()
        || matches!(
            character,
            '\u{2010}'..='\u{2027}' | '\u{2030}'..='\u{205E}' | '\u{3001}'..='\u{301F}' | '\u{FF01}'..='\u{FF0F}'
        )
}

fn is_cjk_ideograph(character: char) -> bool {
    matches!(
        character,
        '\u{3040}'..='\u{30FF}' | '\u{3400}'..='\u{4DBF}' | '\u{4E00}'..='\u{9FFF}' | '\u{AC00}'..='\u{D7AF}'
    )
}

fn attributes_for_text(slice: &str) -> usize {
    let mut attributes = 0usize;
    for character in slice.chars() {
        if character.is_numeric() {
            attributes |= ATTRIBUTE_NUMERIC;
        }
        if is_emoji(character) {
            attributes |= ATTRIBUTE_EMOJI | ATTRIBUTE_SYMBOLIC;
        } else if !character.is_alphanumeric() && !character.is_whitespace() && !is_punctuation(character) {
            attributes |= ATTRIBUTE_SYMBOLIC;
        }
    }
    attributes
}

fn is_emoji(character: char) -> bool {
    matches!(
        character as u32,
        0x1F300..=0x1FAFF | 0x2600..=0x27BF | 0xFE0F | 0x1F1E6..=0x1F1FF
    )
}
