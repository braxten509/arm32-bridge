//! Which wording a language uses for a number: "one", "few", "many", "other" and so on.
//!
//! Used by `super::plurals`. Follows the plural rules of the Unicode CLDR, for whole numbers and for
//! numbers with a fraction.
//!
//! Main parts, in order: `category`, and the rules of the languages with more than two wordings.

/// The CLDR category of `number` in `language` (a code such as `"en"`).
pub(crate) fn category(language: &str, number: f64) -> &'static str {
    let number = number.abs();
    let whole = number.trunc() as u64;
    let is_whole = number.fract() == 0.0;
    let (tens, hundreds) = (whole % 10, whole % 100);
    let one = |is_one: bool| if is_one { "one" } else { "other" };
    match language {
        "ja" | "ko" | "zh" | "yue" | "th" | "vi" | "id" | "ms" | "jv" | "su" | "lo" | "km" | "my" | "wo" | "yo" => {
            "other"
        }
        "fr" | "pt" | "hy" | "ff" | "kab" => match (whole, is_whole) {
            (0 | 1, _) => "one",
            (millions, true) if millions.is_multiple_of(1_000_000) && language != "hy" => "many",
            _ => "other",
        },
        "es" | "it" | "ca" if is_whole && whole != 0 && whole.is_multiple_of(1_000_000) => "many",
        "hi" | "bn" | "fa" | "gu" | "kn" | "am" | "as" | "zu" => one(whole == 0 || number == 1.0),
        "da" => one(number == 1.0 || (!is_whole && whole <= 1)),
        "tr" | "az" | "hu" | "ka" | "kk" | "el" | "bg" | "nb" | "nn" | "no" | "sq" | "ta" | "te" | "ml" | "mr"
        | "ne" | "eu" | "mn" | "uz" | "es" => one(number == 1.0),
        "is" | "mk" => one(is_whole && tens == 1 && hundreds != 11),
        "fil" | "tl" => one(!is_whole || !matches!(tens, 4 | 6 | 9)),
        "ru" | "uk" | "be" => slavic(is_whole, tens, hundreds, "many"),
        "hr" | "sr" | "bs" | "sh" => slavic(is_whole, tens, hundreds, "other"),
        "pl" => match (is_whole, whole) {
            (false, _) => "other",
            (true, 1) => "one",
            _ if (2..=4).contains(&tens) && !(12..=14).contains(&hundreds) => "few",
            _ => "many",
        },
        "cs" | "sk" => match (is_whole, whole) {
            (false, _) => "many",
            (true, 1) => "one",
            (true, 2..=4) => "few",
            _ => "other",
        },
        "ro" | "mo" => match (is_whole, whole) {
            (true, 1) => "one",
            (false, _) | (true, 0) => "few",
            _ if (1..=19).contains(&hundreds) => "few",
            _ => "other",
        },
        "sl" => match (is_whole, hundreds) {
            (false, _) | (true, 3 | 4) => "few",
            (true, 1) => "one",
            (true, 2) => "two",
            _ => "other",
        },
        "lt" => match (is_whole, tens) {
            (false, _) => "many",
            _ if (11..=19).contains(&hundreds) => "other",
            (true, 1) => "one",
            (true, 2..=9) => "few",
            _ => "other",
        },
        "lv" => match (tens, hundreds) {
            _ if !is_whole => "other",
            (_, 11..=19) | (0, _) => "zero",
            (1, _) => "one",
            _ => "other",
        },
        "ar" => match (is_whole, whole, hundreds) {
            (false, ..) => "other",
            (_, 0, _) => "zero",
            (_, 1, _) => "one",
            (_, 2, _) => "two",
            (_, _, 3..=10) => "few",
            (_, _, 11..=99) => "many",
            _ => "other",
        },
        "he" | "iw" => match (is_whole, whole) {
            (true, 1) | (false, 0) => "one",
            (true, 2) => "two",
            _ => "other",
        },
        "ga" => match (is_whole, whole) {
            (false, _) => "other",
            (_, 1) => "one",
            (_, 2) => "two",
            (_, 3..=6) => "few",
            (_, 7..=10) => "many",
            _ => "other",
        },
        "cy" => match (is_whole, whole) {
            (false, _) => "other",
            (_, 0) => "zero",
            (_, 1) => "one",
            (_, 2) => "two",
            (_, 3) => "few",
            (_, 6) => "many",
            _ => "other",
        },
        "mt" => match (is_whole, whole, hundreds) {
            (false, ..) => "other",
            (_, 1, _) => "one",
            (_, 2, _) => "two",
            (_, 0, _) | (_, _, 3..=10) => "few",
            (_, _, 11..=19) => "many",
            _ => "other",
        },
        // English, German, Dutch, Swedish, Italian and most others: one whole thing, or more.
        _ => one(is_whole && whole == 1),
    }
}

/// Russian and its neighbors: 1, 21, 31 / 2-4, 22-24 / the rest.
fn slavic(is_whole: bool, tens: u64, hundreds: u64, rest: &'static str) -> &'static str {
    match (is_whole, tens) {
        (false, _) => "other",
        _ if (11..=14).contains(&hundreds) => rest,
        (_, 1) => "one",
        (_, 2..=4) => "few",
        _ => rest,
    }
}
