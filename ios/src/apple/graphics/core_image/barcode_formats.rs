//! Aztec, PDF417, and Code 128 barcode scanners plus `CIBarcodeDescriptor` class registration.
//!
//! Used by `super::barcodes`. Uses `super::barcodes::{BarcodeSymbology, DecodedBarcode}`,
//! `core_data::data`, `graphics::geometry::{Point, Rect}`, `shared::{counted, described, object}`,
//! and `apple_objects::runtime`.
//!
//! Main parts, in order: `CIBarcodeDescriptor` classes and `descriptor_for`, Aztec bullseye
//! detector, PDF417 row scanner, and Code 128 scanner.

use super::barcode_pdf417::{
    TEXT_MIXED, TEXT_PUNCT, TEXT_SUBMODE_ALPHA, TEXT_SUBMODE_LOWER, TEXT_SUBMODE_MIXED, TEXT_SUBMODE_PUNCT,
};
use super::barcode_pdf417_table::decode_pattern;
use super::barcodes::{BarcodeSymbology, DecodedBarcode};
use crate::apple::core_data::data;
use crate::apple::graphics::geometry::{Point, Rect};
use crate::apple::shared::counted;
use crate::apple::shared::described::{describe, Answer, Described, Kind, BARE};
use crate::apple::shared::object::methods;
use crate::apple_objects::runtime::{self, Id, Sel};

const DESCRIPTOR_CLASSES: &[Described] = &[
    Described {
        name: "CIBarcodeDescriptor",
        ..BARE
    },
    Described {
        name: "CIQRCodeDescriptor",
        parent: "CIBarcodeDescriptor",
        properties: &[
            ("errorCorrectedPayload", Kind::Copied),
            ("symbolVersion", Kind::Whole(1)),
            ("maskPattern", Kind::Whole(0)),
            ("errorCorrectionLevel", Kind::Whole(b'M' as isize)),
        ],
        of_class: &[(
            "descriptorWithPayload:symbolVersion:maskPattern:errorCorrectionLevel:",
            Answer::Make(&[
                "errorCorrectedPayload",
                "symbolVersion",
                "maskPattern",
                "errorCorrectionLevel",
            ]),
        )],
        of_object: &[(
            "initWithPayload:symbolVersion:maskPattern:errorCorrectionLevel:",
            Answer::Fill(&[
                "errorCorrectedPayload",
                "symbolVersion",
                "maskPattern",
                "errorCorrectionLevel",
            ]),
        )],
    },
    Described {
        name: "CIAztecCodeDescriptor",
        parent: "CIBarcodeDescriptor",
        properties: &[
            ("errorCorrectedPayload", Kind::Copied),
            ("isCompact", Kind::Flag(false)),
            ("layerCount", Kind::Whole(1)),
            ("dataCodewordCount", Kind::Whole(0)),
        ],
        of_class: &[(
            "descriptorWithPayload:isCompact:layerCount:dataCodewordCount:",
            Answer::Make(&["errorCorrectedPayload", "isCompact", "layerCount", "dataCodewordCount"]),
        )],
        of_object: &[(
            "initWithPayload:isCompact:layerCount:dataCodewordCount:",
            Answer::Fill(&["errorCorrectedPayload", "isCompact", "layerCount", "dataCodewordCount"]),
        )],
    },
    Described {
        name: "CIPDF417CodeDescriptor",
        parent: "CIBarcodeDescriptor",
        properties: &[
            ("errorCorrectedPayload", Kind::Copied),
            ("isCompact", Kind::Flag(false)),
            ("rowCount", Kind::Whole(3)),
            ("columnCount", Kind::Whole(1)),
        ],
        of_class: &[(
            "descriptorWithPayload:isCompact:rowCount:columnCount:",
            Answer::Make(&["errorCorrectedPayload", "isCompact", "rowCount", "columnCount"]),
        )],
        of_object: &[(
            "initWithPayload:isCompact:rowCount:columnCount:",
            Answer::Fill(&["errorCorrectedPayload", "isCompact", "rowCount", "columnCount"]),
        )],
    },
    Described {
        name: "CIDataMatrixCodeDescriptor",
        parent: "CIBarcodeDescriptor",
        properties: &[
            ("errorCorrectedPayload", Kind::Copied),
            ("rowCount", Kind::Whole(10)),
            ("columnCount", Kind::Whole(10)),
            ("eccVersion", Kind::Whole(200)),
        ],
        of_class: &[(
            "descriptorWithPayload:rowCount:columnCount:eccVersion:",
            Answer::Make(&["errorCorrectedPayload", "rowCount", "columnCount", "eccVersion"]),
        )],
        of_object: &[(
            "initWithPayload:rowCount:columnCount:eccVersion:",
            Answer::Fill(&["errorCorrectedPayload", "rowCount", "columnCount", "eccVersion"]),
        )],
    },
];

/// Registers `CIBarcodeDescriptor` and its four concrete subclasses.
pub(super) fn register_descriptors() {
    describe(DESCRIPTOR_CLASSES);
    let base = runtime::class_named("CIBarcodeDescriptor");
    methods(base, &[("supportsSecureCoding", supports_secure_coding as usize)]);
}

/// Builds a `CIBarcodeDescriptor` Objective-C object from a `DecodedBarcode`.
pub(super) fn descriptor_for(barcode: &DecodedBarcode) -> Id {
    let payload_data = counted::autorelease(data::make(&barcode.payload));
    match barcode.symbology {
        BarcodeSymbology::Qr => runtime::send(
            runtime::class_named("CIQRCodeDescriptor"),
            "descriptorWithPayload:symbolVersion:maskPattern:errorCorrectionLevel:",
            &[
                payload_data,
                barcode.version as usize,
                barcode.mask_pattern as usize,
                barcode.correction_level as usize,
            ],
        ),
        BarcodeSymbology::Aztec => runtime::send(
            runtime::class_named("CIAztecCodeDescriptor"),
            "descriptorWithPayload:isCompact:layerCount:dataCodewordCount:",
            &[
                payload_data,
                usize::from(barcode.is_compact),
                barcode.version as usize,
                barcode.columns as usize,
            ],
        ),
        BarcodeSymbology::Pdf417 => runtime::send(
            runtime::class_named("CIPDF417CodeDescriptor"),
            "descriptorWithPayload:isCompact:rowCount:columnCount:",
            &[
                payload_data,
                usize::from(barcode.is_compact),
                barcode.rows as usize,
                barcode.columns as usize,
            ],
        ),
        BarcodeSymbology::DataMatrix => runtime::send(
            runtime::class_named("CIDataMatrixCodeDescriptor"),
            "descriptorWithPayload:rowCount:columnCount:eccVersion:",
            &[payload_data, barcode.rows as usize, barcode.columns as usize, 200usize],
        ),
        _ => 0,
    }
}

extern "C" fn supports_secure_coding(_: Id, _: Sel) -> bool {
    true
}

// ----- Aztec, PDF417, and Code 128 scanners -----

pub(super) fn detect_aztec(binary: &[bool], width: usize, height: usize) -> Option<DecodedBarcode> {
    super::barcode_aztec_decode::decode_aztec_matrix(binary, width, height)
}

pub(super) fn detect_pdf417(binary: &[bool], width: usize, height: usize) -> Option<DecodedBarcode> {
    let mut matched_rows: Vec<(usize, usize, f64)> = Vec::new();
    for y in 0..height {
        if let Some((start_x, unit)) = find_pdf417_start(binary, width, y) {
            matched_rows.push((y, start_x, unit));
        }
    }
    if matched_rows.len() < 3 {
        return None;
    }
    let first_y = matched_rows.first()?.0;
    let last_y = matched_rows.last()?.0;
    let start_x = matched_rows[0].1;
    let unit = matched_rows[0].2;

    let mut logical_rows: Vec<(usize, u16, Vec<u16>)> = Vec::new();
    let mut row_cursor = 0usize;
    while row_cursor < matched_rows.len() {
        let sample_y = matched_rows[row_cursor].0;
        let left_pattern = sample_pdf417_word(binary, width, sample_y, start_x as f64 + 17.0 * unit, unit)?;
        let (cluster, left_word) =
            (0..3).find_map(|candidate| decode_pattern(candidate, left_pattern).map(|word| (candidate, word)))?;
        let mut words = Vec::new();
        let mut word_index = 2usize;
        while (start_x as f64 + (word_index as f64 + 1.0) * 17.0 * unit) <= width as f64 {
            let Some(pattern) = sample_pdf417_word(
                binary,
                width,
                sample_y,
                start_x as f64 + word_index as f64 * 17.0 * unit,
                unit,
            ) else {
                break;
            };
            if let Some(word) = decode_pattern(cluster, pattern) {
                words.push(word);
                word_index += 1;
            } else {
                break;
            }
        }
        let mut end_cursor = row_cursor + 1;
        while end_cursor < matched_rows.len() {
            let next_y = matched_rows[end_cursor].0;
            let next_left = sample_pdf417_word(binary, width, next_y, start_x as f64 + 17.0 * unit, unit);
            if next_left == Some(left_pattern) {
                end_cursor += 1;
            } else {
                break;
            }
        }
        if !words.is_empty() {
            logical_rows.push((cluster, left_word, words));
        }
        row_cursor = end_cursor;
    }
    if logical_rows.len() < 3 {
        return None;
    }
    let has_right = logical_rows[0].2.len() >= 2;
    let columns = if has_right {
        logical_rows[0].2.len() - 1
    } else {
        logical_rows[0].2.len()
    };
    let mut all_words = Vec::new();
    for (_, _, row_words) in &logical_rows {
        if row_words.len() < columns {
            return None;
        }
        all_words.extend_from_slice(&row_words[..columns]);
    }
    let data_length = (*all_words.first()? as usize).min(all_words.len());
    if data_length < 2 {
        return None;
    }
    let decoded_bytes = decode_pdf417_codewords(&all_words[1..data_length]);
    let message = String::from_utf8(decoded_bytes).ok()?;
    let payload: Vec<u8> = all_words[..data_length]
        .iter()
        .flat_map(|word| word.to_be_bytes())
        .collect();
    let total_width = ((columns + 4) * 17 + 1) as f64 * unit;
    let total_height = (last_y - first_y + 1) as f64;
    let bounds = Rect::new(
        start_x as f64,
        (height - 1 - last_y) as f64,
        total_width.min((width - start_x) as f64),
        total_height,
    );
    let left = bounds.origin.x;
    let bottom = bounds.origin.y;
    let right = left + bounds.size.width;
    let top = bottom + bounds.size.height;
    Some(DecodedBarcode {
        symbology: BarcodeSymbology::Pdf417,
        message,
        payload,
        bounds,
        top_left: Point { x: left, y: top },
        top_right: Point { x: right, y: top },
        bottom_right: Point { x: right, y: bottom },
        bottom_left: Point { x: left, y: bottom },
        version: 1,
        mask_pattern: 0,
        correction_level: 0,
        is_compact: !has_right,
        is_inverted: false,
        rows: logical_rows.len() as isize,
        columns: columns as isize,
    })
}

fn find_pdf417_start(binary: &[bool], width: usize, y: usize) -> Option<(usize, f64)> {
    let mut runs = Vec::new();
    let mut current = binary[y * width];
    let mut length = 1usize;
    for x in 1..width {
        let dark = binary[y * width + x];
        if dark == current {
            length += 1;
        } else {
            runs.push((current, length));
            current = dark;
            length = 1;
        }
    }
    runs.push((current, length));
    let expected = [8.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 3.0];
    let mut offset = 0usize;
    for index in 0..runs.len().saturating_sub(7) {
        if runs[index].0 {
            let total: usize = runs[index..index + 8].iter().map(|entry| entry.1).sum();
            let unit = total as f64 / 17.0;
            if unit >= 0.9 {
                let ok = runs[index..index + 8]
                    .iter()
                    .zip(expected)
                    .all(|(&(_, run_len), wanted)| (run_len as f64 / unit - wanted).abs() < 0.55);
                if ok {
                    return Some((offset, unit));
                }
            }
        }
        offset += runs[index].1;
    }
    None
}

fn sample_pdf417_word(binary: &[bool], width: usize, y: usize, start_x: f64, unit: f64) -> Option<u32> {
    let mut bits = 0u32;
    for step in 0..17 {
        let sample_x = (start_x + (step as f64 + 0.5) * unit).floor() as usize;
        if sample_x >= width {
            return None;
        }
        bits = (bits << 1) | u32::from(binary[y * width + sample_x]);
    }
    Some(bits)
}

fn decode_pdf417_codewords(codewords: &[u16]) -> Vec<u8> {
    let mut output = Vec::new();
    let mut index = 0usize;
    let mut mode = 900u16;
    while index < codewords.len() {
        let word = codewords[index];
        if word == 900 || word == 901 || word == 902 || word == 924 {
            mode = word;
            index += 1;
            continue;
        }
        if word == 913 {
            if let Some(&byte_word) = codewords.get(index + 1) {
                output.push(byte_word as u8);
            }
            index += 2;
            continue;
        }
        match mode {
            901 | 924 => {
                let start = index;
                while index < codewords.len() && codewords[index] < 900 {
                    index += 1;
                }
                let run = &codewords[start..index];
                let full_groups = if mode == 924 || run.len() >= 6 {
                    run.len() / 5
                } else {
                    0
                };
                let mut offset = 0usize;
                for _ in 0..full_groups {
                    let mut value = 0u64;
                    for &part in &run[offset..offset + 5] {
                        value = value * 900 + u64::from(part);
                    }
                    let bytes = value.to_be_bytes();
                    output.extend_from_slice(&bytes[2..8]);
                    offset += 5;
                }
                for &part in &run[offset..] {
                    output.push(part as u8);
                }
            }
            902 => {
                let start = index;
                while index < codewords.len() && codewords[index] < 900 {
                    index += 1;
                }
                decode_numeric_words(&codewords[start..index], &mut output);
            }
            _ => {
                let start = index;
                while index < codewords.len() && codewords[index] < 900 {
                    index += 1;
                }
                decode_text_words(&codewords[start..index], &mut output);
            }
        }
    }
    output
}

fn decode_numeric_words(words: &[u16], output: &mut Vec<u8>) {
    for chunk in words.chunks(15) {
        let mut digits = vec![0u32];
        for &word in chunk {
            let mut carry = u32::from(word);
            for digit in digits.iter_mut().rev() {
                let value = *digit * 900 + carry;
                *digit = value % 10;
                carry = value / 10;
            }
            while carry > 0 {
                digits.insert(0, carry % 10);
                carry /= 10;
            }
        }
        for &digit in digits.iter().skip(1) {
            output.push(b'0' + digit as u8);
        }
    }
}

fn decode_text_words(words: &[u16], output: &mut Vec<u8>) {
    let mut submode = TEXT_SUBMODE_ALPHA;
    let mut shift_mode: Option<usize> = None;
    for &word in words {
        for value in [word / 30, word % 30] {
            let active = shift_mode.take().unwrap_or(submode);
            match active {
                TEXT_SUBMODE_ALPHA => match value {
                    0..=25 => output.push(b'A' + value as u8),
                    26 => output.push(b' '),
                    27 => submode = TEXT_SUBMODE_LOWER,
                    28 => submode = TEXT_SUBMODE_MIXED,
                    29 => shift_mode = Some(TEXT_SUBMODE_PUNCT),
                    _ => {}
                },
                TEXT_SUBMODE_LOWER => match value {
                    0..=25 => output.push(b'a' + value as u8),
                    26 => output.push(b' '),
                    27 => shift_mode = Some(TEXT_SUBMODE_ALPHA),
                    28 => submode = TEXT_SUBMODE_MIXED,
                    29 => shift_mode = Some(TEXT_SUBMODE_PUNCT),
                    _ => {}
                },
                TEXT_SUBMODE_MIXED => match value {
                    0..=24 => output.push(TEXT_MIXED[value as usize]),
                    25 => submode = TEXT_SUBMODE_PUNCT,
                    26 => output.push(b' '),
                    27 => submode = TEXT_SUBMODE_LOWER,
                    28 => submode = TEXT_SUBMODE_ALPHA,
                    29 => shift_mode = Some(TEXT_SUBMODE_PUNCT),
                    _ => {}
                },
                TEXT_SUBMODE_PUNCT => match value {
                    0..=28 => output.push(TEXT_PUNCT[value as usize]),
                    29 => submode = TEXT_SUBMODE_ALPHA,
                    _ => {}
                },
                _ => {}
            }
        }
    }
}

pub(super) fn detect_code128(binary: &[bool], width: usize, height: usize) -> Option<DecodedBarcode> {
    super::barcode_linear::decode_code128_matrix(binary, width, height)
}

pub(super) fn bounds_of_corners(corners: &[Point; 4]) -> Rect {
    let min_x = corners.iter().map(|point| point.x).fold(f64::MAX, f64::min);
    let max_x = corners.iter().map(|point| point.x).fold(f64::MIN, f64::max);
    let min_y = corners.iter().map(|point| point.y).fold(f64::MAX, f64::min);
    let max_y = corners.iter().map(|point| point.y).fold(f64::MIN, f64::max);
    Rect::new(min_x, min_y, (max_x - min_x).max(0.0), (max_y - min_y).max(0.0))
}

pub(super) struct BitReader<'a> {
    bytes: &'a [u8],
    bit_offset: usize,
}

impl<'a> BitReader<'a> {
    pub(super) fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, bit_offset: 0 }
    }

    pub(super) fn remaining(&self) -> usize {
        self.bytes.len().saturating_mul(8).saturating_sub(self.bit_offset)
    }

    pub(super) fn read(&mut self, count: usize) -> Option<u32> {
        if count > self.remaining() || count > 32 {
            return None;
        }
        let mut value = 0u32;
        for _ in 0..count {
            let byte = self.bytes[self.bit_offset / 8];
            let shift = 7 - (self.bit_offset % 8);
            value = (value << 1) | u32::from((byte >> shift) & 1);
            self.bit_offset += 1;
        }
        Some(value)
    }
}
