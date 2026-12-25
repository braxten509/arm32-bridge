//! Character questions and changes: `isalpha`, `tolower`, their `_l` forms and Apple's own extras.
//!
//! Used by `super::register`. Uses `super::runes` (Apple's table of character kinds) and
//! `crate::loader::symbols`.
//!
//! A game usually gets these from Apple's headers, which look in the table themselves. One that
//! takes a function's address, or was built from C++ or another language, calls the real function.
//! The locales here are "C" and UTF-8, whose first 128 characters are alike, so `_l` calls ignore
//! their `locale_t`.
//!
//! Main parts, in order: `register`, the questions, and the changes.

use super::runes::{self, apple_tolower, apple_toupper, maskrune};
use crate::loader::symbols::Registry;

/// Declares one question per kind of character, answering 1 or 0.
macro_rules! questions {
    ($($name:ident, $kinds:expr;)*) => {
        $(extern "C" fn $name(code: i32) -> i32 {
            i32::from(maskrune(code, u64::from($kinds)) != 0)
        })*

        fn register_questions(registry: &mut Registry) {
            $(
                registry.function(stringify!($name), $name as usize);
                registry.function(concat!(stringify!($name), "_l"), $name as usize);
            )*
        }
    };
}

questions! {
    isalnum, runes::RUNE_ALPHA | runes::RUNE_DIGIT;
    isalpha, runes::RUNE_ALPHA;
    isblank, runes::RUNE_BLANK;
    iscntrl, runes::RUNE_CONTROL;
    isdigit, runes::RUNE_DIGIT;
    isgraph, runes::RUNE_GRAPHIC;
    islower, runes::RUNE_LOWER;
    ispunct, runes::RUNE_PUNCTUATION;
    isspace, runes::RUNE_SPACE;
    isupper, runes::RUNE_UPPER;
    ishexnumber, runes::RUNE_HEX;
    isnumber, runes::RUNE_DIGIT;
    isideogram, runes::RUNE_IDEOGRAM;
    isphonogram, runes::RUNE_PHONOGRAM;
    isspecial, runes::RUNE_SPECIAL;
}

pub(super) fn register(registry: &mut Registry) {
    register_questions(registry);
    registry.function("isrune", is_rune as usize);
    registry.function("isascii", is_ascii as usize);
    registry.function("toascii", to_ascii as usize);
    registry.function("tolower", apple_tolower as usize);
    registry.function("toupper", apple_toupper as usize);
    registry.function("tolower_l", apple_tolower as usize);
    registry.function("toupper_l", apple_toupper as usize);
    registry.function("___tolower", apple_tolower as usize);
    registry.function("___toupper", apple_toupper as usize);
    registry.function("___runetype", kinds as usize);
    registry.function("___tolower_l", apple_tolower as usize);
    registry.function("___toupper_l", apple_toupper as usize);
    registry.function("___runetype_l", kinds as usize);
}

/// Whether the character is any known kind at all.
extern "C" fn is_rune(code: i32) -> i32 {
    i32::from(maskrune(code, u64::from(!runes::RUNE_WIDTH_ONE)) != 0)
}

extern "C" fn is_ascii(code: i32) -> i32 {
    i32::from(code & !0x7F == 0)
}

extern "C" fn to_ascii(code: i32) -> i32 {
    code & 0x7F
}

/// Every kind the character is, as the bits of Apple's table.
extern "C" fn kinds(code: i32) -> u64 {
    maskrune(code, u64::MAX)
}
