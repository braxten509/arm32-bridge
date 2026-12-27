//! `CGImageSource` implementation: decoding, incremental updates, properties, and thumbnails.
//!
//! Used by `super::register` and `super::destination` (`CGImageDestinationAddImageFromSource`).
//! Supports PNG (including Apple CgBI and indexed PNGs), JPEG (with EXIF orientation), and
//! BMP/TIFF images, with incremental loading and aspect-preserving thumbnails.
//!
//! Uses `super::{codecs, detect_uti, file_url_path, option_bool, option_f64, option_string,
//! static_uti_string}`, `crate::apple::core_data::{collections, data, string}`,
//! `crate::apple::graphics::drawing`, `crate::apple::shared::{counted, object, type_ids}`,
//! `crate::apple_objects::runtime`, and `crate::loader::symbols`.
//!
//! Main parts, in order: status constants and `SourceState`, `register` and `copy_image_at_index`,
//! all 17 `CGImageSource*` C entry points, and private status/decode helpers.

use std::sync::{Arc, Mutex, OnceLock};

use super::codecs::{build_thumbnail, decode_any, exif_orientation_of, probe_header, ui_to_exif, HeaderInfo};
use super::{
    detect_uti, file_url_path, option_bool, option_f64, option_string, static_uti_string, SOURCE_TYPES, UTI_GIF,
    UTI_JPEG, UTI_PNG, UTI_TIFF,
};
use crate::apple::core_data::{collections, data, string};
use crate::apple::graphics::drawing::{make_image, make_image_shared, provider_bytes, set_image_type, Bitmap, Space};
use crate::apple::shared::object::define_class;
use crate::apple::shared::{counted, type_ids};
use crate::apple_objects::runtime::{self, lock, Class, Id};
use crate::loader::symbols::Registry;

const SOURCE_INSTANCE_SIZE: usize = 16;
const STATE_SLOT_OFFSET: usize = 8;

/// `CGImageSourceStatus` values matching `<ImageIO/CGImageSource.h>`.
pub(super) const STATUS_UNEXPECTED_EOF: i32 = -5;
pub(super) const STATUS_INVALID_DATA: i32 = -4;
pub(super) const STATUS_UNKNOWN_TYPE: i32 = -3;
pub(super) const STATUS_READING_HEADER: i32 = -2;
pub(super) const STATUS_INCOMPLETE: i32 = -1;
pub(super) const STATUS_COMPLETE: i32 = 0;

/// Default screen resolution reported when an image file does not carry explicit DPI metadata.
const DEFAULT_DPI: f64 = 72.0;
/// Minimum header bytes required before reporting `kCGImageStatusUnknownType`.
const HEADER_SNIFF_BYTES: usize = 12;

static SOURCE_CLASS: OnceLock<Class> = OnceLock::new();
static SOURCE_TYPE_ID: OnceLock<usize> = OnceLock::new();

struct SourceState {
    bytes: Vec<u8>,
    incremental: bool,
    final_data: bool,
    type_hint: Option<String>,
    custom_type_string: Option<Id>,
    decoded: Option<(Arc<Bitmap>, u8)>,
}

/// Registers the `CGImageSource` class and all 17 `CGImageSource*` C functions.
pub(super) fn register(registry: &mut Registry) {
    let class = define_class("CGImageSource", "NSObject", SOURCE_INSTANCE_SIZE);
    let type_id = type_ids::bind_counted_class(class);
    let _ = SOURCE_CLASS.set(class);
    let _ = SOURCE_TYPE_ID.set(type_id);

    registry.function("CGImageSourceGetTypeID", image_source_get_type_id as usize);
    registry.function(
        "CGImageSourceCopyTypeIdentifiers",
        image_source_copy_type_identifiers as usize,
    );
    registry.function(
        "CGImageSourceCreateWithDataProvider",
        image_source_create_with_data_provider as usize,
    );
    registry.function("CGImageSourceCreateWithData", image_source_create_with_data as usize);
    registry.function("CGImageSourceCreateWithURL", image_source_create_with_url as usize);
    registry.function("CGImageSourceGetType", image_source_get_type as usize);
    registry.function("CGImageSourceGetCount", image_source_get_count as usize);
    registry.function("CGImageSourceCopyProperties", image_source_copy_properties as usize);
    registry.function(
        "CGImageSourceCopyPropertiesAtIndex",
        image_source_copy_properties_at_index as usize,
    );
    registry.function(
        "CGImageSourceCreateImageAtIndex",
        image_source_create_image_at_index as usize,
    );
    registry.function(
        "CGImageSourceCreateThumbnailAtIndex",
        image_source_create_thumbnail_at_index as usize,
    );
    registry.function(
        "CGImageSourceCreateIncremental",
        image_source_create_incremental as usize,
    );
    registry.function(
        "CGImageSourceRemoveCacheAtIndex",
        image_source_remove_cache_at_index as usize,
    );
    registry.function("CGImageSourceUpdateData", image_source_update_data as usize);
    registry.function(
        "CGImageSourceUpdateDataProvider",
        image_source_update_data_provider as usize,
    );
    registry.function("CGImageSourceGetStatus", image_source_get_status as usize);
    registry.function(
        "CGImageSourceGetStatusAtIndex",
        image_source_get_status_at_index as usize,
    );
}

/// Creates a retained upright `CGImageRef` from `source` at `index` for `AddImageFromSource`.
///
/// Applies EXIF orientation when present so re-encoded outputs preserve visual orientation.
pub(super) fn copy_upright_image_at_index(source: Id, index: usize) -> Id {
    if index != 0 {
        return 0;
    }
    let Some(lock_state) = source_state(source) else {
        return 0;
    };
    let mut state = lock_state.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let Some((bitmap, exif_orientation)) = decode_cached(&mut state) else {
        return 0;
    };
    if exif_orientation == 1 {
        return make_image_shared(bitmap);
    }
    match build_thumbnail(&bitmap, exif_orientation, None, true) {
        Some(upright) => make_image(upright),
        None => make_image_shared(bitmap),
    }
}

/// Scans `source`'s encoded bytes in place and returns only the extracted XMP packet, if present.
pub(super) fn source_xmp_bytes(source: Id) -> Option<Vec<u8>> {
    let lock_state = source_state(source)?;
    let state = lock_state.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    super::xmp::extract_xmp_from_image(&state.bytes)
}

fn make_source(bytes: Vec<u8>, incremental: bool, options: Id) -> Id {
    let Some(&class) = SOURCE_CLASS.get() else {
        return 0;
    };
    let type_hint = option_string(options, "kCGImageSourceTypeIdentifierHint");
    let object = runtime::alloc_instance(class);
    let state = Box::new(Mutex::new(SourceState {
        bytes,
        incremental,
        final_data: !incremental,
        type_hint,
        custom_type_string: None,
        decoded: None,
    }));
    unsafe { *((object + STATE_SLOT_OFFSET) as *mut *mut Mutex<SourceState>) = Box::into_raw(state) };
    counted::track(object, free_source);
    object
}

fn source_state(source: Id) -> Option<&'static Mutex<SourceState>> {
    let &class = SOURCE_CLASS.get()?;
    if source == 0 || lock().class_of(source) != class {
        return None;
    }
    unsafe { (*((source + STATE_SLOT_OFFSET) as *const *const Mutex<SourceState>)).as_ref() }
}

fn free_source(source: Id) {
    let Some(&class) = SOURCE_CLASS.get() else {
        return;
    };
    if source == 0 || lock().class_of(source) != class {
        return;
    }
    let pointer = unsafe {
        std::mem::replace(
            &mut *((source + STATE_SLOT_OFFSET) as *mut *mut Mutex<SourceState>),
            std::ptr::null_mut(),
        )
    };
    if !pointer.is_null() {
        let boxed = unsafe { Box::from_raw(pointer) };
        let custom = boxed
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .custom_type_string;
        if let Some(custom) = custom {
            counted::release(custom);
        }
    }
    runtime::object_finished(source);
}

extern "C" fn image_source_get_type_id() -> usize {
    SOURCE_TYPE_ID.get().copied().unwrap_or(0)
}

extern "C" fn image_source_copy_type_identifiers() -> Id {
    let items: Vec<Id> = SOURCE_TYPES
        .iter()
        .map(|identifier| string::hand_out(identifier))
        .collect();
    collections::array_from(&items)
}

extern "C" fn image_source_create_with_data_provider(provider: Id, options: Id) -> Id {
    let Some(bytes) = provider_bytes(provider) else {
        return 0;
    };
    make_source(bytes, false, options)
}

extern "C" fn image_source_create_with_data(bytes_object: Id, options: Id) -> Id {
    if !data::is_data(bytes_object) {
        return 0;
    }
    make_source(data::bytes(bytes_object), false, options)
}

extern "C" fn image_source_create_with_url(url: Id, options: Id) -> Id {
    let Some(path) = file_url_path(url) else {
        return 0;
    };
    let Ok(bytes) = std::fs::read(&path) else {
        return 0;
    };
    make_source(bytes, false, options)
}

extern "C" fn image_source_create_incremental(options: Id) -> Id {
    make_source(Vec::new(), true, options)
}

extern "C" fn image_source_update_data(source: Id, bytes_object: Id, final_flag: bool) {
    let Some(lock_state) = source_state(source) else {
        return;
    };
    let new_bytes = if data::is_data(bytes_object) {
        data::bytes(bytes_object)
    } else {
        Vec::new()
    };
    let mut state = lock_state.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if !state.incremental {
        return;
    }
    state.bytes = new_bytes;
    state.final_data = final_flag;
    state.decoded = None;
}

extern "C" fn image_source_update_data_provider(source: Id, provider: Id, final_flag: bool) {
    let Some(lock_state) = source_state(source) else {
        return;
    };
    let Some(new_bytes) = provider_bytes(provider) else {
        return;
    };
    let mut state = lock_state.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if !state.incremental {
        return;
    }
    state.bytes = new_bytes;
    state.final_data = final_flag;
    state.decoded = None;
}

extern "C" fn image_source_get_type(source: Id) -> Id {
    let Some(lock_state) = source_state(source) else {
        return 0;
    };
    let mut state = lock_state.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(identifier) = detect_uti(&state.bytes) {
        return static_uti_string(identifier);
    }
    if let Some(hint) = state.type_hint.clone() {
        let known = static_uti_string(&hint);
        if known != 0 {
            return known;
        }
        return *state.custom_type_string.get_or_insert_with(|| string::make(&hint));
    }
    0
}

extern "C" fn image_source_get_count(source: Id) -> usize {
    let Some(lock_state) = source_state(source) else {
        return 0;
    };
    let mut state = lock_state.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if state.bytes.is_empty() {
        return 0;
    }
    if probe_header(&state.bytes).is_some() || decode_cached(&mut state).is_some() {
        1
    } else {
        0
    }
}

extern "C" fn image_source_get_status(source: Id) -> i32 {
    let Some(lock_state) = source_state(source) else {
        return STATUS_INVALID_DATA;
    };
    let mut state = lock_state.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    evaluate_status(&mut state)
}

extern "C" fn image_source_get_status_at_index(source: Id, index: usize) -> i32 {
    let Some(lock_state) = source_state(source) else {
        return STATUS_INVALID_DATA;
    };
    let mut state = lock_state.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let overall = evaluate_status(&mut state);
    if index == 0 {
        overall
    } else {
        STATUS_INVALID_DATA
    }
}

extern "C" fn image_source_copy_properties(source: Id, _options: Id) -> Id {
    let Some(lock_state) = source_state(source) else {
        return 0;
    };
    let state = lock_state.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    collections::dictionary_from(&[(
        string::hand_out("FileSize"),
        collections::number_int(state.bytes.len() as i64),
    )])
}

extern "C" fn image_source_copy_properties_at_index(source: Id, index: usize, _options: Id) -> Id {
    if index != 0 {
        return 0;
    }
    let Some(lock_state) = source_state(source) else {
        return 0;
    };
    let mut state = lock_state.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let info = probe_header(&state.bytes).or_else(|| {
        decode_cached(&mut state).map(|(bitmap, exif)| {
            let has_alpha = bitmap.layout().is_some_and(|layout| layout.has_alpha());
            let (color_model, is_indexed) = match bitmap.space {
                Space::Gray | Space::None => ("Gray", false),
                Space::Indexed(_) => ("RGB", true),
                Space::Rgb => ("RGB", false),
                Space::Managed(model) => match model.components() {
                    1 => ("Gray", false),
                    4 => ("CMYK", false),
                    _ => ("RGB", false),
                },
            };
            HeaderInfo {
                width: bitmap.width,
                height: bitmap.height,
                depth: 8,
                has_alpha,
                is_indexed,
                color_model,
                exif_orientation: exif,
                dpi: None,
            }
        })
    });
    let Some(info) = info else {
        return 0;
    };
    let (dpi_width, dpi_height) = info.dpi.unwrap_or((DEFAULT_DPI, DEFAULT_DPI));
    let mut pairs = vec![
        (
            string::hand_out("PixelWidth"),
            collections::number_int(info.width as i64),
        ),
        (
            string::hand_out("PixelHeight"),
            collections::number_int(info.height as i64),
        ),
        (string::hand_out("Depth"), collections::number_int(info.depth as i64)),
        (string::hand_out("HasAlpha"), collections::number_bool(info.has_alpha)),
        (string::hand_out("ColorModel"), string::hand_out(info.color_model)),
        (
            string::hand_out("Orientation"),
            collections::number_int(i64::from(info.exif_orientation)),
        ),
        (string::hand_out("DPIWidth"), collections::number_float(dpi_width)),
        (string::hand_out("DPIHeight"), collections::number_float(dpi_height)),
    ];
    if info.is_indexed {
        pairs.push((string::hand_out("IsIndexed"), collections::number_bool(true)));
    }
    match detect_uti(&state.bytes) {
        Some(UTI_PNG) => {
            let png_dictionary =
                collections::dictionary_from(&[(string::hand_out("InterlaceType"), collections::number_int(0))]);
            pairs.push((string::hand_out("{PNG}"), counted::autorelease(png_dictionary)));
        }
        Some(UTI_JPEG) => {
            let jfif_dictionary = collections::dictionary_from(&[
                (
                    string::hand_out("XDensity"),
                    collections::number_int(dpi_width.round() as i64),
                ),
                (
                    string::hand_out("YDensity"),
                    collections::number_int(dpi_height.round() as i64),
                ),
            ]);
            pairs.push((string::hand_out("{JFIF}"), counted::autorelease(jfif_dictionary)));
            let tiff_dictionary = collections::dictionary_from(&[(
                string::hand_out("Orientation"),
                collections::number_int(i64::from(info.exif_orientation)),
            )]);
            pairs.push((string::hand_out("{TIFF}"), counted::autorelease(tiff_dictionary)));
        }
        Some(UTI_TIFF) => {
            let tiff_dictionary = collections::dictionary_from(&[(
                string::hand_out("Orientation"),
                collections::number_int(i64::from(info.exif_orientation)),
            )]);
            pairs.push((string::hand_out("{TIFF}"), counted::autorelease(tiff_dictionary)));
        }
        Some(UTI_GIF) => {
            let gif_dictionary =
                collections::dictionary_from(&[(string::hand_out("LoopCount"), collections::number_int(0))]);
            pairs.push((string::hand_out("{GIF}"), counted::autorelease(gif_dictionary)));
        }
        _ => {}
    }
    collections::dictionary_from(&pairs)
}

extern "C" fn image_source_create_image_at_index(source: Id, index: usize, _options: Id) -> Id {
    if index != 0 {
        return 0;
    }
    let Some(lock_state) = source_state(source) else {
        return 0;
    };
    let mut state = lock_state.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let Some((bitmap, _)) = decode_cached(&mut state) else {
        return 0;
    };
    let picture = make_image_shared(bitmap);
    set_image_type(picture, &state.bytes);
    picture
}

/// Drops the decoded pixels kept for the picture; they are decoded again when next asked for.
extern "C" fn image_source_remove_cache_at_index(source: Id, index: usize) {
    if index != 0 {
        return;
    }
    if let Some(lock_state) = source_state(source) {
        lock_state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .decoded = None;
    }
}

extern "C" fn image_source_create_thumbnail_at_index(source: Id, index: usize, options: Id) -> Id {
    if index != 0 {
        return 0;
    }
    let create_always = option_bool(options, "kCGImageSourceCreateThumbnailFromImageAlways");
    let create_if_absent = option_bool(options, "kCGImageSourceCreateThumbnailFromImageIfAbsent");
    if !create_always && !create_if_absent {
        return 0;
    }
    let max_pixel_size = option_f64(options, "kCGImageSourceThumbnailMaxPixelSize")
        .filter(|size| size.is_finite() && *size >= 1.0)
        .map(|size| size.floor() as usize);
    let with_transform = option_bool(options, "kCGImageSourceCreateThumbnailWithTransform");

    let Some(lock_state) = source_state(source) else {
        return 0;
    };
    let mut state = lock_state.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let Some((bitmap, exif_orientation)) = decode_cached(&mut state) else {
        return 0;
    };
    let Some(thumbnail) = build_thumbnail(&bitmap, exif_orientation, max_pixel_size, with_transform) else {
        return 0;
    };
    make_image(thumbnail)
}

fn evaluate_status(state: &mut SourceState) -> i32 {
    if state.bytes.is_empty() {
        return if state.final_data {
            STATUS_INVALID_DATA
        } else {
            STATUS_READING_HEADER
        };
    }
    if detect_uti(&state.bytes).is_none() {
        if !state.final_data && state.bytes.len() < HEADER_SNIFF_BYTES {
            return STATUS_READING_HEADER;
        }
        return STATUS_UNKNOWN_TYPE;
    }
    if decode_cached(state).is_some() {
        return STATUS_COMPLETE;
    }
    if !state.final_data {
        return if probe_header(&state.bytes).is_some() {
            STATUS_INCOMPLETE
        } else {
            STATUS_READING_HEADER
        };
    }
    if probe_header(&state.bytes).is_some() && looks_truncated(&state.bytes) {
        STATUS_UNEXPECTED_EOF
    } else {
        STATUS_INVALID_DATA
    }
}

fn looks_truncated(bytes: &[u8]) -> bool {
    match detect_uti(bytes) {
        Some(UTI_PNG) => !bytes.windows(4).any(|window| window == b"IEND"),
        Some(UTI_JPEG) => bytes.len() < 2 || !bytes.windows(2).any(|window| window == [0xFF, 0xD9]),
        _ => true,
    }
}

fn decode_cached(state: &mut SourceState) -> Option<(Arc<Bitmap>, u8)> {
    if let Some(cached) = &state.decoded {
        return Some(cached.clone());
    }
    let (bitmap, ui_orientation) = decode_any(&state.bytes)?;
    let exif = exif_orientation_of(&state.bytes).unwrap_or_else(|| ui_to_exif(ui_orientation));
    let entry = (Arc::new(bitmap), exif);
    state.decoded = Some(entry.clone());
    Some(entry)
}
