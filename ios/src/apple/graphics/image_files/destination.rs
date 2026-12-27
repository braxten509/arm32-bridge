//! `CGImageDestination` implementation: encoding `CGImage` objects to PNG, JPEG, BMP, or TIFF.
//!
//! Used by `super::register` to cover all 9 `CGImageDestination*` C functions across both 64-bit
//! and 32-bit iPhone games. Supports writing to `CFMutableData`, file `CFURL`, and `CGDataConsumer`
//! with `kCGImageDestinationLossyCompressionQuality` and `kCGImageDestinationBackgroundColor`.
//!
//! Uses `super::{dictionary_entry, file_url_path, option_f64, source}`,
//! `crate::apple::core_data::{collections, data, string}`, `crate::apple::graphics::drawing`,
//! `crate::apple::shared::{counted, object, type_ids}`, `crate::apple_objects::runtime`, and
//! `crate::loader::symbols`.
//!
//! Main parts, in order: constants and `DestinationState`/`DestinationTarget`/`PendingImage` types,
//! `register`, all 9 `CGImageDestination*` C entry points, and PNG/JPEG/BMP/TIFF encoders.

use std::sync::{Mutex, OnceLock};

use super::{
    dictionary_entry, file_url_path, heic, option_f64, source, DESTINATION_TYPES, UTI_BMP, UTI_HEIC, UTI_HEIF,
    UTI_JPEG, UTI_PNG, UTI_TIFF,
};
use crate::apple::core_data::{collections, data, string};
use crate::apple::graphics::drawing::{color_rgba, encode_png, image_bitmap, write_consumer};
use crate::apple::shared::object::define_class;
use crate::apple::shared::{counted, type_ids};
use crate::apple_objects::runtime::{self, lock, Class, Id};
use crate::loader::symbols::Registry;

const DESTINATION_INSTANCE_SIZE: usize = 16;
const STATE_SLOT_OFFSET: usize = 8;
const DEFAULT_JPEG_QUALITY: f64 = 0.85;
const WHITE_BACKGROUND: [f64; 3] = [1.0, 1.0, 1.0];

static DESTINATION_CLASS: OnceLock<Class> = OnceLock::new();
static DESTINATION_TYPE_ID: OnceLock<usize> = OnceLock::new();

#[derive(Clone)]
enum DestinationTarget {
    MutableData(Id),
    FilePath(String),
    Consumer(Id),
}

struct PendingImage {
    image: Id,
    metadata: Id,
    quality: Option<f64>,
    background: Option<[f64; 3]>,
}

struct DestinationState {
    target: Option<DestinationTarget>,
    type_identifier: String,
    expected_count: usize,
    default_quality: Option<f64>,
    default_background: Option<[f64; 3]>,
    images: Vec<PendingImage>,
    finalized: bool,
}

/// Registers the `CGImageDestination` class and all 9 `CGImageDestination*` C functions.
pub(super) fn register(registry: &mut Registry) {
    let class = define_class("CGImageDestination", "NSObject", DESTINATION_INSTANCE_SIZE);
    let type_id = type_ids::bind_counted_class(class);
    let _ = DESTINATION_CLASS.set(class);
    let _ = DESTINATION_TYPE_ID.set(type_id);

    registry.function("CGImageDestinationGetTypeID", image_destination_get_type_id as usize);
    registry.function(
        "CGImageDestinationCopyTypeIdentifiers",
        image_destination_copy_type_identifiers as usize,
    );
    registry.function(
        "CGImageDestinationCreateWithDataConsumer",
        image_destination_create_with_data_consumer as usize,
    );
    registry.function(
        "CGImageDestinationCreateWithData",
        image_destination_create_with_data as usize,
    );
    registry.function(
        "CGImageDestinationCreateWithURL",
        image_destination_create_with_url as usize,
    );
    registry.function(
        "CGImageDestinationSetProperties",
        image_destination_set_properties as usize,
    );
    registry.function("CGImageDestinationAddImage", image_destination_add_image as usize);
    registry.function(
        "CGImageDestinationAddImageFromSource",
        image_destination_add_image_from_source as usize,
    );
    registry.function("CGImageDestinationFinalize", image_destination_finalize as usize);
}

fn make_destination(target: DestinationTarget, type_object: Id, count: usize) -> Id {
    let Some(&class) = DESTINATION_CLASS.get() else {
        release_target(target);
        return 0;
    };
    if count == 0 || type_object == 0 || !string::is_string(type_object) {
        release_target(target);
        return 0;
    }
    let type_identifier = string::get(type_object);
    if !DESTINATION_TYPES.contains(&type_identifier.as_str()) {
        release_target(target);
        return 0;
    }
    let object = runtime::alloc_instance(class);
    let state = Box::new(Mutex::new(DestinationState {
        target: Some(target),
        type_identifier,
        expected_count: count,
        default_quality: None,
        default_background: None,
        images: Vec::new(),
        finalized: false,
    }));
    unsafe { *((object + STATE_SLOT_OFFSET) as *mut *mut Mutex<DestinationState>) = Box::into_raw(state) };
    counted::track(object, free_destination);
    object
}

fn retain_target(target: &DestinationTarget) {
    match target {
        DestinationTarget::MutableData(object) | DestinationTarget::Consumer(object) => {
            counted::retain(*object);
        }
        DestinationTarget::FilePath(_) => {}
    }
}

fn release_target(target: DestinationTarget) {
    match target {
        DestinationTarget::MutableData(object) | DestinationTarget::Consumer(object) => counted::release(object),
        DestinationTarget::FilePath(_) => {}
    }
}

fn destination_state(destination: Id) -> Option<&'static Mutex<DestinationState>> {
    let &class = DESTINATION_CLASS.get()?;
    if destination == 0 || lock().class_of(destination) != class {
        return None;
    }
    unsafe { (*((destination + STATE_SLOT_OFFSET) as *const *const Mutex<DestinationState>)).as_ref() }
}

fn free_destination(destination: Id) {
    let Some(&class) = DESTINATION_CLASS.get() else {
        return;
    };
    if destination == 0 || lock().class_of(destination) != class {
        return;
    }
    let pointer = unsafe {
        std::mem::replace(
            &mut *((destination + STATE_SLOT_OFFSET) as *mut *mut Mutex<DestinationState>),
            std::ptr::null_mut(),
        )
    };
    if !pointer.is_null() {
        let boxed = unsafe { Box::from_raw(pointer) };
        let (images, target) = {
            let mut state = boxed.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            (std::mem::take(&mut state.images), state.target.take())
        };
        for pending in images {
            counted::release(pending.image);
            if pending.metadata != 0 {
                counted::release(pending.metadata);
            }
        }
        if let Some(target) = target {
            release_target(target);
        }
    }
    runtime::object_finished(destination);
}

fn read_background_color(properties: Id) -> Option<[f64; 3]> {
    let color = dictionary_entry(properties, "kCGImageDestinationBackgroundColor");
    color_rgba(color).map(|[red, green, blue, _]| [red, green, blue])
}

extern "C" fn image_destination_get_type_id() -> usize {
    DESTINATION_TYPE_ID.get().copied().unwrap_or(0)
}

extern "C" fn image_destination_copy_type_identifiers() -> Id {
    let items: Vec<Id> = DESTINATION_TYPES
        .iter()
        .map(|identifier| string::hand_out(identifier))
        .collect();
    collections::array_from(&items)
}

extern "C" fn image_destination_create_with_data_consumer(
    consumer: Id,
    type_identifier: Id,
    count: usize,
    _options: Id,
) -> Id {
    if consumer == 0 {
        return 0;
    }
    counted::retain(consumer);
    make_destination(DestinationTarget::Consumer(consumer), type_identifier, count)
}

extern "C" fn image_destination_create_with_data(
    mutable_data: Id,
    type_identifier: Id,
    count: usize,
    _options: Id,
) -> Id {
    if !data::is_data(mutable_data) || !runtime::responds(mutable_data, "appendBytes:length:") {
        return 0;
    }
    counted::retain(mutable_data);
    make_destination(DestinationTarget::MutableData(mutable_data), type_identifier, count)
}

extern "C" fn image_destination_create_with_url(url: Id, type_identifier: Id, count: usize, _options: Id) -> Id {
    let Some(path) = file_url_path(url) else {
        return 0;
    };
    make_destination(DestinationTarget::FilePath(path), type_identifier, count)
}

extern "C" fn image_destination_set_properties(destination: Id, properties: Id) {
    // Read dictionary entries before locking so ObjC dictionary subclasses cannot reenter under lock.
    let quality = option_f64(properties, "kCGImageDestinationLossyCompressionQuality");
    let background = read_background_color(properties);
    let Some(lock_state) = destination_state(destination) else {
        return;
    };
    let mut state = lock_state.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if state.finalized {
        return;
    }
    if quality.is_some() {
        state.default_quality = quality;
    }
    if background.is_some() {
        state.default_background = background;
    }
}

pub(super) fn add_image_with_metadata(destination: Id, image: Id, metadata: Id, properties: Id) {
    if image == 0 || image_bitmap(image).is_none() {
        return;
    }
    let quality = option_f64(properties, "kCGImageDestinationLossyCompressionQuality");
    let background = read_background_color(properties);
    let Some(lock_state) = destination_state(destination) else {
        return;
    };
    let mut state = lock_state.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if state.finalized {
        return;
    }
    if state.images.len() >= state.expected_count {
        crate::log!("CGImageDestinationAddImage: image count limit already reached");
        return;
    }
    counted::retain(image);
    if metadata != 0 {
        counted::retain(metadata);
    }
    state.images.push(PendingImage {
        image,
        metadata,
        quality,
        background,
    });
}

extern "C" fn image_destination_add_image(destination: Id, image: Id, properties: Id) {
    add_image_with_metadata(destination, image, 0, properties);
}

extern "C" fn image_destination_add_image_from_source(destination: Id, image_source: Id, index: usize, properties: Id) {
    let image = source::copy_upright_image_at_index(image_source, index);
    if image == 0 {
        return;
    }
    let metadata = super::metadata::copy_source_metadata(image_source, index);
    add_image_with_metadata(destination, image, metadata, properties);
    if metadata != 0 {
        counted::release(metadata);
    }
    counted::release(image);
}

extern "C" fn image_destination_finalize(destination: Id) -> bool {
    let Some(lock_state) = destination_state(destination) else {
        return false;
    };
    // Snapshot inputs and drop the lock before encoding or calling into consumers/ObjC sinks.
    let snapshot = {
        let mut state = lock_state.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if state.finalized {
            return false;
        }
        state.finalized = true;
        let Some(first) = state.images.first() else {
            return false;
        };
        let Some(target) = state.target.clone() else {
            return false;
        };
        let quality = first.quality.or(state.default_quality).unwrap_or(DEFAULT_JPEG_QUALITY);
        let background = first
            .background
            .or(state.default_background)
            .unwrap_or(WHITE_BACKGROUND);
        counted::retain(first.image);
        if first.metadata != 0 {
            counted::retain(first.metadata);
        }
        retain_target(&target);
        (
            first.image,
            first.metadata,
            state.type_identifier.clone(),
            quality,
            background,
            target,
        )
    };
    let (image, metadata, type_identifier, quality, background, target) = snapshot;
    let xmp_bytes = if metadata != 0 {
        let bytes = super::xmp::serialize_xmp_bytes(metadata);
        counted::release(metadata);
        bytes
    } else {
        Vec::new()
    };
    let encoded = encode_image(image, &type_identifier, quality, background)
        .map(|bytes| super::xmp::embed_xmp_in_image(bytes, &xmp_bytes));
    counted::release(image);
    let wrote = match encoded {
        Some(bytes) => match &target {
            DestinationTarget::MutableData(mutable_data) => {
                runtime::send(
                    *mutable_data,
                    "appendBytes:length:",
                    &[bytes.as_ptr() as usize, bytes.len()],
                );
                true
            }
            DestinationTarget::FilePath(path) => std::fs::write(path, &bytes).is_ok(),
            DestinationTarget::Consumer(consumer) => write_consumer(*consumer, &bytes),
        },
        None => false,
    };
    release_target(target);
    wrote
}

/// Encodes straight RGBA8 pixels in the requested ImageIO UTI format.
pub(super) fn encode_rgba(
    type_identifier: &str,
    width: usize,
    height: usize,
    rgba: &[u8],
    has_alpha: bool,
    quality: f64,
    background: [f64; 3],
) -> Option<Vec<u8>> {
    if width == 0 || height == 0 || rgba.len() < width.checked_mul(height)?.checked_mul(4)? {
        return None;
    }
    match type_identifier {
        UTI_PNG => encode_png(width, height, rgba, has_alpha),
        UTI_JPEG => encode_jpeg(width, height, rgba, quality, background),
        UTI_BMP => Some(encode_bmp(width, height, rgba, has_alpha)),
        UTI_TIFF => Some(encode_tiff(width, height, rgba, has_alpha)),
        UTI_HEIC | UTI_HEIF => heic::encode_heic(width, height, rgba, quality),
        _ => None,
    }
}

fn encode_image(image: Id, type_identifier: &str, quality: f64, background: [f64; 3]) -> Option<Vec<u8>> {
    let bitmap = image_bitmap(image)?;
    let layout = bitmap.layout()?;
    let rgba = bitmap.straight_rgba()?;
    encode_rgba(
        type_identifier,
        bitmap.width,
        bitmap.height,
        &rgba,
        layout.has_alpha(),
        quality,
        background,
    )
}

fn encode_jpeg(width: usize, height: usize, rgba: &[u8], quality: f64, background: [f64; 3]) -> Option<Vec<u8>> {
    let background_rgb = background.map(|component| (component.clamp(0.0, 1.0) * 255.0).round());
    let rgb: Vec<u8> = rgba
        .chunks_exact(4)
        .flat_map(|pixel| {
            let alpha = f64::from(pixel[3]) / 255.0;
            let inverse = 1.0 - alpha;
            [0, 1, 2].map(|channel| {
                (f64::from(pixel[channel]) * alpha + background_rgb[channel] * inverse)
                    .round()
                    .clamp(0.0, 255.0) as u8
            })
        })
        .collect();
    let mut output = Vec::new();
    let quality_byte = (quality.clamp(0.0, 1.0) * 100.0).round().max(1.0) as u8;
    let mut encoder = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut output, quality_byte);
    encoder
        .encode(&rgb, width as u32, height as u32, image::ExtendedColorType::Rgb8)
        .ok()?;
    Some(output)
}

fn encode_bmp(width: usize, height: usize, rgba: &[u8], has_alpha: bool) -> Vec<u8> {
    let bytes_per_pixel = if has_alpha { 4usize } else { 3usize };
    let row_stride = (width * bytes_per_pixel).div_ceil(4) * 4;
    let image_bytes = row_stride * height;
    let file_size = 54 + image_bytes;
    let mut output = Vec::with_capacity(file_size);
    output.extend_from_slice(b"BM");
    output.extend_from_slice(&(file_size as u32).to_le_bytes());
    output.extend_from_slice(&0u32.to_le_bytes());
    output.extend_from_slice(&54u32.to_le_bytes());
    output.extend_from_slice(&40u32.to_le_bytes());
    output.extend_from_slice(&(width as i32).to_le_bytes());
    output.extend_from_slice(&(height as i32).to_le_bytes());
    output.extend_from_slice(&1u16.to_le_bytes());
    output.extend_from_slice(&((bytes_per_pixel * 8) as u16).to_le_bytes());
    output.extend_from_slice(&0u32.to_le_bytes());
    output.extend_from_slice(&(image_bytes as u32).to_le_bytes());
    output.extend_from_slice(&2835u32.to_le_bytes());
    output.extend_from_slice(&2835u32.to_le_bytes());
    output.extend_from_slice(&0u32.to_le_bytes());
    output.extend_from_slice(&0u32.to_le_bytes());
    let padding = row_stride - width * bytes_per_pixel;
    for y in (0..height).rev() {
        for x in 0..width {
            let offset = (y * width + x) * 4;
            output.push(rgba[offset + 2]);
            output.push(rgba[offset + 1]);
            output.push(rgba[offset]);
            if has_alpha {
                output.push(rgba[offset + 3]);
            }
        }
        output.resize(output.len() + padding, 0);
    }
    output
}

fn encode_tiff(width: usize, height: usize, rgba: &[u8], has_alpha: bool) -> Vec<u8> {
    let samples = if has_alpha { 4u16 } else { 3u16 };
    let pixels: Vec<u8> = if has_alpha {
        rgba.to_vec()
    } else {
        rgba.chunks_exact(4)
            .flat_map(|pixel| [pixel[0], pixel[1], pixel[2]])
            .collect()
    };
    let entry_count = if has_alpha { 9u16 } else { 8u16 };
    let directory_offset = 8u32;
    let bits_offset = directory_offset + 2 + u32::from(entry_count) * 12 + 4;
    let strip_offset = bits_offset + u32::from(samples) * 2;
    let mut output = Vec::with_capacity(strip_offset as usize + pixels.len());
    output.extend_from_slice(b"II");
    output.extend_from_slice(&42u16.to_le_bytes());
    output.extend_from_slice(&directory_offset.to_le_bytes());
    output.extend_from_slice(&entry_count.to_le_bytes());
    let mut push_entry = |tag: u16, field_type: u16, count: u32, value: u32| {
        output.extend_from_slice(&tag.to_le_bytes());
        output.extend_from_slice(&field_type.to_le_bytes());
        output.extend_from_slice(&count.to_le_bytes());
        output.extend_from_slice(&value.to_le_bytes());
    };
    push_entry(256, 4, 1, width as u32);
    push_entry(257, 4, 1, height as u32);
    push_entry(258, 3, u32::from(samples), bits_offset);
    push_entry(259, 3, 1, 1);
    push_entry(262, 3, 1, 2);
    push_entry(273, 4, 1, strip_offset);
    push_entry(277, 3, 1, u32::from(samples));
    push_entry(279, 4, 1, pixels.len() as u32);
    if has_alpha {
        push_entry(338, 3, 1, 2);
    }
    output.extend_from_slice(&0u32.to_le_bytes());
    for _ in 0..samples {
        output.extend_from_slice(&8u16.to_le_bytes());
    }
    output.extend_from_slice(&pixels);
    output
}
