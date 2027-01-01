//! Lexer for preprocessed Metal Shading Language (MSL) source code.
//!
//! Used by `compile_msl` in `metal_shaders/mod.rs` to produce a flat token stream for
//! `msl_parser.rs`. Handles identifiers, numeric literals (including `f`/`h`/`u` suffixes and hex),
//! operators, punctuation, and `::`/`->` tokens.
//!
//! Main parts, in order: `TokenKind`, `Token`, `tokenize`, and private lexing helpers for numbers
//! and multi-character operators.

/// Kind of lexical token in preprocessed MSL source code.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum TokenKind {
    Ident(String),
    IntLiteral(String),
    FloatLiteral(String),
    /// A text in quotes, which only messages for people hold.
    Text,
    LParen,
    RParen,
    LBrace,
    RBrace,
    LBracket,
    RBracket,
    Comma,
    Semicolon,
    Colon,
    ColonColon,
    Dot,
    Arrow,
    Question,
    Plus,
    Minus,
    Star,
    Slash,
    Percent,
    PlusPlus,
    MinusMinus,
    Assign,
    PlusAssign,
    MinusAssign,
    StarAssign,
    SlashAssign,
    PercentAssign,
    AmpAssign,
    PipeAssign,
    CaretAssign,
    ShlAssign,
    ShrAssign,
    Equal,
    NotEqual,
    Less,
    LessEqual,
    Greater,
    GreaterEqual,
    Amp,
    AmpAmp,
    Pipe,
    PipePipe,
    Caret,
    Bang,
    Tilde,
    ShiftLeft,
    ShiftRight,
    Eof,
}

impl TokenKind {
    /// How the token is written, for the kinds that lengths, indices and template arguments hold.
    pub(crate) fn text(&self) -> &str {
        match self {
            Self::Ident(text) | Self::IntLiteral(text) | Self::FloatLiteral(text) => text,
            Self::LParen => "(",
            Self::RParen => ")",
            Self::LBracket => "[",
            Self::RBracket => "]",
            Self::Less => "<",
            Self::Greater => ">",
            Self::ShiftLeft => "<<",
            Self::ShiftRight => ">>",
            Self::Comma => ",",
            Self::ColonColon => "::",
            Self::Plus => "+",
            Self::Minus => "-",
            Self::Star => "*",
            Self::Slash => "/",
            Self::Percent => "%",
            Self::Question => "?",
            Self::Colon => ":",
            Self::Amp => "&",
            Self::Pipe => "|",
            _ => " ",
        }
    }
}

/// One token with its 1-based source line number for diagnostics.
#[derive(Clone, Debug)]
pub(crate) struct Token {
    pub(crate) kind: TokenKind,
    pub(crate) line: usize,
}

/// The place after the round brackets that begin at `index`.
fn after_brackets(bytes: &[u8], mut index: usize) -> usize {
    let mut depth = 0usize;
    while let Some(&byte) = bytes.get(index) {
        index += 1;
        match byte {
            b'(' => depth += 1,
            b')' if depth <= 1 => break,
            b')' => depth -= 1,
            _ => {}
        }
    }
    index
}

/// Tokenizes preprocessed MSL source text into a vector ending with `TokenKind::Eof`.
pub(crate) fn tokenize(source: &str) -> Result<Vec<Token>, String> {
    let bytes = source.as_bytes();
    let mut tokens = Vec::with_capacity(source.len() / 4);
    let mut index = 0usize;
    let mut line = 1usize;

    while index < bytes.len() {
        let current = bytes[index];
        if current == b'\n' {
            line += 1;
            index += 1;
            continue;
        }
        // Unity's clear shader ends with a zero byte, which Apple's compiler skips like a space.
        if current.is_ascii_whitespace() || current == 0 {
            index += 1;
            continue;
        }
        if current.is_ascii_alphabetic() || current == b'_' {
            let start = index;
            index += 1;
            while index < bytes.len() && (bytes[index].is_ascii_alphanumeric() || bytes[index] == b'_') {
                index += 1;
            }
            // Hints for Apple's compiler, such as `__attribute__((packed))`, change nothing here.
            if &source[start..index] == "__attribute__" {
                index = after_brackets(bytes, index);
                continue;
            }
            tokens.push(Token {
                kind: TokenKind::Ident(source[start..index].to_string()),
                line,
            });
            continue;
        }
        if current.is_ascii_digit() || (current == b'.' && index + 1 < bytes.len() && bytes[index + 1].is_ascii_digit())
        {
            let (kind, next_index) = read_number(source, index);
            tokens.push(Token { kind, line });
            index = next_index;
            continue;
        }
        if current == b'"' {
            index += 1;
            while index < bytes.len() && bytes[index] != b'"' {
                // A backslash takes the next character along.
                index += if bytes[index] == b'\\' { 2 } else { 1 };
            }
            index += 1;
            tokens.push(Token {
                kind: TokenKind::Text,
                line,
            });
            continue;
        }
        if let Some((kind, advance)) = read_operator(bytes, index) {
            tokens.push(Token { kind, line });
            index += advance;
            continue;
        }
        return Err(format!(
            "unexpected character '{}' in MSL source at line {line}",
            current as char
        ));
    }

    tokens.push(Token {
        kind: TokenKind::Eof,
        line,
    });
    Ok(tokens)
}

fn read_number(source: &str, start: usize) -> (TokenKind, usize) {
    let bytes = source.as_bytes();
    let mut index = start;
    if bytes[index] == b'0' && index + 1 < bytes.len() && (bytes[index + 1] == b'x' || bytes[index + 1] == b'X') {
        index += 2;
        while index < bytes.len() && bytes[index].is_ascii_hexdigit() {
            index += 1;
        }
        if let Some(float) = read_hex_float(source, start + 2, index) {
            return float;
        }
        while index < bytes.len() && matches!(bytes[index], b'u' | b'U' | b'l' | b'L') {
            index += 1;
        }
        return (TokenKind::IntLiteral(source[start..index].to_string()), index);
    }

    let mut is_float = false;
    while index < bytes.len() && bytes[index].is_ascii_digit() {
        index += 1;
    }
    if index < bytes.len() && bytes[index] == b'.' {
        is_float = true;
        index += 1;
        while index < bytes.len() && bytes[index].is_ascii_digit() {
            index += 1;
        }
    }
    if index < bytes.len() && (bytes[index] == b'e' || bytes[index] == b'E') {
        is_float = true;
        index += 1;
        if index < bytes.len() && (bytes[index] == b'+' || bytes[index] == b'-') {
            index += 1;
        }
        while index < bytes.len() && bytes[index].is_ascii_digit() {
            index += 1;
        }
    }
    if index < bytes.len() && matches!(bytes[index], b'f' | b'F' | b'h' | b'H') {
        is_float = true;
        index += 1;
    } else if !is_float {
        while index < bytes.len() && matches!(bytes[index], b'u' | b'U' | b'l' | b'L') {
            index += 1;
        }
    }

    let text = source[start..index].to_string();
    if is_float {
        (TokenKind::FloatLiteral(text), index)
    } else {
        (TokenKind::IntLiteral(text), index)
    }
}

/// `0x1.8p-3f`: a float whose digits are hexadecimal and whose exponent counts doublings.
///
/// `digits` is where they start and `end` where the whole part of them ends.
fn read_hex_float(source: &str, digits: usize, end: usize) -> Option<(TokenKind, usize)> {
    let bytes = source.as_bytes();
    let mut index = end;
    if bytes.get(index) == Some(&b'.') {
        index += 1;
        while bytes.get(index).is_some_and(u8::is_ascii_hexdigit) {
            index += 1;
        }
    }
    if !matches!(bytes.get(index), Some(b'p' | b'P')) {
        return None;
    }
    let mut value = 0.0f64;
    let mut place = None;
    for digit in source[digits..index].chars() {
        match digit.to_digit(16) {
            Some(digit) => {
                value = value * 16.0 + f64::from(digit);
                place = place.map(|place: i32| place + 1);
            }
            None => place = Some(0),
        }
    }
    let exponent_start = index + 1;
    index = exponent_start + usize::from(matches!(bytes.get(exponent_start), Some(b'+' | b'-')));
    while bytes.get(index).is_some_and(u8::is_ascii_digit) {
        index += 1;
    }
    let exponent: i32 = source[exponent_start..index].parse().ok()?;
    value *= 2.0f64.powi(exponent - 4 * place.unwrap_or(0));
    if matches!(bytes.get(index), Some(b'f' | b'F' | b'h' | b'H')) {
        index += 1;
    }
    Some((TokenKind::FloatLiteral(format!("{value:?}")), index))
}

fn read_operator(bytes: &[u8], index: usize) -> Option<(TokenKind, usize)> {
    let remaining = bytes.len() - index;
    if remaining >= 3 {
        match &bytes[index..index + 3] {
            b"<<=" => return Some((TokenKind::ShlAssign, 3)),
            b">>=" => return Some((TokenKind::ShrAssign, 3)),
            _ => {}
        }
    }
    if remaining >= 2 {
        match &bytes[index..index + 2] {
            b"::" => return Some((TokenKind::ColonColon, 2)),
            b"->" => return Some((TokenKind::Arrow, 2)),
            b"++" => return Some((TokenKind::PlusPlus, 2)),
            b"--" => return Some((TokenKind::MinusMinus, 2)),
            b"+=" => return Some((TokenKind::PlusAssign, 2)),
            b"-=" => return Some((TokenKind::MinusAssign, 2)),
            b"*=" => return Some((TokenKind::StarAssign, 2)),
            b"/=" => return Some((TokenKind::SlashAssign, 2)),
            b"%=" => return Some((TokenKind::PercentAssign, 2)),
            b"&=" => return Some((TokenKind::AmpAssign, 2)),
            b"|=" => return Some((TokenKind::PipeAssign, 2)),
            b"^=" => return Some((TokenKind::CaretAssign, 2)),
            b"==" => return Some((TokenKind::Equal, 2)),
            b"!=" => return Some((TokenKind::NotEqual, 2)),
            b"<=" => return Some((TokenKind::LessEqual, 2)),
            b">=" => return Some((TokenKind::GreaterEqual, 2)),
            b"&&" => return Some((TokenKind::AmpAmp, 2)),
            b"||" => return Some((TokenKind::PipePipe, 2)),
            b"<<" => return Some((TokenKind::ShiftLeft, 2)),
            b">>" => return Some((TokenKind::ShiftRight, 2)),
            _ => {}
        }
    }
    let single = match bytes[index] {
        b'(' => TokenKind::LParen,
        b')' => TokenKind::RParen,
        b'{' => TokenKind::LBrace,
        b'}' => TokenKind::RBrace,
        b'[' => TokenKind::LBracket,
        b']' => TokenKind::RBracket,
        b',' => TokenKind::Comma,
        b';' => TokenKind::Semicolon,
        b':' => TokenKind::Colon,
        b'.' => TokenKind::Dot,
        b'?' => TokenKind::Question,
        b'+' => TokenKind::Plus,
        b'-' => TokenKind::Minus,
        b'*' => TokenKind::Star,
        b'/' => TokenKind::Slash,
        b'%' => TokenKind::Percent,
        b'=' => TokenKind::Assign,
        b'<' => TokenKind::Less,
        b'>' => TokenKind::Greater,
        b'&' => TokenKind::Amp,
        b'|' => TokenKind::Pipe,
        b'^' => TokenKind::Caret,
        b'!' => TokenKind::Bang,
        b'~' => TokenKind::Tilde,
        _ => return None,
    };
    Some((single, 1))
}
