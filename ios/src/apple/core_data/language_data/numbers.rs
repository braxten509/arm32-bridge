//! Localized CLDR number symbols, patterns, currency tables, native digits, and plural rules.
//!
//! Used by `core_data::numbers`, `core_data::scanner`, `core_data::string::formatting`,
//! `core_data::collections::number`, and `core_data::files::locale`.
//!
//! Uses `super::reader` for lazy decoding of `numbers.bin` and `currencies.bin`, and
//! `super::supplemental` for numbering systems and currency defaults.
//!
//! Main parts, in order: embedded tables, `NumberLocaleData` and `CurrencyInfo` types, public
//! lookup/digit/plural functions, and private decoders.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};

use super::reader::{BinaryReader, BlockStore};
use super::supplemental::{currency_for_region, numbering_digits, supplemental};
use super::{locale_chain, split_locale};

pub use super::number_rules::{ordinal_plural_category_for, plural_category_for, plural_category_name};

const NUMBERS_BYTES: &[u8] = include_bytes!("numbers.bin");
const CURRENCIES_BYTES: &[u8] = include_bytes!("currencies.bin");

/// Resolved symbols, patterns, digits, and grouping thresholds for one locale.
#[derive(Clone, Debug)]
pub struct NumberLocaleData {
    pub digits: [char; 10],
    pub minimum_grouping_digits: usize,
    pub decimal: String,
    pub group: String,
    pub currency_decimal: String,
    pub currency_group: String,
    pub minus_sign: String,
    pub plus_sign: String,
    pub percent_sign: String,
    pub per_mille: String,
    pub exponential: String,
    pub not_a_number: String,
    pub infinity: String,
    pub time_separator: String,
    pub decimal_pattern: String,
    pub percent_pattern: String,
    pub scientific_pattern: String,
    pub currency_pattern: String,
    pub accounting_pattern: String,
    pub currency_unit_patterns: HashMap<u8, String>,
    pub spacing_before: String,
    pub spacing_after: String,
}

/// Resolved display metadata for one ISO currency code in one locale.
#[derive(Clone, Debug)]
pub struct CurrencyInfo {
    pub symbol: String,
    pub display_name: String,
    pub plural_names: HashMap<u8, String>,
}

/// Parsed pieces of a CLDR number pattern such as `#,##,##0.00;(#,##,##0.00)`.
#[derive(Clone, Debug)]
pub struct ParsedNumberPattern {
    pub positive_prefix: String,
    pub positive_suffix: String,
    pub negative_prefix: String,
    pub negative_suffix: String,
    pub primary_group: usize,
    pub secondary_group: usize,
    pub has_exponent: bool,
}

#[derive(Default)]
struct RawNumberFields {
    values: [Option<String>; 17],
}

#[derive(Default)]
struct RawLocaleNumbers {
    default_system: Option<String>,
    minimum_grouping_digits: Option<u8>,
    systems: HashMap<String, RawNumberFields>,
    unit_patterns: HashMap<String, HashMap<u8, String>>,
    spacing: HashMap<String, (String, String)>,
}

#[derive(Default)]
struct RawCurrencyEntry {
    symbol: Option<String>,
    display_name: Option<String>,
    plural_names: HashMap<u8, String>,
}

const MAX_RESOLVED_CACHE: usize = 128;

/// Returns the lazily resolved `NumberLocaleData` for `locale_id` (honoring `@numbers=`).
pub fn number_locale_data(locale_id: &str) -> Arc<NumberLocaleData> {
    if super::is_posix_locale(locale_id) {
        static POSIX_DATA: OnceLock<Arc<NumberLocaleData>> = OnceLock::new();
        return Arc::clone(POSIX_DATA.get_or_init(|| Arc::new(posix_number_data())));
    }
    let parts = split_locale(locale_id);
    let store = numbers_store();
    let chain = locale_chain(locale_id);
    let effective_tag = chain
        .iter()
        .find(|tag| store.has_locale(tag))
        .cloned()
        .unwrap_or_else(|| "und".to_string());
    let explicit_system = parts
        .keyword("numbers")
        .map(|value| value.to_ascii_lowercase())
        .or_else(|| {
            super::ios_defaults::ios_default_numbering_system(&parts.language, parts.region.as_deref())
                .map(ToString::to_string)
        })
        .unwrap_or_default();
    let cache_key = (effective_tag, explicit_system);

    static RESOLVED_CACHE: OnceLock<Mutex<HashMap<(String, String), Arc<NumberLocaleData>>>> = OnceLock::new();
    let cache = RESOLVED_CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    if let Some(found) = cache
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&cache_key)
    {
        return Arc::clone(found);
    }

    let shared = Arc::new(resolve_number_data(locale_id));
    let mut guard = cache.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if guard.len() >= MAX_RESOLVED_CACHE {
        guard.clear();
    }
    guard.insert(cache_key, Arc::clone(&shared));
    shared
}

/// Resolves symbol, display name, and plural names for ISO `currency_code` in `locale_id`.
pub fn currency_info_for(locale_id: &str, currency_code: &str) -> CurrencyInfo {
    let parts = split_locale(locale_id);
    let upper = currency_code.to_ascii_uppercase();
    let mut symbol: Option<String> = None;
    let mut display_name: Option<String> = None;
    let mut plural_names = HashMap::new();
    let mut chain = locale_chain(locale_id);
    chain.reverse();
    for tag in &chain {
        if let Some(table) = raw_locale_currencies(tag) {
            if let Some(entry) = table.get(&upper) {
                if let Some(value) = &entry.symbol {
                    symbol = Some(value.clone());
                }
                if let Some(value) = &entry.display_name {
                    display_name = Some(value.clone());
                }
                for (&category, name) in &entry.plural_names {
                    plural_names.insert(category, name.clone());
                }
            }
        }
    }
    if let Some(override_symbol) =
        super::ios_defaults::ios_currency_symbol(&parts.language, parts.region.as_deref(), &upper)
    {
        symbol = Some(override_symbol.to_string());
    }
    if let Some(override_name) = super::ios_defaults::ios_currency_display_name(&parts.language, &upper) {
        display_name = Some(override_name.to_string());
    }
    if let Some(override_plural) =
        super::ios_defaults::ios_currency_plural_name(&parts.language, parts.region.as_deref(), &upper)
    {
        plural_names.insert(5, override_plural.to_string());
    }
    CurrencyInfo {
        symbol: symbol.unwrap_or_else(|| upper.clone()),
        display_name: display_name.unwrap_or(upper),
        plural_names,
    }
}

/// Returns the default currency code for `locale_id` (from `@currency=` or its region, or `None`).
pub fn locale_currency_code(locale_id: &str) -> Option<String> {
    let parts = split_locale(locale_id);
    if let Some(explicit) = parts.keyword("currency") {
        if !explicit.is_empty() {
            return Some(explicit.to_ascii_uppercase());
        }
    }
    currency_for_region(parts.region.as_deref()).map(ToString::to_string)
}

/// Translates ASCII digits `'0'..='9'` in `text` into the locale's native digit characters.
pub fn to_locale_digits(text: &str, digits: &[char; 10]) -> String {
    if digits[0] == '0' {
        return text.to_string();
    }
    text.chars()
        .map(|character| {
            if character.is_ascii_digit() {
                digits[(character as u8 - b'0') as usize]
            } else {
                character
            }
        })
        .collect()
}

/// Converts any Unicode decimal digit (Arabic-Indic, Devanagari, Burmese, Thai, etc.) to ASCII.
pub fn unicode_digit_to_ascii(character: char) -> Option<char> {
    if character.is_ascii_digit() {
        return Some(character);
    }
    for digit_string in supplemental().numbering_systems.values() {
        for (index, digit_char) in digit_string.chars().enumerate() {
            if digit_char == character && index < 10 {
                return Some((b'0' + index as u8) as char);
            }
        }
    }
    None
}

/// Replaces all Unicode decimal digits in `text` with ASCII `'0'..='9'`.
pub fn normalize_digits(text: &str) -> String {
    text.chars()
        .map(|character| unicode_digit_to_ascii(character).unwrap_or(character))
        .collect()
}

/// Parses a CLDR number pattern string into affixes and primary/secondary grouping sizes.
pub fn parse_number_pattern(pattern: &str) -> ParsedNumberPattern {
    let (positive_raw, negative_raw) = split_unquoted_semicolon(pattern);
    let (positive_prefix, positive_body, positive_suffix) = split_pattern_sections(&positive_raw);
    let (negative_prefix, negative_suffix) = match negative_raw {
        Some(negative_part) => {
            let (prefix, _, suffix) = split_pattern_sections(&negative_part);
            (prefix, suffix)
        }
        None => (format!("-{positive_prefix}"), positive_suffix.clone()),
    };
    let integer_part = positive_body
        .split('.')
        .next()
        .unwrap_or("")
        .split('E')
        .next()
        .unwrap_or("");
    let groups: Vec<&str> = integer_part.split(',').collect();
    let (primary_group, secondary_group) = match groups.len() {
        0 | 1 => (0, 0),
        2 => (groups[1].len(), groups[1].len()),
        count => (groups[count - 1].len(), groups[count - 2].len()),
    };
    ParsedNumberPattern {
        positive_prefix,
        positive_suffix,
        negative_prefix,
        negative_suffix,
        primary_group,
        secondary_group,
        has_exponent: positive_body.contains('E'),
    }
}

/// Returns whether `character` triggers ICU `currencySpacing` (`[[:^S:]&[:^Z:]]`).
pub fn triggers_currency_spacing(character: char) -> bool {
    let code = character as u32;
    let is_currency_block = (0x20A0..=0x20CF).contains(&code)
        || (0xFFE0..=0xFFE6).contains(&code)
        || matches!(
            code,
            0x0024 | 0x00A2..=0x00A5 | 0x058F | 0x060B | 0x09F2 | 0x09F3 | 0x0E3F | 0x17DB | 0xFE69 | 0xFF04
        );
    !(character.is_whitespace() || is_currency_block || matches!(character, '+' | '-' | '−' | '(' | ')' | '[' | ']'))
}

fn numbers_store() -> &'static BlockStore {
    static STORE: OnceLock<BlockStore> = OnceLock::new();
    STORE.get_or_init(|| BlockStore::open(NUMBERS_BYTES))
}

fn currencies_store() -> &'static BlockStore {
    static STORE: OnceLock<BlockStore> = OnceLock::new();
    STORE.get_or_init(|| BlockStore::open(CURRENCIES_BYTES))
}

fn raw_locale_numbers(locale_tag: &str) -> Option<Arc<RawLocaleNumbers>> {
    let store = numbers_store();
    if !store.has_locale(locale_tag) {
        return None;
    }
    static RAW_CACHE: OnceLock<Mutex<HashMap<String, Arc<RawLocaleNumbers>>>> = OnceLock::new();
    let cache = RAW_CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    if let Some(found) = cache
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(locale_tag)
    {
        return Some(Arc::clone(found));
    }
    let decoded = Arc::new(store.read_locale(locale_tag, decode_locale_numbers)?);
    cache
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(locale_tag.to_string(), Arc::clone(&decoded));
    Some(decoded)
}

fn raw_locale_currencies(locale_tag: &str) -> Option<Arc<HashMap<String, RawCurrencyEntry>>> {
    let store = currencies_store();
    if !store.has_locale(locale_tag) {
        return None;
    }
    static RAW_CACHE: OnceLock<Mutex<HashMap<String, Arc<HashMap<String, RawCurrencyEntry>>>>> = OnceLock::new();
    let cache = RAW_CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    if let Some(found) = cache
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(locale_tag)
    {
        return Some(Arc::clone(found));
    }
    let decoded = Arc::new(store.read_locale(locale_tag, decode_locale_currencies)?);
    cache
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(locale_tag.to_string(), Arc::clone(&decoded));
    Some(decoded)
}

fn decode_locale_numbers(payload: &[u8]) -> RawLocaleNumbers {
    let mut reader = BinaryReader::new(payload);
    let mut data = RawLocaleNumbers::default();
    loop {
        match reader.read_u8() {
            0 => break,
            1 => data.default_system = Some(reader.read_text()),
            2 => data.minimum_grouping_digits = Some(reader.read_u8()),
            3 => {
                let system_name = reader.read_text();
                let mask = reader.read_u32();
                let target = data.systems.entry(system_name).or_default();
                for index in 0..17 {
                    if mask & (1 << index) != 0 {
                        target.values[index] = Some(reader.read_text());
                    }
                }
            }
            4 => {
                let system_name = reader.read_text();
                let count = reader.read_varint();
                let mut units = HashMap::with_capacity(count);
                for _ in 0..count {
                    let category = reader.read_u8();
                    let pattern = reader.read_text();
                    units.insert(category, pattern);
                }
                data.unit_patterns.insert(system_name, units);
            }
            5 => {
                let system_name = reader.read_text();
                let before = reader.read_text();
                let after = reader.read_text();
                data.spacing.insert(system_name, (before, after));
            }
            _ => break,
        }
    }
    data
}

fn decode_locale_currencies(payload: &[u8]) -> HashMap<String, RawCurrencyEntry> {
    let mut reader = BinaryReader::new(payload);
    let count = reader.read_varint();
    let mut table = HashMap::with_capacity(count);
    for _ in 0..count {
        let code = reader.read_fixed_ascii(3);
        let flags = reader.read_u8();
        let symbol = (flags & 1 != 0).then(|| reader.read_text());
        let display_name = (flags & 2 != 0).then(|| reader.read_text());
        let mut plural_names = HashMap::new();
        if flags & 4 != 0 {
            let plural_count = reader.read_varint();
            for _ in 0..plural_count {
                let category = reader.read_u8();
                let name = reader.read_text();
                plural_names.insert(category, name);
            }
        }
        table.insert(
            code,
            RawCurrencyEntry {
                symbol,
                display_name,
                plural_names,
            },
        );
    }
    table
}

fn resolve_number_data(locale_id: &str) -> NumberLocaleData {
    let parts = split_locale(locale_id);
    let mut chain = locale_chain(locale_id);
    chain.reverse();

    let mut default_system = "latn".to_string();
    let mut minimum_grouping_digits: usize = 1;
    let mut systems: HashMap<String, [Option<String>; 17]> = HashMap::new();
    let mut unit_patterns: HashMap<String, HashMap<u8, String>> = HashMap::new();
    let mut spacing: HashMap<String, (String, String)> = HashMap::new();

    for tag in &chain {
        if let Some(raw) = raw_locale_numbers(tag) {
            if let Some(system) = &raw.default_system {
                default_system = system.clone();
            }
            if let Some(minimum) = raw.minimum_grouping_digits {
                minimum_grouping_digits = usize::from(minimum);
            }
            for (name, fields) in &raw.systems {
                let target = systems.entry(name.clone()).or_default();
                for (index, value) in fields.values.iter().enumerate() {
                    if let Some(text) = value {
                        target[index] = Some(text.clone());
                    }
                }
            }
            for (name, units) in &raw.unit_patterns {
                let target = unit_patterns.entry(name.clone()).or_default();
                for (&category, pattern) in units {
                    target.insert(category, pattern.clone());
                }
            }
            for (name, pair) in &raw.spacing {
                spacing.insert(name.clone(), pair.clone());
            }
        }
    }

    let chosen_system = if let Some(explicit) = parts.keyword("numbers") {
        explicit.to_ascii_lowercase()
    } else if let Some(ios_system) =
        super::ios_defaults::ios_default_numbering_system(&parts.language, parts.region.as_deref())
    {
        ios_system.to_string()
    } else {
        default_system
    };

    let mut effective: [Option<String>; 17] = Default::default();
    if let Some(latin) = systems.get("latn") {
        for (index, value) in latin.iter().enumerate() {
            if value.is_some() {
                effective[index] = value.clone();
            }
        }
    }
    if let Some(native) = systems.get(&chosen_system) {
        for (index, value) in native.iter().enumerate() {
            if value.is_some() {
                effective[index] = value.clone();
            }
        }
    }

    let pick = |index: usize, fallback: &str| effective[index].clone().unwrap_or_else(|| fallback.to_string());
    let decimal = pick(0, ".");
    let group = super::ios_defaults::ios_group_separator(&parts.language, parts.region.as_deref(), &chosen_system)
        .map(ToString::to_string)
        .unwrap_or_else(|| pick(1, ","));
    let currency_decimal =
        super::ios_defaults::ios_currency_decimal(&parts.language, parts.region.as_deref(), &chosen_system)
            .map(ToString::to_string)
            .or_else(|| effective[2].clone())
            .unwrap_or_else(|| decimal.clone());
    let currency_group = effective[3].clone().unwrap_or_else(|| group.clone());

    let mut resolved_units = unit_patterns.get("latn").cloned().unwrap_or_default();
    if let Some(native_units) = unit_patterns.get(&chosen_system) {
        resolved_units.extend(native_units.iter().map(|(&category, value)| (category, value.clone())));
    }
    let (spacing_before, spacing_after) = spacing
        .get(&chosen_system)
        .or_else(|| spacing.get("latn"))
        .cloned()
        .unwrap_or_else(|| ("\u{00A0}".into(), "\u{00A0}".into()));

    NumberLocaleData {
        digits: parse_digit_array(numbering_digits(&chosen_system)),
        minimum_grouping_digits,
        decimal,
        group,
        currency_decimal,
        currency_group,
        minus_sign: pick(4, "-"),
        plus_sign: pick(5, "+"),
        percent_sign: pick(6, "%"),
        per_mille: pick(7, "\u{2030}"),
        exponential: pick(8, "E"),
        not_a_number: pick(9, "NaN"),
        infinity: pick(10, "\u{221E}"),
        time_separator: pick(11, ":"),
        decimal_pattern: super::ios_defaults::ios_decimal_pattern(&parts.language, &chosen_system)
            .map(ToString::to_string)
            .unwrap_or_else(|| pick(12, "#,##0.###")),
        percent_pattern: pick(13, "#,##0%"),
        scientific_pattern: pick(14, "#E0"),
        currency_pattern: super::ios_defaults::ios_currency_pattern(
            &parts.language,
            parts.region.as_deref(),
            &chosen_system,
        )
        .map(ToString::to_string)
        .unwrap_or_else(|| pick(15, "\u{00A4}#,##0.00")),
        accounting_pattern: super::ios_defaults::ios_accounting_pattern(
            &parts.language,
            parts.region.as_deref(),
            &chosen_system,
        )
        .map(ToString::to_string)
        .unwrap_or_else(|| pick(16, "\u{00A4}#,##0.00;(\u{00A4}#,##0.00)")),
        currency_unit_patterns: resolved_units,
        spacing_before,
        spacing_after,
    }
}

fn posix_number_data() -> NumberLocaleData {
    NumberLocaleData {
        digits: ['0', '1', '2', '3', '4', '5', '6', '7', '8', '9'],
        minimum_grouping_digits: 1,
        decimal: ".".into(),
        group: ",".into(),
        currency_decimal: ".".into(),
        currency_group: ",".into(),
        minus_sign: "-".into(),
        plus_sign: "+".into(),
        percent_sign: "%".into(),
        per_mille: "\u{2030}".into(),
        exponential: "E".into(),
        not_a_number: "NaN".into(),
        infinity: "\u{221E}".into(),
        time_separator: ":".into(),
        decimal_pattern: "#0.######".into(),
        percent_pattern: "#0%".into(),
        scientific_pattern: "#E0".into(),
        currency_pattern: "\u{00A4}#,##0.00".into(),
        accounting_pattern: "\u{00A4}#,##0.00;(\u{00A4}#,##0.00)".into(),
        currency_unit_patterns: HashMap::new(),
        spacing_before: "\u{00A0}".into(),
        spacing_after: "\u{00A0}".into(),
    }
}

fn parse_digit_array(text: &str) -> [char; 10] {
    let mut digits = ['0', '1', '2', '3', '4', '5', '6', '7', '8', '9'];
    for (index, character) in text.chars().take(10).enumerate() {
        digits[index] = character;
    }
    digits
}

fn split_unquoted_semicolon(pattern: &str) -> (String, Option<String>) {
    let mut quoted = false;
    for (index, character) in pattern.char_indices() {
        if character == '\'' {
            quoted = !quoted;
        } else if character == ';' && !quoted {
            return (pattern[..index].to_string(), Some(pattern[index + 1..].to_string()));
        }
    }
    (pattern.to_string(), None)
}

fn split_pattern_sections(pattern: &str) -> (String, String, String) {
    let (mut prefix, mut body, mut suffix) = (String::new(), String::new(), String::new());
    let mut chars = pattern.chars().peekable();
    let mut quoted = false;
    while let Some(character) = chars.next() {
        if character == '\'' {
            if chars.peek() != Some(&'\'') {
                quoted = !quoted;
                continue;
            }
            chars.next();
        }
        let in_number = !quoted
            && suffix.is_empty()
            && (matches!(character, '#' | '0' | ',' | '.' | '@') || (character == 'E' && !body.is_empty()));
        if in_number {
            body.push(character);
        } else if body.is_empty() {
            prefix.push(character);
        } else {
            suffix.push(character);
        }
    }
    (prefix, body, suffix)
}
