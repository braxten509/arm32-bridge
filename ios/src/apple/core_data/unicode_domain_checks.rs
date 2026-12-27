//! UTS #46 label, BiDi (RFC 5893), ContextJ, and CONTEXTO (RFC 5892) diagnostics for `uidna_*`.
//!
//! Used by `super::unicode_domain_names`. Uses `idna::uts46`, `unicode_bidi`, and `unicode_script`
//! to separate ICU's `UIDNA_ERROR_*` bit flags and encode Unicode labels when optional checks are
//! disabled in `uidna_openUTS46`.
//!
//! Main parts, in order: `UIDNA_ERROR_*` constants, UTS #46 invocation and unchecked Punycode
//! helpers, structural label checks, BiDi check, ContextJ check, and CONTEXTO check.

use idna::uts46::{AsciiDenyList, ErrorPolicy, Hyphens, ProcessingError, ProcessingSuccess, Uts46};
use unicode_bidi::{bidi_class, BidiClass};
use unicode_script::{Script, UnicodeScript};

pub(super) const UIDNA_ERROR_EMPTY_LABEL: u32 = 0x0001;
pub(super) const UIDNA_ERROR_LABEL_TOO_LONG: u32 = 0x0002;
pub(super) const UIDNA_ERROR_DOMAIN_NAME_TOO_LONG: u32 = 0x0004;
pub(super) const UIDNA_ERROR_LEADING_HYPHEN: u32 = 0x0008;
pub(super) const UIDNA_ERROR_TRAILING_HYPHEN: u32 = 0x0010;
pub(super) const UIDNA_ERROR_HYPHEN_3_4: u32 = 0x0020;
pub(super) const UIDNA_ERROR_LEADING_COMBINING_MARK: u32 = 0x0040;
pub(super) const UIDNA_ERROR_DISALLOWED: u32 = 0x0080;
pub(super) const UIDNA_ERROR_PUNYCODE: u32 = 0x0100;
pub(super) const UIDNA_ERROR_LABEL_HAS_DOT: u32 = 0x0200;
pub(super) const UIDNA_ERROR_INVALID_ACE_LABEL: u32 = 0x0400;
pub(super) const UIDNA_ERROR_BIDI: u32 = 0x0800;
pub(super) const UIDNA_ERROR_CONTEXTJ: u32 = 0x1000;
pub(super) const UIDNA_ERROR_CONTEXTO_PUNCTUATION: u32 = 0x2000;
pub(super) const UIDNA_ERROR_CONTEXTO_DIGITS: u32 = 0x4000;

const MAX_DNS_LABEL_LENGTH: usize = 63;
const MAX_DNS_NAME_LENGTH: usize = 253;

pub(super) fn run_uts46(processor: &Uts46, input: &str, deny_list: AsciiDenyList, to_ascii: bool) -> (String, bool) {
    let mut output = String::new();
    let status = processor.process(
        input.as_bytes(),
        deny_list,
        Hyphens::Check,
        ErrorPolicy::MarkErrors,
        |_, _, _| !to_ascii,
        &mut output,
        None,
    );
    match status {
        Ok(ProcessingSuccess::Passthrough) => (input.to_string(), false),
        Ok(ProcessingSuccess::WroteToSink) => (output, false),
        Err(ProcessingError::ValidityError) | Err(ProcessingError::SinkError) => (output, true),
    }
}

pub(super) fn is_label_separator(character: char) -> bool {
    matches!(u32::from(character), 0x002E | 0x3002 | 0xFF0E | 0xFF61)
}

pub(super) fn is_deviation_character(character: char) -> bool {
    matches!(u32::from(character), 0x00DF | 0x03C2 | 0x200C | 0x200D)
}

/// Applies UTS #46 transitional deviation character mappings (`ß`, `ς`, ZWJ, ZWNJ).
pub(super) fn apply_transitional_mapping(input: &str) -> String {
    let mut mapped = String::with_capacity(input.len());
    for character in input.chars() {
        match u32::from(character) {
            0x00DF => mapped.push_str("ss"),
            0x03C2 => mapped.push('\u{03C3}'),
            0x200C | 0x200D => {}
            _ => mapped.push(character),
        }
    }
    mapped
}

/// Encodes mapped Unicode labels to Punycode when `Uts46` rejected only a disabled check.
pub(super) fn encode_domain_unchecked(unicode_domain: &str, to_ascii: bool) -> String {
    if !to_ascii {
        return unicode_domain.to_string();
    }
    unicode_domain
        .split('.')
        .map(|label| {
            if label.is_ascii() {
                label.to_string()
            } else if let Some(encoded) = idna::punycode::encode_str(label) {
                format!("xn--{encoded}")
            } else {
                label.to_string()
            }
        })
        .collect::<Vec<_>>()
        .join(".")
}

pub(super) fn diagnose_label_errors(
    processor: &Uts46,
    input: &str,
    unicode_view: &str,
    deny_list: AsciiDenyList,
) -> u32 {
    let mut bits = 0u32;
    let raw_labels: Vec<&str> = input.split(is_label_separator).collect();
    let unicode_labels: Vec<&str> = unicode_view.split('.').collect();
    for (index, label) in raw_labels.iter().enumerate() {
        let mapped = unicode_labels.get(index).copied().unwrap_or("");
        if label.starts_with('-') || mapped.starts_with('-') {
            bits |= UIDNA_ERROR_LEADING_HYPHEN;
        }
        if label.ends_with('-') || mapped.ends_with('-') {
            bits |= UIDNA_ERROR_TRAILING_HYPHEN;
        }
        let bytes = label.as_bytes();
        if bytes.len() >= 4 && bytes[2] == b'-' && bytes[3] == b'-' {
            if label[..4].eq_ignore_ascii_case("xn--") {
                match idna::punycode::decode_to_string(&label[4..]) {
                    None => bits |= UIDNA_ERROR_PUNYCODE,
                    Some(decoded) if decoded.is_ascii() => bits |= UIDNA_ERROR_INVALID_ACE_LABEL,
                    Some(_) => {}
                }
            } else {
                bits |= UIDNA_ERROR_HYPHEN_3_4;
            }
        }
        if let Some(first) = mapped.chars().next() {
            if is_leading_combining_mark(processor, first, deny_list) {
                bits |= UIDNA_ERROR_LEADING_COMBINING_MARK;
            }
        }
        if mapped.contains('\u{FFFD}') {
            bits |= UIDNA_ERROR_DISALLOWED;
        }
    }
    bits
}

fn is_leading_combining_mark(processor: &Uts46, first: char, deny_list: AsciiDenyList) -> bool {
    if first.is_ascii() {
        return false;
    }
    let solo = first.to_string();
    let prefixed = format!("a{first}");
    run_uts46(processor, &solo, deny_list, false).1 && !run_uts46(processor, &prefixed, deny_list, false).1
}

/// Checks RFC 5893 Section 2 BiDi rules across the mapped Unicode domain.
pub(super) fn check_bidi_domain(unicode_domain: &str) -> bool {
    let is_bidi_domain = unicode_domain
        .chars()
        .any(|character| matches!(bidi_class(character), BidiClass::R | BidiClass::AL | BidiClass::AN));
    if !is_bidi_domain {
        return false;
    }
    for label in unicode_domain.split('.') {
        if label.is_empty() {
            continue;
        }
        let classes: Vec<BidiClass> = label.chars().map(bidi_class).collect();
        let Some(&first) = classes.first() else {
            continue;
        };
        let last_non_mark = classes.iter().rev().copied().find(|&class| class != BidiClass::NSM);
        match first {
            BidiClass::R | BidiClass::AL => {
                let allowed = classes.iter().all(|&class| {
                    matches!(
                        class,
                        BidiClass::R
                            | BidiClass::AL
                            | BidiClass::AN
                            | BidiClass::EN
                            | BidiClass::ES
                            | BidiClass::CS
                            | BidiClass::ET
                            | BidiClass::ON
                            | BidiClass::BN
                            | BidiClass::NSM
                    )
                });
                let valid_end = matches!(
                    last_non_mark,
                    Some(BidiClass::R | BidiClass::AL | BidiClass::EN | BidiClass::AN)
                );
                let mixed_numbers = classes.contains(&BidiClass::EN) && classes.contains(&BidiClass::AN);
                if !allowed || !valid_end || mixed_numbers {
                    return true;
                }
            }
            BidiClass::L => {
                let allowed = classes.iter().all(|&class| {
                    matches!(
                        class,
                        BidiClass::L
                            | BidiClass::EN
                            | BidiClass::ES
                            | BidiClass::CS
                            | BidiClass::ET
                            | BidiClass::ON
                            | BidiClass::BN
                            | BidiClass::NSM
                    )
                });
                let valid_end = matches!(last_non_mark, Some(BidiClass::L | BidiClass::EN));
                if !allowed || !valid_end {
                    return true;
                }
            }
            _ => return true,
        }
    }
    false
}

/// Checks RFC 5892 Appendix A.1/A.2 ContextJ joiner rules (`U+200C`, `U+200D`).
pub(super) fn check_contextj_domain(processor: &Uts46, unicode_domain: &str, deny_list: AsciiDenyList) -> bool {
    for label in unicode_domain.split('.') {
        if !label.contains('\u{200C}') && !label.contains('\u{200D}') {
            continue;
        }
        let stripped: String = label
            .chars()
            .filter(|&character| character != '\u{200C}' && character != '\u{200D}')
            .collect();
        if run_uts46(processor, label, deny_list, false).1 && !run_uts46(processor, &stripped, deny_list, false).1 {
            return true;
        }
    }
    false
}

/// Checks RFC 5892 Appendix A.3-A.9 CONTEXTO punctuation and digit rules.
pub(super) fn check_contexto_domain(unicode_domain: &str) -> u32 {
    let mut bits = 0u32;
    for label in unicode_domain.split('.') {
        let characters: Vec<char> = label.chars().collect();
        let mut has_arabic_indic = false;
        let mut has_extended_arabic_indic = false;
        for (index, &character) in characters.iter().enumerate() {
            match u32::from(character) {
                0x00B7 => {
                    let previous_ok = index > 0 && characters[index - 1] == 'l';
                    let next_ok = index + 1 < characters.len() && characters[index + 1] == 'l';
                    if !(previous_ok && next_ok) {
                        bits |= UIDNA_ERROR_CONTEXTO_PUNCTUATION;
                    }
                }
                0x0375 => {
                    let next_greek = index + 1 < characters.len() && characters[index + 1].script() == Script::Greek;
                    if !next_greek {
                        bits |= UIDNA_ERROR_CONTEXTO_PUNCTUATION;
                    }
                }
                0x05F3 | 0x05F4 => {
                    let previous_hebrew = index > 0 && characters[index - 1].script() == Script::Hebrew;
                    if !previous_hebrew {
                        bits |= UIDNA_ERROR_CONTEXTO_PUNCTUATION;
                    }
                }
                0x30FB => {
                    let has_cjk = characters
                        .iter()
                        .any(|&other| matches!(other.script(), Script::Hiragana | Script::Katakana | Script::Han));
                    if !has_cjk {
                        bits |= UIDNA_ERROR_CONTEXTO_PUNCTUATION;
                    }
                }
                0x0660..=0x0669 => has_arabic_indic = true,
                0x06F0..=0x06F9 => has_extended_arabic_indic = true,
                _ => {}
            }
        }
        if has_arabic_indic && has_extended_arabic_indic {
            bits |= UIDNA_ERROR_CONTEXTO_DIGITS;
        }
    }
    bits
}

pub(super) fn check_label_and_name_errors(result: &str, to_ascii: bool, single_label: bool) -> u32 {
    let mut bits = 0u32;
    if result.is_empty() {
        if to_ascii {
            bits |= UIDNA_ERROR_EMPTY_LABEL;
        }
        return bits;
    }
    if !to_ascii || !result.is_ascii() {
        return bits;
    }
    let without_trailing_dot = result.strip_suffix('.').unwrap_or(result);
    if !single_label && without_trailing_dot.len() > MAX_DNS_NAME_LENGTH {
        bits |= UIDNA_ERROR_DOMAIN_NAME_TOO_LONG;
    }
    for label in without_trailing_dot.split('.') {
        if label.is_empty() {
            bits |= UIDNA_ERROR_EMPTY_LABEL;
        }
        if label.len() > MAX_DNS_LABEL_LENGTH {
            bits |= UIDNA_ERROR_LABEL_TOO_LONG;
        }
    }
    bits
}
