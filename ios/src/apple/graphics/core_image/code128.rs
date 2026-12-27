//! ISO/IEC 15417 Code 128 barcode encoder for Core Image's `CICode128BarcodeGenerator`.
//!
//! Encodes arbitrary byte messages using Code Sets A, B, and C (with automatic switching and FNC4
//! extended-byte support), appends the modulo-103 check symbol and the 13-module stop pattern,
//! and expands to a module bar vector.
//!
//! Used by `super::extra_warps::Code128Generator`. Uses the standard library only.
//!
//! Main parts, in order: the 107-symbol bar/space table, code-set selection and symbol encoding,
//! and module expansion (`encode_code128`).

/// Symbol values for Code 128 control codes (ISO/IEC 15417 Table 1).
const SHIFT_SINGLE: u8 = 98;
const CODE_COMPACT: u8 = 99;
const CODE_BETA: u8 = 100;
const CODE_ALPHA: u8 = 101;
const START_ALPHA: u8 = 103;
const START_BETA: u8 = 104;
const START_COMPACT: u8 = 105;
const STOP: u8 = 106;

/// Bar/space module widths for Code 128 symbols 0..=105 (6 widths totaling 11 modules each).
const PATTERNS: [[u8; 6]; 106] = [
    [2, 1, 2, 2, 2, 2],
    [2, 2, 2, 1, 2, 2],
    [2, 2, 2, 2, 2, 1],
    [1, 2, 1, 2, 2, 3],
    [1, 2, 1, 3, 2, 2],
    [1, 3, 1, 2, 2, 2],
    [1, 2, 2, 2, 1, 3],
    [1, 2, 2, 3, 1, 2],
    [1, 3, 2, 2, 1, 2],
    [2, 2, 1, 2, 1, 3],
    [2, 2, 1, 3, 1, 2],
    [2, 3, 1, 2, 1, 2],
    [1, 1, 2, 2, 3, 2],
    [1, 2, 2, 1, 3, 2],
    [1, 2, 2, 2, 3, 1],
    [1, 1, 3, 2, 2, 2],
    [1, 2, 3, 1, 2, 2],
    [1, 2, 3, 2, 2, 1],
    [2, 2, 3, 2, 1, 1],
    [2, 2, 1, 1, 3, 2],
    [2, 2, 1, 2, 3, 1],
    [2, 1, 3, 2, 1, 2],
    [2, 2, 3, 1, 1, 2],
    [3, 1, 2, 1, 3, 1],
    [3, 1, 1, 2, 2, 2],
    [3, 2, 1, 1, 2, 2],
    [3, 2, 1, 2, 2, 1],
    [3, 1, 2, 2, 1, 2],
    [3, 2, 2, 1, 1, 2],
    [3, 2, 2, 2, 1, 1],
    [2, 1, 2, 1, 2, 3],
    [2, 1, 2, 3, 2, 1],
    [2, 3, 2, 1, 2, 1],
    [1, 1, 1, 3, 2, 3],
    [1, 3, 1, 1, 2, 3],
    [1, 3, 1, 3, 2, 1],
    [1, 1, 2, 3, 1, 3],
    [1, 3, 2, 1, 1, 3],
    [1, 3, 2, 3, 1, 1],
    [2, 1, 1, 3, 1, 3],
    [2, 3, 1, 1, 1, 3],
    [2, 3, 1, 3, 1, 1],
    [1, 1, 2, 1, 3, 3],
    [1, 1, 2, 3, 3, 1],
    [1, 3, 2, 1, 3, 1],
    [1, 1, 3, 1, 2, 3],
    [1, 1, 3, 3, 2, 1],
    [1, 3, 3, 1, 2, 1],
    [3, 1, 3, 1, 2, 1],
    [2, 1, 1, 3, 3, 1],
    [2, 3, 1, 1, 3, 1],
    [2, 1, 3, 1, 1, 3],
    [2, 1, 3, 3, 1, 1],
    [2, 1, 3, 1, 3, 1],
    [3, 1, 1, 1, 2, 3],
    [3, 1, 1, 3, 2, 1],
    [3, 3, 1, 1, 2, 1],
    [3, 1, 2, 1, 1, 3],
    [3, 1, 2, 3, 1, 1],
    [3, 3, 2, 1, 1, 1],
    [3, 1, 4, 1, 1, 1],
    [2, 2, 1, 4, 1, 1],
    [4, 3, 1, 1, 1, 1],
    [1, 1, 1, 2, 2, 4],
    [1, 1, 1, 4, 2, 2],
    [1, 2, 1, 1, 2, 4],
    [1, 2, 1, 4, 2, 1],
    [1, 4, 1, 1, 2, 2],
    [1, 4, 1, 2, 2, 1],
    [1, 1, 2, 2, 1, 4],
    [1, 1, 2, 4, 1, 2],
    [1, 2, 2, 1, 1, 4],
    [1, 2, 2, 4, 1, 1],
    [1, 4, 2, 1, 1, 2],
    [1, 4, 2, 2, 1, 1],
    [2, 4, 1, 2, 1, 1],
    [2, 2, 1, 1, 1, 4],
    [4, 1, 3, 1, 1, 1],
    [2, 4, 1, 1, 1, 2],
    [1, 3, 4, 1, 1, 1],
    [1, 1, 1, 2, 4, 2],
    [1, 2, 1, 1, 4, 2],
    [1, 2, 1, 2, 4, 1],
    [1, 1, 4, 2, 1, 2],
    [1, 2, 4, 1, 1, 2],
    [1, 2, 4, 2, 1, 1],
    [4, 1, 1, 2, 1, 2],
    [4, 2, 1, 1, 1, 2],
    [4, 2, 1, 2, 1, 1],
    [2, 1, 2, 1, 4, 1],
    [2, 1, 4, 1, 2, 1],
    [4, 1, 2, 1, 2, 1],
    [1, 1, 1, 1, 4, 3],
    [1, 1, 1, 3, 4, 1],
    [1, 3, 1, 1, 4, 1],
    [1, 1, 4, 1, 1, 3],
    [1, 1, 4, 3, 1, 1],
    [4, 1, 1, 1, 1, 3],
    [4, 1, 1, 3, 1, 1],
    [1, 1, 3, 1, 4, 1],
    [1, 1, 4, 1, 3, 1],
    [3, 1, 1, 1, 4, 1],
    [4, 1, 1, 1, 3, 1],
    [2, 1, 1, 4, 1, 2],
    [2, 1, 1, 2, 1, 4],
    [2, 1, 1, 2, 3, 2],
];

/// Stop pattern (symbol 106): 7 elements totaling 13 modules (bar, space, bar, space, bar, space, bar).
const STOP_PATTERN: [u8; 7] = [2, 3, 3, 1, 1, 1, 2];

#[derive(Clone, Copy, PartialEq, Eq)]
enum CodeSet {
    Alpha,
    Beta,
    Compact,
}

fn digit_run(bytes: &[u8]) -> usize {
    bytes.iter().take_while(|byte| byte.is_ascii_digit()).count()
}

fn needs_alpha(byte: u8) -> bool {
    (byte & 0x7F) < 32
}

fn needs_beta(byte: u8) -> bool {
    (byte & 0x7F) >= 96
}

fn encode_alpha(low: u8) -> u8 {
    if low < 32 {
        low + 64
    } else {
        low - 32
    }
}

fn encode_beta(low: u8) -> u8 {
    low - 32
}

fn encode_symbols(message: &[u8]) -> Vec<u8> {
    let mut symbols = Vec::with_capacity(message.len() + 3);
    if message.is_empty() {
        symbols.push(START_BETA);
        return symbols;
    }

    let leading_digits = digit_run(message);
    let mut set = if leading_digits >= 4 || (leading_digits == 2 && message.len() == 2) {
        symbols.push(START_COMPACT);
        CodeSet::Compact
    } else if needs_alpha(message[0]) {
        symbols.push(START_ALPHA);
        CodeSet::Alpha
    } else {
        symbols.push(START_BETA);
        CodeSet::Beta
    };

    let mut index = 0usize;
    while index < message.len() {
        let rest = &message[index..];
        let digits = digit_run(rest);
        match set {
            CodeSet::Compact => {
                if digits >= 2 {
                    let value = (rest[0] - b'0') * 10 + (rest[1] - b'0');
                    symbols.push(value);
                    index += 2;
                    continue;
                }
                if needs_alpha(rest[0]) {
                    symbols.push(CODE_ALPHA);
                    set = CodeSet::Alpha;
                } else {
                    symbols.push(CODE_BETA);
                    set = CodeSet::Beta;
                }
            }
            CodeSet::Alpha | CodeSet::Beta => {
                // Switch to Code C when an even digit run saves symbols (4+ digits, or 2 at end).
                let switch_compact = digits >= 4 || (digits >= 2 && digits == rest.len() && digits.is_multiple_of(2));
                if switch_compact {
                    if digits % 2 == 1 {
                        // Emit the single leading digit first so the remaining run is even.
                        let digit = rest[0] - 32;
                        symbols.push(digit);
                        index += 1;
                    }
                    symbols.push(CODE_COMPACT);
                    set = CodeSet::Compact;
                    continue;
                }
                let byte = rest[0];
                let high = byte >= 128;
                let low = byte & 0x7F;
                if set == CodeSet::Alpha && needs_beta(byte) {
                    let next_needs_alpha = rest.get(1).is_some_and(|&next| needs_alpha(next));
                    if next_needs_alpha && !high {
                        symbols.push(SHIFT_SINGLE);
                        symbols.push(encode_beta(low));
                        index += 1;
                        continue;
                    }
                    symbols.push(CODE_BETA);
                    set = CodeSet::Beta;
                } else if set == CodeSet::Beta && needs_alpha(byte) {
                    let next_needs_beta = rest.get(1).is_some_and(|&next| needs_beta(next));
                    if next_needs_beta && !high {
                        symbols.push(SHIFT_SINGLE);
                        symbols.push(encode_alpha(low));
                        index += 1;
                        continue;
                    }
                    symbols.push(CODE_ALPHA);
                    set = CodeSet::Alpha;
                }
                if high {
                    // ISO/IEC 15417 FNC4 single-character shift for bytes 128..=255.
                    symbols.push(if set == CodeSet::Alpha { CODE_ALPHA } else { CODE_BETA });
                }
                let code = if set == CodeSet::Alpha {
                    encode_alpha(low)
                } else {
                    encode_beta(low)
                };
                symbols.push(code);
                index += 1;
            }
        }
    }
    symbols
}

/// Encodes `message` as a Code 128 dark-module bar vector (without quiet zones).
pub(super) fn encode_code128(message: &[u8]) -> Vec<bool> {
    let mut symbols = encode_symbols(message);
    let mut checksum = usize::from(symbols[0]);
    for (position, &symbol) in symbols.iter().enumerate().skip(1) {
        checksum = (checksum + position * usize::from(symbol)) % 103;
    }
    symbols.push(checksum as u8);
    symbols.push(STOP);

    let mut modules = Vec::with_capacity((symbols.len() - 1) * 11 + 13);
    for &symbol in &symbols {
        if symbol == STOP {
            for (slot, &width) in STOP_PATTERN.iter().enumerate() {
                let dark = slot.is_multiple_of(2);
                modules.extend(std::iter::repeat_n(dark, usize::from(width)));
            }
        } else {
            for (slot, &width) in PATTERNS[usize::from(symbol)].iter().enumerate() {
                let dark = slot.is_multiple_of(2);
                modules.extend(std::iter::repeat_n(dark, usize::from(width)));
            }
        }
    }
    modules
}
