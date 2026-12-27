//! CLDR cardinal and ordinal plural rules for number, unit, currency, and RBNF formatting.
//!
//! Used by `super::numbers` (re-exported as `plural_category_for` and
//! `ordinal_plural_category_for`) and `super::rbnf` for `$(cardinal,...)$` and `$(ordinal,...)$`
//! substitutions. Uses `super::split_locale`.
//!
//! Main parts, in order: plural category constants, cardinal plural rules, ordinal plural rules,
//! and category name lookup.

use super::split_locale;

const PLURAL_ZERO: u8 = 0;
const PLURAL_ONE: u8 = 1;
const PLURAL_TWO: u8 = 2;
const PLURAL_FEW: u8 = 3;
const PLURAL_MANY: u8 = 4;
const PLURAL_OTHER: u8 = 5;

/// Returns the CLDR plural category keyword for `category` (`0=zero..5=other`).
pub fn plural_category_name(category: u8) -> &'static str {
    match category {
        PLURAL_ZERO => "zero",
        PLURAL_ONE => "one",
        PLURAL_TWO => "two",
        PLURAL_FEW => "few",
        PLURAL_MANY => "many",
        _ => "other",
    }
}

/// Computes the CLDR cardinal plural category (`0=zero..5=other`) given value and visible decimals.
pub fn plural_category_for(locale_id: &str, value: f64, visible_fraction_digits: usize) -> u8 {
    let parts = split_locale(locale_id);
    let language = parts.language.as_str();
    let absolute = value.abs();
    let whole = absolute.trunc() as u64;
    let tens = whole % 10;
    let hundreds = whole % 100;
    let no_fraction = visible_fraction_digits == 0;
    if language == "pt" && parts.region.as_deref() == Some("PT") {
        return if whole == 1 && no_fraction {
            PLURAL_ONE
        } else if no_fraction && whole != 0 && whole.is_multiple_of(1_000_000) {
            PLURAL_MANY
        } else {
            PLURAL_OTHER
        };
    }
    match language {
        "ja" | "ko" | "zh" | "yue" | "th" | "vi" | "id" | "ms" | "my" | "km" | "lo" => PLURAL_OTHER,
        "fr" | "pt" | "hy" => {
            if whole <= 1 {
                PLURAL_ONE
            } else if no_fraction && whole != 0 && whole.is_multiple_of(1_000_000) && language != "hy" {
                PLURAL_MANY
            } else {
                PLURAL_OTHER
            }
        }
        "es" => {
            if absolute == 1.0 {
                PLURAL_ONE
            } else if no_fraction && whole != 0 && whole.is_multiple_of(1_000_000) {
                PLURAL_MANY
            } else {
                PLURAL_OTHER
            }
        }
        "it" | "ca" => {
            if whole == 1 && no_fraction {
                PLURAL_ONE
            } else if no_fraction && whole != 0 && whole.is_multiple_of(1_000_000) {
                PLURAL_MANY
            } else {
                PLURAL_OTHER
            }
        }
        "hi" | "bn" | "fa" | "gu" | "kn" | "am" | "as" | "zu" => {
            if whole == 0 || absolute == 1.0 {
                PLURAL_ONE
            } else {
                PLURAL_OTHER
            }
        }
        "da" => {
            if absolute == 1.0 || (absolute.fract() != 0.0 && whole <= 1) {
                PLURAL_ONE
            } else {
                PLURAL_OTHER
            }
        }
        "tr" | "az" | "hu" | "ka" | "kk" | "el" | "bg" | "nb" | "nn" | "no" | "sq" | "ta" | "te" | "ml" | "mr"
        | "ne" | "eu" | "mn" | "uz" | "lb" => {
            if absolute == 1.0 {
                PLURAL_ONE
            } else {
                PLURAL_OTHER
            }
        }
        "is" | "mk" => {
            if no_fraction && tens == 1 && hundreds != 11 {
                PLURAL_ONE
            } else {
                PLURAL_OTHER
            }
        }
        "ru" | "uk" | "be" => {
            if !no_fraction {
                PLURAL_OTHER
            } else if (11..=14).contains(&hundreds) {
                PLURAL_MANY
            } else if tens == 1 {
                PLURAL_ONE
            } else if (2..=4).contains(&tens) {
                PLURAL_FEW
            } else {
                PLURAL_MANY
            }
        }
        "hr" | "sr" | "bs" => {
            if !no_fraction || (11..=14).contains(&hundreds) {
                PLURAL_OTHER
            } else if tens == 1 {
                PLURAL_ONE
            } else if (2..=4).contains(&tens) {
                PLURAL_FEW
            } else {
                PLURAL_OTHER
            }
        }
        "pl" => {
            if !no_fraction {
                PLURAL_OTHER
            } else if whole == 1 {
                PLURAL_ONE
            } else if (2..=4).contains(&tens) && !(12..=14).contains(&hundreds) {
                PLURAL_FEW
            } else {
                PLURAL_MANY
            }
        }
        "cs" | "sk" => {
            if !no_fraction {
                PLURAL_MANY
            } else if whole == 1 {
                PLURAL_ONE
            } else if (2..=4).contains(&whole) {
                PLURAL_FEW
            } else {
                PLURAL_OTHER
            }
        }
        "ro" => {
            if no_fraction && whole == 1 {
                PLURAL_ONE
            } else if !no_fraction || whole == 0 || (1..=19).contains(&hundreds) {
                PLURAL_FEW
            } else {
                PLURAL_OTHER
            }
        }
        "sl" => {
            if !no_fraction || matches!(hundreds, 3 | 4) {
                PLURAL_FEW
            } else if hundreds == 1 {
                PLURAL_ONE
            } else if hundreds == 2 {
                PLURAL_TWO
            } else {
                PLURAL_OTHER
            }
        }
        "lt" => {
            let has_nonzero_fraction = (absolute - absolute.trunc()).abs() > 1e-12;
            if has_nonzero_fraction {
                PLURAL_MANY
            } else if (11..=19).contains(&hundreds) {
                PLURAL_OTHER
            } else if tens == 1 {
                PLURAL_ONE
            } else if (2..=9).contains(&tens) {
                PLURAL_FEW
            } else {
                PLURAL_OTHER
            }
        }
        "lv" => {
            if !no_fraction {
                PLURAL_OTHER
            } else if (11..=19).contains(&hundreds) || tens == 0 {
                PLURAL_ZERO
            } else if tens == 1 {
                PLURAL_ONE
            } else {
                PLURAL_OTHER
            }
        }
        "ar" => {
            if !no_fraction {
                PLURAL_OTHER
            } else if whole == 0 {
                PLURAL_ZERO
            } else if whole == 1 {
                PLURAL_ONE
            } else if whole == 2 {
                PLURAL_TWO
            } else if (3..=10).contains(&hundreds) {
                PLURAL_FEW
            } else if (11..=99).contains(&hundreds) {
                PLURAL_MANY
            } else {
                PLURAL_OTHER
            }
        }
        "he" | "iw" => {
            if (no_fraction && whole == 1) || (!no_fraction && whole == 0) {
                PLURAL_ONE
            } else if no_fraction && whole == 2 {
                PLURAL_TWO
            } else {
                PLURAL_OTHER
            }
        }
        _ => {
            if no_fraction && whole == 1 {
                PLURAL_ONE
            } else {
                PLURAL_OTHER
            }
        }
    }
}

/// Computes the CLDR ordinal plural category (`0=zero..5=other`) for integer `number`.
pub fn ordinal_plural_category_for(locale_id: &str, number: u64) -> u8 {
    let language = split_locale(locale_id).language;
    let tens = number % 10;
    let hundreds = number % 100;
    match language.as_str() {
        "en" => match (tens, hundreds) {
            (1, _) if hundreds != 11 => PLURAL_ONE,
            (2, _) if hundreds != 12 => PLURAL_TWO,
            (3, _) if hundreds != 13 => PLURAL_FEW,
            _ => PLURAL_OTHER,
        },
        "fr" | "fil" | "ga" | "hy" | "lo" | "mo" | "ms" | "ro" | "tl" | "vi" => {
            if number == 1 {
                PLURAL_ONE
            } else {
                PLURAL_OTHER
            }
        }
        "sv" => {
            if matches!(tens, 1 | 2) && !matches!(hundreds, 11 | 12) {
                PLURAL_ONE
            } else {
                PLURAL_OTHER
            }
        }
        "ca" => match number {
            1 | 3 => PLURAL_ONE,
            2 => PLURAL_TWO,
            4 => PLURAL_FEW,
            _ => PLURAL_OTHER,
        },
        "hi" | "gu" => match number {
            1 => PLURAL_ONE,
            2 | 3 => PLURAL_TWO,
            4 => PLURAL_FEW,
            6 => PLURAL_MANY,
            _ => PLURAL_OTHER,
        },
        "bn" | "as" => match number {
            1 | 5 | 7 | 8 | 9 | 10 => PLURAL_ONE,
            2 | 3 => PLURAL_TWO,
            4 => PLURAL_FEW,
            6 => PLURAL_MANY,
            _ => PLURAL_OTHER,
        },
        "mr" => match number {
            1 => PLURAL_ONE,
            2 | 3 => PLURAL_TWO,
            4 => PLURAL_FEW,
            _ => PLURAL_OTHER,
        },
        "uk" => {
            if tens == 3 && hundreds != 13 {
                PLURAL_FEW
            } else {
                PLURAL_OTHER
            }
        }
        "kk" => {
            if tens == 6 || tens == 9 || (tens == 0 && number != 0) {
                PLURAL_MANY
            } else {
                PLURAL_OTHER
            }
        }
        "it" | "sc" | "scn" => {
            if matches!(number, 8 | 11 | 80 | 800) {
                PLURAL_MANY
            } else {
                PLURAL_OTHER
            }
        }
        "hu" => {
            if matches!(number, 1 | 5) {
                PLURAL_ONE
            } else {
                PLURAL_OTHER
            }
        }
        "cy" => match number {
            0 | 7 | 8 | 9 => PLURAL_ZERO,
            1 => PLURAL_ONE,
            2 => PLURAL_TWO,
            3 | 4 => PLURAL_FEW,
            5 | 6 => PLURAL_MANY,
            _ => PLURAL_OTHER,
        },
        "ka" => {
            if number == 1 {
                PLURAL_ONE
            } else if number == 0 || matches!(hundreds, 2..=20 | 40 | 60 | 80) {
                PLURAL_MANY
            } else {
                PLURAL_OTHER
            }
        }
        "sq" => {
            if number == 1 {
                PLURAL_ONE
            } else if tens == 4 && hundreds != 14 {
                PLURAL_MANY
            } else {
                PLURAL_OTHER
            }
        }
        "be" => {
            if matches!(tens, 2 | 3) && !matches!(hundreds, 12 | 13) {
                PLURAL_FEW
            } else {
                PLURAL_OTHER
            }
        }
        "mk" => {
            if tens == 1 && hundreds != 11 {
                PLURAL_ONE
            } else if tens == 2 && hundreds != 12 {
                PLURAL_TWO
            } else if matches!(tens, 7 | 8) && !matches!(hundreds, 17 | 18) {
                PLURAL_MANY
            } else {
                PLURAL_OTHER
            }
        }
        "az" => {
            let thousands = number % 1000;
            if matches!(tens, 1 | 2 | 5 | 7 | 8) || matches!(hundreds, 20 | 50 | 70 | 80) {
                PLURAL_ONE
            } else if matches!(tens, 3 | 4) || matches!(thousands, 100 | 200 | 300 | 400 | 500 | 600 | 700 | 800 | 900)
            {
                PLURAL_FEW
            } else if number == 0 || tens == 6 || matches!(hundreds, 40 | 60 | 90) {
                PLURAL_MANY
            } else {
                PLURAL_OTHER
            }
        }
        _ => PLURAL_OTHER,
    }
}
