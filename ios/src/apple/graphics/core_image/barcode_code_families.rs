//! Pure-Rust alphanumeric 1D barcode decoders: Code 128, Code 39 family, Code 93, and Codabar.
//!
//! Used by `super::barcode_one_dimension`. Uses `super::barcode_linear::CODE128_PATTERNS`,
//! `super::barcode_one_dimension::{has_quiet_zone, LineHit, Run, SymbologyMask}`, and
//! `super::barcodes::BarcodeSymbology`.
//!
//! Main parts, in order: Code 128 decoder, Code 39 / Checksum / Full ASCII decoder, Code 93
//! dual-checksum decoder, and Codabar decoder.

use super::barcode_linear::CODE128_PATTERNS;
use super::barcode_one_dimension::{has_quiet_zone, LineHit, Run, SymbologyMask};
use super::barcodes::BarcodeSymbology;

const CODE39_CHARS: &[u8; 44] = b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ-. $/+%*";
const CODE39_PATTERNS: [u16; 44] = [
    0x034, 0x121, 0x061, 0x160, 0x031, 0x130, 0x070, 0x025, 0x124, 0x064, 0x109, 0x049, 0x148, 0x019, 0x118, 0x058,
    0x00D, 0x10C, 0x04C, 0x01C, 0x103, 0x043, 0x142, 0x013, 0x112, 0x052, 0x007, 0x106, 0x046, 0x016, 0x181, 0x0C1,
    0x1C0, 0x091, 0x190, 0x0D0, 0x085, 0x184, 0x0C4, 0x0A8, 0x0A2, 0x08A, 0x02A, 0x094,
];

const CODE93_CHARS: &[u8; 43] = b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ-. $/+%";
const CODE93_PATTERNS: [u16; 48] = [
    0b100010100,
    0b101001000,
    0b101000100,
    0b101000010,
    0b100101000,
    0b100100100,
    0b100100010,
    0b101010000,
    0b100010010,
    0b100001010,
    0b110101000,
    0b110100100,
    0b110100010,
    0b110010100,
    0b110010010,
    0b110001010,
    0b101101000,
    0b101100100,
    0b101100010,
    0b100110100,
    0b100011010,
    0b101011000,
    0b101001100,
    0b101000110,
    0b100101100,
    0b100010110,
    0b110110100,
    0b110110010,
    0b110101100,
    0b110100110,
    0b110010110,
    0b110011010,
    0b101101100,
    0b101100110,
    0b100110110,
    0b100111010,
    0b100101110,
    0b111010100,
    0b111010010,
    0b111001010,
    0b101101110,
    0b101110110,
    0b110101110,
    0b100100110,
    0b111011010,
    0b111010110,
    0b100110010,
    0b101011110,
];

const CODABAR_CHARS: &[u8; 20] = b"0123456789-$:/.+ABCD";
const CODABAR_PATTERNS: [u8; 20] = [
    0x03, 0x06, 0x09, 0x60, 0x12, 0x42, 0x21, 0x24, 0x30, 0x48, 0x0C, 0x18, 0x45, 0x51, 0x54, 0x15, 0x1A, 0x29, 0x0B,
    0x0E,
];

fn pattern_to_six_runs(bits: u16, width_bits: u32) -> [u8; 6] {
    let mut profile = [0u8; 6];
    let mut slot = 0usize;
    let mut current = true;
    for shift in (0..width_bits).rev() {
        let bit = ((bits >> shift) & 1) != 0;
        if bit != current {
            slot += 1;
            current = bit;
        }
        if slot < 6 {
            profile[slot] += 1;
        }
    }
    profile
}

fn match_six_runs(runs: &[Run], start: usize, patterns: &[u16], module_sum: u32) -> Option<usize> {
    if start + 6 > runs.len() || !runs[start].dark {
        return None;
    }
    let widths = [
        runs[start].length as f64,
        runs[start + 1].length as f64,
        runs[start + 2].length as f64,
        runs[start + 3].length as f64,
        runs[start + 4].length as f64,
        runs[start + 5].length as f64,
    ];
    let total: f64 = widths.iter().sum();
    if total < module_sum as f64 * 0.65 {
        return None;
    }
    let scale = module_sum as f64 / total;
    let mut best_index = None;
    let mut best_score = f64::MAX;
    for (index, &bits) in patterns.iter().enumerate() {
        let expected = pattern_to_six_runs(bits, module_sum);
        let mut sum_deviation = 0.0;
        let mut max_deviation = 0.0f64;
        for slot in 0..6 {
            let deviation = (widths[slot] * scale - f64::from(expected[slot])).abs();
            sum_deviation += deviation;
            max_deviation = max_deviation.max(deviation);
        }
        if max_deviation < 0.56 && sum_deviation < best_score {
            best_score = sum_deviation;
            best_index = Some(index);
        }
    }
    if best_score < 1.35 {
        best_index
    } else {
        None
    }
}

fn match_code128_stop(runs: &[Run], start: usize) -> bool {
    if start + 7 > runs.len() || !runs[start].dark {
        return false;
    }
    let expected = [2.0f64, 3.0, 3.0, 1.0, 1.0, 1.0, 2.0];
    let total: f64 = runs[start..start + 7].iter().map(|run| run.length as f64).sum();
    if total < 8.0 {
        return false;
    }
    let scale = 13.0 / total;
    let mut sum_deviation = 0.0;
    for slot in 0..7 {
        let deviation = (runs[start + slot].length as f64 * scale - expected[slot]).abs();
        if deviation > 0.62 {
            return false;
        }
        sum_deviation += deviation;
    }
    sum_deviation < 1.7
}

/// Scans `runs` for all ISO/IEC 15417 Code 128 barcodes.
pub(super) fn scan_code128(runs: &[Run], hits: &mut Vec<LineHit>) {
    let mut index = 0usize;
    while index + 19 <= runs.len() {
        if !runs[index].dark {
            index += 1;
            continue;
        }
        let Some(start_code) = match_six_runs(runs, index, &CODE128_PATTERNS, 11) else {
            index += 1;
            continue;
        };
        if !(103..=105).contains(&start_code) {
            index += 1;
            continue;
        }
        let module = runs[index..index + 6].iter().map(|run| run.length as f64).sum::<f64>() / 11.0;
        let mut codes = vec![start_code];
        let mut cursor = index + 6;
        let mut stop_last_run = None;
        while cursor + 6 <= runs.len() {
            if codes.len() >= 2 && match_code128_stop(runs, cursor) {
                stop_last_run = Some(cursor + 6);
                break;
            }
            let Some(symbol) = match_six_runs(runs, cursor, &CODE128_PATTERNS, 11) else {
                break;
            };
            if symbol >= 103 {
                break;
            }
            codes.push(symbol);
            cursor += 6;
        }
        if let Some(last_run) = stop_last_run {
            if has_quiet_zone(runs, index, last_run, (module * 4.5).max(3.0)) {
                if let Some(message) = decode_code128_symbols(&codes) {
                    hits.push(LineHit {
                        symbology: BarcodeSymbology::Code128,
                        message,
                        start_sample: runs[index].start,
                        end_sample: runs[last_run].start + runs[last_run].length,
                        strong_check: true,
                    });
                    index = last_run + 1;
                    continue;
                }
            }
        }
        index += 1;
    }
}

fn decode_code128_symbols(codes: &[usize]) -> Option<String> {
    if codes.len() < 3 {
        return None;
    }
    let check_symbol = *codes.last()?;
    let data = &codes[..codes.len() - 1];
    let mut sum = data[0];
    for (position, &symbol) in data.iter().enumerate().skip(1) {
        sum += symbol * position;
    }
    if sum % 103 != check_symbol {
        return None;
    }
    let mut mode = match data[0] {
        103 => 0u8,
        104 => 1u8,
        105 => 2u8,
        _ => return None,
    };
    let mut shift_once = false;
    let mut bytes = Vec::new();
    for &symbol in &data[1..] {
        let active = if shift_once {
            shift_once = false;
            if mode == 0 {
                1
            } else {
                0
            }
        } else {
            mode
        };
        match (active, symbol) {
            (_, 98) if active != 2 => shift_once = true,
            (_, 99) if active != 2 => mode = 2,
            (_, 100) if active != 1 => mode = 1,
            (_, 101) if active != 0 => mode = 0,
            (_, 102) => {}
            (0, 0..=63) => bytes.push((symbol + 32) as u8),
            (0, 64..=95) => bytes.push((symbol - 64) as u8),
            (1, 0..=95) => bytes.push((symbol + 32) as u8),
            (2, 0..=99) => {
                bytes.push(b'0' + (symbol / 10) as u8);
                bytes.push(b'0' + (symbol % 10) as u8);
            }
            (_, 96..=101) => {}
            _ => return None,
        }
    }
    String::from_utf8(bytes).ok()
}

fn decode_code39_character(runs: &[Run], start: usize) -> Option<(usize, f64)> {
    if start + 9 > runs.len() || !runs[start].dark {
        return None;
    }
    let mut widths = [0usize; 9];
    for slot in 0..9 {
        widths[slot] = runs[start + slot].length;
    }
    let mut sorted = widths;
    sorted.sort_unstable();
    let min_narrow = sorted[0] as f64;
    let max_narrow = sorted[5] as f64;
    let min_wide = sorted[6] as f64;
    let max_wide = sorted[8] as f64;
    if min_narrow < 1.0 || min_wide < max_narrow * 1.45 || max_wide > min_narrow * 4.5 || max_narrow > min_narrow * 1.9
    {
        return None;
    }
    let threshold = (max_narrow + min_wide) * 0.5;
    let mut pattern = 0u16;
    for width in widths {
        pattern = (pattern << 1) | u16::from(width as f64 > threshold);
    }
    let narrow_mean = sorted[..6].iter().sum::<usize>() as f64 / 6.0;
    CODE39_PATTERNS
        .iter()
        .position(|&candidate| candidate == pattern)
        .map(|symbol| (symbol, narrow_mean))
}

fn expand_full_ascii(codes: &[(u8, bool)]) -> Option<String> {
    let mut bytes = Vec::with_capacity(codes.len());
    let mut index = 0usize;
    while index < codes.len() {
        let (byte, is_shift) = codes[index];
        if is_shift {
            let &(next_byte, next_shift) = codes.get(index + 1)?;
            if next_shift || !next_byte.is_ascii_uppercase() {
                return None;
            }
            let mapped = match byte {
                b'$' => next_byte - b'A' + 1,
                b'%' => match next_byte {
                    b'A'..=b'E' => next_byte - b'A' + 27,
                    b'F'..=b'J' => next_byte - b'F' + b';',
                    b'K'..=b'O' => next_byte - b'K' + b'[',
                    b'P'..=b'T' => next_byte - b'P' + b'{',
                    b'U' => 0,
                    b'V' => b'@',
                    b'W' => b'`',
                    b'X'..=b'Z' => 127,
                    _ => return None,
                },
                b'/' => match next_byte {
                    b'A'..=b'O' => next_byte - b'A' + b'!',
                    b'Z' => b':',
                    _ => return None,
                },
                b'+' => next_byte - b'A' + b'a',
                _ => return None,
            };
            bytes.push(mapped);
            index += 2;
        } else {
            bytes.push(byte);
            index += 1;
        }
    }
    String::from_utf8(bytes).ok()
}

/// Scans `runs` for Code 39 and its Checksum and Full ASCII variants.
pub(super) fn scan_code39(runs: &[Run], mask: SymbologyMask, hits: &mut Vec<LineHit>) {
    let mut index = 0usize;
    while index + 29 <= runs.len() {
        let Some((start_symbol, narrow)) = decode_code39_character(runs, index) else {
            index += 1;
            continue;
        };
        if start_symbol != 43 {
            index += 1;
            continue;
        }
        let mut symbols = Vec::new();
        let mut cursor = index + 9;
        let mut found_end = None;
        while cursor + 10 <= runs.len() {
            let gap = runs[cursor].length as f64;
            if runs[cursor].dark || gap > narrow * 3.8 {
                break;
            }
            cursor += 1;
            let Some((symbol, _)) = decode_code39_character(runs, cursor) else {
                break;
            };
            if symbol == 43 {
                if !symbols.is_empty() && has_quiet_zone(runs, index, cursor + 8, (narrow * 4.5).max(3.0)) {
                    found_end = Some(cursor + 8);
                }
                break;
            }
            symbols.push(symbol);
            cursor += 9;
        }
        if let Some(last_run) = found_end {
            let valid_mod43 = symbols.len() >= 2 && {
                let sum: usize = symbols[..symbols.len() - 1].iter().sum();
                sum % 43 == *symbols.last().unwrap_or(&99)
            };
            let plain_only = mask.contains(BarcodeSymbology::Code39);
            let want_full_check = mask.contains(BarcodeSymbology::Code39FullAsciiChecksum);
            let want_check = mask.contains(BarcodeSymbology::Code39Checksum);
            let want_full = mask.contains(BarcodeSymbology::Code39FullAscii);

            let emitted = if plain_only {
                let message: String = symbols.iter().map(|&symbol| CODE39_CHARS[symbol] as char).collect();
                Some((BarcodeSymbology::Code39, message, false))
            } else if want_full_check && valid_mod43 {
                let body: Vec<(u8, bool)> = symbols[..symbols.len() - 1]
                    .iter()
                    .map(|&symbol| {
                        let byte = CODE39_CHARS[symbol];
                        (byte, matches!(byte, b'$' | b'%' | b'/' | b'+'))
                    })
                    .collect();
                expand_full_ascii(&body).map(|message| (BarcodeSymbology::Code39FullAsciiChecksum, message, true))
            } else if want_check && valid_mod43 {
                let message: String = symbols[..symbols.len() - 1]
                    .iter()
                    .map(|&symbol| CODE39_CHARS[symbol] as char)
                    .collect();
                Some((BarcodeSymbology::Code39Checksum, message, true))
            } else if want_full {
                let body: Vec<(u8, bool)> = symbols
                    .iter()
                    .map(|&symbol| {
                        let byte = CODE39_CHARS[symbol];
                        (byte, matches!(byte, b'$' | b'%' | b'/' | b'+'))
                    })
                    .collect();
                expand_full_ascii(&body).map(|message| (BarcodeSymbology::Code39FullAscii, message, false))
            } else {
                None
            };
            if let Some((symbology, message, strong_check)) = emitted {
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

fn check_code93_checksum(values: &[usize], max_weight: usize, expected: usize) -> bool {
    let mut sum = 0usize;
    for (offset, &value) in values.iter().rev().enumerate() {
        let weight = (offset % max_weight) + 1;
        sum += value * weight;
    }
    sum % 47 == expected
}

/// Scans `runs` for all Code 93 barcodes with mandatory C and K check characters.
pub(super) fn scan_code93(runs: &[Run], hits: &mut Vec<LineHit>) {
    let mut index = 0usize;
    while index + 25 <= runs.len() {
        if !runs[index].dark {
            index += 1;
            continue;
        }
        if match_six_runs(runs, index, &CODE93_PATTERNS, 9) != Some(47) {
            index += 1;
            continue;
        }
        let module = runs[index..index + 6].iter().map(|run| run.length as f64).sum::<f64>() / 9.0;
        let mut symbols = Vec::new();
        let mut cursor = index + 6;
        let mut found_end = None;
        while cursor + 6 <= runs.len() {
            let Some(symbol) = match_six_runs(runs, cursor, &CODE93_PATTERNS, 9) else {
                break;
            };
            if symbol == 47 {
                // Verify single termination bar after stop symbol.
                let term_index = cursor + 6;
                if term_index < runs.len()
                    && runs[term_index].dark
                    && (runs[term_index].length as f64 - module).abs() <= (module * 0.75).max(1.0)
                    && has_quiet_zone(runs, index, term_index, (module * 4.5).max(3.0))
                {
                    found_end = Some(term_index);
                }
                break;
            }
            symbols.push(symbol);
            cursor += 6;
        }
        if let Some(last_run) = found_end {
            if symbols.len() >= 3 {
                let data_length = symbols.len() - 2;
                let check_first = symbols[data_length];
                let check_second = symbols[data_length + 1];
                if check_code93_checksum(&symbols[..data_length], 20, check_first)
                    && check_code93_checksum(&symbols[..=data_length], 15, check_second)
                {
                    let pairs: Vec<(u8, bool)> = symbols[..data_length]
                        .iter()
                        .filter_map(|&symbol| match symbol {
                            0..=42 => Some((CODE93_CHARS[symbol], false)),
                            43 => Some((b'$', true)),
                            44 => Some((b'%', true)),
                            45 => Some((b'/', true)),
                            46 => Some((b'+', true)),
                            _ => None,
                        })
                        .collect();
                    if pairs.len() == data_length {
                        if let Some(message) = expand_full_ascii(&pairs) {
                            hits.push(LineHit {
                                symbology: BarcodeSymbology::Code93,
                                message,
                                start_sample: runs[index].start,
                                end_sample: runs[last_run].start + runs[last_run].length,
                                strong_check: true,
                            });
                            index = last_run + 1;
                            continue;
                        }
                    }
                }
            }
        }
        index += 1;
    }
}

fn decode_codabar_character(runs: &[Run], start: usize) -> Option<(usize, f64)> {
    if start + 7 > runs.len() || !runs[start].dark {
        return None;
    }
    let mut bar_min = usize::MAX;
    let mut bar_max = 0usize;
    let mut space_min = usize::MAX;
    let mut space_max = 0usize;
    for slot in 0..7 {
        let length = runs[start + slot].length;
        if slot.is_multiple_of(2) {
            bar_min = bar_min.min(length);
            bar_max = bar_max.max(length);
        } else {
            space_min = space_min.min(length);
            space_max = space_max.max(length);
        }
    }
    if bar_min < 1 || space_min < 1 {
        return None;
    }
    let bar_split = if bar_max as f64 >= bar_min as f64 * 1.45 {
        (bar_min + bar_max) as f64 * 0.5
    } else {
        bar_max as f64 + 1.0
    };
    let space_split = if space_max as f64 >= space_min as f64 * 1.45 {
        (space_min + space_max) as f64 * 0.5
    } else {
        space_max as f64 + 1.0
    };
    let mut pattern = 0u8;
    for slot in 0..7 {
        let length = runs[start + slot].length as f64;
        let is_wide = if slot.is_multiple_of(2) {
            length > bar_split
        } else {
            length > space_split
        };
        pattern = (pattern << 1) | u8::from(is_wide);
    }
    let narrow = (bar_min.min(space_min)) as f64;
    CODABAR_PATTERNS
        .iter()
        .position(|&candidate| candidate == pattern)
        .map(|symbol| (symbol, narrow))
}

/// Scans `runs` for all Codabar barcodes wrapped in start/stop characters `A..=D`.
pub(super) fn scan_codabar(runs: &[Run], hits: &mut Vec<LineHit>) {
    let mut index = 0usize;
    while index + 23 <= runs.len() {
        let Some((start_symbol, narrow)) = decode_codabar_character(runs, index) else {
            index += 1;
            continue;
        };
        if start_symbol < 16 {
            index += 1;
            continue;
        }
        let mut symbols = vec![start_symbol];
        let mut cursor = index + 7;
        let mut found_end = None;
        while cursor + 8 <= runs.len() {
            let gap = runs[cursor].length as f64;
            if runs[cursor].dark || gap > narrow * 4.5 {
                break;
            }
            cursor += 1;
            let Some((symbol, _)) = decode_codabar_character(runs, cursor) else {
                break;
            };
            symbols.push(symbol);
            if symbol >= 16 {
                if symbols.len() >= 3 && has_quiet_zone(runs, index, cursor + 6, (narrow * 4.5).max(3.0)) {
                    found_end = Some(cursor + 6);
                }
                break;
            }
            cursor += 7;
        }
        if let Some(last_run) = found_end {
            let message: String = symbols.iter().map(|&symbol| CODABAR_CHARS[symbol] as char).collect();
            hits.push(LineHit {
                symbology: BarcodeSymbology::Codabar,
                message,
                start_sample: runs[index].start,
                end_sample: runs[last_run].start + runs[last_run].length,
                strong_check: false,
            });
            index = last_run + 1;
            continue;
        }
        index += 1;
    }
}
