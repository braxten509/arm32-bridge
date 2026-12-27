//! Settings where iOS implicit locale defaults differ from upstream CLDR 46.
//!
//! Covers implicit defaults only (calendars, numbering systems, currency digits/symbols, number
//! and list patterns, week/quote rules, and date/time style patterns and symbol overrides) derived
//! from recorded iPhone public-API answers. Explicit caller overrides (`@calendar=`, `@numbers=`,
//! `setCalendar:`, `setDateFormat:`, `setCurrencySymbol:`, etc.) always take precedence.
//!
//! Used by `super::{supplemental, numbers, dates, date_templates}` and `dates::format_symbols`.
//!
//! Main parts, in order: calendar/week/quote defaults, number/currency/list defaults, date/time
//! style patterns, and date symbol overrides.

/// Returns an iOS default calendar identifier when it differs from CLDR `calendarPreferenceData`.
pub(crate) fn ios_default_calendar(language: &str, region: Option<&str>) -> Option<&'static str> {
    match (language, region) {
        ("ar", Some("SA")) => Some("islamic-umalqura"),
        _ => None,
    }
}

/// Returns iOS `(first_weekday, minimum_days_in_first_week)` when it differs from CLDR `weekData`.
pub(crate) fn ios_week_rules(region: Option<&str>) -> Option<(i64, i64)> {
    match region {
        Some("SI") => Some((2, 4)),
        Some("CN") => Some((1, 5)),
        _ => None,
    }
}

/// Returns iOS quotation marks when they differ from CLDR delimiters (`ar`, `he` ASCII quotes).
pub(crate) fn ios_quotation_marks(language: &str) -> Option<[&'static str; 4]> {
    match language {
        "ar" | "he" => Some(["\"", "\"", "'", "'"]),
        _ => None,
    }
}

/// Returns an iOS default numbering system when it differs from CLDR `defaultNumberingSystem`.
pub(crate) fn ios_default_numbering_system(language: &str, region: Option<&str>) -> Option<&'static str> {
    match (language, region) {
        ("mr" | "bn", _) => Some("latn"),
        ("ur", Some("IN")) => Some("latn"),
        _ => None,
    }
}

/// Returns iOS currency fraction digits when they differ from CLDR 46 (`PKR`, `IDR`, `COP`).
pub(crate) fn ios_currency_fraction_digits(code: &str) -> Option<usize> {
    match code {
        "PKR" | "IDR" | "COP" => Some(0),
        _ => None,
    }
}

/// Returns an iOS currency symbol when it differs from CLDR 46 (`ja` half-width `¥`, `en_CN` `¥`).
pub(crate) fn ios_currency_symbol(language: &str, region: Option<&str>, code: &str) -> Option<&'static str> {
    match (language, region, code) {
        ("ja", _, "JPY") => Some("\u{00A5}"),
        ("en", Some("CN"), "CNY") => Some("\u{00A5}"),
        _ => None,
    }
}

/// Returns an iOS currency display name when it differs from CLDR 46 (`sv` `USD`).
pub(crate) fn ios_currency_display_name(language: &str, code: &str) -> Option<&'static str> {
    match (language, code) {
        ("sv", "USD") => Some("US-dollar"),
        _ => None,
    }
}

/// Returns an iOS plural currency name when it differs from CLDR 46 (`zh_TW` `TWD`).
pub(crate) fn ios_currency_plural_name(language: &str, region: Option<&str>, code: &str) -> Option<&'static str> {
    match (language, region, code) {
        ("zh", Some("TW"), "TWD") => Some("元"),
        _ => None,
    }
}

/// Returns an iOS decimal pattern override when iOS grouping differs from CLDR (`ur` 3-2 grouping).
pub(crate) fn ios_decimal_pattern(language: &str, system_name: &str) -> Option<&'static str> {
    match (language, system_name) {
        ("ur", "latn") => Some("#,##,##0.###"),
        _ => None,
    }
}

/// Returns an iOS grouping separator override when it differs from CLDR 46 (`de_AT` `.`).
pub(crate) fn ios_group_separator(language: &str, region: Option<&str>, system_name: &str) -> Option<&'static str> {
    match (language, region, system_name) {
        ("de", Some("AT"), "latn") => Some("."),
        _ => None,
    }
}

/// Returns an iOS currency decimal separator override when it differs from CLDR 46 (`fr_CH` `,`).
pub(crate) fn ios_currency_decimal(language: &str, region: Option<&str>, system_name: &str) -> Option<&'static str> {
    match (language, region, system_name) {
        ("fr", Some("CH"), "latn") => Some(","),
        _ => None,
    }
}

/// Returns an iOS currency pattern override when it differs from CLDR 46 (`fr_CH`, `ur`).
pub(crate) fn ios_currency_pattern(language: &str, region: Option<&str>, system_name: &str) -> Option<&'static str> {
    match (language, region, system_name) {
        ("fr", Some("CH"), "latn") => Some("\u{00A4}\u{00A0}#,##0.00;\u{00A4}\u{00A0}-#,##0.00"),
        ("ur", _, "latn") => Some("\u{00A4}#,##,##0.00"),
        _ => None,
    }
}

/// Returns an iOS accounting currency pattern override when it differs from CLDR 46.
pub(crate) fn ios_accounting_pattern(language: &str, region: Option<&str>, system_name: &str) -> Option<&'static str> {
    match (language, region, system_name) {
        ("fr", Some("CH"), "latn") => Some("\u{00A4}\u{00A0}#,##0.00;\u{00A4}\u{00A0}-#,##0.00"),
        ("tr", _, "latn") => Some("\u{00A4}#,##0.00"),
        ("ur", _, "latn") => Some("\u{00A4}#,##,##0.00;(\u{00A4}#,##,##0.00)"),
        _ => None,
    }
}

/// Returns an iOS standard list pattern `[pair, start, middle, end]` when it differs from CLDR 46.
pub(crate) fn ios_standard_list_patterns(language: &str, region: Option<&str>) -> Option<[&'static str; 4]> {
    match (language, region) {
        ("en", country) if !matches!(country, Some("GB" | "CA")) => {
            Some(["{0} and {1}", "{0}, {1}", "{0}, {1}", "{0}, and {1}"])
        }
        ("he", _) => Some(["{0} ו-{1}", "{0}, {1}", "{0}, {1}", "{0} ו-{1}"]),
        ("hi", _) => Some(["{0} और {1}", "{0}, {1}", "{0}, {1}", "{0} और {1}"]),
        ("th", _) => Some(["{0} และ {1}", "{0} {1}", "{0} {1}", "{0} และ {1}"]),
        _ => None,
    }
}

/// Returns an iOS date pattern (`date_style` `1..=4`) when it differs from CLDR 46.
pub(crate) fn ios_date_pattern(
    language: &str,
    region: Option<&str>,
    calendar_name: &str,
    date_style: i64,
) -> Option<&'static str> {
    if calendar_name == "islamic-umalqura" && language == "ar" {
        return match date_style {
            1 | 2 => Some("d MMM، y G"),
            3 => Some("d MMMM، y G"),
            4 => Some("EEEE، d MMMM، y G"),
            _ => None,
        };
    }
    if calendar_name != "gregorian" {
        return None;
    }
    match (language, region, date_style) {
        ("en", Some("AU"), 1) => Some("d/M/y"),
        ("cs", Some("CZ") | None, 1) => Some("dd.MM.y"),
        ("sk", Some("SK") | None, 1) => Some("d.M.y"),
        ("hr", Some("HR") | None, 1 | 2) => Some("dd.MM.y."),
        ("ko", Some("KR") | None, 1) => Some("y. M. d."),
        ("cs" | "sk", _, 2) => Some("d.\u{202F}M.\u{202F}y"),
        ("vi", _, 2) => Some("'ngày' d MMM, y"),
        ("vi", _, 3) => Some("'ngày' d MMMM, y"),
        ("vi", _, 4) => Some("EEEE, 'ngày' d MMMM, y"),
        ("ar", _, 3) => Some("d MMMM، y"),
        ("ar", _, 4) => Some("EEEE، d MMMM، y"),
        ("sk", _, 4) => Some("EEEE, d. MMMM y"),
        ("ja" | "zh", _, 4) => Some("y年M月d日 EEEE"),
        _ => None,
    }
}

/// Returns an iOS time pattern (`time_style` `1..=4`) when it differs from CLDR 46.
pub(crate) fn ios_time_pattern(language: &str, region: Option<&str>, time_style: i64) -> Option<&'static str> {
    match (language, region, time_style) {
        ("fr", Some("CA"), 1) => Some("HH:mm"),
        ("fr", Some("CA"), 2) => Some("HH:mm:ss"),
        ("fr", Some("CA"), 3) => Some("HH:mm:ss z"),
        ("fr", Some("CA"), 4) => Some("HH:mm:ss zzzz"),
        ("hi", _, 1) => Some("a h:mm"),
        ("hi", _, 2) => Some("a h:mm:ss"),
        ("hi", _, 3) => Some("a h:mm:ss z"),
        ("hi", _, 4) => Some("a h:mm:ss zzzz"),
        ("ar", _, 1) => Some("h:mm\u{00A0}a"),
        ("ar", _, 2) => Some("h:mm:ss\u{00A0}a"),
        ("ar", _, 3) => Some("h:mm:ss\u{00A0}a z"),
        ("ar", _, 4) => Some("h:mm:ss\u{00A0}a zzzz"),
        ("bg", _, 1) => Some("H:mm"),
        ("bg", _, 2) => Some("H:mm:ss"),
        ("bg", _, 3) => Some("H:mm:ss z"),
        ("bg", _, 4) => Some("H:mm:ss zzzz"),
        ("sv", _, 4) => Some("'kl'. HH:mm:ss zzzz"),
        ("zh", Some("TW"), 3) => Some("z Bh:mm:ss"),
        ("zh", Some("TW"), 4) => Some("zzzz Bh:mm:ss"),
        ("ca", _, 4) => Some("H:mm:ss zzzz"),
        _ => None,
    }
}

/// Resolves the iOS date-time joiner for `date_style` (`1..=4`) from CLDR's `atTime` and plain tables.
pub(crate) fn ios_date_time_joiner<'a>(
    language: &str,
    date_style: i64,
    at_formats: &'a [Option<String>; 4],
    plain_formats: &'a [String; 4],
) -> &'a str {
    let index = (date_style - 1).clamp(0, 3) as usize;
    match (language, date_style) {
        ("en" | "fr", 2) => at_formats[2].as_deref().unwrap_or(&plain_formats[index]),
        ("pl", 2..=4) => "{1} 'o' {0}",
        ("ar" | "hi" | "ta" | "sk" | "sv", 3..=4) => &plain_formats[index],
        ("ca", 3) => "{1}, {0}",
        ("ca", 4) => "{1} 'a' 'les' {0}",
        _ => at_formats[index].as_deref().unwrap_or(&plain_formats[index]),
    }
}

/// Returns iOS `(AM, PM)` symbols when they differ from CLDR 46's `abbreviated` day periods.
pub(crate) fn ios_am_pm(language: &str, region: Option<&str>) -> Option<(&'static str, &'static str)> {
    match (language, region) {
        ("en", Some("CA")) | ("pt", Some("PT")) | ("nl", _) | ("bg", _) => Some(("AM", "PM")),
        ("nb", _) => Some(("am", "pm")),
        ("el", _) => Some(("πμ", "μμ")),
        ("he", _) => Some(("לפ׳", "אח׳")),
        ("hi", _) => Some(("पू", "अ")),
        ("fa", _) => Some(("قبل‌ازظهر", "بعدازظهر")),
        ("ko", _) => Some(("오전", "오후")),
        ("ca", _) => Some(("a.\u{00A0}m.", "p.\u{00A0}m.")),
        _ => None,
    }
}

/// Returns iOS short month symbols (`MMM`) when they differ from CLDR 46.
pub(crate) fn ios_short_months(
    language: &str,
    region: Option<&str>,
    calendar_name: &str,
    standalone: bool,
) -> Option<[&'static str; 12]> {
    if calendar_name == "islamic-umalqura" && language == "ar" {
        return Some([
            "محرم",
            "صفر",
            "ربيع١",
            "ربيع٢",
            "جما١",
            "جما٢",
            "رجب",
            "شعبان",
            "رمضان",
            "شوال",
            "ذو. ق",
            "ذو. ح",
        ]);
    }
    if calendar_name != "gregorian" {
        return None;
    }
    match (language, region, standalone) {
        ("en", Some("GB" | "AU"), _) => Some([
            "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
        ]),
        ("da", _, true) => Some([
            "jan", "feb", "mar", "apr", "maj", "jun", "jul", "aug", "sep", "okt", "nov", "dec",
        ]),
        ("ru", _, false) => Some([
            "янв.",
            "февр.",
            "марта",
            "апр.",
            "мая",
            "июня",
            "июля",
            "авг.",
            "сент.",
            "окт.",
            "нояб.",
            "дек.",
        ]),
        ("ca", _, false) => Some([
            "gen.", "febr.", "març", "abr.", "maig", "juny", "jul.", "ag.", "set.", "oct.", "nov.", "des.",
        ]),
        _ => None,
    }
}

/// Returns iOS short (`EEE`) or narrow (`EEEEE`) weekday symbols when they differ from CLDR 46.
pub(crate) fn ios_weekdays(language: &str, region: Option<&str>, width_index: usize) -> Option<[&'static str; 7]> {
    match (language, region, width_index) {
        ("pt", Some("PT"), 1) => Some(["dom.", "seg.", "ter.", "qua.", "qui.", "sex.", "sáb."]),
        ("ru", _, 1 | 3) => Some(["Вс", "Пн", "Вт", "Ср", "Чт", "Пт", "Сб"]),
        ("ar", _, 1) => Some(["أحد", "اثنين", "ثلاثاء", "أربعاء", "خميس", "جمعة", "سبت"]),
        ("ca", _, 1) => Some(["dg", "dl", "dt", "dc", "dj", "dv", "ds"]),
        ("en", Some("AU"), 3) => Some(["S", "M", "T", "W", "T", "F", "S"]),
        ("es", Some("MX"), 3) => Some(["d", "l", "m", "m", "j", "v", "s"]),
        _ => None,
    }
}

/// Returns iOS quarter symbols (`width_index` 0=wide, 1=short) when they differ from CLDR 46.
pub(crate) fn ios_quarters(language: &str, region: Option<&str>, width_index: usize) -> Option<[&'static str; 4]> {
    match (language, region, width_index) {
        ("es", Some("MX"), 0) => Some(["1er. trimestre", "2º. trimestre", "3er. trimestre", "4o. trimestre"]),
        ("es", Some("MX"), 1) => Some(["1er. trim.", "2º. trim.", "3er. trim.", "4º trim."]),
        ("zh", Some("TW"), 1) => Some(["1季", "2季", "3季", "4季"]),
        _ => None,
    }
}
