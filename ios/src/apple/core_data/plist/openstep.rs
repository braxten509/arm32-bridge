//! OpenStep text property list and `.strings` table parser.
//!
//! Used by `super::parse_any` and `super::reading` when reading old-style `{ key = value; }` dictionaries, `( a, b )`
//! arrays, `<hex>` data literals, and unbraced `.strings` localization files. Uses `super::{Value, MAX_NESTING_DEPTH}`.
//!
//! Main parts, in order: `Text` cursor type, `parse_text` entry point, and `Text` whitespace,
//! dictionary-entry, value, and quoted/bare string parsers.

use super::{Value, MAX_NESTING_DEPTH};

struct Text {
    chars: Vec<char>,
    position: usize,
    /// How many dictionaries and arrays are open.
    depth: usize,
}

/// Parses an OpenStep text property list or unbraced `.strings` table into a [`Value`].
pub(super) fn parse_text(text: &str) -> Option<Value> {
    let mut reader = Text::new(text);
    if matches!(reader.peek(), None | Some('{' | '(' | '<')) {
        return parse_document(text);
    }
    reader.entries(None).map(Value::Dict)
}

/// Parses a whole old-style document as Apple's property list reader does: one value of any kind, or
/// `.strings` pairs without braces; nothing at all is an empty dictionary.
pub(super) fn parse_document(text: &str) -> Option<Value> {
    let mut reader = Text::new(text);
    if reader.peek().is_none() {
        return Some(Value::Dict(Vec::new()));
    }
    let start = reader.position;
    if let Some(value) = reader.value() {
        reader.skip_space();
        if reader.peek().is_none() {
            return Some(value);
        }
    }
    reader.position = start;
    reader.depth = 0;
    reader.entries(None).map(Value::Dict)
}

impl Text {
    /// A reader at the first thing in `text` that is neither space nor comment.
    fn new(text: &str) -> Self {
        let mut reader = Self {
            chars: text.chars().collect(),
            position: 0,
            depth: 0,
        };
        reader.skip_space();
        reader
    }

    fn peek(&self) -> Option<char> {
        self.chars.get(self.position).copied()
    }

    /// Skips whitespace and `/* ... */` or `// ...` comments.
    fn skip_space(&mut self) {
        loop {
            match (self.peek(), self.chars.get(self.position + 1)) {
                (Some(character), _) if character.is_whitespace() => self.position += 1,
                (Some('/'), Some('*')) => {
                    self.position += 2;
                    while self.position < self.chars.len()
                        && !(self.chars[self.position] == '*' && self.chars.get(self.position + 1) == Some(&'/'))
                    {
                        self.position += 1;
                    }
                    self.position = (self.position + 2).min(self.chars.len());
                }
                (Some('/'), Some('/')) => {
                    while self.peek().is_some_and(|character| character != '\n') {
                        self.position += 1;
                    }
                }
                _ => return,
            }
        }
    }

    /// Reads `key = value;` pairs until `close` (or end of input when `close` is `None`).
    fn entries(&mut self, close: Option<char>) -> Option<Vec<(String, Value)>> {
        let mut entries = Vec::new();
        loop {
            self.skip_space();
            match self.peek() {
                None if close.is_none() => return Some(entries),
                character if character == close => {
                    self.position += 1;
                    return Some(entries);
                }
                None => return None,
                _ => {}
            }
            let key = self.string()?;
            self.skip_space();
            let value = match self.peek()? {
                ';' => Value::String(key.clone()),
                '=' => {
                    self.position += 1;
                    let value = self.value()?;
                    self.skip_space();
                    value
                }
                _ => return None,
            };
            if self.peek()? != ';' {
                return None;
            }
            self.position += 1;
            entries.push((key, value));
        }
    }

    fn value(&mut self) -> Option<Value> {
        self.skip_space();
        if self.depth > MAX_NESTING_DEPTH {
            return None;
        }
        self.depth += 1;
        let value = self.value_here();
        self.depth -= 1;
        value
    }

    fn value_here(&mut self) -> Option<Value> {
        match self.peek()? {
            '{' => {
                self.position += 1;
                self.entries(Some('}')).map(Value::Dict)
            }
            '(' => {
                self.position += 1;
                let mut items = Vec::new();
                loop {
                    self.skip_space();
                    if self.peek()? == ')' {
                        self.position += 1;
                        return Some(Value::Array(items));
                    }
                    items.push(self.value()?);
                    self.skip_space();
                    match self.peek()? {
                        ',' => self.position += 1,
                        ')' => {}
                        _ => return None,
                    }
                }
            }
            '<' => {
                self.position += 1;
                let mut hex = String::new();
                loop {
                    match self.peek()? {
                        '>' => break,
                        character if character.is_ascii_hexdigit() => hex.push(character),
                        character if character.is_whitespace() => {}
                        _ => return None,
                    }
                    self.position += 1;
                }
                self.position += 1;
                if !hex.len().is_multiple_of(2) {
                    return None;
                }
                (0..hex.len())
                    .step_by(2)
                    .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).ok())
                    .collect::<Option<Vec<u8>>>()
                    .map(Value::Data)
            }
            _ => self.string().map(Value::String),
        }
    }

    /// Reads a quoted string with C/Unicode/octal escapes or a bare identifier token.
    fn string(&mut self) -> Option<String> {
        let quote = self.peek()?;
        if quote != '"' && quote != '\'' {
            let start = self.position;
            while self
                .peek()
                .is_some_and(|character| character.is_alphanumeric() || "_$+/:.-".contains(character))
            {
                self.position += 1;
            }
            return (self.position > start).then(|| self.chars[start..self.position].iter().collect());
        }
        self.position += 1;
        let mut output = String::new();
        loop {
            let character = self.peek()?;
            self.position += 1;
            if character == quote {
                return Some(output);
            }
            if character != '\\' {
                output.push(character);
                continue;
            }
            let escaped = self.peek()?;
            self.position += 1;
            match escaped {
                'n' => output.push('\n'),
                't' => output.push('\t'),
                'r' => output.push('\r'),
                'a' => output.push('\u{7}'),
                'b' => output.push('\u{8}'),
                'f' => output.push('\u{c}'),
                'v' => output.push('\u{b}'),
                'U' | 'u' => {
                    let digits: String = self.chars[self.position..]
                        .iter()
                        .take(4)
                        .take_while(|character| character.is_ascii_hexdigit())
                        .collect();
                    self.position += digits.len();
                    let unit = u32::from_str_radix(&digits, 16).ok()?;
                    output.push(char::from_u32(unit).unwrap_or('\u{FFFD}'));
                }
                '0'..='7' => {
                    let mut code = escaped.to_digit(8)?;
                    for _ in 0..2 {
                        match self.peek().and_then(|character| character.to_digit(8)) {
                            Some(digit) => {
                                code = code * 8 + digit;
                                self.position += 1;
                            }
                            None => break,
                        }
                    }
                    output.push(char::from_u32(code).unwrap_or('\u{FFFD}'));
                }
                other => output.push(other),
            }
        }
    }
}
