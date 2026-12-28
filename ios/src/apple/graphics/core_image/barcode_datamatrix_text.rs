//! ISO/IEC 16022 Data Matrix ECC 200 codeword-to-text decoder (ASCII, C40, Text, X12, EDIFACT, Base 256).
//!
//! Used by `super::barcode_datamatrix_decode`. Uses no other modules.
//!
//! Main parts, in order: `decode_datamatrix_codewords`, compact-forty and text mode decoder,
//! X12 decoder, EDIFACT decoder, and Base 256 un-randomizing decoder.

/// Decodes error-corrected Data Matrix ECC 200 data codewords into a UTF-8 message.
pub(super) fn decode_datamatrix_codewords(codewords: &[u8]) -> Option<String> {
    let mut output: Vec<u8> = Vec::new();
    let mut trailer: &[u8] = &[];
    let mut index = 0usize;
    let mut upper_shift = false;
    while index < codewords.len() {
        let word = codewords[index];
        index += 1;
        match word {
            0 => return None,
            1..=128 => {
                let mut value = word - 1;
                if upper_shift {
                    value = value.wrapping_add(128);
                    upper_shift = false;
                }
                output.push(value);
            }
            129 => break,
            130..=229 => {
                let pair = word - 130;
                output.push(b'0' + pair / 10);
                output.push(b'0' + pair % 10);
            }
            230 => index = decode_compact_forty_or_text(codewords, index, false, &mut output)?,
            231 => index = decode_base256(codewords, index, &mut output)?,
            232 => output.push(29),
            233 | 234 => {}
            235 => upper_shift = true,
            236 => {
                output.extend_from_slice(b"[)>\x1E05\x1D");
                trailer = b"\x1E\x04";
            }
            237 => {
                output.extend_from_slice(b"[)>\x1E06\x1D");
                trailer = b"\x1E\x04";
            }
            238 => index = decode_x12(codewords, index, &mut output)?,
            239 => index = decode_compact_forty_or_text(codewords, index, true, &mut output)?,
            240 => index = decode_edifact(codewords, index, &mut output)?,
            241 => {
                index = (index + 1).min(codewords.len());
            }
            _ => {}
        }
    }
    output.extend_from_slice(trailer);
    String::from_utf8(output).ok()
}

fn decode_compact_forty_or_text(
    codewords: &[u8],
    mut index: usize,
    text_mode: bool,
    output: &mut Vec<u8>,
) -> Option<usize> {
    const BASIC_COMPACT_FORTY: &[u8] = b"   0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ";
    const BASIC_TEXT: &[u8] = b"   0123456789abcdefghijklmnopqrstuvwxyz";
    const SHIFT_TWO: &[u8] = b"!\"#$%&'()*+,-./:;<=>?@[\\]^_";
    const SHIFT_THREE_TEXT: &[u8] = b"`ABCDEFGHIJKLMNOPQRSTUVWXYZ{|}~\x7F";
    let basic = if text_mode { BASIC_TEXT } else { BASIC_COMPACT_FORTY };
    let mut shift = 0u8;
    let mut upper_shift = false;
    while index < codewords.len() {
        let first = codewords[index];
        if first == 254 {
            return Some(index + 1);
        }
        if index + 1 >= codewords.len() {
            return Some(index + 1);
        }
        let second = codewords[index + 1];
        index += 2;
        let combined = usize::from(first) * 256 + usize::from(second);
        if combined == 0 {
            return None;
        }
        let adjusted = combined - 1;
        let triple = [
            (adjusted / 1600) as u8,
            ((adjusted / 40) % 40) as u8,
            (adjusted % 40) as u8,
        ];
        for value in triple {
            match shift {
                0 => match value {
                    0..=2 => shift = value + 1,
                    3 => output.push(b' '),
                    4..=39 => {
                        let mut byte = basic[value as usize - 1];
                        if upper_shift {
                            byte = byte.wrapping_add(128);
                            upper_shift = false;
                        }
                        output.push(byte);
                    }
                    _ => return None,
                },
                1 => {
                    output.push(if upper_shift { value.wrapping_add(128) } else { value });
                    upper_shift = false;
                    shift = 0;
                }
                2 => {
                    if (value as usize) < SHIFT_TWO.len() {
                        let byte = SHIFT_TWO[value as usize];
                        output.push(if upper_shift { byte.wrapping_add(128) } else { byte });
                        upper_shift = false;
                    } else if value == 27 {
                        output.push(29);
                    } else if value == 30 {
                        upper_shift = true;
                    }
                    shift = 0;
                }
                _ => {
                    let byte = if text_mode {
                        SHIFT_THREE_TEXT.get(value as usize).copied().unwrap_or(b' ')
                    } else {
                        value.wrapping_add(96)
                    };
                    output.push(if upper_shift { byte.wrapping_add(128) } else { byte });
                    upper_shift = false;
                    shift = 0;
                }
            }
        }
    }
    Some(index)
}

fn decode_x12(codewords: &[u8], mut index: usize, output: &mut Vec<u8>) -> Option<usize> {
    while index < codewords.len() {
        let first = codewords[index];
        if first == 254 {
            return Some(index + 1);
        }
        if index + 1 >= codewords.len() {
            return Some(index + 1);
        }
        let second = codewords[index + 1];
        index += 2;
        let combined = usize::from(first) * 256 + usize::from(second);
        if combined == 0 {
            return None;
        }
        let adjusted = combined - 1;
        let triple = [
            (adjusted / 1600) as u8,
            ((adjusted / 40) % 40) as u8,
            (adjusted % 40) as u8,
        ];
        for value in triple {
            let byte = match value {
                0 => b'\r',
                1 => b'*',
                2 => b'>',
                3 => b' ',
                4..=13 => b'0' + (value - 4),
                14..=39 => b'A' + (value - 14),
                _ => return None,
            };
            output.push(byte);
        }
    }
    Some(index)
}

fn decode_edifact(codewords: &[u8], mut index: usize, output: &mut Vec<u8>) -> Option<usize> {
    while index < codewords.len() {
        let count = (codewords.len() - index).min(3);
        let mut bits = 0u32;
        for step in 0..count {
            bits |= u32::from(codewords[index + step]) << (16 - step * 8);
        }
        index += count;
        let chars = (count * 8) / 6;
        for slot in 0..chars {
            let code = ((bits >> (18 - slot * 6)) & 0x3F) as u8;
            if code == 31 {
                return Some(index);
            }
            output.push(if code < 32 { code + 64 } else { code });
        }
    }
    Some(index)
}

fn unrandomize_base256(byte: u8, one_based_position: usize) -> u8 {
    let pseudo = ((149 * one_based_position) % 255) + 1;
    byte.wrapping_sub(pseudo as u8)
}

fn decode_base256(codewords: &[u8], mut index: usize, output: &mut Vec<u8>) -> Option<usize> {
    if index >= codewords.len() {
        return Some(index);
    }
    let first = unrandomize_base256(codewords[index], index + 1);
    index += 1;
    let length = if first == 0 {
        codewords.len().saturating_sub(index)
    } else if first < 250 {
        usize::from(first)
    } else {
        if index >= codewords.len() {
            return None;
        }
        let second = unrandomize_base256(codewords[index], index + 1);
        index += 1;
        250 * (usize::from(first) - 249) + usize::from(second)
    };
    if index + length > codewords.len() {
        return None;
    }
    for _ in 0..length {
        output.push(unrandomize_base256(codewords[index], index + 1));
        index += 1;
    }
    Some(index)
}
