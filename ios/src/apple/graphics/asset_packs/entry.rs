//! One entry of a pack: a picture in one version, a sheet of small pictures, a color or a data file.
//!
//! An entry has a fixed header ("ISTC"), a list of tagged extras (caps, edges, a link into a sheet),
//! and its body. All numbers are little-endian.
//!
//! Used by `super::{pack, unpack, mod}`. Uses `super::container`'s number readers.
//!
//! Main parts, in order: format constants, `Kind`, `Link`, `Entry` with `read` and its getters.

use super::container::{small_u16, small_u32};

const MAGIC: &[u8] = b"ISTC";
const HEADER_BYTES: usize = 184;
const FLAGS_OFFSET: usize = 8;
const WIDTH_OFFSET: usize = 12;
const HEIGHT_OFFSET: usize = 16;
const SCALE_OFFSET: usize = 20;
const PIXEL_KIND_OFFSET: usize = 24;
const LAYOUT_OFFSET: usize = 36;
const EXTRAS_LENGTH_OFFSET: usize = 168;
const BODY_LENGTH_OFFSET: usize = 180;
/// The header keeps the screen scale in hundredths.
const SCALE_STEPS: f64 = 100.0;

const EXTRA_SLICES: usize = 1001;
const EXTRA_EDGES: usize = 1003;
const EXTRA_TYPE: usize = 1005;
const EXTRA_LINK: usize = 1010;
const EXTRA_TRIM: usize = 1011;
const EXTRA_NAMES: usize = 1013;
const SLICE_BYTES: usize = 16;

const LAYOUT_DATA: u16 = 1000;
const LAYOUT_LINK: u16 = 1003;
const LAYOUT_SHEET: u16 = 1004;
const LAYOUT_COLOR: u16 = 1009;
const FIRST_PICTURE_LAYOUT: u16 = 10;
const LAST_PICTURE_LAYOUT: u16 = 40;
const LAYOUT_ACROSS_TILE: u16 = 20;
const LAYOUT_ACROSS_LAST: u16 = 22;
const LAYOUT_DOWN_TILE: u16 = 23;
const LAYOUT_DOWN_LAST: u16 = 25;
const LAYOUT_NINE_TILE: u16 = 30;
const LAYOUT_NINE_LAST: u16 = 34;

const TRIM_FULL_SIZE_OFFSET: usize = 8;
const TRIM_KEPT_PLACE_OFFSET: usize = 16;

const LINK_MAGIC: &[u8] = b"KLNI";
const LINK_RECTANGLE_OFFSET: usize = 8;
const LINK_LAYOUT_OFFSET: usize = 24;
const LINK_KEY_LENGTH_OFFSET: usize = 26;
const LINK_KEY_OFFSET: usize = 30;

/// `UIImageRenderingMode`, from the two flag bits that hold original, template or automatic.
const RENDERING_SHIFT: usize = 3;
const RENDERING_MODES: [i64; 4] = [1, 2, 0, 0];

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    Picture,
    Sheet,
    Color,
    Data,
    Other,
}

/// Where a small picture lies inside a sheet: the sheet's key and a rectangle in pixels.
pub struct Link {
    /// (attribute, value) pairs; attributes left out are 0.
    pub key: Vec<(u16, u16)>,
    /// Left, bottom, width and height; the sheet's rows are counted from its bottom.
    pub rectangle: [usize; 4],
    layout: u16,
}

/// How a sprite's empty edges were cut off before packing, in pixels counted from the top left.
pub struct Trim {
    pub width: usize,
    pub height: usize,
    pub left: usize,
    pub top: usize,
}

pub struct Entry {
    pub width: usize,
    pub height: usize,
    pub scale: f64,
    /// The four letters naming the pixels or the file, such as `ARGB`, `GA8 ` or `JPEG`.
    pub pixels: [u8; 4],
    flags: usize,
    layout: u16,
    extras: &'static [u8],
    pub body: &'static [u8],
}

impl Entry {
    pub fn read(bytes: &'static [u8]) -> Option<Entry> {
        if !bytes.starts_with(MAGIC) {
            return None;
        }
        let extras_end = HEADER_BYTES.checked_add(small_u32(bytes, EXTRAS_LENGTH_OFFSET)?)?;
        let body_end = extras_end.checked_add(small_u32(bytes, BODY_LENGTH_OFFSET)?)?;
        let mut pixels: [u8; 4] = bytes.get(PIXEL_KIND_OFFSET..PIXEL_KIND_OFFSET + 4)?.try_into().ok()?;
        pixels.reverse();
        Some(Entry {
            width: small_u32(bytes, WIDTH_OFFSET)?,
            height: small_u32(bytes, HEIGHT_OFFSET)?,
            scale: small_u32(bytes, SCALE_OFFSET)? as f64 / SCALE_STEPS,
            pixels,
            flags: small_u32(bytes, FLAGS_OFFSET)?,
            layout: small_u16(bytes, LAYOUT_OFFSET)?,
            extras: bytes.get(HEADER_BYTES..extras_end)?,
            body: bytes.get(extras_end..body_end.min(bytes.len()))?,
        })
    }

    pub fn kind(&self) -> Kind {
        match self.layout {
            FIRST_PICTURE_LAYOUT..=LAST_PICTURE_LAYOUT | LAYOUT_LINK => Kind::Picture,
            LAYOUT_SHEET => Kind::Sheet,
            LAYOUT_COLOR => Kind::Color,
            LAYOUT_DATA => Kind::Data,
            _ => Kind::Other,
        }
    }

    pub fn rendering_mode(&self) -> i64 {
        RENDERING_MODES[self.flags >> RENDERING_SHIFT & 3]
    }

    /// The body of the extra tagged `wanted`.
    fn extra(&self, wanted: usize) -> Option<&'static [u8]> {
        let mut at = 0;
        loop {
            let tag = small_u32(self.extras, at)?;
            let length = small_u32(self.extras, at + 4)?;
            let body = self.extras.get(at + 8..(at + 8).checked_add(length)?)?;
            if tag == wanted {
                return Some(body);
            }
            at += 8 + length;
        }
    }

    pub fn link(&self) -> Option<Link> {
        let body = self.extra(EXTRA_LINK).filter(|body| body.starts_with(LINK_MAGIC))?;
        let side = |index: usize| small_u32(body, LINK_RECTANGLE_OFFSET + index * 4);
        let length = small_u32(body, LINK_KEY_LENGTH_OFFSET)?;
        let pairs = body.get(LINK_KEY_OFFSET..LINK_KEY_OFFSET + length)?;
        Some(Link {
            key: pairs
                .chunks_exact(4)
                .map(|pair| {
                    (
                        u16::from_le_bytes([pair[0], pair[1]]),
                        u16::from_le_bytes([pair[2], pair[3]]),
                    )
                })
                .take_while(|&(attribute, _)| attribute != 0)
                .collect(),
            rectangle: [side(0)?, side(1)?, side(2)?, side(3)?],
            layout: small_u16(body, LINK_LAYOUT_OFFSET)?,
        })
    }

    /// The full size of a sprite without its empty edges, and where the kept part belongs.
    pub fn trim(&self) -> Option<Trim> {
        let body = self.extra(EXTRA_TRIM)?;
        Some(Trim {
            width: small_u32(body, TRIM_FULL_SIZE_OFFSET)?,
            height: small_u32(body, TRIM_FULL_SIZE_OFFSET + 4)?,
            left: small_u32(body, TRIM_KEPT_PLACE_OFFSET)?,
            top: small_u32(body, TRIM_KEPT_PLACE_OFFSET + 4)?,
        })
    }

    /// The stretchable picture's cap insets in points (top, left, bottom, right), and whether its middle tiles.
    pub fn caps(&self) -> Option<([f64; 4], bool)> {
        let layout = match self.link() {
            Some(link) => link.layout,
            None => self.layout,
        };
        let slices = self.extra(EXTRA_SLICES)?;
        // Slices run from the top left, row by row, each as x, y, width, height.
        let side = |slice: usize, part: usize| {
            small_u32(slices, 4 + slice * SLICE_BYTES + part * 4).map(|pixels| pixels as f64 / self.scale.max(1.0))
        };
        let (width, height) = (2, 3);
        match layout {
            LAYOUT_ACROSS_TILE..=LAYOUT_ACROSS_LAST => Some((
                [0.0, side(0, width)?, 0.0, side(2, width)?],
                layout == LAYOUT_ACROSS_TILE,
            )),
            LAYOUT_DOWN_TILE..=LAYOUT_DOWN_LAST => Some((
                [side(0, height)?, 0.0, side(2, height)?, 0.0],
                layout == LAYOUT_DOWN_TILE,
            )),
            LAYOUT_NINE_TILE..=LAYOUT_NINE_LAST => Some((
                [side(0, height)?, side(0, width)?, side(6, height)?, side(2, width)?],
                layout == LAYOUT_NINE_TILE,
            )),
            _ => None,
        }
    }

    /// `alignmentRectInsets` in points: top, left, bottom, right.
    pub fn aligned(&self) -> [f64; 4] {
        let edge = |index: usize| {
            let pixels = self
                .extra(EXTRA_EDGES)
                .and_then(|edges| small_u32(edges, 4 + index * 4));
            pixels.unwrap_or(0) as u32 as i32 as f64 / self.scale.max(1.0)
        };
        [edge(1), edge(0), edge(3), edge(2)]
    }

    /// A data file's type identifier, such as `public.json`.
    pub fn type_identifier(&self) -> Option<String> {
        let body = self.extra(EXTRA_TYPE)?;
        let length = small_u32(body, 0)?;
        let text = body.get(8..8usize.checked_add(length)?)?;
        Some(String::from_utf8_lossy(text).trim_end_matches('\0').to_string())
    }

    /// The picture names a sprite atlas lists.
    pub fn listed_names(&self) -> Option<Vec<String>> {
        let list = self.extra(EXTRA_NAMES)?;
        let mut at = 8;
        (0..small_u32(list, 0)?)
            .map(|_| {
                let length = small_u32(list, at)?;
                let name = list.get(at + 4..(at + 4).checked_add(length)?)?;
                at += 4 + length;
                Some(String::from_utf8_lossy(name).trim_end_matches('\0').to_string())
            })
            .collect()
    }
}
