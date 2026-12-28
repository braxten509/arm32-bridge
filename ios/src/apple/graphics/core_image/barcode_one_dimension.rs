//! Shared multi-orientation, multi-code 1D barcode scanline engine.
//!
//! Used by `super::barcodes`. Uses `super::barcode_code_families`, `super::barcode_retail`,
//! `super::barcode_formats::bounds_of_corners`, `super::barcodes::{BarcodeSymbology, DecodedBarcode}`,
//! and `graphics::geometry::Point`.
//!
//! Main parts, in order: `SymbologyMask`, run-length scanline types, multi-angle scanline
//! sampling with adaptive thresholding, hit clustering and deduplication, and `scan_one_dimension`.

use super::barcode_code_families::{scan_codabar, scan_code128, scan_code39, scan_code93};
use super::barcode_formats::bounds_of_corners;
use super::barcode_retail::{scan_ean13, scan_ean8, scan_interleaved, scan_msi, scan_upce};
use super::barcodes::{BarcodeSymbology, DecodedBarcode};
use crate::apple::graphics::geometry::Point;

impl BarcodeSymbology {
    /// Returns the Apple Vision `VNBarcodeSymbology*` constant name for this symbology.
    pub(crate) const fn vision_name(self) -> &'static str {
        match self {
            Self::Qr => "VNBarcodeSymbologyQR",
            Self::Aztec => "VNBarcodeSymbologyAztec",
            Self::Pdf417 => "VNBarcodeSymbologyPDF417",
            Self::DataMatrix => "VNBarcodeSymbologyDataMatrix",
            Self::Code128 => "VNBarcodeSymbologyCode128",
            Self::Ean13 => "VNBarcodeSymbologyEAN13",
            Self::Ean8 => "VNBarcodeSymbologyEAN8",
            Self::UpcE => "VNBarcodeSymbologyUPCE",
            Self::Code39 => "VNBarcodeSymbologyCode39",
            Self::Code39Checksum => "VNBarcodeSymbologyCode39Checksum",
            Self::Code39FullAscii => "VNBarcodeSymbologyCode39FullASCII",
            Self::Code39FullAsciiChecksum => "VNBarcodeSymbologyCode39FullASCIIChecksum",
            Self::Code93 => "VNBarcodeSymbologyCode93",
            Self::I2of5 => "VNBarcodeSymbologyI2of5",
            Self::I2of5Checksum => "VNBarcodeSymbologyI2of5Checksum",
            Self::Itf14 => "VNBarcodeSymbologyITF14",
            Self::Codabar => "VNBarcodeSymbologyCodabar",
            Self::MsiPlessey => "VNBarcodeSymbologyMSIPlessey",
        }
    }

    /// Maps a Vision `VNBarcodeSymbology*` string back to a supported `BarcodeSymbology`.
    pub(crate) fn from_vision_name(name: &str) -> Option<Self> {
        match name {
            "VNBarcodeSymbologyQR" => Some(Self::Qr),
            "VNBarcodeSymbologyAztec" => Some(Self::Aztec),
            "VNBarcodeSymbologyPDF417" => Some(Self::Pdf417),
            "VNBarcodeSymbologyDataMatrix" => Some(Self::DataMatrix),
            "VNBarcodeSymbologyCode128" => Some(Self::Code128),
            "VNBarcodeSymbologyEAN13" => Some(Self::Ean13),
            "VNBarcodeSymbologyEAN8" => Some(Self::Ean8),
            "VNBarcodeSymbologyUPCE" => Some(Self::UpcE),
            "VNBarcodeSymbologyCode39" => Some(Self::Code39),
            "VNBarcodeSymbologyCode39Checksum" => Some(Self::Code39Checksum),
            "VNBarcodeSymbologyCode39FullASCII" => Some(Self::Code39FullAscii),
            "VNBarcodeSymbologyCode39FullASCIIChecksum" => Some(Self::Code39FullAsciiChecksum),
            "VNBarcodeSymbologyCode93" => Some(Self::Code93),
            "VNBarcodeSymbologyI2of5" => Some(Self::I2of5),
            "VNBarcodeSymbologyI2of5Checksum" => Some(Self::I2of5Checksum),
            "VNBarcodeSymbologyITF14" => Some(Self::Itf14),
            "VNBarcodeSymbologyCodabar" => Some(Self::Codabar),
            "VNBarcodeSymbologyMSIPlessey" => Some(Self::MsiPlessey),
            _ => None,
        }
    }
}

/// Bitmask of enabled `BarcodeSymbology` variants for filtering scans.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct SymbologyMask(u32);

impl SymbologyMask {
    /// Returns a mask enabling every implemented symbology.
    pub(crate) const fn all() -> Self {
        Self(u32::MAX)
    }

    /// Returns a mask enabling only QR codes.
    pub(crate) const fn qr_only() -> Self {
        Self(Self::bit_for(BarcodeSymbology::Qr))
    }

    /// Builds a mask from Vision `VNBarcodeSymbology*` names.
    pub(crate) fn from_vision_names(names: &[String]) -> Self {
        let mut bits = 0u32;
        for name in names {
            if let Some(symbology) = BarcodeSymbology::from_vision_name(name) {
                bits |= Self::bit_for(symbology);
            }
        }
        Self(bits)
    }

    /// Returns whether `symbology` is enabled by this mask.
    pub(crate) const fn contains(self, symbology: BarcodeSymbology) -> bool {
        (self.0 & Self::bit_for(symbology)) != 0
    }

    /// Returns whether any 1D symbology is enabled by this mask.
    pub(crate) const fn has_any_linear(self) -> bool {
        let linear_bits = Self::bit_for(BarcodeSymbology::Code128)
            | Self::bit_for(BarcodeSymbology::Ean13)
            | Self::bit_for(BarcodeSymbology::Ean8)
            | Self::bit_for(BarcodeSymbology::UpcE)
            | Self::bit_for(BarcodeSymbology::Code39)
            | Self::bit_for(BarcodeSymbology::Code39Checksum)
            | Self::bit_for(BarcodeSymbology::Code39FullAscii)
            | Self::bit_for(BarcodeSymbology::Code39FullAsciiChecksum)
            | Self::bit_for(BarcodeSymbology::Code93)
            | Self::bit_for(BarcodeSymbology::I2of5)
            | Self::bit_for(BarcodeSymbology::I2of5Checksum)
            | Self::bit_for(BarcodeSymbology::Itf14)
            | Self::bit_for(BarcodeSymbology::Codabar)
            | Self::bit_for(BarcodeSymbology::MsiPlessey);
        (self.0 & linear_bits) != 0
    }

    const fn bit_for(symbology: BarcodeSymbology) -> u32 {
        1u32 << (symbology as u32)
    }
}

/// One dark or light run along a 1D scanline.
#[derive(Clone, Copy, Debug)]
pub(super) struct Run {
    pub(super) dark: bool,
    pub(super) start: usize,
    pub(super) length: usize,
}

/// One decoded 1D barcode hit along a single scanline in sample coordinates.
#[derive(Clone, Debug)]
pub(super) struct LineHit {
    pub(super) symbology: BarcodeSymbology,
    pub(super) message: String,
    pub(super) start_sample: usize,
    pub(super) end_sample: usize,
    pub(super) strong_check: bool,
}

/// Checks whether a light quiet zone of at least `min_width` samples flanks `[first_run..=last_run]`.
pub(super) fn has_quiet_zone(runs: &[Run], first_run: usize, last_run: usize, min_width: f64) -> bool {
    let left_ok = if first_run == 0 {
        false
    } else {
        !runs[first_run - 1].dark && runs[first_run - 1].length as f64 >= min_width
    };
    let right_ok = if last_run + 1 >= runs.len() {
        false
    } else {
        !runs[last_run + 1].dark && runs[last_run + 1].length as f64 >= min_width
    };
    left_ok && right_ok
}

struct HitCluster {
    symbology: BarcodeSymbology,
    message: String,
    is_inverted: bool,
    strong_check: bool,
    hits: usize,
    start_points: Vec<Point>,
    end_points: Vec<Point>,
}

/// Scans `gray` across horizontal, vertical, and tilted lines in both polarities and directions.
pub(super) fn scan_one_dimension(gray: &[u8], width: usize, height: usize, mask: SymbologyMask) -> Vec<DecodedBarcode> {
    if !mask.has_any_linear() || width < 16 || height < 2 || gray.len() < width * height {
        return Vec::new();
    }
    let mut clusters: Vec<HitCluster> = Vec::new();
    let mut samples = Vec::with_capacity(width.max(height) + 16);
    let mut binary_line = Vec::with_capacity(width.max(height) + 16);

    // Horizontal scanlines (top-to-bottom).
    let row_count = height.min(56);
    for step in 0..row_count {
        let y = if row_count == 1 {
            height / 2
        } else {
            (step * (height - 1)) / (row_count - 1)
        };
        process_scanline(
            gray,
            width,
            height,
            0.0,
            y as f64,
            (width - 1) as f64,
            y as f64,
            mask,
            &mut samples,
            &mut binary_line,
            &mut clusters,
        );
    }

    // Vertical scanlines (sideways 90-degree barcodes).
    if height >= 16 {
        let column_count = width.min(56);
        for step in 0..column_count {
            let x = if column_count == 1 {
                width / 2
            } else {
                (step * (width - 1)) / (column_count - 1)
            };
            process_scanline(
                gray,
                width,
                height,
                x as f64,
                0.0,
                x as f64,
                (height - 1) as f64,
                mask,
                &mut samples,
                &mut binary_line,
                &mut clusters,
            );
        }
    }

    // Slightly tilted scanlines (+/-8 and +/-16 degrees) for angled 1D barcodes.
    if width >= 32 && height >= 32 {
        let slopes = [0.14f64, -0.14, 0.28, -0.28];
        for &slope in &slopes {
            let line_count = 14usize;
            for step in 0..line_count {
                let fraction = (step as f64 + 0.5) / line_count as f64;
                let center_y = fraction * (height - 1) as f64;
                let half_delta_y = slope * (width as f64 * 0.5);
                process_scanline(
                    gray,
                    width,
                    height,
                    0.0,
                    center_y - half_delta_y,
                    (width - 1) as f64,
                    center_y + half_delta_y,
                    mask,
                    &mut samples,
                    &mut binary_line,
                    &mut clusters,
                );

                let center_x = fraction * (width - 1) as f64;
                let half_delta_x = slope * (height as f64 * 0.5);
                process_scanline(
                    gray,
                    width,
                    height,
                    center_x - half_delta_x,
                    0.0,
                    center_x + half_delta_x,
                    (height - 1) as f64,
                    mask,
                    &mut samples,
                    &mut binary_line,
                    &mut clusters,
                );
            }
        }
    }

    finalize_clusters(clusters, height)
}

#[allow(clippy::too_many_arguments)]
fn process_scanline(
    gray: &[u8],
    width: usize,
    height: usize,
    start_x: f64,
    start_y: f64,
    end_x: f64,
    end_y: f64,
    mask: SymbologyMask,
    samples: &mut Vec<u8>,
    binary_line: &mut Vec<bool>,
    clusters: &mut Vec<HitCluster>,
) {
    let delta_x = end_x - start_x;
    let delta_y = end_y - start_y;
    let length = delta_x.hypot(delta_y).round() as usize;
    if length < 16 {
        return;
    }
    samples.clear();
    let mut min_shade = 255u8;
    let mut max_shade = 0u8;
    for step in 0..=length {
        let fraction = step as f64 / length as f64;
        let sample_x = (start_x + delta_x * fraction).round() as isize;
        let sample_y = (start_y + delta_y * fraction).round() as isize;
        let shade = if sample_x >= 0 && sample_y >= 0 && (sample_x as usize) < width && (sample_y as usize) < height {
            gray[sample_y as usize * width + sample_x as usize]
        } else {
            255
        };
        min_shade = min_shade.min(shade);
        max_shade = max_shade.max(shade);
        samples.push(shade);
    }
    if max_shade.saturating_sub(min_shade) < 28 {
        return;
    }
    binarize_scanline(samples, min_shade, max_shade, binary_line);
    let forward_runs = build_runs(binary_line, false);
    let total_samples = binary_line.len();
    scan_polarity(
        &forward_runs,
        total_samples,
        false,
        start_x,
        start_y,
        delta_x,
        delta_y,
        height,
        mask,
        clusters,
    );
    let inverted_runs = build_runs(binary_line, true);
    scan_polarity(
        &inverted_runs,
        total_samples,
        true,
        start_x,
        start_y,
        delta_x,
        delta_y,
        height,
        mask,
        clusters,
    );
}

fn binarize_scanline(samples: &[u8], min_shade: u8, max_shade: u8, output: &mut Vec<bool>) {
    output.clear();
    let global_mid = (usize::from(min_shade) + usize::from(max_shade)) / 2;
    let count = samples.len();
    let radius = 36usize;
    for index in 0..count {
        let low = index.saturating_sub(radius);
        let high = (index + radius + 1).min(count);
        let mut local_min = 255u8;
        let mut local_max = 0u8;
        for &shade in &samples[low..high] {
            local_min = local_min.min(shade);
            local_max = local_max.max(shade);
        }
        let threshold = if local_max.saturating_sub(local_min) >= 36 {
            (usize::from(local_min) + usize::from(local_max)) / 2
        } else {
            global_mid
        };
        output.push(usize::from(samples[index]) <= threshold);
    }
}

fn build_runs(binary_line: &[bool], invert: bool) -> Vec<Run> {
    if binary_line.is_empty() {
        return Vec::new();
    }
    let mut runs = Vec::with_capacity(binary_line.len() / 4);
    let mut current = binary_line[0] ^ invert;
    let mut start = 0usize;
    for (index, &bit) in binary_line.iter().enumerate().skip(1) {
        let dark = bit ^ invert;
        if dark != current {
            runs.push(Run {
                dark: current,
                start,
                length: index - start,
            });
            current = dark;
            start = index;
        }
    }
    runs.push(Run {
        dark: current,
        start,
        length: binary_line.len() - start,
    });
    runs
}

fn reverse_runs(runs: &[Run], total_samples: usize) -> Vec<Run> {
    let mut reversed = Vec::with_capacity(runs.len());
    for run in runs.iter().rev() {
        let end = run.start + run.length;
        reversed.push(Run {
            dark: run.dark,
            start: total_samples.saturating_sub(end),
            length: run.length,
        });
    }
    reversed
}

#[allow(clippy::too_many_arguments)]
fn scan_polarity(
    runs: &[Run],
    total_samples: usize,
    is_inverted: bool,
    start_x: f64,
    start_y: f64,
    delta_x: f64,
    delta_y: f64,
    height: usize,
    mask: SymbologyMask,
    clusters: &mut Vec<HitCluster>,
) {
    let denom = total_samples.saturating_sub(1).max(1) as f64;
    let mut forward_hits = Vec::new();
    decode_all_on_runs(runs, mask, &mut forward_hits);
    for hit in forward_hits {
        let first = sample_to_point(hit.start_sample, denom, start_x, start_y, delta_x, delta_y, height);
        let second = sample_to_point(hit.end_sample, denom, start_x, start_y, delta_x, delta_y, height);
        record_hit(clusters, hit, is_inverted, first, second);
    }

    let reversed = reverse_runs(runs, total_samples);
    let mut reverse_hits = Vec::new();
    decode_all_on_runs(&reversed, mask, &mut reverse_hits);
    for hit in reverse_hits {
        let mapped_start = total_samples.saturating_sub(hit.end_sample);
        let mapped_end = total_samples.saturating_sub(hit.start_sample);
        let first = sample_to_point(mapped_start, denom, start_x, start_y, delta_x, delta_y, height);
        let second = sample_to_point(mapped_end, denom, start_x, start_y, delta_x, delta_y, height);
        record_hit(clusters, hit, is_inverted, first, second);
    }
}

fn sample_to_point(
    sample: usize,
    denom: f64,
    start_x: f64,
    start_y: f64,
    delta_x: f64,
    delta_y: f64,
    height: usize,
) -> Point {
    let fraction = (sample as f64 / denom).clamp(0.0, 1.0);
    let x = start_x + delta_x * fraction;
    let y_down = start_y + delta_y * fraction;
    Point {
        x,
        y: height as f64 - y_down,
    }
}

fn decode_all_on_runs(runs: &[Run], mask: SymbologyMask, hits: &mut Vec<LineHit>) {
    if runs.len() < 15 {
        return;
    }
    if mask.contains(BarcodeSymbology::Code128) {
        scan_code128(runs, hits);
    }
    if mask.contains(BarcodeSymbology::Ean13) {
        scan_ean13(runs, hits);
    }
    if mask.contains(BarcodeSymbology::Ean8) {
        scan_ean8(runs, hits);
    }
    if mask.contains(BarcodeSymbology::UpcE) {
        scan_upce(runs, hits);
    }
    if mask.contains(BarcodeSymbology::Code39)
        || mask.contains(BarcodeSymbology::Code39Checksum)
        || mask.contains(BarcodeSymbology::Code39FullAscii)
        || mask.contains(BarcodeSymbology::Code39FullAsciiChecksum)
    {
        scan_code39(runs, mask, hits);
    }
    if mask.contains(BarcodeSymbology::Code93) {
        scan_code93(runs, hits);
    }
    if mask.contains(BarcodeSymbology::I2of5)
        || mask.contains(BarcodeSymbology::I2of5Checksum)
        || mask.contains(BarcodeSymbology::Itf14)
    {
        scan_interleaved(runs, mask, hits);
    }
    if mask.contains(BarcodeSymbology::Codabar) {
        scan_codabar(runs, hits);
    }
    if mask.contains(BarcodeSymbology::MsiPlessey) {
        scan_msi(runs, hits);
    }
}

fn record_hit(clusters: &mut Vec<HitCluster>, hit: LineHit, is_inverted: bool, first: Point, second: Point) {
    let mid_x = (first.x + second.x) * 0.5;
    let mid_y = (first.y + second.y) * 0.5;
    let span = (second.x - first.x).hypot(second.y - first.y).max(16.0);
    for cluster in clusters.iter_mut() {
        if cluster.symbology != hit.symbology || cluster.is_inverted != is_inverted || cluster.message != hit.message {
            continue;
        }
        let existing_x = (cluster.start_points[0].x + cluster.end_points[0].x) * 0.5;
        let existing_y = (cluster.start_points[0].y + cluster.end_points[0].y) * 0.5;
        if (mid_x - existing_x).hypot(mid_y - existing_y) <= span * 1.1 {
            cluster.hits += 1;
            cluster.start_points.push(first);
            cluster.end_points.push(second);
            return;
        }
    }
    clusters.push(HitCluster {
        symbology: hit.symbology,
        message: hit.message,
        is_inverted,
        strong_check: hit.strong_check,
        hits: 1,
        start_points: vec![first],
        end_points: vec![second],
    });
}

fn finalize_clusters(clusters: Vec<HitCluster>, image_height: usize) -> Vec<DecodedBarcode> {
    let mut results = Vec::new();
    for cluster in clusters {
        let min_hits = if cluster.strong_check || image_height <= 4 {
            1
        } else {
            2
        };
        if cluster.hits < min_hits {
            continue;
        }
        let mut min_x = f64::MAX;
        let mut max_x = f64::MIN;
        let mut min_y = f64::MAX;
        let mut max_y = f64::MIN;
        for point in cluster.start_points.iter().chain(cluster.end_points.iter()) {
            min_x = min_x.min(point.x);
            max_x = max_x.max(point.x);
            min_y = min_y.min(point.y);
            max_y = max_y.max(point.y);
        }
        if (max_y - min_y) < 1.0 {
            min_y = (min_y - 1.0).max(0.0);
            max_y += 1.0;
        }
        if (max_x - min_x) < 1.0 {
            min_x = (min_x - 1.0).max(0.0);
            max_x += 1.0;
        }
        let corners = [
            Point { x: min_x, y: max_y },
            Point { x: max_x, y: max_y },
            Point { x: max_x, y: min_y },
            Point { x: min_x, y: min_y },
        ];
        let bounds = bounds_of_corners(&corners);
        let payload = cluster.message.as_bytes().to_vec();
        results.push(DecodedBarcode {
            symbology: cluster.symbology,
            message: cluster.message,
            payload,
            bounds,
            top_left: corners[0],
            top_right: corners[1],
            bottom_right: corners[2],
            bottom_left: corners[3],
            version: 0,
            mask_pattern: 0,
            correction_level: 0,
            is_compact: false,
            is_inverted: cluster.is_inverted,
            rows: 1,
            columns: 0,
        });
    }
    results
}
