//! ISO/IEC 15438 PDF417 barcode encoder and descriptor renderer.
//!
//! Used by `super::barcode_linear` for `CIPDF417BarcodeGenerator` and `CIBarcodeGenerator`, and
//! by `super::barcode_formats` for shared text compaction tables. Uses
//! `super::barcode_pdf417_table::PDF417_PATTERNS`.
//!
//! Main parts, in order: `Pdf417Options`, `encode_pdf417` / `render_pdf417_descriptor`,
//! dimension search, compaction encoders, GF(929) Reed-Solomon coding, and matrix rendering.

use super::barcode_pdf417_table::PDF417_PATTERNS;

const START_PATTERN: u32 = 0b1_1111_1110_1010_1000;
const STOP_PATTERN: u32 = 0b11_1111_1010_0010_1001;
const QUIET_ZONE: usize = 2;
const ROW_SCALE: usize = 3;

pub(super) const TEXT_SUBMODE_ALPHA: usize = 0;
pub(super) const TEXT_SUBMODE_LOWER: usize = 1;
pub(super) const TEXT_SUBMODE_MIXED: usize = 2;
pub(super) const TEXT_SUBMODE_PUNCT: usize = 3;

pub(super) const TEXT_MIXED: &[u8] = b"0123456789&\r\t,:#-.$/+%*=^";
pub(super) const TEXT_PUNCT: &[u8] = b";<>@[\\]_`~!\r\t,:\n-.$/\"|*()?{}'";

/// Input parameters accepted by `CIPDF417BarcodeGenerator`.
#[derive(Clone, Copy, Default)]
pub(super) struct Pdf417Options {
    pub(super) min_width: Option<f64>,
    pub(super) max_width: Option<f64>,
    pub(super) min_height: Option<f64>,
    pub(super) max_height: Option<f64>,
    pub(super) data_columns: Option<isize>,
    pub(super) rows: Option<isize>,
    pub(super) preferred_aspect_ratio: Option<f64>,
    pub(super) compaction_mode: Option<isize>,
    pub(super) compact_style: bool,
    pub(super) correction_level: Option<isize>,
    pub(super) always_specify_compaction: bool,
}

/// Validates PDF417 filter settings before copying or encoding the payload.
pub(super) fn validate_options(options: Pdf417Options) -> bool {
    let (width_low, width_high) = if options.compact_style {
        (56.0, 549.0)
    } else {
        (90.0, 583.0)
    };
    if let Some(value) = options.min_width {
        if !value.is_finite() || value < width_low || value > width_high {
            return false;
        }
    }
    if let Some(value) = options.max_width {
        if !value.is_finite() || value < width_low || value > width_high {
            return false;
        }
    }
    if let (Some(low), Some(high)) = (options.min_width, options.max_width) {
        if low > high {
            return false;
        }
    }
    if let Some(value) = options.min_height {
        if !value.is_finite() || !(13.0..=283.0).contains(&value) {
            return false;
        }
    }
    if let Some(value) = options.max_height {
        if !value.is_finite() || !(13.0..=283.0).contains(&value) {
            return false;
        }
    }
    if let (Some(low), Some(high)) = (options.min_height, options.max_height) {
        if low > high {
            return false;
        }
    }
    if let Some(columns) = options.data_columns {
        if !(1..=30).contains(&columns) {
            return false;
        }
    }
    if let Some(rows) = options.rows {
        if !(3..=90).contains(&rows) {
            return false;
        }
    }
    if let Some(level) = options.correction_level {
        if !(0..=8).contains(&level) {
            return false;
        }
    }
    if let Some(mode) = options.compaction_mode {
        if !(0..=3).contains(&mode) {
            return false;
        }
    }
    true
}

/// Encodes `message` into a PDF417 matrix with Apple's 2-module quiet zone and 3px row height.
pub(super) fn encode_pdf417(message: &[u8], options: Pdf417Options) -> Option<(usize, usize, Vec<bool>)> {
    if message.is_empty() || message.len() > 2710 || !validate_options(options) {
        return None;
    }
    let body = encode_payload(
        message,
        options.compaction_mode.unwrap_or(0),
        options.always_specify_compaction,
    )?;
    if body.len() > 925 {
        return None;
    }
    let ec_level = match options.correction_level {
        Some(value) => value as usize,
        None => default_ec_level(body.len()),
    };
    let ec_count = 1usize << (ec_level + 1);
    let min_total = 1 + body.len() + ec_count;
    if min_total > 928 {
        return None;
    }

    let (columns, rows) = select_dimensions(min_total, options)?;
    let data_capacity = columns * rows - ec_count;
    let mut data_words = Vec::with_capacity(data_capacity);
    data_words.push(data_capacity as u16);
    data_words.extend_from_slice(&body);
    while data_words.len() < data_capacity {
        data_words.push(900);
    }
    let ec_words = rs_pdf417(&data_words, ec_level);
    let mut all_words = data_words;
    all_words.extend_from_slice(&ec_words);
    render_pdf417_grid(&all_words, columns, rows, ec_level, options.compact_style)
}

/// Renders a `CIPDF417CodeDescriptor` directly from its codewords.
pub(super) fn render_pdf417_descriptor(
    payload: &[u8],
    compact_style: bool,
    rows: isize,
    columns: isize,
) -> Option<(usize, usize, Vec<bool>)> {
    if !(3..=90).contains(&rows) || !(1..=30).contains(&columns) || payload.is_empty() || payload.len() > 2710 {
        return None;
    }
    let rows = rows as usize;
    let columns = columns as usize;
    let capacity = rows * columns;
    if capacity > 928 {
        return None;
    }
    let raw_words: Vec<u16> = if payload.len() >= 2 && payload.len().is_multiple_of(2) {
        let parsed: Vec<u16> = payload
            .chunks_exact(2)
            .map(|pair| u16::from_be_bytes([pair[0], pair[1]]))
            .collect();
        if parsed.iter().all(|&word| word < 929) && parsed.first().copied().unwrap_or(0) as usize <= capacity {
            parsed
        } else {
            let mut body = vec![0u16];
            body.extend_from_slice(&encode_payload(payload, 0, false)?);
            body[0] = body.len() as u16;
            body
        }
    } else {
        let mut body = vec![0u16];
        body.extend_from_slice(&encode_payload(payload, 0, false)?);
        body[0] = body.len() as u16;
        body
    };
    let ec_level = (0..=8usize)
        .rev()
        .find(|&level| raw_words.len() + (1usize << (level + 1)) <= capacity)?;
    let ec_count = 1usize << (ec_level + 1);
    let data_capacity = capacity - ec_count;
    let mut data_words = raw_words;
    if data_words.len() > data_capacity {
        return None;
    }
    data_words[0] = data_capacity as u16;
    while data_words.len() < data_capacity {
        data_words.push(900);
    }
    let ec_words = rs_pdf417(&data_words, ec_level);
    data_words.extend_from_slice(&ec_words);
    render_pdf417_grid(&data_words, columns, rows, ec_level, compact_style)
}

fn default_ec_level(data_count: usize) -> usize {
    if data_count <= 40 {
        2
    } else if data_count <= 160 {
        3
    } else if data_count <= 320 {
        4
    } else if data_count <= 863 {
        5
    } else {
        6
    }
}

fn final_width(columns: usize, compact_style: bool) -> usize {
    let symbol = if compact_style {
        17 * (columns + 2) + 1
    } else {
        17 * (columns + 4) + 1
    };
    symbol + QUIET_ZONE * 2
}

fn final_height(rows: usize) -> usize {
    rows * ROW_SCALE + QUIET_ZONE * 2
}

fn select_dimensions(min_total: usize, options: Pdf417Options) -> Option<(usize, usize)> {
    let target_aspect = match options.preferred_aspect_ratio {
        Some(value) if value.is_finite() && value > 0.0 => value,
        _ => 3.0,
    };
    let column_min = options.data_columns.map_or(1, |value| value as usize);
    let column_max = options.data_columns.map_or(30, |value| value as usize);
    let min_height_rows = options.min_height.map_or(3, |limit| {
        let needed = (limit - (QUIET_ZONE * 2) as f64).max(0.0);
        (needed / ROW_SCALE as f64).ceil().max(3.0) as usize
    });

    let mut best: Option<(f64, usize, usize)> = None;
    for columns in column_min..=column_max {
        let width_px = final_width(columns, options.compact_style) as f64;
        if options.min_width.is_some_and(|limit| width_px < limit)
            || options.max_width.is_some_and(|limit| width_px > limit)
        {
            continue;
        }
        let min_rows = min_total.div_ceil(columns).max(3).max(min_height_rows);
        let rows = match options.rows {
            Some(wanted) if (wanted as usize) >= min_rows => wanted as usize,
            Some(_) => continue,
            None => min_rows,
        };
        if rows > 90 || columns * rows > 928 {
            continue;
        }
        let height_px = final_height(rows) as f64;
        if options.min_height.is_some_and(|limit| height_px < limit)
            || options.max_height.is_some_and(|limit| height_px > limit)
        {
            continue;
        }
        let aspect = width_px / height_px;
        let diff = (aspect - target_aspect).abs();
        if best.is_none_or(|(best_diff, _, _)| diff < best_diff) {
            best = Some((diff, columns, rows));
        }
    }
    best.map(|(_, columns, rows)| (columns, rows))
}

fn encode_payload(message: &[u8], mode: isize, always_specify: bool) -> Option<Vec<u16>> {
    match mode {
        0 => encode_auto(message, always_specify),
        1 => {
            if !message.iter().all(|byte| byte.is_ascii_digit()) {
                return None;
            }
            let mut out = vec![902u16];
            encode_numeric_run(message, &mut out);
            (out.len() <= 925).then_some(out)
        }
        2 => {
            if !message.iter().all(|&byte| is_text_byte(byte)) {
                return None;
            }
            let mut out = Vec::new();
            if always_specify {
                out.push(900);
            }
            encode_text_run(message, &mut out);
            (out.len() <= 925).then_some(out)
        }
        3 => {
            let mut out = Vec::new();
            encode_byte_run(message, &mut out);
            (out.len() <= 925).then_some(out)
        }
        _ => None,
    }
}

fn encode_auto(message: &[u8], always_specify: bool) -> Option<Vec<u16>> {
    let mut out = Vec::new();
    let mut index = 0usize;
    let mut current_mode = 2usize;
    while index < message.len() {
        if out.len() > 925 {
            return None;
        }
        let digits = message[index..].iter().take_while(|byte| byte.is_ascii_digit()).count();
        if digits >= 13 {
            out.push(902);
            encode_numeric_run(&message[index..index + digits], &mut out);
            current_mode = 1;
            index += digits;
            continue;
        }
        let text_len = message[index..].iter().take_while(|&&byte| is_text_byte(byte)).count();
        if text_len >= 5 {
            if current_mode != 2 || (out.is_empty() && always_specify) {
                out.push(900);
            }
            encode_text_run(&message[index..index + text_len], &mut out);
            current_mode = 2;
            index += text_len;
            continue;
        }
        let mut byte_end = index + 1;
        while byte_end < message.len() {
            let next_digits = message[byte_end..]
                .iter()
                .take_while(|byte| byte.is_ascii_digit())
                .count();
            let next_text = message[byte_end..]
                .iter()
                .take_while(|&&byte| is_text_byte(byte))
                .count();
            if next_digits >= 13 || next_text >= 5 {
                break;
            }
            byte_end += 1;
        }
        let byte_slice = &message[index..byte_end];
        if byte_slice.len() == 1 && current_mode == 2 {
            if byte_slice[0].is_ascii_digit() {
                if out.is_empty() && always_specify {
                    out.push(900);
                }
                encode_text_run(byte_slice, &mut out);
            } else {
                out.push(913);
                out.push(u16::from(byte_slice[0]));
            }
        } else {
            encode_byte_run(byte_slice, &mut out);
            current_mode = 3;
        }
        index = byte_end;
    }
    (out.len() <= 925).then_some(out)
}

fn is_text_byte(byte: u8) -> bool {
    byte == b'\t' || byte == b'\n' || byte == b'\r' || (32..=126).contains(&byte)
}

fn encode_byte_run(bytes: &[u8], out: &mut Vec<u16>) {
    if bytes.is_empty() {
        return;
    }
    out.push(if bytes.len().is_multiple_of(6) { 924 } else { 901 });
    let mut offset = 0usize;
    while offset + 6 <= bytes.len() {
        let mut value = 0u64;
        for &byte in &bytes[offset..offset + 6] {
            value = (value << 8) | u64::from(byte);
        }
        let mut group = [0u16; 5];
        for slot in (0..5).rev() {
            group[slot] = (value % 900) as u16;
            value /= 900;
        }
        out.extend_from_slice(&group);
        offset += 6;
    }
    for &byte in &bytes[offset..] {
        out.push(u16::from(byte));
    }
}

fn encode_numeric_run(digits: &[u8], out: &mut Vec<u16>) {
    for chunk in digits.chunks(44) {
        let mut decimal = vec![1u32];
        for &byte in chunk {
            decimal.push(u32::from(byte - b'0'));
        }
        let mut codewords = Vec::new();
        while !decimal.is_empty() {
            let mut next_decimal = Vec::new();
            let mut remainder = 0u32;
            for digit in decimal {
                let value = remainder * 10 + digit;
                let quotient = value / 900;
                remainder = value % 900;
                if !next_decimal.is_empty() || quotient > 0 {
                    next_decimal.push(quotient);
                }
            }
            codewords.push(remainder as u16);
            decimal = next_decimal;
        }
        codewords.reverse();
        out.extend_from_slice(&codewords);
    }
}

fn encode_text_run(bytes: &[u8], out: &mut Vec<u16>) {
    let mut submode = TEXT_SUBMODE_ALPHA;
    let mut values = Vec::new();
    let mut index = 0usize;
    while index < bytes.len() {
        let byte = bytes[index];
        if let Some(code) = text_code(byte, submode) {
            values.push(code);
            index += 1;
            continue;
        }
        match submode {
            TEXT_SUBMODE_ALPHA => {
                if let Some(code) = text_code(byte, TEXT_SUBMODE_LOWER) {
                    values.push(27);
                    submode = TEXT_SUBMODE_LOWER;
                    values.push(code);
                } else if let Some(code) = text_code(byte, TEXT_SUBMODE_MIXED) {
                    values.push(28);
                    submode = TEXT_SUBMODE_MIXED;
                    values.push(code);
                } else if let Some(code) = text_code(byte, TEXT_SUBMODE_PUNCT) {
                    values.push(29);
                    values.push(code);
                }
                index += 1;
            }
            TEXT_SUBMODE_LOWER => {
                if let Some(code) = text_code(byte, TEXT_SUBMODE_ALPHA) {
                    values.push(27);
                    values.push(code);
                } else if let Some(code) = text_code(byte, TEXT_SUBMODE_MIXED) {
                    values.push(28);
                    submode = TEXT_SUBMODE_MIXED;
                    values.push(code);
                } else if let Some(code) = text_code(byte, TEXT_SUBMODE_PUNCT) {
                    values.push(29);
                    values.push(code);
                }
                index += 1;
            }
            TEXT_SUBMODE_MIXED => {
                if let Some(code) = text_code(byte, TEXT_SUBMODE_ALPHA) {
                    values.push(28);
                    submode = TEXT_SUBMODE_ALPHA;
                    values.push(code);
                    index += 1;
                } else if let Some(code) = text_code(byte, TEXT_SUBMODE_LOWER) {
                    values.push(27);
                    submode = TEXT_SUBMODE_LOWER;
                    values.push(code);
                    index += 1;
                } else if let Some(code) = text_code(byte, TEXT_SUBMODE_PUNCT) {
                    let next_is_punct = bytes
                        .get(index + 1)
                        .is_some_and(|&next| text_code(next, TEXT_SUBMODE_PUNCT).is_some());
                    if next_is_punct {
                        values.push(25);
                        submode = TEXT_SUBMODE_PUNCT;
                        values.push(code);
                    } else {
                        values.push(29);
                        values.push(code);
                    }
                    index += 1;
                } else {
                    index += 1;
                }
            }
            _ => {
                values.push(29);
                submode = TEXT_SUBMODE_ALPHA;
            }
        }
    }
    let mut offset = 0usize;
    while offset < values.len() {
        let high = values[offset];
        let low = values.get(offset + 1).copied().unwrap_or(29);
        out.push(high * 30 + low);
        offset += 2;
    }
}

fn text_code(byte: u8, submode: usize) -> Option<u16> {
    match submode {
        TEXT_SUBMODE_ALPHA => {
            if byte == b' ' {
                Some(26)
            } else if byte.is_ascii_uppercase() {
                Some(u16::from(byte - b'A'))
            } else {
                None
            }
        }
        TEXT_SUBMODE_LOWER => {
            if byte == b' ' {
                Some(26)
            } else if byte.is_ascii_lowercase() {
                Some(u16::from(byte - b'a'))
            } else {
                None
            }
        }
        TEXT_SUBMODE_MIXED => {
            if byte == b' ' {
                Some(26)
            } else {
                TEXT_MIXED.iter().position(|&item| item == byte).map(|i| i as u16)
            }
        }
        TEXT_SUBMODE_PUNCT => TEXT_PUNCT.iter().position(|&item| item == byte).map(|i| i as u16),
        _ => None,
    }
}

fn rs_pdf417(data_words: &[u16], ec_level: usize) -> Vec<u16> {
    let count = 1usize << (ec_level + 1);
    let mut generator = vec![1i32];
    let mut factor = 3i32;
    for _ in 0..count {
        let mut next = vec![0i32; generator.len() + 1];
        for (index, &coeff) in generator.iter().enumerate() {
            next[index] = (next[index] - coeff * factor).rem_euclid(929);
            next[index + 1] = (next[index + 1] + coeff).rem_euclid(929);
        }
        generator = next;
        factor = (factor * 3) % 929;
    }
    let mut remainder = vec![0i32; count];
    for &word in data_words {
        let term = (i32::from(word) + remainder[0]) % 929;
        remainder.rotate_left(1);
        remainder[count - 1] = 0;
        for index in 0..count {
            remainder[index] = (remainder[index] - term * generator[count - 1 - index]).rem_euclid(929);
        }
    }
    remainder
        .into_iter()
        .map(|value| (-value).rem_euclid(929) as u16)
        .collect()
}

fn render_pdf417_grid(
    codewords: &[u16],
    columns: usize,
    rows: usize,
    ec_level: usize,
    compact_style: bool,
) -> Option<(usize, usize, Vec<bool>)> {
    let symbol_width = if compact_style {
        17 * (columns + 2) + 1
    } else {
        17 * (columns + 4) + 1
    };
    let total_width = symbol_width + QUIET_ZONE * 2;
    let total_height = rows * ROW_SCALE + QUIET_ZONE * 2;
    let mut grid = vec![false; total_width * total_height];

    for row in 0..rows {
        let cluster = row % 3;
        let group = row / 3;
        let (left_word, right_word) = match cluster {
            0 => (30 * group + (rows - 1) / 3, 30 * group + (columns - 1)),
            1 => (30 * group + ec_level * 3 + (rows - 1) % 3, 30 * group + (rows - 1) / 3),
            _ => (30 * group + (columns - 1), 30 * group + ec_level * 3 + (rows - 1) % 3),
        };
        let mut line = Vec::with_capacity(symbol_width);
        push_pattern(&mut line, START_PATTERN, 17);
        push_pattern(&mut line, *PDF417_PATTERNS[cluster].get(left_word)?, 17);
        for column in 0..columns {
            let word = codewords[row * columns + column] as usize;
            push_pattern(&mut line, *PDF417_PATTERNS[cluster].get(word)?, 17);
        }
        if compact_style {
            line.push(true);
        } else {
            push_pattern(&mut line, *PDF417_PATTERNS[cluster].get(right_word)?, 17);
            push_pattern(&mut line, STOP_PATTERN, 18);
        }
        for repeat in 0..ROW_SCALE {
            let pixel_row = QUIET_ZONE + row * ROW_SCALE + repeat;
            let row_start = pixel_row * total_width + QUIET_ZONE;
            grid[row_start..row_start + symbol_width].copy_from_slice(&line);
        }
    }
    Some((total_width, total_height, grid))
}

fn push_pattern(line: &mut Vec<bool>, pattern: u32, width: usize) {
    for shift in (0..width).rev() {
        line.push(((pattern >> shift) & 1) != 0);
    }
}
