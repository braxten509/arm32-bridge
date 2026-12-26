//! Hands pictures and PowerVR texture files to OpenGL for `GLKTextureLoader`.
//!
//! Used by `super::textures`. Uses `crate::apple::graphics::{eagl, opengl}`.
//!
//! Main parts, in order: `Texels` (one picture's pixels), `Texture`, `texture` and `unbind`, the
//! guard over the game's upload settings, and `PowerFile` (PVR files, versions 2 and 3).

use crate::apple::graphics::{eagl, opengl};

pub(super) const FLAT: u32 = 0x0DE1;
pub(super) const CUBE_MAP: u32 = 0x8513;
pub(super) const CUBE_SIDES: usize = 6;

const CUBE_FIRST_SIDE: u32 = 0x8515;
const MOST_FLAT_SIZE: u32 = 0x0D33;
const MOST_CUBE_SIZE: u32 = 0x851C;
const CURVED_COLORS: u32 = 0x8C43;
const LINEAR_WITH_MIPMAPS: u32 = 0x2703;
const BYTES_PER_PIXEL: usize = 4;

/// One picture's pixels: red, green, blue and alpha bytes, first row first.
pub(super) struct Texels {
    pub(super) width: usize,
    pub(super) height: usize,
    pub(super) bytes: Vec<u8>,
}

impl Texels {
    /// The six squares of a picture that has them below or beside each other.
    pub(super) fn six_sides(&self) -> Vec<Texels> {
        let row = self.width * BYTES_PER_PIXEL;
        if self.height == self.width * CUBE_SIDES {
            let side = row * self.width;
            let cut = |bytes: &[u8]| Texels {
                width: self.width,
                height: self.width,
                bytes: bytes.to_vec(),
            };
            return self.bytes.chunks_exact(side).map(cut).collect();
        }
        if self.width != self.height * CUBE_SIDES {
            return Vec::new();
        }
        let part = row / CUBE_SIDES;
        let cut = |index: usize| Texels {
            width: self.height,
            height: self.height,
            bytes: self
                .bytes
                .chunks_exact(row)
                .flat_map(|line| &line[index * part..(index + 1) * part])
                .copied()
                .collect(),
        };
        (0..CUBE_SIDES).map(cut).collect()
    }
}

/// A finished texture's facts.
pub(super) struct Texture {
    pub(super) name: u32,
    pub(super) target: u32,
    pub(super) width: usize,
    pub(super) height: usize,
    pub(super) levels: usize,
}

/// The game's upload settings, set to plain ones until this goes.
struct Settings {
    kept: Vec<(u32, i32)>,
    buffer: i32,
}

impl Settings {
    fn plain() -> Settings {
        let mut names = vec![(opengl::UNPACK_ALIGNMENT, 1)];
        let mut buffer = 0;
        if !eagl::current_is_es1() {
            names.extend([
                (opengl::UNPACK_ROW_LENGTH, 0),
                (opengl::UNPACK_SKIP_ROWS, 0),
                (opengl::UNPACK_SKIP_PIXELS, 0),
            ]);
            unsafe {
                opengl::glGetIntegerv(opengl::PIXEL_UNPACK_BUFFER_BINDING, &mut buffer);
                if buffer != 0 {
                    opengl::glBindBuffer(opengl::PIXEL_UNPACK_BUFFER, 0);
                }
            }
        }
        let swap = |(name, plain)| {
            let mut before = 0;
            unsafe {
                opengl::glGetIntegerv(name, &mut before);
                opengl::glPixelStorei(name, plain);
            }
            (name, before)
        };
        Settings {
            kept: names.into_iter().map(swap).collect(),
            buffer,
        }
    }
}

impl Drop for Settings {
    fn drop(&mut self) {
        unsafe {
            for &(name, value) in &self.kept {
                opengl::glPixelStorei(name, value);
            }
            if self.buffer != 0 {
                opengl::glBindBuffer(opengl::PIXEL_UNPACK_BUFFER, self.buffer as u32);
            }
        }
    }
}

/// A new texture of one picture or six sides. It stays bound, as Apple's loader leaves it.
pub(super) fn texture(target: u32, sides: &[Texels], mipmaps: bool, curved: bool) -> Option<Texture> {
    let first = sides.first()?;
    let (width, height) = (first.width, first.height);
    if !fits(target, width, height) {
        return None;
    }
    let old = eagl::current_is_es1();
    let _settings = Settings::plain();
    let name = new_texture(target, mipmaps && !old)?;
    let inside = if curved && !old { CURVED_COLORS } else { opengl::RGBA };
    for (index, side) in sides.iter().enumerate() {
        unsafe {
            opengl::glTexImage2D(
                side_target(target, index),
                0,
                inside as i32,
                width as i32,
                height as i32,
                0,
                opengl::RGBA,
                opengl::UNSIGNED_BYTE,
                side.bytes.as_ptr(),
            );
        }
    }
    let mut levels = 1;
    if mipmaps && !old {
        unsafe { opengl::glGenerateMipmap(target) };
        levels = width.max(height).ilog2() as usize + 1;
    }
    Some(Texture {
        name,
        target,
        width,
        height,
        levels,
    })
}

/// Leaves no texture bound, as Apple's loader does when it loads for later.
pub(super) fn unbind(target: u32) {
    unsafe { opengl::glBindTexture(target, 0) };
}

fn fits(target: u32, width: usize, height: usize) -> bool {
    let name = if target == CUBE_MAP {
        MOST_CUBE_SIZE
    } else {
        MOST_FLAT_SIZE
    };
    let mut most = 0;
    unsafe { opengl::glGetIntegerv(name, &mut most) };
    width > 0 && height > 0 && (most <= 0 || width.max(height) <= most as usize)
}

fn side_target(target: u32, index: usize) -> u32 {
    if target == CUBE_MAP {
        CUBE_FIRST_SIDE + index as u32
    } else {
        target
    }
}

fn new_texture(target: u32, mipmaps: bool) -> Option<u32> {
    let mut name = 0;
    let smaller = if mipmaps { LINEAR_WITH_MIPMAPS } else { opengl::LINEAR };
    unsafe {
        opengl::glGenTextures(1, &mut name);
        if name == 0 {
            return None;
        }
        opengl::glBindTexture(target, name);
        for (setting, value) in [
            (opengl::TEXTURE_MIN_FILTER, smaller),
            (opengl::TEXTURE_MAG_FILTER, opengl::LINEAR),
            (opengl::TEXTURE_WRAP_HORIZONTAL, opengl::CLAMP_TO_EDGE),
            (opengl::TEXTURE_WRAP_VERTICAL, opengl::CLAMP_TO_EDGE),
        ] {
            opengl::glTexParameteri(target, setting, value as i32);
        }
    }
    Some(name)
}

/// How a PowerVR file's pixels are stored.
#[derive(Clone, Copy)]
enum Format {
    /// OpenGL's number of a compressed format, and whether a pixel takes two bits (else four).
    Packed(u32, bool),
    /// OpenGL's format, kind of number, and bytes of a pixel.
    Plain(u32, u32, usize),
}

impl Format {
    fn level_bytes(self, width: usize, height: usize) -> usize {
        match self {
            Format::Packed(_, true) => width.max(16) * height.max(8) / 4,
            Format::Packed(_, false) => width.max(8) * height.max(8) / 2,
            Format::Plain(_, _, bytes) => width * height * bytes,
        }
    }
}

/// A PowerVR texture file (`.pvr`).
pub(super) struct PowerFile<'a> {
    format: Format,
    width: usize,
    height: usize,
    sides: usize,
    levels: usize,
    pub(super) alpha: bool,
    pixels: &'a [u8],
}

const HEADER_BYTES: usize = 52;
const VERSION_THREE: u32 = 0x0352_5650;
const VERSION_TWO_TAG: u32 = 0x2152_5650;
const VERSION_TWO_CUBE: u32 = 0x1000;

const BYTE: u32 = opengl::UNSIGNED_BYTE;
const SHORT_4444: u32 = 0x8033;
const SHORT_5551: u32 = 0x8034;
const SHORT_565: u32 = 0x8363;
const RGB: u32 = 0x1907;
const ALPHA: u32 = 0x1906;
const GRAY: u32 = 0x1909;
const GRAY_ALPHA: u32 = 0x190A;

impl<'a> PowerFile<'a> {
    /// Reads the file's start; `None` for any other file.
    pub(super) fn read(bytes: &'a [u8]) -> Option<PowerFile<'a>> {
        let word = |index: usize| {
            Some(u32::from_le_bytes(
                bytes.get(index * 4..index * 4 + 4)?.try_into().ok()?,
            ))
        };
        let mut file = if word(0)? == VERSION_THREE {
            let (format, alpha) = version_three_format(word(2)?, word(3)?)?;
            PowerFile {
                format,
                alpha,
                height: word(6)? as usize,
                width: word(7)? as usize,
                sides: word(10)? as usize,
                levels: word(11)? as usize,
                pixels: bytes.get(HEADER_BYTES + word(12)? as usize..)?,
            }
        } else if word(0)? as usize == HEADER_BYTES && word(11)? == VERSION_TWO_TAG {
            let (format, alpha) = version_two_format(word(4)?, word(10)? != 0)?;
            let cube = word(4)? & VERSION_TWO_CUBE != 0;
            PowerFile {
                format,
                alpha,
                height: word(1)? as usize,
                width: word(2)? as usize,
                sides: if cube { CUBE_SIDES } else { 1 },
                // This version counts the smaller pictures only.
                levels: word(3)? as usize + 1,
                pixels: bytes.get(HEADER_BYTES..)?,
            }
        } else {
            return None;
        };
        file.levels = file.levels.max(1);
        file.sides = if file.sides == CUBE_SIDES { CUBE_SIDES } else { 1 };
        Some(file)
    }

    /// Makes the texture, which stays bound; `None` when the file is cut short or too large.
    pub(super) fn texture(&self) -> Option<Texture> {
        let target = if self.sides == CUBE_SIDES { CUBE_MAP } else { FLAT };
        if !fits(target, self.width, self.height) || self.places().last()?.end > self.pixels.len() {
            return None;
        }
        let _settings = Settings::plain();
        let name = new_texture(target, self.levels > 1)?;
        for place in self.places() {
            self.upload(side_target(target, place.side), &place);
        }
        Some(Texture {
            name,
            target,
            width: self.width,
            height: self.height,
            levels: self.levels,
        })
    }

    /// Every side of every level, in the file's order.
    fn places(&self) -> Vec<Place> {
        let mut all = Vec::new();
        let mut start: usize = 0;
        for level in 0..self.levels.min(32) {
            let (width, height) = ((self.width >> level).max(1), (self.height >> level).max(1));
            for index in 0..self.sides {
                // Version 2 keeps each side's levels together, but games' cube maps have one level.
                let end = start.saturating_add(self.format.level_bytes(width, height));
                all.push(Place {
                    side: index,
                    level: level as i32,
                    width: width as i32,
                    height: height as i32,
                    start,
                    end,
                });
                start = end;
            }
        }
        all
    }

    fn upload(&self, target: u32, place: &Place) {
        let bytes = &self.pixels[place.start..place.end];
        let (level, width, height) = (place.level, place.width, place.height);
        match self.format {
            Format::Packed(format, _) => {
                let count = bytes.len() as i32;
                opengl::upload_compressed(target, level, format, width, height, count, bytes.as_ptr());
            }
            Format::Plain(format, kind, _) => unsafe {
                let inside = format as i32;
                opengl::glTexImage2D(target, level, inside, width, height, 0, format, kind, bytes.as_ptr());
            },
        }
    }
}

/// Where one side of one level is in the file.
struct Place {
    side: usize,
    level: i32,
    width: i32,
    height: i32,
    start: usize,
    end: usize,
}

const PACKED_RGB_FOUR: u32 = 0x8C00;
const PACKED_RGB_TWO: u32 = 0x8C01;
const PACKED_RGBA_FOUR: u32 = 0x8C02;
const PACKED_RGBA_TWO: u32 = 0x8C03;

/// The format, and whether it has alpha. The two words are a number, or letters and bit counts.
fn version_three_format(low: u32, high: u32) -> Option<(Format, bool)> {
    if high == 0 {
        return Some(match low {
            // The blocks of the first and third may have clear spots too, and Apple's loader says so.
            0 => (Format::Packed(PACKED_RGB_TWO, true), true),
            1 => (Format::Packed(PACKED_RGBA_TWO, true), true),
            2 => (Format::Packed(PACKED_RGB_FOUR, false), true),
            3 => (Format::Packed(PACKED_RGBA_FOUR, false), true),
            _ => return None,
        });
    }
    let (letters, bits) = (low.to_le_bytes(), high.to_le_bytes());
    Some(match (&letters, bits) {
        (b"rgba", [8, 8, 8, 8]) => (Format::Plain(opengl::RGBA, BYTE, 4), true),
        (b"rgba", [4, 4, 4, 4]) => (Format::Plain(opengl::RGBA, SHORT_4444, 2), true),
        (b"rgba", [5, 5, 5, 1]) => (Format::Plain(opengl::RGBA, SHORT_5551, 2), true),
        (b"rgb\0", [8, 8, 8, 0]) => (Format::Plain(RGB, BYTE, 3), false),
        (b"rgb\0", [5, 6, 5, 0]) => (Format::Plain(RGB, SHORT_565, 2), false),
        (b"l\0\0\0", [8, 0, 0, 0]) => (Format::Plain(GRAY, BYTE, 1), false),
        (b"a\0\0\0", [8, 0, 0, 0]) => (Format::Plain(ALPHA, BYTE, 1), true),
        (b"la\0\0", [8, 8, 0, 0]) => (Format::Plain(GRAY_ALPHA, BYTE, 2), true),
        _ => return None,
    })
}

fn version_two_format(flags: u32, has_alpha: bool) -> Option<(Format, bool)> {
    Some(match flags & 0xFF {
        0x10 => (Format::Plain(opengl::RGBA, SHORT_4444, 2), true),
        0x11 => (Format::Plain(opengl::RGBA, SHORT_5551, 2), true),
        0x12 => (Format::Plain(opengl::RGBA, BYTE, 4), true),
        0x13 => (Format::Plain(RGB, SHORT_565, 2), false),
        0x15 => (Format::Plain(RGB, BYTE, 3), false),
        0x16 => (Format::Plain(GRAY, BYTE, 1), false),
        0x17 => (Format::Plain(GRAY_ALPHA, BYTE, 2), true),
        0x18 if has_alpha => (Format::Packed(PACKED_RGBA_TWO, true), true),
        0x18 => (Format::Packed(PACKED_RGB_TWO, true), false),
        0x19 if has_alpha => (Format::Packed(PACKED_RGBA_FOUR, false), true),
        0x19 => (Format::Packed(PACKED_RGB_FOUR, false), false),
        _ => return None,
    })
}
