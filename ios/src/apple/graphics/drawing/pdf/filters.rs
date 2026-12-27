//! The stream filters of PDF files, with the predictors that go after them.
//!
//! Used by `objects` for `CGPDFStreamCopyData`, by `parser` for object streams and by `render`.
//! Uses `parser` for the values that name the filters, `fax` for fax pictures and `miniz_oxide`.
//!
//! Main parts, in order: `Decoded`, `decode`, then one function for each filter and the predictor.

use std::collections::HashMap;

use super::fax::{decode_fax, FaxSettings};
use super::parser::{dict_lookup, follow, PdfObjectKey, PdfValue};

/// No stream of a real document unpacks to more than this.
const LARGEST_STREAM: usize = 256 * 1024 * 1024;
const LZW_CLEAR: u16 = 256;
const LZW_END: u16 = 257;
const LZW_TABLE_SIZE: usize = 4096;

/// What a stream holds after its filters.
pub(super) struct Decoded {
    pub(super) bytes: Vec<u8>,
    /// The picture format still to be read: `None` for plain bytes.
    pub(super) format: Option<Picture>,
}

/// A filter that only a picture reader can undo.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Picture {
    Jpeg,
    Jpeg2000,
    /// A format with no reader here (`JBIG2Decode`).
    Unreadable,
}

/// The settings a filter takes from `DecodeParms`.
struct Settings<'a> {
    entries: &'a [(String, PdfValue)],
    table: &'a HashMap<PdfObjectKey, PdfValue>,
}

impl Settings<'_> {
    fn number(&self, name: &str, fallback: i64) -> i64 {
        match dict_lookup(self.entries, name).map(|value| follow(value, self.table)) {
            Some(PdfValue::Integer(number)) => *number,
            Some(PdfValue::Real(number)) => *number as i64,
            Some(PdfValue::Boolean(flag)) => i64::from(*flag),
            _ => fallback,
        }
    }
}

/// Undoes the filters that `dictionary` names, up to the first one that makes a picture.
///
/// Inline pictures name their filters with short keys and names, which are read too.
pub(super) fn decode(
    dictionary: &[(String, PdfValue)],
    raw: &[u8],
    table: &HashMap<PdfObjectKey, PdfValue>,
) -> Decoded {
    let entry = |long: &str, short: &str| {
        let value = dict_lookup(dictionary, long).or_else(|| dict_lookup(dictionary, short));
        value.map(|value| follow(value, table))
    };
    let filters: Vec<&PdfValue> = match entry("Filter", "F") {
        Some(name @ PdfValue::Name(_)) => vec![name],
        Some(PdfValue::Array(items)) => items.iter().map(|item| follow(item, table)).collect(),
        _ => Vec::new(),
    };
    let settings: Vec<&PdfValue> = match entry("DecodeParms", "DP") {
        Some(PdfValue::Array(items)) => items.iter().map(|item| follow(item, table)).collect(),
        Some(single) => vec![single],
        None => Vec::new(),
    };
    let mut bytes = raw.to_vec();
    for (place, filter) in filters.iter().enumerate() {
        let PdfValue::Name(name) = filter else { continue };
        let entries = match settings.get(place) {
            Some(PdfValue::Dictionary(entries)) => entries.as_slice(),
            _ => &[],
        };
        let settings = Settings { entries, table };
        let format = match name.as_str() {
            "DCTDecode" | "DCT" => Some(Picture::Jpeg),
            "JPXDecode" => Some(Picture::Jpeg2000),
            "JBIG2Decode" => Some(Picture::Unreadable),
            _ => None,
        };
        if format.is_some() {
            return Decoded { bytes, format };
        }
        bytes = match name.as_str() {
            "FlateDecode" | "Fl" => predicted(inflate(&bytes), &settings),
            "LZWDecode" | "LZW" => predicted(lzw(&bytes, settings.number("EarlyChange", 1) != 0), &settings),
            "ASCII85Decode" | "A85" => base_85(&bytes),
            "ASCIIHexDecode" | "AHx" => hexadecimal(&bytes),
            "RunLengthDecode" | "RL" => run_length(&bytes),
            "CCITTFaxDecode" | "CCF" => decode_fax(
                &bytes,
                &FaxSettings {
                    kind: settings.number("K", 0),
                    columns: settings.number("Columns", 1728).clamp(1, 1 << 16) as usize,
                    rows: settings.number("Rows", 0).clamp(0, 1 << 20) as usize,
                    black_is_one: settings.number("BlackIs1", 0) != 0,
                    byte_aligned: settings.number("EncodedByteAlign", 0) != 0,
                },
            ),
            _ => bytes,
        };
    }
    Decoded { bytes, format: None }
}

fn inflate(bytes: &[u8]) -> Vec<u8> {
    match miniz_oxide::inflate::decompress_to_vec_zlib_with_limit(bytes, LARGEST_STREAM) {
        Ok(plain) => plain,
        // A stream cut short still shows what it holds.
        Err(problem) => problem.output,
    }
}

fn lzw(bytes: &[u8], early_change: bool) -> Vec<u8> {
    let mut out = Vec::new();
    let mut table: Vec<Vec<u8>> = Vec::new();
    let reset = |table: &mut Vec<Vec<u8>>| {
        *table = (0..=255u8).map(|byte| vec![byte]).collect();
        table.extend([Vec::new(), Vec::new()]);
    };
    reset(&mut table);
    let (mut held, mut bits, mut width) = (0u32, 0u32, 9u32);
    let mut previous: Option<Vec<u8>> = None;
    for &byte in bytes {
        held = held << 8 | u32::from(byte);
        bits += 8;
        while bits >= width {
            let code = (held >> (bits - width) & ((1 << width) - 1)) as u16;
            bits -= width;
            if code == LZW_END || out.len() > LARGEST_STREAM {
                return out;
            }
            if code == LZW_CLEAR {
                reset(&mut table);
                (width, previous) = (9, None);
                continue;
            }
            let entry = match (table.get(usize::from(code)), &previous) {
                (Some(entry), _) => entry.clone(),
                (None, Some(before)) => {
                    let mut entry = before.clone();
                    entry.extend(before.first());
                    entry
                }
                (None, None) => return out,
            };
            out.extend_from_slice(&entry);
            if let Some(mut before) = previous.take() {
                if table.len() < LZW_TABLE_SIZE {
                    before.extend(entry.first());
                    table.push(before);
                }
            }
            previous = Some(entry);
            let reach = table.len() + usize::from(early_change);
            if reach >= (1 << width) && width < 12 {
                width += 1;
            }
        }
    }
    out
}

fn base_85(bytes: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    let (mut group, mut count) = (0u32, 0usize);
    let digits = bytes.strip_prefix(b"<~").unwrap_or(bytes);
    for &byte in digits {
        match byte {
            b'~' => break,
            b'z' if count == 0 => out.extend([0; 4]),
            b'!'..=b'u' => {
                group = group.wrapping_mul(85).wrapping_add(u32::from(byte - b'!'));
                count += 1;
                if count == 5 {
                    out.extend(group.to_be_bytes());
                    (group, count) = (0, 0);
                }
            }
            _ => {}
        }
    }
    if count > 1 {
        for _ in count..5 {
            group = group.wrapping_mul(85).wrapping_add(84);
        }
        out.extend(&group.to_be_bytes()[..count - 1]);
    }
    out
}

fn hexadecimal(bytes: &[u8]) -> Vec<u8> {
    let digits = bytes.iter().take_while(|&&byte| byte != b'>');
    let digits: Vec<u8> = digits
        .filter_map(|&byte| (byte as char).to_digit(16))
        .map(|digit| digit as u8)
        .collect();
    let pairs = digits.chunks(2);
    pairs
        .map(|pair| pair[0] << 4 | pair.get(1).copied().unwrap_or(0))
        .collect()
}

fn run_length(bytes: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut place = 0;
    while let Some(&head) = bytes.get(place) {
        place += 1;
        match head {
            0..=127 => {
                let end = (place + usize::from(head) + 1).min(bytes.len());
                out.extend_from_slice(&bytes[place..end]);
                place = end;
            }
            128 => break,
            _ => {
                let Some(&byte) = bytes.get(place) else { break };
                out.extend(std::iter::repeat_n(byte, 257 - usize::from(head)));
                place += 1;
            }
        }
        if out.len() > LARGEST_STREAM {
            break;
        }
    }
    out
}

/// Undoes the TIFF (2) or PNG (10 and up) predictor.
fn predicted(bytes: Vec<u8>, settings: &Settings<'_>) -> Vec<u8> {
    let predictor = settings.number("Predictor", 1);
    if predictor < 2 {
        return bytes;
    }
    let colors = settings.number("Colors", 1).clamp(1, 32) as usize;
    let depth = settings.number("BitsPerComponent", 8).clamp(1, 16) as usize;
    let columns = settings.number("Columns", 1).clamp(1, 1 << 20) as usize;
    let stride = (colors * depth * columns).div_ceil(8);
    let pixel = (colors * depth).div_ceil(8);
    if predictor == 2 {
        let mut out = bytes;
        // Differences of whole samples; packed samples are left as they are.
        if depth == 8 {
            for row in out.chunks_mut(stride) {
                for place in pixel..row.len() {
                    row[place] = row[place].wrapping_add(row[place - pixel]);
                }
            }
        }
        return out;
    }
    let mut out = Vec::with_capacity(bytes.len());
    let mut above = vec![0u8; stride];
    for row in bytes.chunks(stride + 1) {
        let (kind, data) = (row[0], &row[1..]);
        let mut line = vec![0u8; data.len()];
        for place in 0..data.len() {
            let left = if place >= pixel { line[place - pixel] } else { 0 };
            let up = above[place];
            let corner = if place >= pixel { above[place - pixel] } else { 0 };
            let guess = match kind {
                1 => left,
                2 => up,
                3 => ((u16::from(left) + u16::from(up)) / 2) as u8,
                4 => nearest(left, up, corner),
                _ => 0,
            };
            line[place] = data[place].wrapping_add(guess);
        }
        above[..line.len()].copy_from_slice(&line);
        out.extend_from_slice(&line);
    }
    out
}

/// The PNG "Paeth" guess: whichever neighbor is nearest to `left + up - corner`.
fn nearest(left: u8, up: u8, corner: u8) -> u8 {
    let target = i16::from(left) + i16::from(up) - i16::from(corner);
    let distance = |value: u8| (target - i16::from(value)).abs();
    if distance(left) <= distance(up) && distance(left) <= distance(corner) {
        left
    } else if distance(up) <= distance(corner) {
        up
    } else {
        corner
    }
}
