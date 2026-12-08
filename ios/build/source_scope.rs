//! Tracks the parts of Rust source that participate in lexical name lookup.
//!
//! The method scanner uses an offset-preserving copy with literals and comments blanked out.
//! Brace ranges let its call and registration passes share the same local binding lookup.

use std::ops::Range;

use super::{closing_delimiter, is_identifier_byte};

pub(super) struct SourceScope {
    pub code: String,
    blocks: Vec<Range<usize>>,
}

impl SourceScope {
    pub fn new(text: &str) -> Self {
        let code = blank_source(text, true);
        let mut starts = Vec::new();
        let mut blocks = Vec::new();
        for (position, byte) in code.bytes().enumerate() {
            if byte == b'{' {
                starts.push(position + 1);
            } else if byte == b'}' {
                if let Some(start) = starts.pop() {
                    blocks.push(start..position);
                }
            }
        }
        Self { code, blocks }
    }

    /// Returns the smallest enclosing brace range, or the whole file for module items.
    pub fn block(&self, position: usize) -> Range<usize> {
        self.blocks
            .iter()
            .find(|block| block.contains(&position))
            .cloned()
            .unwrap_or(0..self.code.len())
    }

    /// Finds a terminator outside any nested delimiters, beginning at a token boundary.
    pub fn terminator(&self, start: usize, wanted: &[u8]) -> Option<usize> {
        let bytes = self.code.as_bytes();
        let mut position = start;
        while let Some(&byte) = bytes.get(position) {
            if wanted.contains(&byte) {
                return Some(position);
            }
            position = match byte {
                b'(' | b'[' | b'{' => closing_delimiter(bytes, position)?,
                b')' | b']' | b'}' => return None,
                _ => position + 1,
            };
        }
        None
    }
}

/// Masks non-code bytes while preserving line breaks and offsets into the original source.
pub(super) fn blank_source(text: &str, literals: bool) -> String {
    let bytes = text.as_bytes();
    let mut output = bytes.to_vec();
    let mut position = 0;
    while position < bytes.len() {
        let rest = &bytes[position..];
        let (end, blank) = if rest.starts_with(b"//") {
            (
                position + rest.iter().position(|&byte| byte == b'\n').unwrap_or(rest.len()),
                true,
            )
        } else if rest.starts_with(b"/*") {
            (comment_end(bytes, position), true)
        } else if let Some(length) = raw_string_length(rest) {
            (position + length, literals)
        } else if rest[0] == b'"' {
            (quoted_end(bytes, position, b'"'), literals)
        } else if let Some(length) = character_length(&text[position..]) {
            (position + length, literals)
        } else {
            position += text[position..].chars().next().unwrap().len_utf8();
            continue;
        };
        if blank {
            for byte in &mut output[position..end] {
                if *byte != b'\n' {
                    *byte = b' ';
                }
            }
        }
        position = end;
    }
    String::from_utf8(output).unwrap()
}

fn comment_end(bytes: &[u8], start: usize) -> usize {
    let mut depth = 1;
    let mut position = start + 2;
    while position + 1 < bytes.len() {
        match &bytes[position..position + 2] {
            b"/*" => depth += 1,
            b"*/" => {
                depth -= 1;
                if depth == 0 {
                    return position + 2;
                }
            }
            _ => {
                position += 1;
                continue;
            }
        }
        position += 2;
    }
    bytes.len()
}

fn raw_string_length(bytes: &[u8]) -> Option<usize> {
    let prefix = bytes.strip_prefix(b"r")?;
    let hashes = prefix.iter().take_while(|&&byte| byte == b'#').count();
    if prefix.get(hashes) != Some(&b'"') {
        return None;
    }
    let start = hashes + 2;
    let end = bytes[start..]
        .iter()
        .enumerate()
        .find(|&(index, byte)| {
            *byte == b'"' && bytes.get(start + index + 1..start + index + 1 + hashes) == Some(&prefix[..hashes])
        })
        .map_or(bytes.len(), |(index, _)| start + index + 1 + hashes);
    Some(end)
}

fn quoted_end(bytes: &[u8], start: usize, quote: u8) -> usize {
    let mut position = start + 1;
    while let Some(&byte) = bytes.get(position) {
        position += 1;
        if byte == quote {
            break;
        }
        if byte == b'\\' {
            position += 1;
        }
    }
    position.min(bytes.len())
}

/// Recognizes character literals while leaving lifetimes visible as Rust tokens.
fn character_length(text: &str) -> Option<usize> {
    let rest = text.strip_prefix('\'')?;
    let character = rest.chars().next()?;
    if character == '\\' {
        return Some(quoted_end(text.as_bytes(), 0, b'\''));
    }
    (rest.as_bytes().get(character.len_utf8()) == Some(&b'\'')).then_some(character.len_utf8() + 2)
}

/// Recognizes a single Rust identifier in the subset used by the scanner.
pub(super) fn identifier(text: &str) -> bool {
    text.as_bytes()
        .first()
        .is_some_and(|byte| *byte == b'_' || byte.is_ascii_alphabetic())
        && text.bytes().all(is_identifier_byte)
}
