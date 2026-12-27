//! Image objects and inline images of a PDF page, turned into pictures the canvas can draw.
//!
//! Used by `painter`. Uses `values`, `colors` and Core Graphics' picture decoder.
//!
//! Main parts, in order: unpacking samples, `Known` (colors worked out before), `picture`, masks and `straight`.

use super::colors::ColorSpace;
use super::values::{Book, Dictionary};
use crate::apple::graphics::drawing::image_decode::decode;
use crate::apple::graphics::drawing::pdf::filters::Picture;
use crate::apple::graphics::drawing::pdf::parser::PdfValue;
use crate::apple::graphics::drawing::pixel_format::{Bitmap, Space, PREMULTIPLIED_LAST};

/// No page shows a picture with more pixels than this.
const MOST_PIXELS: usize = 1 << 26;

/// Straight RGBA pixels, top row first.
struct Pixels {
    width: usize,
    height: usize,
    data: Vec<u8>,
}

/// An entry of an image dictionary, by its long key or the short one of inline images.
fn entry<'a>(book: Book<'a>, entries: &'a Dictionary, long: &str, short: &str) -> &'a PdfValue {
    match book.get(entries, long) {
        PdfValue::Null => book.get(entries, short),
        found => found,
    }
}

fn whole(book: Book<'_>, value: &PdfValue) -> usize {
    book.number(value).map_or(0, |number| number.max(0.0) as usize)
}

/// Puts the numbers of one row of `bits`-wide samples in `into`.
fn samples(row: &[u8], bits: u32, into: &mut [u32]) {
    let at = |place: usize| u32::from(row.get(place).copied().unwrap_or(0));
    match bits {
        8 => {
            into.fill(0);
            for (sample, &byte) in into.iter_mut().zip(row) {
                *sample = u32::from(byte);
            }
        }
        16 => {
            for (place, sample) in into.iter_mut().enumerate() {
                *sample = at(place * 2) << 8 | at(place * 2 + 1);
            }
        }
        _ => {
            for (place, sample) in into.iter_mut().enumerate() {
                let start = place * bits as usize;
                *sample = at(start / 8) >> (8 - bits as usize - start % 8) & ((1 << bits) - 1);
            }
        }
    }
}

/// Colors worked out before, each in the place its samples lead to; a newer one takes an older one's place.
struct Known {
    colors: Vec<Option<(u64, [u8; 4])>>,
}

impl Known {
    const PLACES: usize = 1 << 14;

    /// The color of `pixel`, which `work_out` gives the first time.
    fn color(&mut self, pixel: &[u32], work_out: impl Fn(&[u32]) -> [u8; 4]) -> [u8; 4] {
        // Four samples fill the key; with more parts than that nothing is kept.
        if pixel.len() > 4 {
            return work_out(pixel);
        }
        let key = pixel.iter().fold(0u64, |key, &sample| key << 16 | u64::from(sample));
        let place = (key.wrapping_mul(0x9e37_79b9_7f4a_7c15) >> 50) as usize;
        match self.colors[place] {
            Some((known, color)) if known == key => color,
            _ => {
                let color = work_out(pixel);
                self.colors[place] = Some((key, color));
                color
            }
        }
    }
}

/// The premultiplied picture of an image; a stencil mask takes `fill`.
///
/// `data` is the image's bytes after their filters.
pub(super) fn picture<'a>(
    book: Book<'a>,
    entries: &'a Dictionary,
    data: &[u8],
    format: Option<Picture>,
    resources: &'a Dictionary,
    fill: [f64; 3],
) -> Option<Bitmap> {
    let mut pixels = straight(book, entries, data, format, resources, fill)?;
    let soft = entry(book, entries, "SMask", "SMask");
    let explicit = entry(book, entries, "Mask", "Mask");
    if let Some((entries, mask)) = book.stream(soft) {
        let resources: &Dictionary = &[];
        if let Some(mask) = straight(book, entries, &mask.bytes, mask.format, resources, [0.0; 3]) {
            apply(&mut pixels, &mask, |sample| sample[0]);
        }
    } else if let Some((entries, mask)) = book.stream(explicit) {
        // A stencil mask paints where the picture shows.
        if let Some(mask) = straight(book, entries, &mask.bytes, mask.format, &[], [0.0; 3]) {
            apply(&mut pixels, &mask, |sample| sample[3]);
        }
    }
    for pixel in pixels.data.chunks_exact_mut(4) {
        let alpha = u16::from(pixel[3]);
        for channel in &mut pixel[..3] {
            *channel = ((u16::from(*channel) * alpha + 127) / 255) as u8;
        }
    }
    Some(Bitmap {
        width: pixels.width,
        height: pixels.height,
        bits_per_pixel: 32,
        bytes_per_row: pixels.width * 4,
        info: PREMULTIPLIED_LAST,
        space: Space::Rgb,
        data: pixels.data,
    })
}

/// Multiplies each pixel's alpha by what `mask`, stretched over it, says there.
fn apply(pixels: &mut Pixels, mask: &Pixels, of: impl Fn(&[u8]) -> u8) {
    if mask.width == 0 || mask.height == 0 || pixels.width == 0 {
        return;
    }
    let columns: Vec<usize> = (0..pixels.width)
        .map(|column| column * mask.width / pixels.width * 4)
        .collect();
    for (row, line) in pixels.data.chunks_exact_mut(pixels.width * 4).enumerate() {
        let start = row * mask.height / pixels.height * mask.width * 4;
        let mask = &mask.data[start..start + mask.width * 4];
        for (pixel, &column) in line.chunks_exact_mut(4).zip(&columns) {
            let alpha = u16::from(of(&mask[column..column + 4]));
            pixel[3] = ((u16::from(pixel[3]) * alpha + 127) / 255) as u8;
        }
    }
}

fn straight<'a>(
    book: Book<'a>,
    entries: &'a Dictionary,
    data: &[u8],
    format: Option<Picture>,
    resources: &'a Dictionary,
    fill: [f64; 3],
) -> Option<Pixels> {
    if format == Some(Picture::Jpeg) {
        let (bitmap, _) = decode(data)?;
        let data = bitmap.straight_rgba()?;
        return Some(Pixels {
            width: bitmap.width,
            height: bitmap.height,
            data,
        });
    }
    if format.is_some() {
        crate::log!("CGContextDrawPDFPage: a JPEG 2000 or JBIG2 picture has no reader and is left out");
        return None;
    }
    let width = whole(book, entry(book, entries, "Width", "W"));
    let height = whole(book, entry(book, entries, "Height", "H"));
    if width == 0 || height == 0 || width.saturating_mul(height) > MOST_PIXELS {
        return None;
    }
    let stencil = matches!(entry(book, entries, "ImageMask", "IM"), PdfValue::Boolean(true));
    let bits = match stencil {
        true => 1,
        false => whole(book, entry(book, entries, "BitsPerComponent", "BPC")).clamp(1, 16) as u32,
    };
    let space = match stencil {
        true => ColorSpace::Gray,
        false => ColorSpace::read(book, entry(book, entries, "ColorSpace", "CS"), resources),
    };
    if !matches!(bits, 1 | 2 | 4 | 8 | 16) {
        crate::log!("CGContextDrawPDFPage: a picture with {bits} bits for each part is left out");
        return None;
    }
    let parts = space.parts().clamp(1, 32);
    let top = ((1u32 << bits) - 1) as f64;
    let mut range = book.numbers(entry(book, entries, "Decode", "D"));
    if range.len() < parts * 2 {
        range = match &space {
            ColorSpace::Indexed { .. } => vec![0.0, top],
            _ => (0..parts).flat_map(|_| [0.0, 1.0]).collect(),
        };
    }
    // Ranges of sample values that are see-through.
    let keys = book.numbers(entry(book, entries, "Mask", "Mask"));
    let stride = (width * parts * bits as usize).div_ceil(8);
    let color = |pixel: &[u32]| -> [u8; 4] {
        let number = |place: usize| {
            let (low, high) = (range[place * 2], range[place * 2 + 1]);
            // The finer half of 16-bit samples is only looked at by color keys.
            let (sample, top) = if bits == 16 {
                (pixel[place] >> 8, 255.0)
            } else {
                (pixel[place], top)
            };
            low + f64::from(sample) * (high - low) / top
        };
        if stencil {
            // Zero paints, unless `Decode` turns it round.
            let [red, green, blue] = fill.map(|channel| (channel * 255.0).round() as u8);
            return [red, green, blue, if number(0) < 0.5 { 255 } else { 0 }];
        }
        let numbers: Vec<f64> = (0..parts).map(number).collect();
        let [red, green, blue] = space.rgb(&numbers).map(|channel| (channel * 255.0).round() as u8);
        let is_keyed = keys.len() == parts * 2
            && (0..parts).all(|place| {
                let value = f64::from(pixel[place]);
                value >= keys[place * 2] && value <= keys[place * 2 + 1]
            });
        [red, green, blue, if is_keyed { 0 } else { 255 }]
    };
    // Pictures of one part have few colors, which are all worked out first.
    let table: Vec<[u8; 4]> = match parts == 1 && bits <= 8 {
        true => (0..1u32 << bits).map(|sample| color(&[sample])).collect(),
        false => Vec::new(),
    };
    let mut known = Known {
        colors: vec![None; if table.is_empty() { Known::PLACES } else { 0 }],
    };
    let mut out = vec![0; width * height * 4];
    let mut line = vec![0; width * parts];
    for (row, pixels) in out.chunks_exact_mut(width * 4).enumerate() {
        let start = (row * stride).min(data.len());
        samples(&data[start..(start + stride).min(data.len())], bits, &mut line);
        let pixels = pixels.chunks_exact_mut(4);
        if table.is_empty() {
            for (pixel, samples) in pixels.zip(line.chunks_exact(parts)) {
                pixel.copy_from_slice(&known.color(samples, color));
            }
        } else {
            for (pixel, &sample) in pixels.zip(&line) {
                pixel.copy_from_slice(&table[sample as usize]);
            }
        }
    }
    Some(Pixels {
        width,
        height,
        data: out,
    })
}
