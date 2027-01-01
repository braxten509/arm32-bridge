//! Core Graphics pixel formats, color-channel layouts, fixed-point blending, and in-memory bitmaps.
//!
//! Used across `super` (`apple::graphics::drawing`), `compose`, `shapes`, `text`, `render`,
//! and `crate::apple::screens::views` to pack, unpack, premultiply, bilinear-sample, and convert bitmap pixels.
//!
//! Uses only the Rust standard library (`std::sync::{Mutex, OnceLock}`).
//!
//! Main parts, in order: bitmap-info and fixed-point constants, `Space`/`Palette`/`Slot`/`Layout`/
//! `Fast`/`Bitmap` types with their methods, public `layout()`, and shared blend and palette helpers.

use super::color_models::ColorModel;
use std::sync::{Mutex, OnceLock};

pub const ALPHA_MASK: u32 = 0x1F;
pub const ORDER_MASK: u32 = 0x7000;
pub const ORDER_32_LITTLE: u32 = 2 << 12;
pub const ORDER_32_BIG: u32 = 4 << 12;
const FLOAT_COMPONENTS: u32 = 1 << 8;
pub const ALPHA_NONE: u32 = 0;
pub const PREMULTIPLIED_LAST: u32 = 1;
pub const PREMULTIPLIED_FIRST: u32 = 2;
pub const ALPHA_LAST: u32 = 3;
pub const ALPHA_FIRST: u32 = 4;
pub const NONE_SKIP_LAST: u32 = 5;
pub const NONE_SKIP_FIRST: u32 = 6;
pub const ALPHA_ONLY: u32 = 7;

/// Fixed-point scale for fast blending (128 sub-steps per byte so only the final write rounds).
pub(super) const FIX: u32 = 128;

/// Shared fixed-point denominator (`255 * FIX * FIX`) for premultiplied alpha blending.
pub(super) const DENOM: u32 = 255 * FIX * FIX;

/// Half of `DENOM` for round-to-nearest integer division.
pub(super) const HALF: u32 = DENOM / 2;

/// An indexed color space's 256 RGB palette entries, addressed by byte index.
pub type Palette = [[u8; 3]; 256];

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Space {
    Rgb,
    Gray,
    /// No color space: alpha-only bitmaps.
    None,
    /// Palette indices into RGB colors (`CGColorSpaceCreateIndexed`).
    Indexed(&'static Palette),
    /// Any space whose numbers have to be converted to sRGB.
    Managed(&'static ColorModel),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Slot {
    Red,
    Green,
    Blue,
    Gray,
    Alpha,
    Skip,
    /// The fourth ink of CMYK.
    Black,
    /// A palette index whose RGB color comes from the layout's palette.
    Index,
}

/// Where each component of one pixel sits in memory (8-bit integer or 32-bit float).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Layout {
    pub(super) slots: [Slot; 4],
    pub bytes: usize,
    pub(super) premultiplied: bool,
    /// True when each channel is a 32-bit IEEE 754 float rather than an 8-bit integer.
    pub(super) float_32: bool,
    /// Byte order of 32-bit float channels (`ORDER_32_BIG`).
    pub(super) big_endian: bool,
    /// Four-byte RGB pixel byte offsets for fast channel reads and writes.
    pub(super) fast: Option<Fast>,
    /// Palette entries for indexed pixel formats.
    pub(super) palette: Option<&'static Palette>,
    /// What the color numbers mean, when they are not sRGB.
    pub(super) model: Option<&'static ColorModel>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Fast {
    pub(super) red: usize,
    pub(super) green: usize,
    pub(super) blue: usize,
    pub(super) fourth: usize,
    /// True when the fourth byte holds alpha; false when skipped (read opaque, written 255).
    pub(super) alpha: bool,
}

impl Layout {
    fn channel_count(&self) -> usize {
        if self.float_32 {
            self.bytes / 4
        } else {
            self.bytes
        }
    }

    fn read_channel(&self, pixel: &[u8], index: usize) -> f32 {
        if self.float_32 {
            let chunk: [u8; 4] = pixel[index * 4..index * 4 + 4].try_into().unwrap_or([0; 4]);
            if self.big_endian {
                f32::from_be_bytes(chunk)
            } else {
                f32::from_le_bytes(chunk)
            }
        } else {
            pixel[index] as f32 / 255.0
        }
    }

    fn write_channel(&self, pixel: &mut [u8], index: usize, value: f32) {
        if self.float_32 {
            let bytes = if self.big_endian {
                value.to_be_bytes()
            } else {
                value.to_le_bytes()
            };
            pixel[index * 4..index * 4 + 4].copy_from_slice(&bytes);
        } else {
            pixel[index] = to_byte(value);
        }
    }

    pub fn has_alpha(&self) -> bool {
        self.slots[..self.channel_count()].contains(&Slot::Alpha)
    }

    /// Whether the stored colors are multiplied by alpha.
    pub fn is_multiplied(&self) -> bool {
        self.premultiplied
    }

    /// Reads the pixel as stored (red, green, blue, alpha in `0..=1`, premultiplied or straight).
    pub(super) fn unpack(&self, pixel: &[u8]) -> [f32; 4] {
        match self.fast {
            Some(fast) => {
                let channel = |at: usize| pixel[at] as f32 / 255.0;
                [
                    channel(fast.red),
                    channel(fast.green),
                    channel(fast.blue),
                    if fast.alpha { channel(fast.fourth) } else { 1.0 },
                ]
            }
            None => self.unpack_slots(pixel),
        }
    }

    /// The numbers of a converted space, made into the stored form of an sRGB color.
    fn unpack_managed(&self, model: &ColorModel, pixel: &[u8]) -> [f32; 4] {
        let (mut numbers, mut alpha) = ([0.0f64; 4], 1.0f64);
        for (index, slot) in self.slots[..self.channel_count()].iter().enumerate() {
            let value = f64::from(self.read_channel(pixel, index));
            match slot {
                Slot::Red | Slot::Gray => numbers[0] = value,
                Slot::Green => numbers[1] = value,
                Slot::Blue => numbers[2] = value,
                Slot::Black => numbers[3] = value,
                Slot::Alpha => alpha = value,
                Slot::Skip | Slot::Index => {}
            }
        }
        // Colors stored multiplied by alpha convert as the colors they stand for.
        let multiplier = if self.premultiplied { alpha } else { 1.0 };
        if multiplier > 0.0 {
            numbers = numbers.map(|number| number / multiplier);
        }
        let color = model
            .to_srgb(&numbers)
            .map(|channel| (channel.clamp(0.0, 1.0) * multiplier) as f32);
        [color[0], color[1], color[2], alpha as f32]
    }

    fn write_managed(&self, model: &ColorModel, pixel: &mut [u8], color: [f32; 4]) {
        let alpha = color[3];
        let straight = [0, 1, 2].map(|lane| match alpha > 0.0 {
            true => f64::from(color[lane] / alpha),
            false => 0.0,
        });
        let multiplier = if self.premultiplied { f64::from(alpha) } else { 1.0 };
        let numbers = model.encode_srgb(straight).map(|number| (number * multiplier) as f32);
        for (index, slot) in self.slots[..self.channel_count()].iter().enumerate() {
            let value = match slot {
                Slot::Red | Slot::Gray => numbers[0],
                Slot::Green => numbers[1],
                Slot::Blue => numbers[2],
                Slot::Black => numbers[3],
                Slot::Alpha => alpha,
                Slot::Skip => 1.0,
                Slot::Index => 0.0,
            };
            self.write_channel(pixel, index, value);
        }
    }

    pub(super) fn unpack_slots(&self, pixel: &[u8]) -> [f32; 4] {
        if let Some(model) = self.model {
            return self.unpack_managed(model, pixel);
        }
        let mut out = [0.0, 0.0, 0.0, 1.0];
        for (index, slot) in self.slots[..self.channel_count()].iter().enumerate() {
            let value = self.read_channel(pixel, index);
            match slot {
                Slot::Red => out[0] = value,
                Slot::Green => out[1] = value,
                Slot::Blue => out[2] = value,
                Slot::Gray => out[..3].fill(value),
                Slot::Alpha => out[3] = value,
                Slot::Skip | Slot::Black => {}
                Slot::Index => {
                    let colour = self.palette.map_or([0; 3], |palette| palette[pixel[index] as usize]);
                    out[..3].copy_from_slice(&colour.map(|channel| channel as f32 / 255.0));
                }
            }
        }
        out
    }

    /// Reads the pixel with premultiplied alpha.
    pub fn read(&self, pixel: &[u8]) -> [f32; 4] {
        let mut color = self.unpack(pixel);
        let alpha = color[3];
        if !self.premultiplied {
            for channel in &mut color[..3] {
                *channel *= alpha;
            }
        }
        color
    }

    /// Reads the pixel with straight (unpremultiplied) alpha.
    pub fn read_straight(&self, pixel: &[u8]) -> [f32; 4] {
        let mut color = self.unpack(pixel);
        let alpha = color[3];
        if self.premultiplied {
            for channel in &mut color[..3] {
                *channel = if alpha > 0.0 { *channel / alpha } else { 0.0 };
            }
        }
        color
    }

    /// Stores a premultiplied color into `pixel` in this layout's byte order.
    pub fn write(&self, pixel: &mut [u8], color: [f32; 4]) {
        let Some(fast) = self.fast else {
            return self.write_slots(pixel, color);
        };
        let mut color = color;
        let alpha = color[3];
        if !self.premultiplied && fast.alpha {
            for channel in &mut color[..3] {
                *channel = if alpha > 0.0 { *channel / alpha } else { 0.0 };
            }
        }
        pixel[fast.red] = to_byte(color[0]);
        pixel[fast.green] = to_byte(color[1]);
        pixel[fast.blue] = to_byte(color[2]);
        pixel[fast.fourth] = if fast.alpha { to_byte(alpha) } else { 255 };
    }

    pub(super) fn write_slots(&self, pixel: &mut [u8], color: [f32; 4]) {
        if let Some(model) = self.model {
            return self.write_managed(model, pixel, color);
        }
        let mut color = color;
        let alpha = color[3];
        if !self.premultiplied && self.has_alpha() {
            for channel in &mut color[..3] {
                *channel = if alpha > 0.0 { *channel / alpha } else { 0.0 };
            }
        }
        for (index, slot) in self.slots[..self.channel_count()].iter().enumerate() {
            let value = match slot {
                Slot::Red => color[0],
                Slot::Green => color[1],
                Slot::Blue => color[2],
                Slot::Gray => 0.299 * color[0] + 0.587 * color[1] + 0.114 * color[2],
                Slot::Alpha => color[3],
                Slot::Skip => 1.0,
                // Indexed contexts are never created, so this branch is unreachable in practice.
                Slot::Index | Slot::Black => 0.0,
            };
            self.write_channel(pixel, index, value);
        }
    }
}

pub struct Bitmap {
    pub width: usize,
    pub height: usize,
    pub bits_per_pixel: usize,
    pub bytes_per_row: usize,
    pub info: u32,
    pub space: Space,
    pub data: Vec<u8>,
}

impl Bitmap {
    pub fn layout(&self) -> Option<Layout> {
        let bits_per_component = if self.info & FLOAT_COMPONENTS != 0 { 32 } else { 8 };
        layout(self.space, bits_per_component, self.bits_per_pixel, self.info)
    }

    pub(super) fn pixel(&self, layout: &Layout, x: usize, row: usize) -> [f32; 4] {
        let at = row * self.bytes_per_row + x * layout.bytes;
        layout.read(&self.data[at..at + layout.bytes])
    }

    /// Samples the bitmap bilinearly at `(across, down)` in `0..=1`, with `down` from the top row.
    pub(super) fn sample(&self, layout: &Layout, across: f64, down: f64) -> [f32; 4] {
        let x = (across * self.width as f64 - 0.5).clamp(0.0, self.width as f64 - 1.0);
        let y = (down * self.height as f64 - 0.5).clamp(0.0, self.height as f64 - 1.0);
        let (x0, y0) = (x.floor() as usize, y.floor() as usize);
        let (x1, y1) = ((x0 + 1).min(self.width - 1), (y0 + 1).min(self.height - 1));
        let (frac_x, frac_y) = ((x - x0 as f64) as f32, (y - y0 as f64) as f32);
        let mix = |first: [f32; 4], second: [f32; 4], weight: f32| {
            [0, 1, 2, 3].map(|i| first[i] + (second[i] - first[i]) * weight)
        };
        let top = mix(self.pixel(layout, x0, y0), self.pixel(layout, x1, y0), frac_x);
        let bottom = mix(self.pixel(layout, x0, y1), self.pixel(layout, x1, y1), frac_x);
        mix(top, bottom, frac_y)
    }

    /// Expands an indexed bitmap into 32-bit RGBX bytes for fast drawing, or `None` if not indexed.
    pub fn unindexed(&self) -> Option<Bitmap> {
        let Space::Indexed(palette) = self.space else {
            return None;
        };
        let mut data = Vec::with_capacity(self.width * self.height * 4);
        for row in 0..self.height {
            for &index in &self.data[row * self.bytes_per_row..row * self.bytes_per_row + self.width] {
                let [red, green, blue] = palette[index as usize];
                data.extend_from_slice(&[red, green, blue, 255]);
            }
        }
        Some(Bitmap {
            width: self.width,
            height: self.height,
            bits_per_pixel: 32,
            bytes_per_row: self.width * 4,
            info: NONE_SKIP_LAST,
            space: Space::Rgb,
            data,
        })
    }

    /// Whether every pixel is wholly see-through, so that drawing the picture changes nothing. Stops at the
    /// first pixel that shows (within a few pixels of it).
    pub fn shows_nothing(&self) -> bool {
        let Some(layout) = self.layout().filter(Layout::has_alpha) else {
            return false;
        };
        let row = self.width * layout.bytes;
        if row == 0 || self.height == 0 || self.bytes_per_row < row {
            return false;
        }
        let mut rows = self.data.chunks(self.bytes_per_row).take(self.height);
        match layout.fast.filter(|fast| fast.alpha) {
            // Four bytes a pixel: sixteen pixels are looked at together, which the processor does at once.
            Some(fast) => rows.all(|line| {
                line[..row]
                    .chunks(64)
                    .all(|block| block.chunks_exact(4).fold(0, |any, pixel| any | pixel[fast.fourth]) == 0)
            }),
            None => rows.all(|line| {
                line[..row]
                    .chunks_exact(layout.bytes)
                    .all(|pixel| layout.unpack(pixel)[3] <= 0.0)
            }),
        }
    }

    /// Converts all rows top-to-bottom into packed straight RGBA bytes with no row padding.
    pub fn straight_rgba(&self) -> Option<Vec<u8>> {
        let layout = self.layout()?;
        if self.width == 0 || self.height == 0 {
            return Some(Vec::new());
        }
        // Four-byte layouts convert via a lookup table matching `read_straight` + `to_byte`.
        if let (Some(fast), 4) = (layout.fast, layout.bytes) {
            let table = straight_table();
            let mut out = vec![0u8; self.width * self.height * 4];
            for (row, to) in out.chunks_exact_mut(self.width * 4).enumerate() {
                let from = &self.data[row * self.bytes_per_row..row * self.bytes_per_row + self.width * 4];
                for (pixel, target) in from.chunks_exact(4).zip(to.chunks_exact_mut(4)) {
                    let alpha = if fast.alpha { pixel[fast.fourth] } else { 255 };
                    let line = if layout.premultiplied && fast.alpha {
                        alpha as usize * 256
                    } else {
                        255 * 256
                    };
                    target[0] = table[line + pixel[fast.red] as usize];
                    target[1] = table[line + pixel[fast.green] as usize];
                    target[2] = table[line + pixel[fast.blue] as usize];
                    target[3] = table[255 * 256 + alpha as usize];
                }
            }
            return Some(out);
        }
        self.straight_rgba_each(&layout)
    }

    /// Converts all rows into straight RGBA one pixel at a time for any supported layout.
    pub(super) fn straight_rgba_each(&self, layout: &Layout) -> Option<Vec<u8>> {
        let mut out = Vec::with_capacity(self.width * self.height * 4);
        for row in 0..self.height {
            for x in 0..self.width {
                let at = row * self.bytes_per_row + x * layout.bytes;
                out.extend(layout.read_straight(&self.data[at..at + layout.bytes]).map(to_byte));
            }
        }
        Some(out)
    }
}

/// Computes the memory layout of an 8-bit integer or 32-bit float format, or `None` if unsupported.
pub fn layout(space: Space, bits_per_component: usize, bits_per_pixel: usize, info: u32) -> Option<Layout> {
    use Slot::*;
    let float_32 = info & FLOAT_COMPONENTS != 0;
    let valid_depth = (bits_per_component == 8 && !float_32) || (bits_per_component == 32 && float_32);
    if !valid_depth {
        return None;
    }
    let alpha = info & ALPHA_MASK;
    let order = info & ORDER_MASK;
    // A converted space stores its numbers where sRGB or gray would store theirs.
    let (shape, model) = match space {
        Space::Managed(model) => match model.components() {
            1 => (Space::Gray, Some(model)),
            4 => (Space::None, Some(model)),
            _ => (Space::Rgb, Some(model)),
        },
        other => (other, None),
    };
    let list: &[Slot] = match (shape, alpha) {
        (Space::None, ALPHA_NONE) if model.is_some() => &[Red, Green, Blue, Black],
        (Space::Rgb, ALPHA_NONE) => &[Red, Green, Blue],
        (Space::Rgb, PREMULTIPLIED_LAST | ALPHA_LAST) => &[Red, Green, Blue, Alpha],
        (Space::Rgb, PREMULTIPLIED_FIRST | ALPHA_FIRST) => &[Alpha, Red, Green, Blue],
        (Space::Rgb, NONE_SKIP_LAST) => &[Red, Green, Blue, Skip],
        (Space::Rgb, NONE_SKIP_FIRST) => &[Skip, Red, Green, Blue],
        (Space::Gray, ALPHA_NONE) => &[Gray],
        (Space::Gray, PREMULTIPLIED_LAST | ALPHA_LAST) => &[Gray, Alpha],
        (Space::Gray, PREMULTIPLIED_FIRST | ALPHA_FIRST) => &[Alpha, Gray],
        (Space::Gray, NONE_SKIP_LAST) => &[Gray, Skip],
        (Space::Gray, NONE_SKIP_FIRST) => &[Skip, Gray],
        (Space::None, ALPHA_ONLY) => &[Alpha],
        (Space::Indexed(_), ALPHA_NONE) if !float_32 => &[Index],
        _ => return None,
    };
    let palette = match space {
        Space::Indexed(palette) => Some(palette),
        _ => None,
    };
    let channel_bytes = if float_32 { 4 } else { 1 };
    if bits_per_pixel != list.len() * channel_bytes * 8 {
        return None;
    }
    let mut slots = [Skip; 4];
    slots[..list.len()].copy_from_slice(list);
    let mut big_endian = false;
    if float_32 {
        match order {
            0 | ORDER_32_LITTLE => {}
            ORDER_32_BIG => big_endian = true,
            _ => return None,
        }
    } else {
        match order {
            0 | ORDER_32_BIG if order == 0 || list.len() == 4 => {}
            ORDER_32_LITTLE if list.len() == 4 => slots.reverse(),
            _ => return None,
        }
    }
    let find_slot = |wanted: Slot| slots.iter().position(|&slot| slot == wanted);
    let fast = match (
        list.len(),
        find_slot(Red),
        find_slot(Green),
        find_slot(Blue),
        find_slot(Alpha).or(find_slot(Skip)),
    ) {
        (4, Some(red), Some(green), Some(blue), Some(fourth)) if model.is_none() && !float_32 => Some(Fast {
            red,
            green,
            blue,
            fourth,
            alpha: slots[fourth] == Alpha,
        }),
        _ => None,
    };
    Some(Layout {
        slots,
        bytes: list.len() * channel_bytes,
        premultiplied: matches!(alpha, PREMULTIPLIED_LAST | PREMULTIPLIED_FIRST),
        float_32,
        big_endian,
        fast,
        palette,
        model,
    })
}

/// Interns a 256-entry RGB palette for the lifetime of the process so images can share it.
pub(super) fn palette_ref(colours: &[[u8; 3]]) -> &'static Palette {
    static KEPT: Mutex<Vec<&'static Palette>> = Mutex::new(Vec::new());
    let mut palette = [[0u8; 3]; 256];
    for (slot, colour) in palette.iter_mut().zip(colours) {
        *slot = *colour;
    }
    let mut kept = KEPT.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(&found) = kept.iter().find(|&&existing| *existing == palette) {
        return found;
    }
    let made: &'static Palette = Box::leak(Box::new(palette));
    kept.push(made);
    made
}

/// Reports whether `CGBitmapContextCreate` supports drawing into this format on iOS.
pub(super) fn context_supported(space: Space, bits_per_pixel: usize, info: u32) -> bool {
    let alpha = info & ALPHA_MASK;
    let scale = if info & FLOAT_COMPONENTS != 0 { 4 } else { 1 };
    match space {
        Space::Rgb => {
            bits_per_pixel == 32 * scale
                && matches!(
                    alpha,
                    PREMULTIPLIED_LAST | PREMULTIPLIED_FIRST | NONE_SKIP_LAST | NONE_SKIP_FIRST
                )
        }
        Space::Gray => bits_per_pixel == 8 * scale && alpha == ALPHA_NONE,
        Space::None => bits_per_pixel == 8 * scale && alpha == ALPHA_ONLY,
        Space::Indexed(_) => false,
        Space::Managed(model) => match model.components() {
            1 => context_supported(Space::Gray, bits_per_pixel, info),
            4 => bits_per_pixel == 32 * scale && alpha == ALPHA_NONE,
            _ => context_supported(Space::Rgb, bits_per_pixel, info),
        },
    }
}

pub(super) fn to_byte(value: f32) -> u8 {
    (value.clamp(0.0, 1.0) * 255.0 + 0.5) as u8
}

/// Composites a premultiplied `source` color over a premultiplied `destination` color.
pub(super) fn over(source: [f32; 4], destination: [f32; 4]) -> [f32; 4] {
    let keep = 1.0 - source[3];
    [
        source[0] + destination[0] * keep,
        source[1] + destination[1] * keep,
        source[2] + destination[2] * keep,
        source[3] + destination[3] * keep,
    ]
}

pub(super) fn scaled(color: [f32; 4], factor: f32) -> [f32; 4] {
    [
        color[0] * factor,
        color[1] * factor,
        color[2] * factor,
        color[3] * factor,
    ]
}

pub(super) fn premultiply(color: [f64; 4]) -> [f32; 4] {
    [
        (color[0] * color[3]) as f32,
        (color[1] * color[3]) as f32,
        (color[2] * color[3]) as f32,
        color[3] as f32,
    ]
}

/// Reads one 4-byte pixel as premultiplied channels at `FIX` fixed-point scale.
#[inline(always)]
pub(super) fn premul_fix(data: &[u8], fast: Fast, premul: bool, at: usize) -> (u32, u32, u32, u32) {
    let red = data[at + fast.red] as u32;
    let green = data[at + fast.green] as u32;
    let blue = data[at + fast.blue] as u32;
    let alpha = if fast.alpha { data[at + fast.fourth] as u32 } else { 255 };
    if premul {
        (
            (red * alpha * FIX + 127) / 255,
            (green * alpha * FIX + 127) / 255,
            (blue * alpha * FIX + 127) / 255,
            alpha * FIX,
        )
    } else {
        (red * FIX, green * FIX, blue * FIX, alpha * FIX)
    }
}

/// Blends `first` toward `second` by `weight / FIX` (both values at `FIX` scale, rounded).
#[inline(always)]
pub(super) fn mix_fix(first: u32, second: u32, weight: u32) -> u32 {
    (first * (FIX - weight) + second * weight + (FIX >> 1)) >> 7
}

/// Lookup table of `to_byte(color / alpha)` for every `(alpha, color)` byte pair.
fn straight_table() -> &'static [u8] {
    static TABLE: OnceLock<Vec<u8>> = OnceLock::new();
    TABLE.get_or_init(|| {
        let mut table = vec![0u8; 256 * 256];
        for alpha_byte in 0..256usize {
            let alpha = alpha_byte as f32 / 255.0;
            for value_byte in 0..256usize {
                let channel = value_byte as f32 / 255.0;
                table[alpha_byte * 256 + value_byte] = to_byte(if alpha > 0.0 { channel / alpha } else { 0.0 });
            }
        }
        table
    })
}
