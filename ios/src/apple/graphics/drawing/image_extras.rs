//! Extended Core Graphics `CGImage`, `CGDataProvider`, and `CGBitmapContext` C functions.
//!
//! Used by `drawing::register` and `context_calls` to expose image copying, cropping, JPEG/PNG
//! provider decoding, chroma-key masking, file/URL/direct/sequential data providers, and
//! `CGBitmapContextCreateWithData` release callbacks plus `CGBitmapContextGetAlphaInfo`.
//!
//! Uses `super::{canvas_state, color_space, context_calls, image_decode, image_objects,
//! pixel_format, shapes}`, `crate::apple::core_data::string`, `crate::apple::graphics::geometry`,
//! `crate::apple_objects::runtime`, and `crate::loader::symbols`.
//!
//! Main parts, in order: callback struct definitions and constants, release-callback table,
//! `register()`, `run_context_release_callback()`, and all 14 `CGImage*`/`CGDataProvider*`/
//! `CGBitmapContext*` C entry points.

use std::collections::HashMap;
use std::ffi::{c_char, CStr};
use std::sync::Mutex;

use super::canvas_state::Canvas;
use super::color_space::{space_components, space_of};
use super::context_calls::{locked, make_context};
use super::image_decode::{decode, MOST_PIXEL_BYTES};
use super::image_objects::{image, is_mask, make_image, set_image_type};
use super::pixel_format::{layout, Bitmap, Space, ALPHA_MASK, PREMULTIPLIED_LAST};
use super::shapes::{make_bytes_provider, provider_bytes};
use crate::apple::core_data::string;
use crate::apple::graphics::geometry::Rect;
use crate::apple_objects::runtime::{self, Id};
use crate::loader::symbols::Registry;

const MAX_PROVIDER_BYTES: usize = MOST_PIXEL_BYTES;
const SEQUENTIAL_CHUNK_BYTES: usize = 65_536;
const RGBA_BYTES_PER_PIXEL: usize = 4;
const RGBA_BITS_PER_PIXEL: usize = 32;
const FULL_BYTE_FLOAT: f64 = 255.0;

type BitmapReleaseCallback = extern "C" fn(usize, *mut u8);
type DirectGetBytePointer = extern "C" fn(usize) -> *const u8;
type DirectReleaseBytePointer = extern "C" fn(usize, *const u8);
type DirectGetBytesAtPosition = extern "C" fn(usize, *mut u8, i64, usize) -> usize;
type SequentialGetBytes = extern "C" fn(usize, *mut u8, usize) -> usize;
type SequentialSkipForward = extern "C" fn(usize, i64) -> i64;
type SequentialRewind = extern "C" fn(usize);
type ProviderReleaseInfo = extern "C" fn(usize);

#[repr(C)]
struct DataProviderDirectCallbacks {
    version: u32,
    get_byte_pointer: Option<DirectGetBytePointer>,
    release_byte_pointer: Option<DirectReleaseBytePointer>,
    get_bytes_at_position: Option<DirectGetBytesAtPosition>,
    release_info: Option<ProviderReleaseInfo>,
}

#[repr(C)]
struct DataProviderSequentialCallbacks {
    version: u32,
    get_bytes: Option<SequentialGetBytes>,
    skip_forward: Option<SequentialSkipForward>,
    rewind: Option<SequentialRewind>,
    release_info: Option<ProviderReleaseInfo>,
}

#[derive(Clone, Copy)]
struct ContextReleaseEntry {
    callback: BitmapReleaseCallback,
    info: usize,
    data: usize,
}

#[derive(Clone, Copy)]
struct ImageOptions {
    should_interpolate: bool,
    rendering_intent: i32,
}

static CONTEXT_RELEASES: Mutex<Option<HashMap<Id, ContextReleaseEntry>>> = Mutex::new(None);
static IMAGE_OPTIONS: Mutex<Option<HashMap<Id, ImageOptions>>> = Mutex::new(None);

/// Registers the 8 `CGImage*`, 4 `CGDataProvider*`, and 2 `CGBitmapContext*` extended C functions.
pub(super) fn register(registry: &mut Registry) {
    for (name, function) in [
        ("CGImageCreateCopy", image_create_copy as usize),
        (
            "CGImageCreateCopyWithColorSpace",
            image_create_copy_with_color_space as usize,
        ),
        ("CGImageCreateWithImageInRect", image_create_with_image_in_rect as usize),
        (
            "CGImageCreateWithJPEGDataProvider",
            image_create_with_encoded_provider as usize,
        ),
        (
            "CGImageCreateWithPNGDataProvider",
            image_create_with_encoded_provider as usize,
        ),
        (
            "CGImageCreateWithMaskingColors",
            image_create_with_masking_colors as usize,
        ),
        ("CGImageGetRenderingIntent", image_get_rendering_intent as usize),
        ("CGImageGetShouldInterpolate", image_get_should_interpolate as usize),
        (
            "CGDataProviderCreateWithFilename",
            data_provider_create_with_filename as usize,
        ),
        ("CGDataProviderCreateWithURL", data_provider_create_with_url as usize),
        ("CGDataProviderCreateDirect", data_provider_create_direct as usize),
        (
            "CGDataProviderCreateSequential",
            data_provider_create_sequential as usize,
        ),
        (
            "CGBitmapContextCreateWithData",
            bitmap_context_create_with_data as usize,
        ),
        ("CGBitmapContextGetAlphaInfo", bitmap_context_get_alpha_info as usize),
    ] {
        registry.function(name, function);
    }
}

/// Fires and removes any `CGBitmapContextCreateWithData` release callback when `context` drops.
pub(super) fn run_context_release_callback(context: Id) {
    let entry = CONTEXT_RELEASES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_mut()
        .and_then(|table| table.remove(&context));
    if let Some(release) = entry {
        (release.callback)(release.info, release.data as *mut u8);
    }
}

/// Clears any stored interpolation/intent metadata when `image_id` is freed.
pub(super) fn clear_image_options(image_id: Id) {
    IMAGE_OPTIONS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_mut()
        .and_then(|table| table.remove(&image_id));
}

/// Extracts a filesystem path string from a `CFURL`/`NSURL` or `CFString` handle.
pub(super) fn file_path_from_url(url: Id) -> Option<String> {
    if url == 0 {
        return None;
    }
    if string::is_string(url) {
        let text = string::get(url);
        return Some(text.strip_prefix("file://").unwrap_or(&text).to_string());
    }
    if runtime::responds(url, "path") {
        let path_object = runtime::send(url, "path", &[]);
        if path_object != 0 && string::is_string(path_object) {
            let path = string::get(path_object);
            if !path.is_empty() {
                return Some(path);
            }
        }
    }
    if runtime::responds(url, "absoluteString") {
        let abs = runtime::send(url, "absoluteString", &[]);
        if abs != 0 && string::is_string(abs) {
            let text = string::get(abs);
            return Some(text.strip_prefix("file://").unwrap_or(&text).to_string());
        }
    }
    None
}

fn record_image_options(image_id: Id, should_interpolate: bool, rendering_intent: i32) {
    if image_id == 0 {
        return;
    }
    IMAGE_OPTIONS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_or_insert_with(HashMap::new)
        .insert(
            image_id,
            ImageOptions {
                should_interpolate,
                rendering_intent,
            },
        );
}

fn image_options(image_id: Id) -> ImageOptions {
    IMAGE_OPTIONS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|table| table.get(&image_id).copied())
        .unwrap_or(ImageOptions {
            should_interpolate: true,
            rendering_intent: 0,
        })
}

extern "C" fn image_create_copy(source: Id) -> Id {
    let Some(bitmap) = image(source) else {
        return 0;
    };
    let copy = make_image(Bitmap {
        width: bitmap.width,
        height: bitmap.height,
        bits_per_pixel: bitmap.bits_per_pixel,
        bytes_per_row: bitmap.bytes_per_row,
        info: bitmap.info,
        space: bitmap.space,
        data: bitmap.data.clone(),
    });
    let options = image_options(source);
    record_image_options(copy, options.should_interpolate, options.rendering_intent);
    copy
}

extern "C" fn image_create_copy_with_color_space(source: Id, space: Id) -> Id {
    if is_mask(source) {
        return 0;
    }
    let Some(bitmap) = image(source) else {
        return 0;
    };
    let target_space = space_of(space);
    if target_space == Space::None || space_components(target_space) != space_components(bitmap.space) {
        return 0;
    }
    let copy = make_image(Bitmap {
        width: bitmap.width,
        height: bitmap.height,
        bits_per_pixel: bitmap.bits_per_pixel,
        bytes_per_row: bitmap.bytes_per_row,
        info: bitmap.info,
        space: target_space,
        data: bitmap.data.clone(),
    });
    let options = image_options(source);
    record_image_options(copy, options.should_interpolate, options.rendering_intent);
    copy
}

extern "C" fn image_create_with_image_in_rect(source: Id, rect: Rect) -> Id {
    let Some(bitmap) = image(source) else {
        return 0;
    };
    let Some(pixel_layout) = bitmap.layout() else {
        return 0;
    };
    let mut standard = rect;
    if standard.size.width < 0.0 {
        standard.origin.x += standard.size.width;
        standard.size.width = -standard.size.width;
    }
    if standard.size.height < 0.0 {
        standard.origin.y += standard.size.height;
        standard.size.height = -standard.size.height;
    }
    let x0 = (standard.origin.x.floor() as isize).clamp(0, bitmap.width as isize) as usize;
    let y0 = (standard.origin.y.floor() as isize).clamp(0, bitmap.height as isize) as usize;
    let x1 = ((standard.origin.x + standard.size.width).ceil() as isize).clamp(0, bitmap.width as isize) as usize;
    let y1 = ((standard.origin.y + standard.size.height).ceil() as isize).clamp(0, bitmap.height as isize) as usize;
    if x1 <= x0 || y1 <= y0 {
        return 0;
    }
    let crop_width = x1 - x0;
    let crop_height = y1 - y0;
    let row_bytes = crop_width * pixel_layout.bytes;
    let mut data = Vec::with_capacity(row_bytes * crop_height);
    for row in y0..y1 {
        let start = row * bitmap.bytes_per_row + x0 * pixel_layout.bytes;
        data.extend_from_slice(&bitmap.data[start..start + row_bytes]);
    }
    make_image(Bitmap {
        width: crop_width,
        height: crop_height,
        bits_per_pixel: bitmap.bits_per_pixel,
        bytes_per_row: row_bytes,
        info: bitmap.info,
        space: bitmap.space,
        data,
    })
}

extern "C" fn image_create_with_encoded_provider(
    source: Id,
    _decode: *const f64,
    should_interpolate: bool,
    intent: i32,
) -> Id {
    let Some(bytes) = provider_bytes(source) else {
        return 0;
    };
    let Some((bitmap, _orientation)) = decode(&bytes) else {
        return 0;
    };
    let created = make_image(bitmap);
    set_image_type(created, &bytes);
    record_image_options(created, should_interpolate, intent);
    created
}

extern "C" fn image_create_with_masking_colors(source: Id, components: *const f64) -> Id {
    if components.is_null() {
        return 0;
    }
    let Some(bitmap) = image(source) else {
        return 0;
    };
    let Some(source_layout) = bitmap.layout() else {
        return 0;
    };
    let Some(out_layout) = layout(Space::Rgb, 8, RGBA_BITS_PER_PIXEL, PREMULTIPLIED_LAST) else {
        return 0;
    };
    let channel_count = space_components(bitmap.space);
    if channel_count == 0 {
        return 0;
    }
    let ranges = unsafe { std::slice::from_raw_parts(components, channel_count * 2) };
    let mut data = vec![0u8; bitmap.width * bitmap.height * RGBA_BYTES_PER_PIXEL];
    for row in 0..bitmap.height {
        for x in 0..bitmap.width {
            let offset = row * bitmap.bytes_per_row + x * source_layout.bytes;
            let straight = source_layout.read_straight(&bitmap.data[offset..offset + source_layout.bytes]);
            let masked = (0..channel_count).all(|channel| {
                let sample = f64::from(straight[channel]) * FULL_BYTE_FLOAT;
                let low = ranges[channel * 2];
                let high = ranges[channel * 2 + 1];
                sample >= low && sample <= high
            });
            let destination = (row * bitmap.width + x) * RGBA_BYTES_PER_PIXEL;
            if masked {
                data[destination..destination + RGBA_BYTES_PER_PIXEL].fill(0);
            } else {
                let alpha = straight[3];
                let premultiplied = [straight[0] * alpha, straight[1] * alpha, straight[2] * alpha, alpha];
                out_layout.write(
                    &mut data[destination..destination + RGBA_BYTES_PER_PIXEL],
                    premultiplied,
                );
            }
        }
    }
    make_image(Bitmap {
        width: bitmap.width,
        height: bitmap.height,
        bits_per_pixel: RGBA_BITS_PER_PIXEL,
        bytes_per_row: bitmap.width * RGBA_BYTES_PER_PIXEL,
        info: PREMULTIPLIED_LAST,
        space: Space::Rgb,
        data,
    })
}

extern "C" fn image_get_rendering_intent(source: Id) -> i32 {
    if image(source).is_none() {
        return 0;
    }
    image_options(source).rendering_intent
}

extern "C" fn image_get_should_interpolate(source: Id) -> bool {
    if image(source).is_none() {
        return false;
    }
    image_options(source).should_interpolate
}

extern "C" fn data_provider_create_with_filename(filename: *const c_char) -> Id {
    if filename.is_null() {
        return 0;
    }
    let Ok(path) = unsafe { CStr::from_ptr(filename) }.to_str() else {
        return 0;
    };
    let Ok(bytes) = std::fs::read(path) else {
        return 0;
    };
    make_bytes_provider(bytes, 0, None)
}

extern "C" fn data_provider_create_with_url(url: Id) -> Id {
    let Some(path) = file_path_from_url(url) else {
        return 0;
    };
    let Ok(bytes) = std::fs::read(&path) else {
        return 0;
    };
    make_bytes_provider(bytes, 0, None)
}

extern "C" fn data_provider_create_direct(info: usize, size: i64, callbacks: *const DataProviderDirectCallbacks) -> Id {
    if callbacks.is_null() || size < 0 || size as usize > MAX_PROVIDER_BYTES {
        return 0;
    }
    let table = unsafe { &*callbacks };
    let byte_count = size as usize;
    let mut bytes = Vec::new();
    let mut populated = false;
    if let Some(get_pointer) = table.get_byte_pointer {
        let pointer = get_pointer(info);
        if !pointer.is_null() {
            if byte_count > 0 {
                bytes = unsafe { std::slice::from_raw_parts(pointer, byte_count) }.to_vec();
            }
            if let Some(release_pointer) = table.release_byte_pointer {
                release_pointer(info, pointer);
            }
            populated = true;
        }
    }
    if !populated {
        if let Some(get_at) = table.get_bytes_at_position {
            bytes.resize(byte_count, 0);
            let mut cursor = 0usize;
            while cursor < byte_count {
                let read = get_at(
                    info,
                    unsafe { bytes.as_mut_ptr().add(cursor) },
                    cursor as i64,
                    byte_count - cursor,
                );
                if read == 0 {
                    break;
                }
                cursor += read.min(byte_count - cursor);
            }
            bytes.truncate(cursor);
        }
    }
    make_bytes_provider(bytes, info, table.release_info)
}

extern "C" fn data_provider_create_sequential(info: usize, callbacks: *const DataProviderSequentialCallbacks) -> Id {
    if callbacks.is_null() {
        return 0;
    }
    let table = unsafe { &*callbacks };
    let mut bytes = Vec::new();
    if let Some(get_bytes) = table.get_bytes {
        let mut chunk = vec![0u8; SEQUENTIAL_CHUNK_BYTES];
        while bytes.len() < MAX_PROVIDER_BYTES {
            let room = (MAX_PROVIDER_BYTES - bytes.len()).min(SEQUENTIAL_CHUNK_BYTES);
            let read = get_bytes(info, chunk.as_mut_ptr(), room);
            if read == 0 {
                break;
            }
            bytes.extend_from_slice(&chunk[..read.min(room)]);
        }
    }
    make_bytes_provider(bytes, info, table.release_info)
}

#[allow(clippy::too_many_arguments)]
pub(super) extern "C" fn bitmap_context_create_with_data(
    data: *mut u8,
    width: usize,
    height: usize,
    bits_per_component: usize,
    bytes_per_row: usize,
    space: Id,
    info: u32,
    release_callback: Option<BitmapReleaseCallback>,
    release_info: usize,
) -> Id {
    let context = match Canvas::new(
        data,
        width,
        height,
        bits_per_component,
        bytes_per_row,
        space_of(space),
        info,
    ) {
        Ok(canvas) => make_context(canvas),
        Err(reason) => {
            crate::log!("CGBitmapContextCreateWithData: {reason}");
            return 0;
        }
    };
    if let Some(callback) = release_callback {
        CONTEXT_RELEASES
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get_or_insert_with(HashMap::new)
            .insert(
                context,
                ContextReleaseEntry {
                    callback,
                    info: release_info,
                    data: data as usize,
                },
            );
    }
    context
}

extern "C" fn bitmap_context_get_alpha_info(context: Id) -> u32 {
    locked(context).map_or(0, |canvas_guard| canvas_guard.info & ALPHA_MASK)
}
