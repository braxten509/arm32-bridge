//! Pure-Rust retail and numeric 1D barcode decoders: EAN-13/UPC-A, EAN-8, UPC-E, Interleaved 2 of 5, ITF-14, and MSI Plessey.
//!
//! Used by `super::barcode_one_dimension`. Uses `super::barcode_one_dimension::{has_quiet_zone,
//! LineHit, Run, SymbologyMask}` and `super::barcodes::BarcodeSymbology`.
//!
//! Main parts, in order: EAN/UPC L/G/R digit patterns and parity tables, `scan_ean13`, `scan_ean8`,
//! `scan_upce`, Interleaved 2 of 5 / ITF-14 (`scan_interleaved`), and MSI Plessey (`scan_msi`).

use super::barcode_one_dimension::{has_quiet_zone, LineHit, Run, SymbologyMask};
use super::barcodes::BarcodeSymbology;

/// 7-module L-code (and R-code) run widths for digits `0..=9`.
const EAN_LEFT_PATTERNS: [[u8; 4]; 10] = [
    [3, 2, 1, 1],
    [2, 2, 2, 1],
    [2, 1, 2, 2],
    [1, 4, 1, 1],
    [1, 1, 3, 2],
    [1, 2, 3, 1],
    [1, 1, 1, 4],
    [1, 3, 1, 2],
    [1, 2, 1, 3],
    [3, 1, 1, 2],
];

/// First-digit parity masks for EAN-13 (`0` = L-code, `1` = G-code, MSB first).
const EAN13_PARITY_TABLE: [u8; 10] = [0x00, 0x0B, 0x0D, 0x0E, 0x13, 0x19, 0x1C, 0x15, 0x16, 0x1A];

/// UPC-E number-system-0 parity masks for check digits `0..=9` (`0` = odd/L, `1` = even/G).
const UPCE_PARITY_TABLE: [u8; 10] = [0x38, 0x34, 0x32, 0x31, 0x2C, 0x26, 0x23, 0x2A, 0x29, 0x25];

/// Interleaved 2 of 5 wide/narrow bitmasks for digits `0..=9` (`1` = wide, `0` = narrow).
const INTERLEAVED_PATTERNS: [u8; 10] = [
    0b00110, 0b10001, 0b01001, 0b11000, 0b00101, 0b10100, 0b01100, 0b00011, 0b10010, 0b01010,
];

fn match_guard(runs: &[Run], start: usize, count: usize, module: f64) -> bool {
    if start + count > runs.len() || module < 0.7 {
        return false;
    }
    let tolerance = (module * 0.65).max(0.8);
    for offset in 0..count {
        if (runs[start + offset].length as f64 - module).abs() > tolerance {
            return false;
        }
    }
    true
}

fn decode_ean_digit(runs: &[Run], start: usize, allow_even: bool) -> Option<(u8, bool)> {
    if start + 4 > runs.len() {
        return None;
    }
    let widths = [
        runs[start].length as f64,
        runs[start + 1].length as f64,
        runs[start + 2].length as f64,
        runs[start + 3].length as f64,
    ];
    let total: f64 = widths.iter().sum();
    if total < 4.0 {
        return None;
    }
    let scale = 7.0 / total;
    let mut best_digit = 0u8;
    let mut best_even = false;
    let mut best_score = f64::MAX;

    for (digit, pattern) in EAN_LEFT_PATTERNS.iter().enumerate() {
        let mut odd_sum = 0.0;
        let mut odd_max = 0.0f64;
        for slot in 0..4 {
            let delta = (widths[slot] * scale - f64::from(pattern[slot])).abs();
            odd_sum += delta;
            odd_max = odd_max.max(delta);
        }
        if odd_max < 0.62 && odd_sum < best_score {
            best_score = odd_sum;
            best_digit = digit as u8;
            best_even = false;
        }

        if allow_even {
            let mut even_sum = 0.0;
            let mut even_max = 0.0f64;
            for slot in 0..4 {
                let delta = (widths[slot] * scale - f64::from(pattern[3 - slot])).abs();
                even_sum += delta;
                even_max = even_max.max(delta);
            }
            if even_max < 0.62 && even_sum < best_score {
                best_score = even_sum;
                best_digit = digit as u8;
                best_even = true;
            }
        }
    }
    if best_score < 1.35 {
        Some((best_digit, best_even))
    } else {
        None
    }
}

fn check_gtin_mod10(digits: &[u8]) -> bool {
    if digits.len() < 2 {
        return false;
    }
    let mut sum = 0usize;
    let payload_length = digits.len() - 1;
    for (offset, &digit) in digits[..payload_length].iter().rev().enumerate() {
        let weight = if offset.is_multiple_of(2) { 3 } else { 1 };
        sum += usize::from(digit) * weight;
    }
    (sum + usize::from(digits[payload_length])).is_multiple_of(10)
}

/// Scans `runs` for all EAN-13 (and UPC-A reported with leading `'0'`) barcodes.
pub(super) fn scan_ean13(runs: &[Run], hits: &mut Vec<LineHit>) {
    let mut index = 0usize;
    while index + 59 <= runs.len() {
        if !runs[index].dark {
            index += 1;
            continue;
        }
        let guard_width = (runs[index].length + runs[index + 1].length + runs[index + 2].length) as f64;
        let module = guard_width / 3.0;
        if !match_guard(runs, index, 3, module)
            || !match_guard(runs, index + 27, 5, module)
            || !match_guard(runs, index + 56, 3, module)
            || !has_quiet_zone(runs, index, index + 58, (module * 4.5).max(3.0))
        {
            index += 1;
            continue;
        }
        let mut digits = [0u8; 13];
        let mut parity_bits = 0u8;
        let mut valid = true;
        for group in 0..6 {
            let Some((digit, is_even)) = decode_ean_digit(runs, index + 3 + group * 4, true) else {
                valid = false;
                break;
            };
            digits[1 + group] = digit;
            parity_bits = (parity_bits << 1) | u8::from(is_even);
        }
        if !valid {
            index += 1;
            continue;
        }
        let Some(first_digit) = EAN13_PARITY_TABLE.iter().position(|&mask| mask == parity_bits) else {
            index += 1;
            continue;
        };
        digits[0] = first_digit as u8;
        for group in 0..6 {
            let Some((digit, _)) = decode_ean_digit(runs, index + 32 + group * 4, false) else {
                valid = false;
                break;
            };
            digits[7 + group] = digit;
        }
        if valid && check_gtin_mod10(&digits) {
            let message: String = digits.iter().map(|&digit| (b'0' + digit) as char).collect();
            hits.push(LineHit {
                symbology: BarcodeSymbology::Ean13,
                message,
                start_sample: runs[index].start,
                end_sample: runs[index + 58].start + runs[index + 58].length,
                strong_check: true,
            });
            index += 59;
            continue;
        }
        index += 1;
    }
}

/// Scans `runs` for all EAN-8 barcodes.
pub(super) fn scan_ean8(runs: &[Run], hits: &mut Vec<LineHit>) {
    let mut index = 0usize;
    while index + 43 <= runs.len() {
        if !runs[index].dark {
            index += 1;
            continue;
        }
        let guard_width = (runs[index].length + runs[index + 1].length + runs[index + 2].length) as f64;
        let module = guard_width / 3.0;
        if !match_guard(runs, index, 3, module)
            || !match_guard(runs, index + 19, 5, module)
            || !match_guard(runs, index + 40, 3, module)
            || !has_quiet_zone(runs, index, index + 42, (module * 4.5).max(3.0))
        {
            index += 1;
            continue;
        }
        let mut digits = [0u8; 8];
        let mut valid = true;
        for (group, place) in digits[..4].iter_mut().enumerate() {
            let Some((digit, _)) = decode_ean_digit(runs, index + 3 + group * 4, false) else {
                valid = false;
                break;
            };
            *place = digit;
        }
        if valid {
            for group in 0..4 {
                let Some((digit, _)) = decode_ean_digit(runs, index + 24 + group * 4, false) else {
                    valid = false;
                    break;
                };
                digits[4 + group] = digit;
            }
        }
        if valid && check_gtin_mod10(&digits) {
            let message: String = digits.iter().map(|&digit| (b'0' + digit) as char).collect();
            hits.push(LineHit {
                symbology: BarcodeSymbology::Ean8,
                message,
                start_sample: runs[index].start,
                end_sample: runs[index + 42].start + runs[index + 42].length,
                strong_check: true,
            });
            index += 43;
            continue;
        }
        index += 1;
    }
}

fn expand_upce_to_twelve(system: u8, body: &[u8; 6], check: u8) -> [u8; 12] {
    match body[5] {
        0..=2 => [
            system, body[0], body[1], body[5], 0, 0, 0, 0, body[2], body[3], body[4], check,
        ],
        3 => [
            system, body[0], body[1], body[2], 0, 0, 0, 0, 0, body[3], body[4], check,
        ],
        4 => [
            system, body[0], body[1], body[2], body[3], 0, 0, 0, 0, 0, body[4], check,
        ],
        _ => [
            system, body[0], body[1], body[2], body[3], body[4], 0, 0, 0, 0, body[5], check,
        ],
    }
}

/// Scans `runs` for all UPC-E barcodes (number systems 0 and 1).
pub(super) fn scan_upce(runs: &[Run], hits: &mut Vec<LineHit>) {
    let mut index = 0usize;
    while index + 33 <= runs.len() {
        if !runs[index].dark {
            index += 1;
            continue;
        }
        let guard_width = (runs[index].length + runs[index + 1].length + runs[index + 2].length) as f64;
        let module = guard_width / 3.0;
        if !match_guard(runs, index, 3, module)
            || !match_guard(runs, index + 27, 6, module)
            || !has_quiet_zone(runs, index, index + 32, (module * 4.5).max(3.0))
        {
            index += 1;
            continue;
        }
        let mut body = [0u8; 6];
        let mut parity_bits = 0u8;
        let mut valid = true;
        for (group, place) in body.iter_mut().enumerate() {
            let Some((digit, is_even)) = decode_ean_digit(runs, index + 3 + group * 4, true) else {
                valid = false;
                break;
            };
            *place = digit;
            parity_bits = (parity_bits << 1) | u8::from(is_even);
        }
        if !valid {
            index += 1;
            continue;
        }
        let decoded_header = UPCE_PARITY_TABLE
            .iter()
            .position(|&mask| mask == parity_bits)
            .map(|check| (0u8, check as u8))
            .or_else(|| {
                UPCE_PARITY_TABLE
                    .iter()
                    .position(|&mask| (mask ^ 0x3F) == parity_bits)
                    .map(|check| (1u8, check as u8))
            });
        if let Some((system, check)) = decoded_header {
            let expanded = expand_upce_to_twelve(system, &body, check);
            if check_gtin_mod10(&expanded) {
                let mut message = String::with_capacity(8);
                message.push((b'0' + system) as char);
                for digit in body {
                    message.push((b'0' + digit) as char);
                }
                message.push((b'0' + check) as char);
                hits.push(LineHit {
                    symbology: BarcodeSymbology::UpcE,
                    message,
                    start_sample: runs[index].start,
                    end_sample: runs[index + 32].start + runs[index + 32].length,
                    strong_check: true,
                });
                index += 33;
                continue;
            }
        }
        index += 1;
    }
}

fn decode_two_of_five(widths: [usize; 5]) -> Option<u8> {
    let mut sorted = widths;
    sorted.sort_unstable();
    let min_narrow = sorted[0] as f64;
    let max_narrow = sorted[2] as f64;
    let min_wide = sorted[3] as f64;
    let max_wide = sorted[4] as f64;
    if min_narrow < 1.0 || min_wide < max_narrow * 1.45 || max_wide > min_narrow * 4.5 || max_narrow > min_narrow * 1.9
    {
        return None;
    }
    let threshold = (max_narrow + min_wide) * 0.5;
    let mut mask = 0u8;
    for width in widths {
        mask = (mask << 1) | u8::from(width as f64 > threshold);
    }
    INTERLEAVED_PATTERNS
        .iter()
        .position(|&pattern| pattern == mask)
        .map(|digit| digit as u8)
}

fn has_interleaved_flanks(runs: &[Run], first_run: usize, last_run: usize, narrow: f64) -> bool {
    let quiet = (narrow * 5.0).max(4.0);
    if has_quiet_zone(runs, first_run, last_run, quiet) {
        return true;
    }
    // Allow ITF-14 bearer bars flanking light quiet zones.
    let left_ok = first_run >= 2
        && !runs[first_run - 1].dark
        && runs[first_run - 1].length as f64 >= quiet * 0.8
        && runs[first_run - 2].dark;
    let right_ok = last_run + 2 < runs.len()
        && !runs[last_run + 1].dark
        && runs[last_run + 1].length as f64 >= quiet * 0.8
        && runs[last_run + 2].dark;
    left_ok && right_ok
}

/// Scans `runs` for Interleaved 2 of 5 (`I2of5`, `I2of5Checksum`, and `ITF14`).
pub(super) fn scan_interleaved(runs: &[Run], mask: SymbologyMask, hits: &mut Vec<LineHit>) {
    let mut index = 0usize;
    while index + 27 <= runs.len() {
        if !runs[index].dark {
            index += 1;
            continue;
        }
        let start_lengths = [
            runs[index].length,
            runs[index + 1].length,
            runs[index + 2].length,
            runs[index + 3].length,
        ];
        let start_min = *start_lengths.iter().min().unwrap_or(&0) as f64;
        let start_max = *start_lengths.iter().max().unwrap_or(&0) as f64;
        if start_min < 1.0 || start_max > start_min * 1.9 {
            index += 1;
            continue;
        }
        let narrow = start_lengths.iter().sum::<usize>() as f64 / 4.0;
        let mut digits = Vec::new();
        let mut cursor = index + 4;
        let mut found_stop = None;
        while cursor + 3 <= runs.len() {
            // Check stop pattern (wide bar, narrow space, narrow bar) once at least 4 digits are decoded.
            if digits.len() >= 4 {
                let stop_bar = runs[cursor].length as f64;
                let stop_space = runs[cursor + 1].length as f64;
                let stop_end = runs[cursor + 2].length as f64;
                let stop_narrow = (stop_space + stop_end) * 0.5;
                if stop_bar >= stop_narrow * 1.5
                    && stop_bar <= stop_narrow * 4.5
                    && (stop_space - stop_end).abs() <= stop_narrow * 0.85
                    && (stop_narrow - narrow).abs() <= narrow * 0.75
                    && has_interleaved_flanks(runs, index, cursor + 2, narrow)
                {
                    found_stop = Some(cursor + 2);
                    break;
                }
            }
            if cursor + 10 > runs.len() {
                break;
            }
            let bar_widths = [
                runs[cursor].length,
                runs[cursor + 2].length,
                runs[cursor + 4].length,
                runs[cursor + 6].length,
                runs[cursor + 8].length,
            ];
            let space_widths = [
                runs[cursor + 1].length,
                runs[cursor + 3].length,
                runs[cursor + 5].length,
                runs[cursor + 7].length,
                runs[cursor + 9].length,
            ];
            let (Some(first_digit), Some(second_digit)) =
                (decode_two_of_five(bar_widths), decode_two_of_five(space_widths))
            else {
                break;
            };
            digits.push(first_digit);
            digits.push(second_digit);
            cursor += 10;
        }
        if let Some(last_run) = found_stop {
            let valid_check = check_gtin_mod10(&digits);
            let chosen = if digits.len() == 14 && valid_check && mask.contains(BarcodeSymbology::Itf14) {
                Some((BarcodeSymbology::Itf14, true))
            } else if valid_check
                && mask.contains(BarcodeSymbology::I2of5Checksum)
                && !mask.contains(BarcodeSymbology::I2of5)
            {
                Some((BarcodeSymbology::I2of5Checksum, true))
            } else if mask.contains(BarcodeSymbology::I2of5) && digits.len() >= 6 {
                Some((BarcodeSymbology::I2of5, false))
            } else if valid_check && mask.contains(BarcodeSymbology::I2of5Checksum) {
                Some((BarcodeSymbology::I2of5Checksum, true))
            } else {
                None
            };
            if let Some((symbology, strong_check)) = chosen {
                let message: String = digits.iter().map(|&digit| (b'0' + digit) as char).collect();
                hits.push(LineHit {
                    symbology,
                    message,
                    start_sample: runs[index].start,
                    end_sample: runs[last_run].start + runs[last_run].length,
                    strong_check,
                });
                index = last_run + 1;
                continue;
            }
        }
        index += 1;
    }
}

fn check_msi_luhn(digits: &[u8]) -> bool {
    if digits.len() < 2 {
        return false;
    }
    let payload_length = digits.len() - 1;
    let mut sum = 0usize;
    for (offset, &digit) in digits[..payload_length].iter().rev().enumerate() {
        if offset.is_multiple_of(2) {
            let doubled = usize::from(digit) * 2;
            sum += doubled / 10 + doubled % 10;
        } else {
            sum += usize::from(digit);
        }
    }
    (sum + usize::from(digits[payload_length])).is_multiple_of(10)
}

/// Scans `runs` for MSI Plessey barcodes with a Luhn Mod-10 check digit.
pub(super) fn scan_msi(runs: &[Run], hits: &mut Vec<LineHit>) {
    let mut index = 0usize;
    while index + 21 <= runs.len() {
        if !runs[index].dark {
            index += 1;
            continue;
        }
        let start_bar = runs[index].length as f64;
        let start_space = runs[index + 1].length as f64;
        if start_bar < start_space * 1.45 || start_bar > start_space * 3.8 {
            index += 1;
            continue;
        }
        let narrow = start_space;
        let mut cursor = index + 2;
        let mut digits = Vec::new();
        let mut found_stop = None;
        while cursor + 3 <= runs.len() {
            // Stop pattern: narrow bar, wide space, narrow bar.
            if digits.len() >= 2 {
                let first_bar = runs[cursor].length as f64;
                let middle_space = runs[cursor + 1].length as f64;
                let second_bar = runs[cursor + 2].length as f64;
                if middle_space >= first_bar * 1.45
                    && middle_space >= second_bar * 1.45
                    && (first_bar - narrow).abs() <= narrow * 0.75
                    && (second_bar - narrow).abs() <= narrow * 0.75
                    && has_quiet_zone(runs, index, cursor + 2, (narrow * 4.5).max(3.0))
                {
                    found_stop = Some(cursor + 2);
                    break;
                }
            }
            if cursor + 8 > runs.len() {
                break;
            }
            let mut value = 0u8;
            let mut bit_ok = true;
            for bit in 0..4 {
                let bar = runs[cursor + bit * 2].length as f64;
                let space = runs[cursor + bit * 2 + 1].length as f64;
                let ratio = bar / space.max(0.5);
                if (1.45..=3.8).contains(&ratio) {
                    value = (value << 1) | 1;
                } else if (1.45..=3.8).contains(&(1.0 / ratio)) {
                    value <<= 1;
                } else {
                    bit_ok = false;
                    break;
                }
            }
            if !bit_ok || value > 9 {
                break;
            }
            digits.push(value);
            cursor += 8;
        }
        if let Some(last_run) = found_stop {
            if digits.len() >= 3 && check_msi_luhn(&digits) {
                let message: String = digits.iter().map(|&digit| (b'0' + digit) as char).collect();
                hits.push(LineHit {
                    symbology: BarcodeSymbology::MsiPlessey,
                    message,
                    start_sample: runs[index].start,
                    end_sample: runs[last_run].start + runs[last_run].length,
                    strong_check: true,
                });
                index = last_run + 1;
                continue;
            }
        }
        index += 1;
    }
}
