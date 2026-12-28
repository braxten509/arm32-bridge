//! Packed pictures, colors and data files: the `Assets.car` that Xcode makes of an app's asset catalog.
//!
//! Used by `crate::apple::screens` (`UIImage`, `UIColor` and `NSDataAsset` by name) and by the sprite and
//! texture classes in `crate::apple::graphics`. Uses `crate::apple::graphics::drawing` bitmaps.
//!
//! Main parts, in order: submodules, `Picture`, the opened packs, `picture`, `color`, `data`,
//! `atlas_names`, and the sheets that small pictures are cut from.

mod container;
mod entry;
pub mod pack;
mod photos;
mod plain_pixels;
mod tiles;
mod unpack;

use std::collections::HashMap;
use std::panic::AssertUnwindSafe;
use std::sync::{Arc, Mutex, OnceLock};

use super::drawing::{Bitmap, PREMULTIPLIED_LAST};
use container::small_u32;
use entry::{Entry, Kind, Link, Trim};
use pack::Pack;
pub use pack::Wanted;

const PACK_NAME: &str = "Assets.car";

const COLOR_MAGIC: &[u8] = b"RLOC";
const COLOR_SPACE_OFFSET: usize = 8;
const COLOR_COUNT_OFFSET: usize = 12;
const COLOR_VALUES_OFFSET: usize = 16;
const SPACE_WIDE: usize = 3;
const SPACE_LINEAR: usize = 5;
const SPACE_MASK: usize = 0xFF;

/// Unpacked sheets are kept up to this many bytes together, as their pictures are asked for in turn.
const MOST_SHEET_BYTES: usize = 32 << 20;

/// A picture out of a pack, in the version that fits the device.
pub struct Picture {
    pub bitmap: Bitmap,
    pub scale: f64,
    /// `UIImageRenderingMode`: 0 automatic, 1 original, 2 template.
    pub rendering_mode: i64,
    /// A stretchable picture's cap insets (top, left, bottom, right) and whether its middle tiles.
    pub caps: Option<([f64; 4], bool)>,
    /// `alignmentRectInsets`: top, left, bottom, right.
    pub aligned: [f64; 4],
}

/// The pack in `folder`, opened once; `None` when the folder has none.
fn pack_of(folder: &str) -> Option<Arc<Pack>> {
    type Opened = HashMap<String, Option<Arc<Pack>>>;
    static PACKS: OnceLock<Mutex<Opened>> = OnceLock::new();
    let mut packs = PACKS
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(known) = packs.get(folder) {
        return known.clone();
    }
    let path = format!("{folder}/{PACK_NAME}");
    let opened = Pack::open(&path).map(Arc::new);
    if opened.is_none() && std::path::Path::new(&path).is_file() {
        crate::log!("{path}: this picture pack can't be read");
    }
    packs.insert(folder.to_string(), opened.clone());
    opened
}

/// The picture called `name` in `folder`'s pack.
pub fn picture(folder: &str, name: &str, wanted: &Wanted) -> Option<Picture> {
    let pack = pack_of(folder)?;
    let versions = pack.best(name, Kind::Picture, wanted);
    // A damaged pack may break rules nobody thought of: that costs one picture, not the game.
    let found = versions.iter().find_map(|entry| {
        std::panic::catch_unwind(AssertUnwindSafe(|| whole_picture(folder, &pack, entry))).unwrap_or(None)
    });
    if found.is_none() && !versions.is_empty() {
        crate::log!("picture {name} in {folder}/{PACK_NAME}: packed in a way that can't be read here");
    }
    found
}

fn whole_picture(folder: &str, pack: &Pack, entry: &Entry) -> Option<Picture> {
    let bitmap = match entry.link() {
        Some(link) => {
            let kept = cut_from_sheet(folder, pack, &link)?;
            match entry.trim() {
                Some(trim) => with_empty_edges(&kept, &trim)?,
                None => kept,
            }
        }
        None => unpack::picture(entry)?,
    };
    Some(Picture {
        bitmap,
        scale: if entry.scale > 0.0 { entry.scale } else { 1.0 },
        rendering_mode: entry.rendering_mode(),
        caps: entry.caps(),
        aligned: entry.aligned(),
    })
}

/// The color called `name`, as red, green, blue and alpha in (extended) sRGB.
pub fn color(folder: &str, name: &str, wanted: &Wanted) -> Option<[f64; 4]> {
    let entry = pack_of(folder)?.best(name, Kind::Color, wanted).into_iter().next()?;
    let body = entry.body;
    if !body.starts_with(COLOR_MAGIC) {
        return None;
    }
    let value = |index: usize| {
        let at = COLOR_VALUES_OFFSET + index * size_of::<f64>();
        Some(f64::from_le_bytes(
            body.get(at..at + size_of::<f64>())?.try_into().ok()?,
        ))
    };
    if small_u32(body, COLOR_COUNT_OFFSET)? < 4 {
        let gray = value(0)?;
        return Some([gray, gray, gray, value(1).unwrap_or(1.0)]);
    }
    let [red, green, blue, alpha] = [value(0)?, value(1)?, value(2)?, value(3)?];
    let [red, green, blue] = match small_u32(body, COLOR_SPACE_OFFSET)? & SPACE_MASK {
        SPACE_WIDE => standard_from_wide([red, green, blue]),
        SPACE_LINEAR => [red, green, blue].map(to_curve),
        _ => [red, green, blue],
    };
    Some([red, green, blue, alpha])
}

/// The data file called `name` and its type identifier.
pub fn data(folder: &str, name: &str, wanted: &Wanted) -> Option<(Vec<u8>, Option<String>)> {
    let entry = pack_of(folder)?.best(name, Kind::Data, wanted).into_iter().next()?;
    Some((unpack::file(&entry)?, entry.type_identifier()))
}

/// The names of the pictures in the sprite atlas called `name`.
pub fn atlas_names(folder: &str, name: &str) -> Vec<String> {
    pack_of(folder).map_or_else(Vec::new, |pack| pack.atlas_names(name))
}

// ----- Sheets -----

/// One unpacked sheet: its pack's folder, its key, and its pixels.
type KeptSheet = (String, Vec<(u16, u16)>, Arc<Bitmap>);

fn cut_from_sheet(folder: &str, pack: &Pack, link: &Link) -> Option<Bitmap> {
    let sheet = sheet(folder, pack, link)?;
    let [left, bottom, width, height] = link.rectangle;
    let top = sheet.height.checked_sub(bottom.checked_add(height)?)?;
    if width == 0 || height == 0 || left.checked_add(width)? > sheet.width {
        return None;
    }
    let pixel_bytes = sheet.bits_per_pixel / 8;
    let mut data = Vec::with_capacity(width * height * pixel_bytes);
    for row in sheet.data.chunks_exact(sheet.bytes_per_row).skip(top).take(height) {
        data.extend_from_slice(&row[left * pixel_bytes..(left + width) * pixel_bytes]);
    }
    Some(Bitmap {
        width,
        height,
        bits_per_pixel: sheet.bits_per_pixel,
        bytes_per_row: width * pixel_bytes,
        info: sheet.info,
        space: sheet.space,
        data,
    })
}

/// Puts a trimmed sprite back in its place on an empty picture of the full size.
fn with_empty_edges(kept: &Bitmap, trim: &Trim) -> Option<Bitmap> {
    let fits = trim.left.checked_add(kept.width)? <= trim.width && trim.top.checked_add(kept.height)? <= trim.height;
    if !fits || trim.width.checked_mul(trim.height)? > unpack::MOST_PIXELS {
        return None;
    }
    let pixel_bytes = kept.bits_per_pixel / 8;
    let bytes_per_row = trim.width * pixel_bytes;
    let mut data = vec![0; bytes_per_row * trim.height];
    for (row, pixels) in kept.data.chunks_exact(kept.bytes_per_row).enumerate() {
        let start = (trim.top + row) * bytes_per_row + trim.left * pixel_bytes;
        data[start..start + pixels.len()].copy_from_slice(pixels);
    }
    Some(Bitmap {
        width: trim.width,
        height: trim.height,
        bits_per_pixel: kept.bits_per_pixel,
        bytes_per_row,
        info: PREMULTIPLIED_LAST,
        space: kept.space,
        data,
    })
}

fn sheet(folder: &str, pack: &Pack, link: &Link) -> Option<Arc<Bitmap>> {
    /// The most recently used sheets, newest last.
    static KEPT: Mutex<Vec<KeptSheet>> = Mutex::new(Vec::new());
    let kept = || KEPT.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    {
        let mut kept = kept();
        if let Some(place) = kept
            .iter()
            .position(|(from, key, _)| from == folder && *key == link.key)
        {
            let found = kept.remove(place);
            let bitmap = found.2.clone();
            kept.push(found);
            return Some(bitmap);
        }
    }
    let entry: Entry = pack.sheet(link)?;
    let bitmap = Arc::new(unpack::picture(&entry)?);
    let mut kept = kept();
    // Another thread may have unpacked the same sheet meanwhile.
    kept.retain(|(from, key, _)| from != folder || *key != link.key);
    kept.push((folder.to_string(), link.key.clone(), bitmap.clone()));
    let mut total: usize = kept.iter().map(|(_, _, sheet)| sheet.data.len()).sum();
    while total > MOST_SHEET_BYTES && kept.len() > 1 {
        total -= kept.remove(0).2.data.len();
    }
    Some(bitmap)
}

// ----- Color spaces -----

/// sRGB's curve, continued the same way below zero.
fn to_curve(linear: f64) -> f64 {
    let size = linear.abs();
    let curved = if size <= 0.0031308 {
        size * 12.92
    } else {
        1.055 * size.powf(1.0 / 2.4) - 0.055
    };
    curved.copysign(linear)
}

fn from_curve(curved: f64) -> f64 {
    let size = curved.abs();
    let linear = if size <= 0.04045 {
        size / 12.92
    } else {
        ((size + 0.055) / 1.055).powf(2.4)
    };
    linear.copysign(curved)
}

/// Display P3 numbers in extended sRGB, where strong colors reach past 0 and 1.
pub(crate) fn standard_from_wide(wide: [f64; 3]) -> [f64; 3] {
    /// The two sets of primaries share one white point, so each row adds up to 1.
    const TO_STANDARD: [[f64; 3]; 3] = [
        [1.224_940_2, -0.224_940_2, 0.0],
        [-0.042_056_9, 1.042_056_9, 0.0],
        [-0.019_637_6, -0.078_636_1, 1.098_273_7],
    ];
    let linear = wide.map(from_curve);
    TO_STANDARD.map(|row| to_curve(row.iter().zip(linear).map(|(weight, value)| weight * value).sum()))
}
