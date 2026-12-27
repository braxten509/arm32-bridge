//! Image objects and inline images of a PDF page, turned into pictures the canvas can draw.
//!
//! Used by `painter`. Uses `values`, `colors` and Core Graphics' picture decoder.
//!
//! Main parts, in order: `picture`, unpacking samples into colors, and the two kinds of mask.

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

/// The numbers of one row of `bits`-wide samples.
fn samples(row: &[u8], bits: u32, count: usize) -> Vec<u32> {
    (0..count)
        .map(|place| {
            let start = place * bits as usize;
            match bits {
                8 => u32::from(row.get(place).copied().unwrap_or(0)),
                16 => u32::from(row.get(place * 2).copied().unwrap_or(0)) << 8,
                _ => {
                    let byte = u32::from(row.get(start / 8).copied().unwrap_or(0));
                    byte >> (8 - bits as usize - start % 8) & ((1 << bits) - 1)
                }
            }
        })
        .collect()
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
    if mask.width == 0 || mask.height == 0 {
        return;
    }
    for (place, pixel) in pixels.data.chunks_exact_mut(4).enumerate() {
        let column = (place % pixels.width) * mask.width / pixels.width;
        let row = (place / pixels.width) * mask.height / pixels.height;
        let start = (row * mask.width + column) * 4;
        let alpha = u16::from(of(&mask.data[start..start + 4]));
        pixel[3] = ((u16::from(pixel[3]) * alpha + 127) / 255) as u8;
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
    let mut out = Vec::with_capacity(width * height * 4);
    let mut last: (Vec<u32>, [u8; 4]) = (Vec::new(), [0; 4]);
    for row in 0..height {
        let start = (row * stride).min(data.len());
        let row = &data[start..(start + stride).min(data.len())];
        for pixel in samples(row, bits, width * parts).chunks_exact(parts) {
            if pixel != last.0 {
                let number = |place: usize| {
                    let (low, high) = (range[place * 2], range[place * 2 + 1]);
                    low + f64::from(pixel[place]) * (high - low) / if bits == 16 { 65280.0 } else { top }
                };
                let color = if stencil {
                    // Zero paints, unless `Decode` turns it round.
                    let paints = number(0) < 0.5;
                    let [red, green, blue] = fill.map(|channel| (channel * 255.0).round() as u8);
                    [red, green, blue, if paints { 255 } else { 0 }]
                } else {
                    let numbers: Vec<f64> = (0..parts).map(number).collect();
                    let [red, green, blue] = space.rgb(&numbers).map(|channel| (channel * 255.0).round() as u8);
                    let keyed = keys.len() == parts * 2
                        && (0..parts).all(|place| {
                            let value = f64::from(pixel[place]);
                            value >= keys[place * 2] && value <= keys[place * 2 + 1]
                        });
                    [red, green, blue, if keyed { 0 } else { 255 }]
                };
                last = (pixel.to_vec(), color);
            }
            out.extend(last.1);
        }
    }
    Some(Pixels {
        width,
        height,
        data: out,
    })
}
