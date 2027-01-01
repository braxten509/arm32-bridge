//! A layer's contents cut in nine, as its `contentsCenter` asks: the corners keep their size, the rest stretches.
//!
//! Used by `crate::apple::graphics::layers` (which reads the layer's settings), by `pictures` to show such a
//! layer on the screen and by `render` for `-renderInContext:`. Uses `super::Bitmap`.
//!
//! React Native draws its rounded boxes and borders this way: one small picture with a thin middle.
//!
//! Main parts, in order: `Stretch`, one side's pixels, and the pixels of one part.

use super::Bitmap;
use crate::apple::graphics::geometry::Rect;

/// How a layer's contents are cut, in the picture's own pixels.
pub struct Stretch {
    /// The pixels shown (x, y, width, height): what `contentsRect` names.
    pub area: [usize; 4],
    /// How many pixels at each side keep their size (top, left, bottom, right).
    pub caps: [usize; 4],
}

impl Stretch {
    /// `center` is in unit coordinates of `shown`, itself in unit coordinates of a picture `width` by
    /// `height` pixels. None when the center is all of it, which then stretches evenly.
    pub fn new(center: Rect, shown: Rect, width: usize, height: usize) -> Option<Stretch> {
        if center == Rect::new(0.0, 0.0, 1.0, 1.0) || width == 0 || height == 0 {
            return None;
        }
        let span = |start: f64, length: f64, pixels: usize| {
            let first = ((start * pixels as f64).round().max(0.0) as usize).min(pixels - 1);
            let count = ((length * pixels as f64).round().max(1.0) as usize).min(pixels - first);
            (first, count)
        };
        let (x, across) = span(shown.origin.x, shown.size.width, width);
        let (y, down) = span(shown.origin.y, shown.size.height, height);
        let (left, right) = side(center.origin.x, center.size.width, across);
        let (top, bottom) = side(center.origin.y, center.size.height, down);
        Some(Stretch {
            area: [x, y, across, down],
            caps: [top, left, bottom, right],
        })
    }

    /// The pixels of one of the nine parts (0-8, rows from the top); a side of no size has a width or height of 0.
    pub fn part(&self, part: usize) -> [usize; 4] {
        let [x, y, width, height] = self.area;
        let [top, left, bottom, right] = self.caps;
        let columns = [(0, left), (left, width - left - right), (width - right, right)];
        let rows = [(0, top), (top, height - top - bottom), (height - bottom, bottom)];
        let ((across, wide), (down, high)) = (columns[part % 3], rows[part / 3]);
        [x + across, y + down, wide, high]
    }
}

/// The pixels that keep their size before and after a side's stretching middle.
fn side(start: f64, length: f64, pixels: usize) -> (usize, usize) {
    let whole = pixels as f64;
    let middle = length * whole;
    // A middle thinner than a pixel stretches the one pixel it starts in.
    let first = if middle < 1.0 {
        (start * whole + 1e-6).floor()
    } else {
        (start * whole).round()
    };
    let first = (first.max(0.0) as usize).min(pixels - 1);
    let middle = (middle.round().max(1.0) as usize).min(pixels - first);
    (first, pixels - first - middle)
}

/// A copy of the pixels in `area` (x, y, width, height). None where the picture has no such pixels.
pub fn cut(bitmap: &Bitmap, [x, y, width, height]: [usize; 4]) -> Option<Bitmap> {
    let bytes = bitmap.bits_per_pixel / 8;
    if bytes == 0 || width == 0 || height == 0 || x + width > bitmap.width || y + height > bitmap.height {
        return None;
    }
    let mut data = Vec::with_capacity(width * height * bytes);
    for row in y..y + height {
        let at = row * bitmap.bytes_per_row + x * bytes;
        data.extend_from_slice(bitmap.data.get(at..at + width * bytes)?);
    }
    Some(Bitmap {
        width,
        height,
        bits_per_pixel: bitmap.bits_per_pixel,
        bytes_per_row: width * bytes,
        info: bitmap.info,
        space: bitmap.space,
        data,
    })
}
