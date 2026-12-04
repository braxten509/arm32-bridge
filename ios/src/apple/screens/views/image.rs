//! `UIImage` loading, bundle file-list caching, dimension probing, and stretchable cap insets.
//!
//! Used by `views::mod` (re-exporting `ImageInfo`, `make_image`, `image_points`, `image_info`,
//! `clear_app_files`), `views::image_view`, `graphics::{drawing, pictures}`, and
//! `screens::{controls, nib, storyboard, tables}`.
//!
//! Uses `crate::apple::core_data::string`, `crate::apple::graphics::{drawing, geometry}`,
//! `crate::apple::screens::controls`, `crate::apple::shared::{counted, object}`,
//! `crate::apple_objects::runtime`, and `crate::loader::app_folder`.
//!
//! Main parts, in order: image constants and cache state, `ImageInfo`, public constructors and
//! accessors (`make_image`, `image_points`, `image_info`, `clear_app_files`), `register`,
//! file/dimension helpers, and `UIImage` Objective-C methods.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex, OnceLock};

use crate::apple::core_data::string;
use crate::apple::graphics::drawing;
use crate::apple::graphics::geometry::Size;
use crate::apple::screens::controls;
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::loader::app_folder;

const IMAGE_INSTANCE_SIZE: usize = 16;
const IMAGE_INFO_OFFSET: usize = 8;
const PNG_MIN_HEADER_BYTES: usize = 24;
const PNG_STANDARD_WIDTH_OFFSET: usize = 16;
const PNG_CGBI_WIDTH_OFFSET: usize = 32;
const SCALE_1X: f64 = 1.0;
const SCALE_2X: f64 = 2.0;
const SCALE_3X: f64 = 3.0;
const RESIZING_MODE_TILE: isize = 0;

/// The app folder's files, listed once per folder (an app's bundle files do not change).
static APP_FILES: Mutex<Option<HashMap<String, HashSet<String>>>> = Mutex::new(None);

/// Metadata and lazily decoded backing handles stored on every `UIImage` instance.
#[derive(Default)]
pub struct ImageInfo {
    /// The picture's file (`""` for pictures made in memory).
    pub path: String,
    /// Raw file bytes kept until `CGImage` is first decoded, then dropped to avoid holding pixels twice.
    pub bytes: Mutex<Option<Arc<Vec<u8>>>>,
    pub pixels: (u32, u32),
    pub scale: f64,
    /// `UIImageOrientation` (`0` = up).
    pub orientation: i64,
    /// A stretchable image's cap insets in points (top, left, bottom, right).
    pub caps: Option<[f64; 4]>,
    /// Whether the stretchable center is tiled instead of stretched (`UIImageResizingModeTile`).
    pub tile: bool,
    /// Backing `CGImage` created on demand by `graphics::drawing`.
    pub cg: OnceLock<Id>,
    /// Upright PNG cached on disk for Android screen display.
    pub picture_file: OnceLock<Option<String>>,
    /// Whether writing `picture_file` has started.
    pub picture_started: AtomicBool,
    /// Nine-patch PNG slice paths cached for stretchable images.
    pub part_files: OnceLock<Vec<Option<String>>>,
    /// Whether writing `part_files` has started.
    pub parts_started: AtomicBool,
}

/// Allocates a new reference-counted `UIImage` owning `info` with a +1 retain count.
pub fn make_image(info: ImageInfo) -> Id {
    let object = runtime::alloc_instance(runtime::class_named("UIImage"));
    unsafe { *((object + IMAGE_INFO_OFFSET) as *mut *mut ImageInfo) = Box::into_raw(Box::new(info)) };
    counted::track(object, drawing::ui_image_clean_up);
    object
}

/// Returns `image`'s size in points, swapping width and height for sideways EXIF orientations.
pub fn image_points(image: Id) -> Size {
    match image_info(image) {
        Some(info) => {
            let (w, h) = (info.pixels.0 as f64 / info.scale, info.pixels.1 as f64 / info.scale);
            if matches!(info.orientation, 2 | 3 | 6 | 7) {
                Size { width: h, height: w }
            } else {
                Size { width: w, height: h }
            }
        }
        None => Size::default(),
    }
}

/// Returns a reference to the `ImageInfo` backing `image`, or `None` for nil.
pub fn image_info(image: Id) -> Option<&'static ImageInfo> {
    if image == 0 {
        return None;
    }
    unsafe { (*((image + IMAGE_INFO_OFFSET) as *const *const ImageInfo)).as_ref() }
}

/// Clears cached app-folder listings for tests that create and remove temporary bundle files.
#[cfg(test)]
pub fn clear_app_files() {
    if let Some(folders) = APP_FILES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_mut()
    {
        folders.clear();
    }
}

/// Defines `UIImage` and attaches loading, sizing, and cap-inset methods.
pub(super) fn register() {
    let image = define_class("UIImage", "NSObject", IMAGE_INSTANCE_SIZE);
    class_methods(
        image,
        &[
            ("imageNamed:", image_named as usize),
            ("imageWithContentsOfFile:", image_with_contents_of_file as usize),
        ],
    );
    methods(
        image,
        &[
            ("initWithContentsOfFile:", image_init_with_contents_of_file as usize),
            ("size", image_size as usize),
            ("scale", image_scale as usize),
            ("resizableImageWithCapInsets:", image_resizable as usize),
            (
                "resizableImageWithCapInsets:resizingMode:",
                image_resizable_mode as usize,
            ),
            (
                "stretchableImageWithLeftCapWidth:topCapHeight:",
                image_stretchable as usize,
            ),
            ("leftCapWidth", image_left_cap_width as usize),
            ("topCapHeight", image_top_cap_height as usize),
            ("capInsets", image_cap_insets as usize),
        ],
    );
}

pub(super) fn image_from_path(path: &str) -> Id {
    // The file is read once: its size, orientation and pixels all come from
    // these bytes (the CGImage is read from them too, the first time).
    let Some(bytes) = std::fs::read(path).ok() else {
        crate::log!("image {path}: can't read its size");
        return 0;
    };
    let Some(pixels) = png_size(&bytes).or_else(|| image_dimensions_bytes(path, &bytes)) else {
        crate::log!("image {path}: can't read its size");
        return 0;
    };
    let scale = if path.contains("@3x") {
        SCALE_3X
    } else if path.contains("@2x") {
        SCALE_2X
    } else {
        SCALE_1X
    };
    // A photo's EXIF tag turns it, as UIImage reads it (the size is then swapped).
    let orientation = drawing::file_orientation(&bytes);
    make_image(ImageInfo {
        path: path.into(),
        bytes: Mutex::new(Some(Arc::new(bytes))),
        pixels,
        scale,
        orientation,
        ..Default::default()
    })
}

pub(super) extern "C" fn image_size(this: Id, _selector: Sel) -> Size {
    image_points(this)
}

fn png_size(bytes: &[u8]) -> Option<(u32, u32)> {
    if bytes.len() < PNG_MIN_HEADER_BYTES || &bytes[1..4] != b"PNG" {
        return None;
    }
    // Apple's crushed PNGs put a CgBI chunk before the header.
    let offset = if &bytes[12..16] == b"CgBI" {
        PNG_CGBI_WIDTH_OFFSET
    } else {
        PNG_STANDARD_WIDTH_OFFSET
    };
    let width = u32::from_be_bytes(bytes.get(offset..offset + 4)?.try_into().ok()?);
    let height = u32::from_be_bytes(bytes.get(offset + 4..offset + 8)?.try_into().ok()?);
    Some((width, height))
}

/// Reads an image's width and height from `bytes` using the format named by `path`'s extension.
fn image_dimensions_bytes(path: &str, bytes: &[u8]) -> Option<(u32, u32)> {
    let extension = std::path::Path::new(path).extension()?.to_str()?;
    let format = ::image::ImageFormat::from_extension(extension)?;
    ::image::ImageReader::with_format(std::io::Cursor::new(bytes), format)
        .into_dimensions()
        .ok()
}

/// Recursively lists every regular file under `folder` once so bundle lookups avoid repeated stats.
fn list_files(folder: &str) -> HashSet<String> {
    let mut files = HashSet::new();
    let mut pending = vec![folder.to_string()];
    while let Some(current_folder) = pending.pop() {
        let Ok(entries) = std::fs::read_dir(&current_folder) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let path = path.to_string_lossy().into_owned();
            match entry.file_type() {
                Ok(kind) if kind.is_dir() => pending.push(path),
                Ok(kind) if kind.is_file() => {
                    files.insert(path);
                }
                // A link counts only if it leads to a file (linked folders
                // aren't walked: a miss looks at the disk anyway).
                Ok(kind) if kind.is_symlink() && std::path::Path::new(&path).is_file() => {
                    files.insert(path);
                }
                _ => {}
            }
        }
    }
    files
}

/// Checks whether `candidate` exists inside `folder` using the cached bundle listing when possible.
fn app_has_file(folder: &str, candidate: &str) -> bool {
    let listed = candidate.starts_with(folder)
        && APP_FILES
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get_or_insert_with(HashMap::new)
            .entry(folder.to_string())
            .or_insert_with(|| list_files(folder))
            .contains(candidate);
    listed || std::path::Path::new(candidate).is_file()
}

/// Creates an autoreleased `UIImage` sharing `image`'s backing data with stretchable `caps`.
fn image_with_caps(image: Id, caps: [f64; 4], tile: bool) -> Id {
    let Some(info) = image_info(image) else { return 0 };
    let bytes = info
        .bytes
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .clone();
    let cg = OnceLock::new();
    if let Some(&picture) = info.cg.get() {
        counted::retain(picture);
        let _ = cg.set(picture);
    } else if bytes.is_none() {
        let picture = drawing::image_cg(image);
        counted::retain(picture);
        let _ = cg.set(picture);
    }
    let copy = ImageInfo {
        path: info.path.clone(),
        bytes: Mutex::new(bytes),
        pixels: info.pixels,
        scale: info.scale,
        orientation: info.orientation,
        caps: Some(caps),
        tile,
        cg,
        ..Default::default()
    };
    counted::autorelease(make_image(copy))
}

extern "C" fn image_named(_class: Class, _selector: Sel, name: Id) -> Id {
    let name = string::get(name);
    let folder = app_folder();
    // UIKit keeps named images in its cache (which holds its own reference),
    // and an app's pictures don't change: a name seen before (found or not)
    // is answered without looking at the files again.
    static CACHE: Mutex<Option<HashMap<(String, String), Id>>> = Mutex::new(None);
    // One picture per file, whichever name found it.
    static BY_FILE: Mutex<Option<HashMap<String, Id>>> = Mutex::new(None);
    let key = (folder, name);
    if let Some(&image) = CACHE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_or_insert_with(HashMap::new)
        .get(&key)
    {
        return image;
    }
    let (folder, name) = &key;
    let (stem, extension) = match name.rsplit_once('.') {
        Some((base, suffix)) if !base.is_empty() => (base.to_string(), suffix.to_string()),
        _ => (name.clone(), "png".to_string()),
    };
    let candidates = [
        format!("{folder}/{stem}@2x.{extension}"),
        format!("{folder}/{stem}.{extension}"),
        format!("{folder}/{name}"),
    ];
    // A file only: an empty name would otherwise find the app's folder.
    let image = match candidates.iter().find(|candidate| app_has_file(folder, candidate)) {
        Some(path) => {
            let mut by_file = BY_FILE.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            let by_file = by_file.get_or_insert_with(HashMap::new);
            match by_file.get(path) {
                Some(&image) => image,
                None => {
                    let image = image_from_path(path);
                    if image != 0 {
                        by_file.insert(path.clone(), image);
                    }
                    image
                }
            }
        }
        None => {
            crate::log!("imageNamed {name}: not in the app");
            0
        }
    };
    CACHE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_or_insert_with(HashMap::new)
        .insert(key, image);
    image
}

extern "C" fn image_with_contents_of_file(_class: Class, _selector: Sel, path: Id) -> Id {
    counted::autorelease(image_from_path(&string::get(path)))
}

extern "C" fn image_init_with_contents_of_file(_this: Id, _selector: Sel, path: Id) -> Id {
    image_from_path(&string::get(path))
}

extern "C" fn image_resizable(this: Id, _selector: Sel, top: f64, left: f64, bottom: f64, right: f64) -> Id {
    image_with_caps(this, [top, left, bottom, right], false)
}

extern "C" fn image_resizable_mode(
    this: Id,
    _selector: Sel,
    top: f64,
    left: f64,
    bottom: f64,
    right: f64,
    mode: isize,
) -> Id {
    image_with_caps(this, [top, left, bottom, right], mode == RESIZING_MODE_TILE)
}

/// Implements legacy `-stretchableImageWithLeftCapWidth:topCapHeight:` with a one-point stretch middle.
extern "C" fn image_stretchable(this: Id, _selector: Sel, left: isize, top: isize) -> Id {
    let size = image_points(this);
    let (left, top) = (left.max(0) as f64, top.max(0) as f64);
    let right = if left > 0.0 {
        (size.width - left - 1.0).max(0.0)
    } else {
        0.0
    };
    let bottom = if top > 0.0 {
        (size.height - top - 1.0).max(0.0)
    } else {
        0.0
    };
    image_with_caps(this, [top, left, bottom, right], false)
}

extern "C" fn image_left_cap_width(this: Id, _selector: Sel) -> isize {
    image_info(this)
        .and_then(|info| info.caps)
        .map_or(0, |caps| caps[1] as isize)
}

extern "C" fn image_top_cap_height(this: Id, _selector: Sel) -> isize {
    image_info(this)
        .and_then(|info| info.caps)
        .map_or(0, |caps| caps[0] as isize)
}

extern "C" fn image_cap_insets(this: Id, _selector: Sel) -> controls::Insets {
    let [top, left, bottom, right] = image_info(this).and_then(|info| info.caps).unwrap_or([0.0; 4]);
    controls::Insets {
        top,
        left,
        bottom,
        right,
    }
}

extern "C" fn image_scale(this: Id, _selector: Sel) -> f64 {
    image_info(this).map(|info| info.scale).unwrap_or(SCALE_1X)
}
