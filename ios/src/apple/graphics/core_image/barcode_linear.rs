//! ISO/IEC 15417 Code 128 encoder/decoder and Core Image barcode generator filter dispatcher.
//!
//! Used by `super::more_filters` for `CIQRCodeGenerator`, `CIAztecCodeGenerator`,
//! `CIPDF417BarcodeGenerator`, `CICode128BarcodeGenerator`, and `CIBarcodeGenerator`, and by
//! `super::barcode_formats` for Code 128 decoding.
//!
//! Uses `super::{barcode_aztec, barcode_datamatrix, barcode_pdf417, barcode_qr, barcodes,
//! filter_list, recipe}`, `core_data::{collections, data}`, `graphics::{drawing, geometry}`,
//! and `apple_objects::runtime`.
//!
//! Main parts, in order: Code 128 pattern table, `build_barcode_filter`, Code 128 encoder and
//! decoder, and `CIBarcodeGenerator` descriptor dispatcher.

use std::sync::Arc;

use super::barcode_aztec::{encode_aztec, render_aztec_descriptor};
use super::barcode_datamatrix::render_datamatrix_descriptor;
use super::barcode_pdf417::{encode_pdf417, render_pdf417_descriptor, validate_options, Pdf417Options};
use super::barcode_qr::{encode_qr, render_qr_descriptor};
use super::barcodes::{BarcodeSymbology, DecodedBarcode};
use super::filter_list::Inputs;
use super::recipe::Recipe;
use crate::apple::core_data::{collections, data};
use crate::apple::graphics::drawing::{Bitmap, Space, PREMULTIPLIED_LAST};
use crate::apple::graphics::geometry::{Point, Rect};
use crate::apple_objects::runtime::{self, Id};

const CODE128_STOP: u16 = 0b1100011101011;
const QR_MAX_INPUT_BYTES: usize = 7089;
const AZTEC_MAX_INPUT_BYTES: usize = 3832;
const PDF417_MAX_INPUT_BYTES: usize = 2710;
const CODE128_MAX_INPUT_BYTES: usize = 65_536;
const DESCRIPTOR_MAX_PAYLOAD_BYTES: usize = 8192;

/// All 106 ISO/IEC 15417 11-bit Code 128 symbol patterns (`0..=105`).
pub(super) const CODE128_PATTERNS: [u16; 106] = [
    0x6CC, 0x66C, 0x666, 0x498, 0x48C, 0x44C, 0x4C8, 0x4C4, 0x464, 0x648, 0x644, 0x624, 0x59C, 0x4DC, 0x4CE, 0x5CC,
    0x4EC, 0x4E6, 0x672, 0x65C, 0x64E, 0x6E4, 0x674, 0x76E, 0x74C, 0x72C, 0x726, 0x764, 0x734, 0x732, 0x6D8, 0x6C6,
    0x636, 0x518, 0x458, 0x446, 0x588, 0x468, 0x462, 0x688, 0x628, 0x622, 0x5B8, 0x58E, 0x46E, 0x5D8, 0x5C6, 0x476,
    0x776, 0x68E, 0x62E, 0x6E8, 0x6E2, 0x6EE, 0x758, 0x746, 0x716, 0x768, 0x762, 0x71A, 0x77A, 0x642, 0x78A, 0x530,
    0x50C, 0x4B0, 0x486, 0x42C, 0x426, 0x590, 0x584, 0x4D0, 0x4C2, 0x434, 0x432, 0x612, 0x650, 0x7BA, 0x614, 0x47A,
    0x53C, 0x4BC, 0x49E, 0x5E4, 0x4F4, 0x4F2, 0x7A4, 0x794, 0x792, 0x6DE, 0x6F6, 0x7B6, 0x578, 0x51E, 0x45E, 0x5E8,
    0x5E2, 0x7A8, 0x7A2, 0x5DE, 0x5EE, 0x75E, 0x7AE, 0x684, 0x690, 0x69C,
];

fn truncate_to_isize(value: f64) -> Option<isize> {
    if !value.is_finite() {
        return None;
    }
    Some(value.trunc() as isize)
}

/// Dispatches the five Core Image barcode generator filters and returns a `Recipe::Bitmap`.
pub(super) fn build_barcode_filter(name: &str, inputs: &dyn Inputs) -> Option<Arc<Recipe>> {
    let matrix = match name {
        "CIQRCodeGenerator" => {
            let level = inputs.text("inputCorrectionLevel").unwrap_or_else(|| "M".to_string());
            if !matches!(level.trim().to_ascii_uppercase().as_str(), "L" | "M" | "Q" | "H") {
                return None;
            }
            let message = inputs.optional_data_bounded("inputMessage", QR_MAX_INPUT_BYTES)?;
            encode_qr(&message, &level)?
        }
        "CIAztecCodeGenerator" => {
            let level = inputs.optional_number("inputCorrectionLevel").unwrap_or(23.0);
            if !level.is_finite() || !(5.0..=95.0).contains(&level) {
                collections::raise_named(
                    "CIAztecCodeGenerator",
                    "CIAztecCodeGenerator: inputCorrectionLevel must be between 5 and 95".to_string(),
                );
                return None;
            }
            let layers = match inputs.optional_number("inputLayers") {
                Some(raw) => {
                    let truncated = truncate_to_isize(raw);
                    if !truncated.is_some_and(|value| (1..=32).contains(&value)) {
                        collections::raise_named(
                            "CIAztecCodeGenerator",
                            "CIAztecCodeGenerator: inputLayers must be between 1 and 32".to_string(),
                        );
                        return None;
                    }
                    truncated
                }
                None => None,
            };
            let compact = inputs.optional_number("inputCompactStyle").map(|value| value != 0.0);
            let message = inputs.optional_data_bounded("inputMessage", AZTEC_MAX_INPUT_BYTES)?;
            encode_aztec(&message, level, layers, compact)?
        }
        "CIPDF417BarcodeGenerator" => {
            let options = Pdf417Options {
                min_width: inputs.optional_number("inputMinWidth"),
                max_width: inputs.optional_number("inputMaxWidth"),
                min_height: inputs.optional_number("inputMinHeight"),
                max_height: inputs.optional_number("inputMaxHeight"),
                data_columns: match inputs.optional_number("inputDataColumns") {
                    Some(raw) => Some(truncate_to_isize(raw)?),
                    None => None,
                },
                rows: match inputs.optional_number("inputRows") {
                    Some(raw) => Some(truncate_to_isize(raw)?),
                    None => None,
                },
                preferred_aspect_ratio: inputs.optional_number("inputPreferredAspectRatio"),
                compaction_mode: match inputs.optional_number("inputCompactionMode") {
                    Some(raw) => Some(truncate_to_isize(raw)?),
                    None => None,
                },
                compact_style: inputs
                    .optional_number("inputCompactStyle")
                    .is_some_and(|value| value != 0.0),
                correction_level: match inputs.optional_number("inputCorrectionLevel") {
                    Some(raw) => Some(truncate_to_isize(raw)?),
                    None => None,
                },
                always_specify_compaction: inputs
                    .optional_number("inputAlwaysSpecifyCompaction")
                    .is_some_and(|value| value != 0.0),
            };
            if !validate_options(options) {
                return None;
            }
            let message = inputs.optional_data_bounded("inputMessage", PDF417_MAX_INPUT_BYTES)?;
            encode_pdf417(&message, options)?
        }
        "CICode128BarcodeGenerator" => {
            let quiet = inputs.optional_number("inputQuietSpace").unwrap_or(10.0);
            let height = inputs.optional_number("inputBarcodeHeight").unwrap_or(32.0);
            if !quiet.is_finite() || !height.is_finite() {
                return None;
            }
            let message = inputs.optional_data_bounded("inputMessage", CODE128_MAX_INPUT_BYTES)?;
            encode_code128(&message, quiet, height)?
        }
        "CIBarcodeGenerator" => {
            let descriptor = inputs.object("inputBarcodeDescriptor");
            render_descriptor(descriptor)?
        }
        _ => return None,
    };
    Some(Arc::new(Recipe::Bitmap(Arc::new(matrix_to_bitmap(
        matrix.0, matrix.1, &matrix.2,
    )))))
}

/// Converts a top-down dark-module matrix into a black-on-white RGBA `Bitmap`.
fn matrix_to_bitmap(width: usize, height: usize, dark: &[bool]) -> Bitmap {
    let mut pixels = Vec::with_capacity(width * height * 4);
    for &is_dark in &dark[..width * height] {
        let shade = if is_dark { 0u8 } else { 255u8 };
        pixels.extend_from_slice(&[shade, shade, shade, 255u8]);
    }
    Bitmap {
        width,
        height,
        bits_per_pixel: 32,
        bytes_per_row: width * 4,
        info: PREMULTIPLIED_LAST,
        space: Space::Rgb,
        data: pixels,
    }
}

/// Encodes ASCII `message` into Code 128 with `quiet_space` on all four sides and `barcode_height`.
fn encode_code128(message: &[u8], quiet_space: f64, barcode_height: f64) -> Option<(usize, usize, Vec<bool>)> {
    if message.is_empty() || message.len() > CODE128_MAX_INPUT_BYTES || !message.iter().all(|byte| byte.is_ascii()) {
        return None;
    }
    if !quiet_space.is_finite() || !barcode_height.is_finite() {
        return None;
    }
    let quiet = quiet_space.clamp(0.0, 100.0).round() as usize;
    let bar_height = barcode_height.clamp(1.0, 500.0).round() as usize;

    let codes = build_code128_codes(message);
    let mut checksum = (codes[0] as usize) % 103;
    for (position, &code) in codes.iter().enumerate().skip(1) {
        checksum = (checksum + position * code as usize) % 103;
    }
    let mut row_bits = Vec::with_capacity((codes.len() + 1) * 11 + 13);
    for &code in codes.iter().chain(std::iter::once(&(checksum as u8))) {
        let pattern = CODE128_PATTERNS[code as usize];
        for shift in (0..11).rev() {
            row_bits.push(((pattern >> shift) & 1) != 0);
        }
    }
    for shift in (0..13).rev() {
        row_bits.push(((CODE128_STOP >> shift) & 1) != 0);
    }

    let total_width = row_bits.len() + quiet * 2;
    let total_height = bar_height + quiet * 2;
    let mut grid = vec![false; total_width * total_height];
    for row in quiet..quiet + bar_height {
        let start = row * total_width + quiet;
        grid[start..start + row_bits.len()].copy_from_slice(&row_bits);
    }
    Some((total_width, total_height, grid))
}

fn build_code128_codes(message: &[u8]) -> Vec<u8> {
    let leading_digits = message.iter().take_while(|byte| byte.is_ascii_digit()).count();
    let mut codes = Vec::new();
    let mut index = 0usize;
    let mut active_set: u8;

    if leading_digits >= 4
        || (leading_digits >= 2 && leading_digits == message.len() && leading_digits.is_multiple_of(2))
    {
        codes.push(105);
        active_set = b'C';
    } else if message.first().is_some_and(|&byte| byte < 32) {
        codes.push(103);
        active_set = b'A';
    } else {
        codes.push(104);
        active_set = b'B';
    }

    while index < message.len() {
        if active_set == b'C' {
            if index + 1 < message.len() && message[index].is_ascii_digit() && message[index + 1].is_ascii_digit() {
                let pair = (message[index] - b'0') * 10 + (message[index + 1] - b'0');
                codes.push(pair);
                index += 2;
                continue;
            }
            if message[index] < 32 {
                codes.push(101);
                active_set = b'A';
            } else {
                codes.push(100);
                active_set = b'B';
            }
        }
        let digit_run = message[index..].iter().take_while(|byte| byte.is_ascii_digit()).count();
        if digit_run >= 6 || (digit_run >= 4 && index + digit_run == message.len()) {
            if !digit_run.is_multiple_of(2) {
                codes.push(message[index] - 32);
                index += 1;
            }
            codes.push(99);
            active_set = b'C';
            continue;
        }
        let byte = message[index];
        if active_set == b'A' {
            if byte < 32 {
                codes.push(byte + 64);
            } else if byte <= 95 {
                codes.push(byte - 32);
            } else {
                codes.push(100);
                active_set = b'B';
                codes.push(byte - 32);
            }
        } else if (32..=127).contains(&byte) {
            codes.push(byte - 32);
        } else {
            codes.push(101);
            active_set = b'A';
            codes.push(byte + 64);
        }
        index += 1;
    }
    codes
}

/// Detects and decodes a Code 128 barcode from a binarized image.
pub(super) fn decode_code128_matrix(binary: &[bool], width: usize, height: usize) -> Option<DecodedBarcode> {
    let mid_y = height / 2;
    let mut runs = Vec::new();
    let mut current = binary[mid_y * width];
    let mut length = 1usize;
    for x in 1..width {
        let dark = binary[mid_y * width + x];
        if dark == current {
            length += 1;
        } else {
            runs.push((current, length));
            current = dark;
            length = 1;
        }
    }
    runs.push((current, length));

    let mut start_x = 0usize;
    let mut found: Option<(usize, f64, u8)> = None;
    for index in 0..runs.len().saturating_sub(5) {
        if runs[index].0 {
            let total: usize = runs[index..index + 6].iter().map(|entry| entry.1).sum();
            let unit = total as f64 / 11.0;
            if unit >= 0.9 {
                let pattern = sample_bits(binary, width, mid_y, start_x as f64, unit, 11);
                if let Some(bits) = pattern {
                    if bits == CODE128_PATTERNS[103] || bits == CODE128_PATTERNS[104] || bits == CODE128_PATTERNS[105] {
                        let start_code = if bits == CODE128_PATTERNS[103] {
                            103
                        } else if bits == CODE128_PATTERNS[104] {
                            104
                        } else {
                            105
                        };
                        found = Some((start_x, unit, start_code));
                        break;
                    }
                }
            }
        }
        start_x += runs[index].1;
    }
    let (origin_x, unit, start_code) = found?;
    let mut codes = vec![start_code];
    let mut cursor = origin_x as f64 + 11.0 * unit;
    let mut saw_stop = false;
    while cursor + 11.0 * unit <= width as f64 {
        if cursor + 13.0 * unit <= width as f64
            && sample_bits(binary, width, mid_y, cursor, unit, 13) == Some(CODE128_STOP)
        {
            cursor += 13.0 * unit;
            saw_stop = true;
            break;
        }
        let bits = sample_bits(binary, width, mid_y, cursor, unit, 11)?;
        let code = CODE128_PATTERNS.iter().position(|&entry| entry == bits)? as u8;
        codes.push(code);
        cursor += 11.0 * unit;
    }
    if !saw_stop || codes.len() < 2 {
        return None;
    }
    let check_code = codes.pop()?;
    let mut expected = (codes[0] as usize) % 103;
    for (position, &code) in codes.iter().enumerate().skip(1) {
        expected = (expected + position * code as usize) % 103;
    }
    if expected != check_code as usize {
        return None;
    }
    let mut active_set = match codes[0] {
        103 => b'A',
        104 => b'B',
        _ => b'C',
    };
    let mut bytes = Vec::new();
    let mut shift_next = false;
    for &code in &codes[1..] {
        let current_set = if shift_next {
            shift_next = false;
            if active_set == b'A' {
                b'B'
            } else {
                b'A'
            }
        } else {
            active_set
        };
        match code {
            98 if current_set != b'C' => shift_next = true,
            99 if current_set != b'C' => active_set = b'C',
            100 if current_set != b'B' => active_set = b'B',
            101 if current_set != b'A' => active_set = b'A',
            _ if current_set == b'C' && code < 100 => {
                bytes.push(b'0' + code / 10);
                bytes.push(b'0' + code % 10);
            }
            _ if current_set == b'A' && code < 96 => {
                bytes.push(if code < 64 { code + 32 } else { code - 64 });
            }
            _ if current_set == b'B' && code < 96 => {
                bytes.push(code + 32);
            }
            _ => {}
        }
    }
    let message = String::from_utf8(bytes.clone()).ok()?;
    let bounds = Rect::new(
        origin_x as f64,
        0.0,
        (cursor - origin_x as f64).min((width - origin_x) as f64),
        height as f64,
    );
    let left = bounds.origin.x;
    let right = left + bounds.size.width;
    Some(DecodedBarcode {
        symbology: BarcodeSymbology::Code128,
        message,
        payload: bytes,
        bounds,
        top_left: Point {
            x: left,
            y: height as f64,
        },
        top_right: Point {
            x: right,
            y: height as f64,
        },
        bottom_right: Point { x: right, y: 0.0 },
        bottom_left: Point { x: left, y: 0.0 },
        version: 1,
        mask_pattern: 0,
        correction_level: 0,
        is_compact: false,
        is_inverted: false,
        rows: 1,
        columns: codes.len() as isize,
    })
}

fn sample_bits(binary: &[bool], width: usize, y: usize, start_x: f64, unit: f64, count: usize) -> Option<u16> {
    let mut bits = 0u16;
    for step in 0..count {
        let sample_x = (start_x + (step as f64 + 0.5) * unit).floor() as usize;
        if sample_x >= width {
            return None;
        }
        bits = (bits << 1) | u16::from(binary[y * width + sample_x]);
    }
    Some(bits)
}

/// Renders any `CIBarcodeDescriptor` subclass for `CIBarcodeGenerator`.
fn render_descriptor(descriptor: Id) -> Option<(usize, usize, Vec<bool>)> {
    if descriptor == 0 {
        return None;
    }
    let payload_id = runtime::send(descriptor, "errorCorrectedPayload", &[]);
    if payload_id == 0 || !data::is_data(payload_id) {
        return None;
    }
    if runtime::send(payload_id, "length", &[]) > DESCRIPTOR_MAX_PAYLOAD_BYTES {
        return None;
    }
    let payload = data::bytes(payload_id);

    if runtime::is_kind_of(descriptor, runtime::class_named("CIQRCodeDescriptor")) {
        let version = runtime::send(descriptor, "symbolVersion", &[]) as isize;
        let mask_pattern = runtime::send(descriptor, "maskPattern", &[]) as u8;
        let level = runtime::send(descriptor, "errorCorrectionLevel", &[]) as isize;
        return render_qr_descriptor(&payload, version, mask_pattern, level);
    }
    if runtime::is_kind_of(descriptor, runtime::class_named("CIAztecCodeDescriptor")) {
        let compact = runtime::send(descriptor, "isCompact", &[]) != 0;
        let layers = runtime::send(descriptor, "layerCount", &[]) as isize;
        let data_words = runtime::send(descriptor, "dataCodewordCount", &[]) as isize;
        return render_aztec_descriptor(&payload, compact, layers, data_words);
    }
    if runtime::is_kind_of(descriptor, runtime::class_named("CIPDF417CodeDescriptor")) {
        let compact = runtime::send(descriptor, "isCompact", &[]) != 0;
        let rows = runtime::send(descriptor, "rowCount", &[]) as isize;
        let columns = runtime::send(descriptor, "columnCount", &[]) as isize;
        return render_pdf417_descriptor(&payload, compact, rows, columns);
    }
    if runtime::is_kind_of(descriptor, runtime::class_named("CIDataMatrixCodeDescriptor")) {
        let rows = runtime::send(descriptor, "rowCount", &[]) as isize;
        let columns = runtime::send(descriptor, "columnCount", &[]) as isize;
        let ecc_version = runtime::send(descriptor, "eccVersion", &[]) as isize;
        return render_datamatrix_descriptor(&payload, rows, columns, ecc_version);
    }
    None
}
