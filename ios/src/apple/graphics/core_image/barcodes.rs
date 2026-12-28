//! Core Image `CIBarcodeDescriptor` hierarchy and pure-Rust QR, Aztec, PDF417, and Code 128 barcode decoders shared with Vision.
//!
//! Used by `super::{register, detector}` and `graphics::vision::algorithms`. Uses `super::counted_class`,
//! `core_data::data`, `graphics::geometry`, and `apple_objects::runtime`.
//!
//! Main parts, in order: `DecodedBarcode` types, `register` for barcode descriptors, QR code
//! detector and Reed-Solomon decoder, Aztec bullseye decoder, PDF417 bar-cluster decoder, and
//! Code 128 1D scanner.

use super::barcode_datamatrix_decode::detect_datamatrix_all;
use super::barcode_formats::{bounds_of_corners, BitReader};
use super::barcode_one_dimension::{scan_one_dimension, SymbologyMask};
use crate::apple::graphics::geometry::{Point, Rect};
use crate::apple_objects::runtime::Id;

pub(super) const ALPHANUMERIC_TABLE: &[u8] = b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ $%*+-./:";
pub(super) const QR_FORMAT_MASK: u32 = 0x5412;

/// Symbology recognized by the barcode scanner.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub(crate) enum BarcodeSymbology {
    Qr = 0,
    Aztec = 1,
    Pdf417 = 2,
    DataMatrix = 3,
    Code128 = 4,
    Ean13 = 5,
    Ean8 = 6,
    UpcE = 7,
    Code39 = 8,
    Code39Checksum = 9,
    Code39FullAscii = 10,
    Code39FullAsciiChecksum = 11,
    Code93 = 12,
    I2of5 = 13,
    I2of5Checksum = 14,
    Itf14 = 15,
    Codabar = 16,
    MsiPlessey = 17,
}

/// One decoded barcode with its image-space corners, payload text, and raw metadata.
#[derive(Clone, Debug)]
pub(crate) struct DecodedBarcode {
    pub(crate) symbology: BarcodeSymbology,
    pub(crate) message: String,
    pub(crate) payload: Vec<u8>,
    pub(crate) bounds: Rect,
    pub(crate) top_left: Point,
    pub(crate) top_right: Point,
    pub(crate) bottom_right: Point,
    pub(crate) bottom_left: Point,
    pub(crate) version: isize,
    pub(crate) mask_pattern: u8,
    pub(crate) correction_level: isize,
    pub(crate) is_compact: bool,
    pub(crate) is_inverted: bool,
    pub(crate) rows: isize,
    pub(crate) columns: isize,
}

/// Registers `CIBarcodeDescriptor` and its four concrete subclasses.
pub(super) fn register() {
    super::barcode_formats::register_descriptors();
}

/// Builds a `CIBarcodeDescriptor` Objective-C object from a `DecodedBarcode`.
pub(crate) fn descriptor_for(barcode: &DecodedBarcode) -> Id {
    super::barcode_formats::descriptor_for(barcode)
}

/// Scans a grayscale image (`width * height`, top-down, 0..=255) for all supported barcodes.
pub(crate) fn scan_barcodes(gray: &[u8], width: usize, height: usize, qr_only: bool) -> Vec<DecodedBarcode> {
    let mask = if qr_only {
        SymbologyMask::qr_only()
    } else {
        SymbologyMask::all()
    };
    scan_barcodes_with_mask(gray, width, height, mask)
}

/// Scans a grayscale image while restricting results to `allowed` Vision symbology names when given.
pub(crate) fn scan_barcodes_filtered(
    gray: &[u8],
    width: usize,
    height: usize,
    allowed: Option<&[String]>,
) -> Vec<DecodedBarcode> {
    let mask = match allowed {
        Some(names) => SymbologyMask::from_vision_names(names),
        None => SymbologyMask::all(),
    };
    scan_barcodes_with_mask(gray, width, height, mask)
}

/// A code found for another part of the program: Vision's name for its kind, its text and its corners
/// (top left, top right, bottom right, bottom left) in the picture's points.
pub struct ReadCode {
    pub kind: &'static str,
    pub text: String,
    pub corners: [Point; 4],
}

/// Reads the codes of these kinds (Vision's names) in a gray picture.
pub fn read_codes(gray: &[u8], width: usize, height: usize, kinds: &[&str]) -> Vec<ReadCode> {
    let kinds: Vec<String> = kinds.iter().map(|kind| (*kind).to_string()).collect();
    scan_barcodes_filtered(gray, width, height, Some(&kinds))
        .into_iter()
        .map(|found| ReadCode {
            kind: found.symbology.vision_name(),
            corners: [found.top_left, found.top_right, found.bottom_right, found.bottom_left],
            text: found.message,
        })
        .collect()
}

fn push_unique_barcode(results: &mut Vec<DecodedBarcode>, candidate: DecodedBarcode) {
    let duplicate = results.iter().any(|existing| {
        existing.symbology == candidate.symbology
            && existing.message == candidate.message
            && (existing.bounds.origin.x - candidate.bounds.origin.x).abs() < 24.0
            && (existing.bounds.origin.y - candidate.bounds.origin.y).abs() < 24.0
    });
    if !duplicate {
        results.push(candidate);
    }
}

fn scan_barcodes_with_mask(gray: &[u8], width: usize, height: usize, mask: SymbologyMask) -> Vec<DecodedBarcode> {
    if width < 10 || height < 2 || gray.len() < width * height {
        return Vec::new();
    }
    let mut results = Vec::new();
    let need_two_dimensional = mask.contains(BarcodeSymbology::Qr)
        || mask.contains(BarcodeSymbology::Aztec)
        || mask.contains(BarcodeSymbology::Pdf417)
        || mask.contains(BarcodeSymbology::DataMatrix);
    if need_two_dimensional && width >= 10 && height >= 10 {
        let binary = binarize(gray, width, height);
        let inverted: Vec<bool> = binary.iter().map(|&bit| !bit).collect();
        for (polarity_bits, is_inverted) in [(&binary, false), (&inverted, true)] {
            if mask.contains(BarcodeSymbology::Qr) {
                for found in detect_qr_all(polarity_bits, width, height, is_inverted) {
                    push_unique_barcode(&mut results, found);
                }
            }
            if mask.contains(BarcodeSymbology::Aztec) {
                if let Some(mut found) = super::barcode_formats::detect_aztec(polarity_bits, width, height) {
                    found.is_inverted = is_inverted;
                    push_unique_barcode(&mut results, found);
                }
            }
            if mask.contains(BarcodeSymbology::Pdf417) {
                if let Some(mut found) = super::barcode_formats::detect_pdf417(polarity_bits, width, height) {
                    found.is_inverted = is_inverted;
                    push_unique_barcode(&mut results, found);
                }
            }
            if mask.contains(BarcodeSymbology::DataMatrix) {
                for found in detect_datamatrix_all(polarity_bits, width, height, is_inverted) {
                    push_unique_barcode(&mut results, found);
                }
            }
        }
    }
    if mask.has_any_linear() {
        for found in scan_one_dimension(gray, width, height, mask) {
            push_unique_barcode(&mut results, found);
        }
        if mask.contains(BarcodeSymbology::Code128) && results.is_empty() && width >= 16 && height >= 4 {
            let binary = binarize(gray, width, height);
            if let Some(found) = super::barcode_formats::detect_code128(&binary, width, height) {
                push_unique_barcode(&mut results, found);
            }
        }
    }
    results
}

/// Adaptive threshold (Otsu global with local fallback) producing `true` for dark modules.
fn binarize(gray: &[u8], width: usize, height: usize) -> Vec<bool> {
    let mut histogram = [0usize; 256];
    for &byte in &gray[..width * height] {
        histogram[byte as usize] += 1;
    }
    let total = (width * height) as f64;
    let mut sum_all = 0.0;
    for (level, &count) in histogram.iter().enumerate() {
        sum_all += level as f64 * count as f64;
    }
    let mut sum_back = 0.0;
    let mut weight_back = 0.0;
    let mut best_variance = -1.0;
    let mut threshold = 128u8;
    for (level, &count) in histogram.iter().enumerate() {
        weight_back += count as f64;
        if weight_back == 0.0 {
            continue;
        }
        let weight_fore = total - weight_back;
        if weight_fore == 0.0 {
            break;
        }
        sum_back += level as f64 * count as f64;
        let mean_back = sum_back / weight_back;
        let mean_fore = (sum_all - sum_back) / weight_fore;
        let variance = weight_back * weight_fore * (mean_back - mean_fore).powi(2);
        if variance > best_variance {
            best_variance = variance;
            threshold = level as u8;
        }
    }
    gray[..width * height].iter().map(|&byte| byte <= threshold).collect()
}

// ----- QR Code detector & decoder -----

#[derive(Clone, Copy)]
struct FinderCenter {
    x: f64,
    y: f64,
    module_size: f64,
}

fn check_ratio_11311(counts: &[usize; 5]) -> bool {
    let total: usize = counts.iter().sum();
    if total < 7 {
        return false;
    }
    let module = total as f64 / 7.0;
    let tolerance = module * 0.55;
    (counts[0] as f64 - module).abs() <= tolerance
        && (counts[1] as f64 - module).abs() <= tolerance
        && (counts[2] as f64 - 3.0 * module).abs() <= 3.0 * tolerance
        && (counts[3] as f64 - module).abs() <= tolerance
        && (counts[4] as f64 - module).abs() <= tolerance
}

fn verify_vertical_finder(
    binary: &[bool],
    width: usize,
    height: usize,
    center_x: usize,
    start_y: usize,
) -> Option<f64> {
    let mut counts = [0usize; 5];
    let mut y = start_y as isize;
    while y >= 0 && binary[y as usize * width + center_x] {
        counts[2] += 1;
        y -= 1;
    }
    while y >= 0 && !binary[y as usize * width + center_x] {
        counts[1] += 1;
        y -= 1;
    }
    while y >= 0 && binary[y as usize * width + center_x] {
        counts[0] += 1;
        y -= 1;
    }
    let mut down = start_y + 1;
    while down < height && binary[down * width + center_x] {
        counts[2] += 1;
        down += 1;
    }
    while down < height && !binary[down * width + center_x] {
        counts[3] += 1;
        down += 1;
    }
    while down < height && binary[down * width + center_x] {
        counts[4] += 1;
        down += 1;
    }
    if !check_ratio_11311(&counts) {
        return None;
    }
    let end = down as f64;
    Some(end - counts[4] as f64 - counts[3] as f64 - counts[2] as f64 * 0.5)
}

fn find_qr_finders(binary: &[bool], width: usize, height: usize) -> Vec<FinderCenter> {
    let mut centers: Vec<(FinderCenter, usize)> = Vec::new();
    let step = (height / 120).max(1);
    for y in (0..height).step_by(step) {
        let mut counts = [0usize; 5];
        let mut state = 0usize;
        for x in 0..width {
            let dark = binary[y * width + x];
            if dark {
                if state % 2 == 1 {
                    state += 1;
                }
                counts[state] += 1;
            } else if state.is_multiple_of(2) {
                if state == 4 {
                    if check_ratio_11311(&counts) {
                        let total: usize = counts.iter().sum();
                        let center_x = x as f64 - counts[4] as f64 - counts[3] as f64 - counts[2] as f64 * 0.5;
                        let module = total as f64 / 7.0;
                        if let Some(center_y) = verify_vertical_finder(binary, width, height, center_x as usize, y) {
                            merge_finder(
                                &mut centers,
                                FinderCenter {
                                    x: center_x,
                                    y: center_y,
                                    module_size: module,
                                },
                            );
                        }
                    }
                    counts[0] = counts[2];
                    counts[1] = counts[3];
                    counts[2] = counts[4];
                    counts[3] = 1;
                    counts[4] = 0;
                    state = 3;
                } else {
                    state += 1;
                    counts[state] += 1;
                }
            } else {
                counts[state] += 1;
            }
        }
    }
    centers.sort_by(|left, right| right.1.cmp(&left.1));
    centers.into_iter().take(18).map(|(center, _)| center).collect()
}

fn merge_finder(list: &mut Vec<(FinderCenter, usize)>, candidate: FinderCenter) {
    for (existing, hits) in list.iter_mut() {
        let distance = (existing.x - candidate.x).hypot(existing.y - candidate.y);
        if distance < candidate.module_size * 2.5 {
            let total = *hits as f64 + 1.0;
            existing.x = (existing.x * *hits as f64 + candidate.x) / total;
            existing.y = (existing.y * *hits as f64 + candidate.y) / total;
            existing.module_size = (existing.module_size * *hits as f64 + candidate.module_size) / total;
            *hits += 1;
            return;
        }
    }
    list.push((candidate, 1));
}

fn detect_qr_all(binary: &[bool], width: usize, height: usize, is_inverted: bool) -> Vec<DecodedBarcode> {
    let finders = find_qr_finders(binary, width, height);
    if finders.len() < 3 {
        return Vec::new();
    }
    let mut found = Vec::new();
    let count = finders.len();
    for first in 0..count {
        for second in first + 1..count {
            for third in second + 1..count {
                let triplet = [finders[first], finders[second], finders[third]];
                let min_module = triplet[0]
                    .module_size
                    .min(triplet[1].module_size)
                    .min(triplet[2].module_size);
                let max_module = triplet[0]
                    .module_size
                    .max(triplet[1].module_size)
                    .max(triplet[2].module_size);
                if min_module <= 0.0 || max_module > min_module * 1.8 {
                    continue;
                }
                if let Some(decoded) = decode_qr_triplet(binary, width, height, triplet, is_inverted) {
                    push_unique_barcode(&mut found, decoded);
                }
            }
        }
    }
    found
}

fn decode_qr_triplet(
    binary: &[bool],
    width: usize,
    height: usize,
    triplet: [FinderCenter; 3],
    is_inverted: bool,
) -> Option<DecodedBarcode> {
    let (top_left, top_right, bottom_left) = order_qr_finders(triplet);
    let avg_module = (top_left.module_size + top_right.module_size + bottom_left.module_size) / 3.0;
    let dist_top = (top_right.x - top_left.x).hypot(top_right.y - top_left.y);
    let dist_left = (bottom_left.x - top_left.x).hypot(bottom_left.y - top_left.y);
    if dist_top < avg_module * 10.0 || dist_left < avg_module * 10.0 {
        return None;
    }
    if (dist_top / dist_left - 1.0).abs() > 0.35 {
        return None;
    }
    let span_modules = ((dist_top + dist_left) * 0.5 / avg_module).round() as isize;
    let dimension = ((span_modules + 7) / 4 * 4 + 1).clamp(21, 177) as usize;
    let version = ((dimension - 17) / 4) as isize;

    let origin_x = top_left.x
        - (top_right.x - top_left.x) * (3.5 / (dimension - 7) as f64)
        - (bottom_left.x - top_left.x) * (3.5 / (dimension - 7) as f64);
    let origin_y = top_left.y
        - (top_right.y - top_left.y) * (3.5 / (dimension - 7) as f64)
        - (bottom_left.y - top_left.y) * (3.5 / (dimension - 7) as f64);
    let step_right = (
        (top_right.x - top_left.x) / (dimension - 7) as f64,
        (top_right.y - top_left.y) / (dimension - 7) as f64,
    );
    let step_down = (
        (bottom_left.x - top_left.x) / (dimension - 7) as f64,
        (bottom_left.y - top_left.y) / (dimension - 7) as f64,
    );

    let mut grid = vec![false; dimension * dimension];
    for row in 0..dimension {
        for column in 0..dimension {
            let sample_x =
                (origin_x + (column as f64 + 0.5) * step_right.0 + (row as f64 + 0.5) * step_down.0).floor() as isize;
            let sample_y =
                (origin_y + (column as f64 + 0.5) * step_right.1 + (row as f64 + 0.5) * step_down.1).floor() as isize;
            if sample_x >= 0 && sample_y >= 0 && (sample_x as usize) < width && (sample_y as usize) < height {
                grid[row * dimension + column] = binary[sample_y as usize * width + sample_x as usize];
            }
        }
    }
    let (mask_pattern, correction_level, payload, message) = decode_qr_grid(&grid, dimension, version)?;
    let corners = [
        Point {
            x: origin_x,
            y: height as f64 - origin_y,
        },
        Point {
            x: origin_x + dimension as f64 * step_right.0,
            y: height as f64 - (origin_y + dimension as f64 * step_right.1),
        },
        Point {
            x: origin_x + dimension as f64 * (step_right.0 + step_down.0),
            y: height as f64 - (origin_y + dimension as f64 * (step_right.1 + step_down.1)),
        },
        Point {
            x: origin_x + dimension as f64 * step_down.0,
            y: height as f64 - (origin_y + dimension as f64 * step_down.1),
        },
    ];
    let bounds = bounds_of_corners(&corners);
    Some(DecodedBarcode {
        symbology: BarcodeSymbology::Qr,
        message,
        payload,
        bounds,
        top_left: corners[0],
        top_right: corners[1],
        bottom_right: corners[2],
        bottom_left: corners[3],
        version,
        mask_pattern,
        correction_level,
        is_compact: false,
        is_inverted,
        rows: dimension as isize,
        columns: dimension as isize,
    })
}

fn order_qr_finders(points: [FinderCenter; 3]) -> (FinderCenter, FinderCenter, FinderCenter) {
    let dist01 = (points[0].x - points[1].x).hypot(points[0].y - points[1].y);
    let dist12 = (points[1].x - points[2].x).hypot(points[1].y - points[2].y);
    let dist02 = (points[0].x - points[2].x).hypot(points[0].y - points[2].y);
    let (top_left, first, second) = if dist12 >= dist01 && dist12 >= dist02 {
        (points[0], points[1], points[2])
    } else if dist02 >= dist01 && dist02 >= dist12 {
        (points[1], points[0], points[2])
    } else {
        (points[2], points[0], points[1])
    };
    let cross = (first.x - top_left.x) * (second.y - top_left.y) - (first.y - top_left.y) * (second.x - top_left.x);
    if cross > 0.0 {
        (top_left, first, second)
    } else {
        (top_left, second, first)
    }
}

fn decode_qr_grid(grid: &[bool], dimension: usize, version: isize) -> Option<(u8, isize, Vec<u8>, String)> {
    let mut format_bits = 0u32;
    let format_coords = [
        (8, 0),
        (8, 1),
        (8, 2),
        (8, 3),
        (8, 4),
        (8, 5),
        (8, 7),
        (8, 8),
        (7, 8),
        (5, 8),
        (4, 8),
        (3, 8),
        (2, 8),
        (1, 8),
        (0, 8),
    ];
    for &(row, column) in &format_coords {
        format_bits = (format_bits << 1) | u32::from(grid[row * dimension + column]);
    }
    let unmasked = format_bits ^ QR_FORMAT_MASK;
    let level_bits = (unmasked >> 13) & 0x3;
    let mask_pattern = ((unmasked >> 10) & 0x7) as u8;
    let correction_level = match level_bits {
        0 => b'M' as isize,
        1 => b'L' as isize,
        2 => b'H' as isize,
        _ => b'Q' as isize,
    };

    let mut raw_bits = Vec::new();
    let mut upward = true;
    let mut column = dimension as isize - 1;
    let version_number = version.max(1) as usize;
    while column > 0 {
        if column == 6 {
            column -= 1;
        }
        for step in 0..dimension {
            let row = if upward { dimension - 1 - step } else { step };
            for delta in 0..2 {
                let current_column = (column - delta) as usize;
                if super::barcode_qr_tables::is_function_module(version_number, row, current_column) {
                    continue;
                }
                let raw = grid[row * dimension + current_column];
                let flipped = qr_mask_bit(mask_pattern, row, current_column);
                raw_bits.push(raw ^ flipped);
            }
        }
        column -= 2;
        upward = !upward;
    }
    let raw_bytes: Vec<u8> = raw_bits
        .chunks_exact(8)
        .map(|chunk| chunk.iter().fold(0u8, |value, &bit| (value << 1) | u8::from(bit)))
        .collect();
    let data_bytes = super::barcode_qr_tables::deinterleave_data(version_number, correction_level, &raw_bytes)?;
    let message = decode_qr_bitstream(&data_bytes, version)?;
    Some((mask_pattern, correction_level, data_bytes, message))
}

pub(super) fn qr_mask_bit(mask: u8, row: usize, column: usize) -> bool {
    match mask {
        0 => (row + column).is_multiple_of(2),
        1 => row.is_multiple_of(2),
        2 => column.is_multiple_of(3),
        3 => (row + column).is_multiple_of(3),
        4 => ((row / 2) + (column / 3)).is_multiple_of(2),
        5 => ((row * column) % 2) + ((row * column) % 3) == 0,
        6 => (((row * column) % 2) + ((row * column) % 3)).is_multiple_of(2),
        _ => (((row + column) % 2) + ((row * column) % 3)).is_multiple_of(2),
    }
}

fn decode_qr_bitstream(bytes: &[u8], version: isize) -> Option<String> {
    let mut reader = BitReader::new(bytes);
    let mut output = Vec::new();
    while reader.remaining() >= 4 {
        let mode = reader.read(4)?;
        match mode {
            0 => break,
            1 => {
                let count_bits = if version <= 9 {
                    10
                } else if version <= 26 {
                    12
                } else {
                    14
                };
                let mut count = reader.read(count_bits)? as usize;
                while count >= 3 {
                    let group = reader.read(10)?;
                    output.extend_from_slice(format!("{group:03}").as_bytes());
                    count -= 3;
                }
                if count == 2 {
                    let group = reader.read(7)?;
                    output.extend_from_slice(format!("{group:02}").as_bytes());
                } else if count == 1 {
                    let group = reader.read(4)?;
                    output.extend_from_slice(format!("{group}").as_bytes());
                }
            }
            2 => {
                let count_bits = if version <= 9 {
                    9
                } else if version <= 26 {
                    11
                } else {
                    13
                };
                let mut count = reader.read(count_bits)? as usize;
                while count >= 2 {
                    let pair = reader.read(11)? as usize;
                    output.push(*ALPHANUMERIC_TABLE.get(pair / 45)?);
                    output.push(*ALPHANUMERIC_TABLE.get(pair % 45)?);
                    count -= 2;
                }
                if count == 1 {
                    let single = reader.read(6)? as usize;
                    output.push(*ALPHANUMERIC_TABLE.get(single)?);
                }
            }
            4 => {
                let count_bits = if version <= 9 { 8 } else { 16 };
                let count = reader.read(count_bits)? as usize;
                if count > bytes.len() {
                    return None;
                }
                for _ in 0..count {
                    output.push(reader.read(8)? as u8);
                }
            }
            _ => break,
        }
    }
    if output.is_empty() {
        return None;
    }
    String::from_utf8(output).ok()
}
