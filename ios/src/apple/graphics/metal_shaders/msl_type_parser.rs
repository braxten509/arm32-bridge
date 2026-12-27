//! Parsing of MSL type names, with the words, marks and array lengths around them.
//!
//! Used by `msl_parser.rs` and `msl_statement_parser.rs`. Uses `msl_parser`'s cursor, `msl_lexer`
//! and `msl_types`.
//!
//! Main parts, in order: words and marks that change nothing here, `parse_type`, array lengths,
//! and telling a declaration or a cast from an expression.

use super::msl_lexer::TokenKind;
use super::msl_parser::Parser;
use super::msl_templates::type_from_text;
use super::msl_types::MslType;

/// Words before or after a type that change nothing in the translation.
const PLAIN_WORDS: &[&str] = &[
    "const",
    "constexpr",
    "static",
    "constant",
    "device",
    "thread",
    "threadgroup",
    "volatile",
    "restrict",
    "__restrict",
    "typename",
    "inline",
    "struct",
    "enum",
];
/// `spvUnsafeArray` is the array SPIRV-Cross writes into every shader that copies one.
const ARRAY_TYPES: &[&str] = &["array", "metal::array", "spvUnsafeArray"];

impl Parser<'_> {
    /// Skips words such as `const`, and marks such as `__attribute__((always_inline))`.
    pub(super) fn skip_plain_words(&mut self) {
        loop {
            if self.eat_ident("__attribute__") {
                self.skip_balanced(&TokenKind::LParen, &TokenKind::RParen);
            } else if self.eat_ident("coherent") {
                if self.peek().kind == TokenKind::LParen {
                    self.skip_balanced(&TokenKind::LParen, &TokenKind::RParen);
                }
            } else if matches!(&self.peek().kind, TokenKind::Ident(word) if PLAIN_WORDS.contains(&word.as_str())) {
                self.advance();
            } else {
                return;
            }
        }
    }

    /// Skips from an opening bracket, if one is next, to the one that closes it.
    pub(super) fn skip_balanced(&mut self, opening: &TokenKind, closing: &TokenKind) {
        let mut depth = 0usize;
        while !self.at_eof() {
            let kind = &self.advance().kind;
            if kind == opening {
                depth += 1;
            } else if kind == closing {
                depth = depth.saturating_sub(1);
            }
            if depth == 0 {
                return;
            }
        }
    }

    /// Skips `[[maybe_unused]]` and other marks in front of a declaration.
    pub(super) fn skip_leading_marks(&mut self) {
        while self.peek().kind == TokenKind::LBracket && self.peek_at(1).kind == TokenKind::LBracket {
            self.skip_balanced(&TokenKind::LBracket, &TokenKind::RBracket);
        }
    }

    pub(super) fn parse_type(&mut self) -> Result<MslType, String> {
        self.skip_plain_words();
        let mut name = self.expect_ident()?;
        while self.eat(&TokenKind::ColonColon) {
            let segment = self.expect_ident()?;
            name.push_str("::");
            name.push_str(&segment);
        }
        if name == "unsigned" {
            if let TokenKind::Ident(next_word) = self.peek().kind.clone() {
                if matches!(next_word.as_str(), "int" | "short" | "char" | "long") {
                    self.advance();
                    name = format!("u{next_word}");
                }
            }
        }
        let mut parsed = MslType::plain(&name);
        if self.eat(&TokenKind::Less) {
            if ARRAY_TYPES.contains(&name.as_str()) {
                parsed = self.parse_type()?;
                self.expect(&TokenKind::Comma)?;
                let arguments = self.parse_template_arguments();
                parsed.dimensions.insert(0, arguments.join(","));
            } else {
                parsed.template_arguments = self.parse_template_arguments();
            }
            if name.ends_with("enable_if_t") {
                // Which of several functions is meant shows from what they are given.
                parsed = match parsed.template_arguments.get(1) {
                    Some(chosen) => type_from_text(chosen),
                    None => MslType::plain("void"),
                };
            }
        }
        self.skip_plain_words();
        while self.eat(&TokenKind::Star) || self.eat(&TokenKind::Amp) {
            if matches!(self.tokens[self.cursor - 1].kind, TokenKind::Star) {
                parsed.is_pointer = true;
            } else {
                parsed.is_reference = true;
            }
            self.skip_plain_words();
        }
        Ok(parsed)
    }

    /// The texts between `<` (read already) and the `>` that closes it.
    pub(super) fn parse_template_arguments(&mut self) -> Vec<String> {
        let mut arguments = Vec::new();
        let mut current = String::new();
        let mut depth = 1usize;
        while !self.at_eof() {
            let kind = self.advance().kind.clone();
            match kind {
                TokenKind::Less => depth += 1,
                TokenKind::Greater => depth -= 1,
                TokenKind::ShiftRight => depth = depth.saturating_sub(2),
                TokenKind::Comma if depth == 1 => {
                    arguments.push(std::mem::take(&mut current));
                    continue;
                }
                _ => {}
            }
            if depth == 0 {
                if kind == TokenKind::ShiftRight {
                    current.push('>');
                }
                break;
            }
            current.push_str(kind.text());
        }
        if !current.is_empty() {
            arguments.push(current);
        }
        arguments
    }

    /// The text up to the `]` that closes a bracket read already.
    pub(super) fn read_bracket_text(&mut self) -> Result<String, String> {
        let mut text = String::new();
        let mut depth = 1usize;
        while !self.at_eof() {
            let kind = self.advance().kind.clone();
            match kind {
                TokenKind::LBracket => depth += 1,
                TokenKind::RBracket => depth -= 1,
                _ => {}
            }
            if depth == 0 {
                break;
            }
            text.push_str(kind.text());
        }
        Ok(text)
    }

    /// Reads `[2][3]` after a name, but not the `[[` that opens an attribute.
    pub(super) fn parse_dimensions(&mut self) -> Result<Vec<String>, String> {
        let mut dimensions = Vec::new();
        while self.peek().kind == TokenKind::LBracket && self.peek_at(1).kind != TokenKind::LBracket {
            self.advance();
            dimensions.push(self.read_bracket_text()?);
        }
        Ok(dimensions)
    }

    /// Reads a declared name, which stands in brackets when it is a reference to an array: `(&name)[2]`.
    pub(super) fn parse_declared_name(&mut self, declared: &mut MslType) -> Result<String, String> {
        let bracketed = self.peek().kind == TokenKind::LParen
            && matches!(self.peek_at(1).kind, TokenKind::Amp | TokenKind::Star)
            && self.eat(&TokenKind::LParen);
        if bracketed {
            let token = self.advance().kind.clone();
            declared.is_reference |= token == TokenKind::Amp;
            declared.is_pointer |= token == TokenKind::Star;
            self.skip_plain_words();
        }
        let name = self.expect_ident()?;
        if bracketed {
            self.expect(&TokenKind::RParen)?;
        }
        let dimensions = self.parse_dimensions()?;
        // Lengths after the name come before those of an array type.
        declared.dimensions.splice(0..0, dimensions);
        Ok(name)
    }

    /// Whether a declaration of a variable is next: a known type, then a name.
    pub(super) fn looks_like_variable_declaration(&self) -> bool {
        let (after, _) = match self.type_ends_at(0) {
            Some(found) => found,
            None => return false,
        };
        match self.peek_at(after).kind {
            TokenKind::Ident(_) => true,
            TokenKind::LParen => {
                self.peek_at(after + 1).kind == TokenKind::Amp && self.peek_at(after + 3).kind == TokenKind::RParen
            }
            _ => false,
        }
    }

    /// Whether `(type)` is next, in front of the value to convert.
    pub(super) fn looks_like_type_cast(&self) -> bool {
        self.type_ends_at(1).is_some_and(|(after, _)| {
            self.peek_at(after).kind == TokenKind::RParen
                && !matches!(
                    self.peek_at(after + 1).kind,
                    TokenKind::RParen | TokenKind::Semicolon | TokenKind::Comma | TokenKind::Dot
                )
        })
    }

    /// Where the type that starts `offset` tokens on ends, and whether it is a pointer or reference.
    fn type_ends_at(&self, mut offset: usize) -> Option<(usize, bool)> {
        let skip_words = |mut offset: usize| {
            while matches!(&self.peek_at(offset).kind, TokenKind::Ident(word) if PLAIN_WORDS.contains(&word.as_str())) {
                offset += 1;
            }
            offset
        };
        offset = skip_words(offset);
        let TokenKind::Ident(first) = &self.peek_at(offset).kind else {
            return None;
        };
        let mut name = first.clone();
        offset += 1;
        while self.peek_at(offset).kind == TokenKind::ColonColon {
            let TokenKind::Ident(segment) = &self.peek_at(offset + 1).kind else {
                return None;
            };
            name.push_str("::");
            name.push_str(segment);
            offset += 2;
        }
        if name == "unsigned" {
            return Some((offset + 1, false));
        }
        if !self.is_known_type_name(&name) {
            return None;
        }
        if self.peek_at(offset).kind == TokenKind::Less {
            offset = self.template_arguments_end_at(offset)?;
        }
        offset = skip_words(offset);
        let mut points = false;
        while matches!(self.peek_at(offset).kind, TokenKind::Star | TokenKind::Amp) {
            points = true;
            offset = skip_words(offset + 1);
        }
        Some((offset, points))
    }

    /// Where `<...>` that starts `offset` tokens on ends, if it is one and no comparison.
    pub(super) fn template_arguments_end_at(&self, mut offset: usize) -> Option<usize> {
        let mut depth = 0usize;
        loop {
            match self.peek_at(offset).kind {
                TokenKind::Less => depth += 1,
                TokenKind::Greater => depth -= 1,
                TokenKind::ShiftRight => depth = depth.checked_sub(2)?,
                TokenKind::Semicolon | TokenKind::LBrace | TokenKind::Eof => return None,
                _ => {}
            }
            offset += 1;
            if depth == 0 {
                return Some(offset);
            }
        }
    }
}
