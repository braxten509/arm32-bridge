//! Pure-Rust character set formulas, Unicode category predicates, and UTF-16 trimming.
//!
//! Used by `super::character_set` (Objective-C wrapper), `super::string_methods`,
//! `super::text_scanner`, and `crate::apple::core_data::string` (through `trim`).
//!
//! Uses only Rust standard library character and slice utilities.
//!
//! Main parts, in order: Unicode range constants, `Builtin` and `Set` types, public `trim` helper,
//! shared UTF-16 `member_at` check, and private Unicode category predicates.

/// Unreserved ASCII punctuation allowed across URL character sets.
const URL_UNRESERVED: &str = "-._~";
const HIGH_SURROGATE_START: u16 = 0xD800;
const LOW_SURROGATE_START: u16 = 0xDC00;
const SURROGATE_END: u16 = 0xE000;
const SUPPLEMENTARY_PLANE_BASE: u32 = 0x1_0000;
const DECIMAL_RADIX: u32 = 10;

/// Built-in Unicode and URL character classes matching Apple's `NSCharacterSet` factories.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Builtin {
    Whitespace,
    WhitespaceAndNewline,
    Newline,
    DecimalDigit,
    Letter,
    Lowercase,
    Uppercase,
    Capitalized,
    Alphanumeric,
    Punctuation,
    Symbol,
    Control,
    NonBase,
    Decomposable,
    Illegal,
    UrlQuery,
    UrlPath,
    UrlHost,
    UrlFragment,
    UrlUser,
    UrlPassword,
}

impl Builtin {
    fn contains(self, character: char) -> bool {
        let code = character as u32;
        let in_url_set = |extra: &str| {
            character.is_ascii_alphanumeric() || URL_UNRESERVED.contains(character) || extra.contains(character)
        };
        match self {
            Builtin::Whitespace => is_unicode_whitespace(character),
            Builtin::WhitespaceAndNewline => is_unicode_whitespace(character) || is_newline(character),
            Builtin::Newline => is_newline(character),
            Builtin::DecimalDigit => {
                character.is_numeric() && character.to_digit(DECIMAL_RADIX).is_some()
                    || (character.is_numeric()
                        && !character.is_ascii()
                        && !matches!(code, 0x00B2 | 0x00B3 | 0x00B9 | 0x00BC..=0x00BE))
            }
            Builtin::Letter => character.is_alphabetic() || is_non_base(character),
            Builtin::Lowercase => character.is_lowercase(),
            Builtin::Uppercase => character.is_uppercase(),
            Builtin::Capitalized => matches!(
                code,
                0x01C5
                    | 0x01C8
                    | 0x01CB
                    | 0x01F2
                    | 0x1F88..=0x1F8F
                    | 0x1F98..=0x1F9F
                    | 0x1FA8..=0x1FAF
                    | 0x1FBC
                    | 0x1FCC
                    | 0x1FFC
            ),
            Builtin::Alphanumeric => character.is_alphanumeric() || is_non_base(character),
            Builtin::Punctuation => is_punctuation(character),
            Builtin::Symbol => is_symbol(character),
            Builtin::Control => {
                character.is_control() || matches!(code, 0x200B..=0x200F | 0x202A..=0x202E | 0x2060..=0x2064 | 0xFEFF)
            }
            Builtin::NonBase => is_non_base(character),
            Builtin::Decomposable => is_decomposable(code),
            Builtin::Illegal => false,
            Builtin::UrlQuery | Builtin::UrlFragment => in_url_set("!$&'()*+,;=:@/?"),
            Builtin::UrlPath => in_url_set("!$&'()*+,;=:@/"),
            Builtin::UrlHost => in_url_set("!$&'()*+,;=:[]"),
            Builtin::UrlUser | Builtin::UrlPassword => in_url_set("!$&'()*+,;="),
        }
    }
}

/// A character set represented as a small formula over built-in classes and code-point ranges.
#[derive(Clone, Debug)]
pub enum Set {
    Builtin(Builtin),
    /// Inclusive Unicode scalar ranges.
    Ranges(Vec<(u32, u32)>),
    Not(Box<Set>),
    Union(Vec<Set>),
    Intersection(Vec<Set>),
}

impl Set {
    /// Builds a character set containing every Unicode scalar in `text`.
    pub fn of_text(text: &str) -> Set {
        Set::Ranges(
            text.chars()
                .map(|character| (character as u32, character as u32))
                .collect(),
        )
    }

    /// Reports whether Unicode code point `code` belongs to the set.
    pub fn contains(&self, code: u32) -> bool {
        match self {
            Set::Builtin(builtin) => char::from_u32(code)
                .map(|character| builtin.contains(character))
                .unwrap_or(false),
            Set::Ranges(ranges) => ranges.iter().any(|&(low, high)| code >= low && code <= high),
            Set::Not(inner) => !inner.contains(code),
            Set::Union(list) => list.iter().any(|member| member.contains(code)),
            Set::Intersection(list) => list.iter().all(|member| member.contains(code)),
        }
    }

    /// Reports UTF-16 unit membership; surrogate halves are never members, matching Apple.
    pub fn contains_unit(&self, unit: u16) -> bool {
        !(HIGH_SURROGATE_START..SURROGATE_END).contains(&unit) && self.contains(unit as u32)
    }
}

/// Removes characters belonging to `character_set` from both ends of a UTF-16 slice.
pub fn trim(units: &[u16], character_set: &Set) -> Vec<u16> {
    let mut start = 0;
    while start < units.len() {
        let (inside, width) = member_at(character_set, units, start);
        if !inside {
            break;
        }
        start += width;
    }
    let mut end = units.len();
    while end > start {
        let low_surrogate = end >= 2
            && (LOW_SURROGATE_START..SURROGATE_END).contains(&units[end - 1])
            && (HIGH_SURROGATE_START..LOW_SURROGATE_START).contains(&units[end - 2]);
        let begin = if low_surrogate { end - 2 } else { end - 1 };
        if !member_at(character_set, units, begin).0 {
            break;
        }
        end = begin;
    }
    units[start..end].to_vec()
}

/// Checks whether the character (or surrogate pair) starting at `index` belongs to `character_set`.
pub(super) fn member_at(character_set: &Set, units: &[u16], index: usize) -> (bool, usize) {
    let unit = units[index];
    if (HIGH_SURROGATE_START..LOW_SURROGATE_START).contains(&unit)
        && index + 1 < units.len()
        && (LOW_SURROGATE_START..SURROGATE_END).contains(&units[index + 1])
    {
        let code = SUPPLEMENTARY_PLANE_BASE
            + (((unit as u32) - HIGH_SURROGATE_START as u32) << 10)
            + (units[index + 1] as u32 - LOW_SURROGATE_START as u32);
        return (character_set.contains(code), 2);
    }
    (character_set.contains_unit(unit), 1)
}

fn is_newline(character: char) -> bool {
    matches!(
        character as u32,
        0x000A | 0x000D | 0x000B | 0x000C | 0x0085 | 0x2028 | 0x2029
    )
}

fn is_unicode_whitespace(character: char) -> bool {
    matches!(
        character as u32,
        0x0009 | 0x0020 | 0x00A0 | 0x1680 | 0x2000..=0x200A | 0x202F | 0x205F | 0x3000
    )
}

fn is_punctuation(character: char) -> bool {
    if character.is_ascii() {
        // Unicode puts $ + < = > ^ ` | ~ under symbols.
        return character.is_ascii_punctuation() && !"$+<=>^`|~".contains(character);
    }
    matches!(
        character as u32,
        0x00A1
            | 0x00A7
            | 0x00AB
            | 0x00B6
            | 0x00B7
            | 0x00BB
            | 0x00BF
            | 0x2010..=0x2027
            | 0x2030..=0x2043
            | 0x2045..=0x2051
            | 0x2053..=0x205E
            | 0x3001..=0x3003
            | 0x3008..=0x3011
            | 0x3014..=0x301F
            | 0xFF01..=0xFF03
            | 0xFF05..=0xFF0A
            | 0xFF0C..=0xFF0F
            | 0xFF1A
            | 0xFF1B
            | 0xFF1F
            | 0xFF20
    )
}

fn is_symbol(character: char) -> bool {
    if character.is_ascii() {
        return "$+<=>^`|~".contains(character);
    }
    matches!(
        character as u32,
        0x00A2..=0x00A6
            | 0x00A8
            | 0x00A9
            | 0x00AC
            | 0x00AE..=0x00B1
            | 0x00B4
            | 0x00B8
            | 0x00D7
            | 0x00F7
            | 0x2044
            | 0x20A0..=0x20CF
            | 0x2100..=0x214F
            | 0x2190..=0x23FF
            | 0x2500..=0x27BF
            | 0x2900..=0x2BFF
            | 0x1F000..=0x1FAFF
    )
}

fn is_non_base(character: char) -> bool {
    matches!(
        character as u32,
        0x0300..=0x036F
            | 0x0483..=0x0489
            | 0x0591..=0x05BD
            | 0x0610..=0x061A
            | 0x064B..=0x065F
            | 0x1AB0..=0x1AFF
            | 0x1DC0..=0x1DFF
            | 0x20D0..=0x20FF
            | 0xFE20..=0xFE2F
    )
}

fn is_decomposable(code: u32) -> bool {
    matches!(code, 0x00C0..=0x017F)
        && code != 0x00D7
        && code != 0x00F7
        && !matches!(
            code,
            0x00D0
                | 0x00DE
                | 0x00DF
                | 0x00F0
                | 0x00FE
                | 0x0110
                | 0x0111
                | 0x0126
                | 0x0127
                | 0x0131
                | 0x0138
                | 0x0141
                | 0x0142
                | 0x0149
                | 0x014A
                | 0x014B
                | 0x0152
                | 0x0153
                | 0x0166
                | 0x0167
                | 0x017F
                | 0x013F
                | 0x0140
                | 0x0132
                | 0x0133
        )
}
