//! Turns a pattern written for Apple's text-pattern engine into one our library reads the same way.
//!
//! Used by `super::compile`. Apple's engine is ICU; its syntax is described in the public ICU user
//! guide. Ours is `fancy_regex`, which has nearly everything (look-around, back references, groups
//! that never give back), but reads some escapes differently or not at all.
//!
//! Main parts, in order: replacement texts for whole escapes, `to_library_syntax`,
//! `has_edge_anchor`, and `Translator`, which walks the pattern once and rewrites only what differs.

/// Every line ending except the two-character one.
const LINE_ENDINGS: &str = r"\n\x0B\x0C\r\x{85}\x{2028}\x{2029}";
const HORIZONTAL_SPACES: &str = r"\t\p{Zs}";
/// `\X`: one character as a person sees it, near enough for text without joined pictures.
const VISIBLE_CHARACTER: &str = r"(?>\r\n|\P{M}\p{M}*|\p{M}+)";
/// `\Z`: the end, or just before a last line ending.
const END_BEFORE_LINE_ENDING: &str = r"(?=(?:\r\n|[\n\r])?\z)";
/// Escapes that stand for several characters and so can't begin or end a range in brackets.
const CLASS_ESCAPES: &str = "wWdDsSpPhHvV";
const REPLACEMENT_CHARACTER: u32 = 0xFFFD;
const LONGEST_OCTAL: usize = 3;
const HEXADECIMAL: u32 = 16;
const OCTAL: u32 = 8;
/// `\cA` is 1: a control character is its letter without the upper bits.
const CONTROL_MASK: u32 = 0x1F;

/// The same pattern in our library's syntax.
///
/// Anything it does not know is passed on as it is, so the library reports what is wrong with it.
///
/// Unless `$` also matches at every line's end (`lines`, or `(?m)` in the pattern), Apple's
/// matches at the very end and just before a last line ending; ours only at the very end.
pub(super) fn to_library_syntax(pattern: &str, lines: bool) -> String {
    let mut translator = Translator {
        characters: pattern.chars().collect(),
        position: 0,
        bracket_depth: 0,
        rewrites_end: !lines && !switches_lines_on(pattern),
        output: String::with_capacity(pattern.len()),
    };
    translator.run();
    translator.output
}

/// Whether a translated pattern asks where the text begins or ends (`^`, `$`, `\A`, `\z`).
pub(super) fn has_edge_anchor(translated: &str) -> bool {
    let mut bracket_depth = 0usize;
    let mut characters = translated.chars();
    while let Some(character) = characters.next() {
        match character {
            '\\' if matches!(characters.next(), Some('A' | 'z')) => return true,
            '[' => bracket_depth += 1,
            ']' => bracket_depth = bracket_depth.saturating_sub(1),
            '^' | '$' if bracket_depth == 0 => return true,
            _ => {}
        }
    }
    false
}

/// Whether the pattern has an inline switch such as `(?m)` or `(?im:`.
fn switches_lines_on(pattern: &str) -> bool {
    pattern.split("(?").skip(1).any(|rest| {
        rest.chars()
            .take_while(|letter| letter.is_ascii_alphabetic())
            .any(|letter| letter == 'm')
    })
}

struct Translator {
    characters: Vec<char>,
    position: usize,
    /// How many `[` are open: sets may hold sets.
    bracket_depth: usize,
    /// `$` needs rewriting: see `to_library_syntax`.
    rewrites_end: bool,
    output: String,
}

impl Translator {
    fn run(&mut self) {
        while let Some(character) = self.next() {
            match character {
                '\\' => self.escape(),
                '[' => {
                    self.bracket_depth += 1;
                    self.output.push('[');
                    if self.peek(0) == Some('^') {
                        self.position += 1;
                        self.output.push('^');
                    }
                }
                ']' if self.bracket_depth > 0 => {
                    self.bracket_depth -= 1;
                    self.output.push(']');
                }
                // A plain character in Apple's sets, an operator (when doubled) in ours.
                '~' if self.bracket_depth > 0 => self.output.push_str(r"\~"),
                '-' if self.bracket_depth > 0 && self.class_escape_follows() => self.output.push_str(r"\-"),
                '$' if self.bracket_depth == 0 && self.rewrites_end => self.output.push_str(END_BEFORE_LINE_ENDING),
                '(' if self.bracket_depth == 0 && self.peek(0) == Some('?') && self.peek(1) == Some('#') => {
                    while self.next().is_some_and(|skipped| skipped != ')') {}
                }
                other => self.output.push(other),
            }
        }
    }

    fn peek(&self, ahead: usize) -> Option<char> {
        self.characters.get(self.position + ahead).copied()
    }

    fn next(&mut self) -> Option<char> {
        let character = self.peek(0)?;
        self.position += 1;
        Some(character)
    }

    /// Whether what comes next is an escape such as `\w`, so a `-` before it means itself.
    fn class_escape_follows(&self) -> bool {
        self.peek(0) == Some('\\') && self.peek(1).is_some_and(|letter| CLASS_ESCAPES.contains(letter))
    }

    /// Rewrites one escape; the backslash has been read.
    fn escape(&mut self) {
        let Some(letter) = self.next() else {
            self.output.push('\\');
            return;
        };
        match letter {
            'Q' => self.quoted(),
            'E' => {}
            'h' => self.set("", HORIZONTAL_SPACES),
            'H' => self.set("^", HORIZONTAL_SPACES),
            'v' => self.set("", LINE_ENDINGS),
            'V' => self.set("^", LINE_ENDINGS),
            'R' if self.bracket_depth == 0 => self.output += &format!(r"(?>\r\n|[{LINE_ENDINGS}])"),
            'X' if self.bracket_depth == 0 => self.output.push_str(VISIBLE_CHARACTER),
            'Z' if self.bracket_depth == 0 => self.output.push_str(END_BEFORE_LINE_ENDING),
            'e' => self.code_point(0x1B),
            'u' => self.unicode_escape(4),
            'U' => self.unicode_escape(8),
            '0' => {
                let value = self.digits(LONGEST_OCTAL, OCTAL);
                self.code_point(value.unwrap_or(0));
            }
            'c' => match self.next() {
                Some(control) => self.code_point(control as u32 & CONTROL_MASK),
                None => self.output.push_str(r"\c"),
            },
            _ if letter.is_alphanumeric() && letter.is_ascii() => {
                self.output.push('\\');
                self.output.push(letter);
            }
            // Apple: a backslash before anything else makes it mean itself.
            _ => self.literal(letter),
        }
        if CLASS_ESCAPES.contains(letter) {
            self.name_of_property(letter);
            self.plain_dash_after_class();
        }
    }

    /// Copies the `{Name}` of `\p{Name}`, which holds no pattern syntax.
    fn name_of_property(&mut self, letter: char) {
        if !matches!(letter, 'p' | 'P') || self.peek(0) != Some('{') {
            return;
        }
        while let Some(character) = self.next() {
            self.output.push(character);
            if character == '}' {
                return;
            }
        }
    }

    /// In a set, the `-` of `[\w-.]` means itself to Apple; ours takes it for a broken range.
    fn plain_dash_after_class(&mut self) {
        if self.bracket_depth > 0 && self.peek(0) == Some('-') && !matches!(self.peek(1), Some('-' | '[')) {
            self.position += 1;
            self.output.push_str(r"\-");
        }
    }

    fn set(&mut self, negation: &str, members: &str) {
        self.output += &format!("[{negation}{members}]");
    }

    /// `\Q...\E`: everything between means itself.
    fn quoted(&mut self) {
        while let Some(character) = self.next() {
            if character == '\\' && self.peek(0) == Some('E') {
                self.position += 1;
                return;
            }
            self.literal(character);
        }
    }

    fn literal(&mut self, character: char) {
        if character.is_ascii_alphanumeric() {
            self.output.push(character);
        } else {
            self.code_point(character as u32);
        }
    }

    fn code_point(&mut self, value: u32) {
        self.output += &format!(r"\x{{{value:X}}}");
    }

    /// `\uhhhh` and `\Uhhhhhhhh`. Two of the short ones may be the halves of one character.
    fn unicode_escape(&mut self, length: usize) {
        let start = self.position;
        let Some(first) = self
            .digits(length, HEXADECIMAL)
            .filter(|_| self.position == start + length)
        else {
            self.position = start;
            self.output.push_str(if length == 4 { r"\u" } else { r"\U" });
            return;
        };
        if char::from_u32(first).is_some() {
            return self.code_point(first);
        }
        let after_first = self.position;
        if self.peek(0) == Some('\\') && self.peek(1) == Some('u') {
            self.position += 2;
            let second = self.digits(length, HEXADECIMAL).unwrap_or(0);
            if let Some(Ok(character)) = char::decode_utf16([first as u16, second as u16]).next() {
                return self.code_point(character as u32);
            }
            self.position = after_first;
        }
        // Half a character: our texts hold the replacement character in its place.
        self.code_point(REPLACEMENT_CHARACTER);
    }

    /// Reads up to `longest` digits and gives their value; `None` if there are none.
    fn digits(&mut self, longest: usize, base: u32) -> Option<u32> {
        let mut value = None;
        for _ in 0..longest {
            let Some(digit) = self.peek(0).and_then(|character| character.to_digit(base)) else {
                break;
            };
            self.position += 1;
            value = Some(value.unwrap_or(0) * base + digit);
        }
        value
    }
}
