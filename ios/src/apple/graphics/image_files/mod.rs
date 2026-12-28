//! Apple `ImageIO` framework (`CGImageSource`, `CGImageDestination`, and `kCGImage*` properties).
//!
//! Used by `crate::apple::register` to provide image decoding, incremental loading, metadata
//! inspection, thumbnail generation, and PNG/JPEG/BMP/TIFF encoding for both 64-bit and 32-bit
//! iPhone games (32-bit wrappers bind automatically via `iphone_32bit::apple::generated`).
//!
//! Uses `crate::apple::core_data::{collections, data, string}`, `crate::apple::graphics::drawing`,
//! `crate::apple::shared::{counted, object, type_ids}`, `crate::apple_objects::runtime`, and
//! `crate::loader::symbols`.
//!
//! Main parts, in order: job submodules (`codecs`, `destination`, `properties`, `source`, tests),
//! public `register`, UTI constants and image format detection, and shared option/URL helpers.

mod codecs;
mod destination;
mod heic;
mod metadata;
mod metadata_paths;
mod properties;
mod source;
mod xmp;
mod xmp_io;

#[cfg(feature = "own_tests")]
mod image_files_tests;

use std::sync::OnceLock;

use crate::apple::core_data::{collections, string};
use crate::apple_objects::runtime::{self, Id};
use crate::loader::symbols::Registry;

pub(super) const UTI_PNG: &str = "public.png";
pub(super) const UTI_JPEG: &str = "public.jpeg";
pub(super) const UTI_GIF: &str = "com.compuserve.gif";
pub(super) const UTI_TIFF: &str = "public.tiff";
pub(super) const UTI_BMP: &str = "com.microsoft.bmp";
pub(super) const UTI_ICO: &str = "com.microsoft.ico";
pub(super) const UTI_ICNS: &str = "com.apple.icns";
pub(super) const UTI_HEIC: &str = "public.heic";
pub(super) const UTI_HEIF: &str = "public.heif";

pub(super) const SOURCE_TYPES: &[&str] = &[UTI_PNG, UTI_JPEG, UTI_TIFF, UTI_BMP, UTI_HEIC, UTI_HEIF];
#[cfg(target_os = "android")]
pub(super) const DESTINATION_TYPES: &[&str] = &[UTI_PNG, UTI_JPEG, UTI_TIFF, UTI_BMP, UTI_HEIC, UTI_HEIF];
#[cfg(not(target_os = "android"))]
pub(super) const DESTINATION_TYPES: &[&str] = &[UTI_PNG, UTI_JPEG, UTI_TIFF, UTI_BMP];

/// Registers all ImageIO functions (`CGImageSource*`, `CGImageDestination*`) and 300 constants.
pub fn register(registry: &mut Registry) {
    properties::register(registry);
    source::register(registry);
    destination::register(registry);
    metadata::register(registry);
}

/// The permanent type identifier string for a file that starts with `bytes`, if it is a picture.
pub fn type_of_bytes(bytes: &[u8]) -> Option<Id> {
    detect_uti(bytes).map(static_uti_string)
}

/// Encodes straight RGBA8 pixels using the crate's real encoder for `type_identifier`, if supported.
pub(crate) fn encode_rgba(
    type_identifier: &str,
    width: usize,
    height: usize,
    rgba: &[u8],
    has_alpha: bool,
    quality: f64,
) -> Option<Vec<u8>> {
    destination::encode_rgba(type_identifier, width, height, rgba, has_alpha, quality, [1.0; 3])
}

/// Identifies an image container's Apple UTI string from its magic header bytes.
pub(super) fn detect_uti(bytes: &[u8]) -> Option<&'static str> {
    if bytes.len() >= 8 && &bytes[..8] == b"\x89PNG\r\n\x1a\n" {
        return Some(UTI_PNG);
    }
    if bytes.len() >= 3 && bytes[0] == 0xFF && bytes[1] == 0xD8 && bytes[2] == 0xFF {
        return Some(UTI_JPEG);
    }
    if bytes.len() >= 6 && (&bytes[..6] == b"GIF87a" || &bytes[..6] == b"GIF89a") {
        return Some(UTI_GIF);
    }
    if bytes.len() >= 4
        && ((bytes[0] == b'I' && bytes[1] == b'I' && bytes[2] == 42 && bytes[3] == 0)
            || (bytes[0] == b'M' && bytes[1] == b'M' && bytes[2] == 0 && bytes[3] == 42))
    {
        return Some(UTI_TIFF);
    }
    if bytes.len() >= 2 && &bytes[..2] == b"BM" {
        return Some(UTI_BMP);
    }
    if bytes.len() >= 4 && bytes[0] == 0 && bytes[1] == 0 && (bytes[2] == 1 || bytes[2] == 2) && bytes[3] == 0 {
        return Some(UTI_ICO);
    }
    if bytes.len() >= 4 && &bytes[..4] == b"icns" {
        return Some(UTI_ICNS);
    }
    if bytes.len() >= 12 && &bytes[4..8] == b"ftyp" {
        return match &bytes[8..12] {
            b"heic" | b"heix" | b"hevc" | b"hevx" => Some(UTI_HEIC),
            b"mif1" | b"msf1" => Some(UTI_HEIF),
            _ => None,
        };
    }
    None
}

/// Returns a permanent non-retained `CFStringRef` for a known UTI string.
pub(super) fn static_uti_string(uti: &str) -> Id {
    static PNG: OnceLock<Id> = OnceLock::new();
    static JPEG: OnceLock<Id> = OnceLock::new();
    static GIF: OnceLock<Id> = OnceLock::new();
    static TIFF: OnceLock<Id> = OnceLock::new();
    static BMP: OnceLock<Id> = OnceLock::new();
    static ICO: OnceLock<Id> = OnceLock::new();
    static ICNS: OnceLock<Id> = OnceLock::new();
    static HEIC: OnceLock<Id> = OnceLock::new();
    static HEIF: OnceLock<Id> = OnceLock::new();
    match uti {
        UTI_PNG => *PNG.get_or_init(|| string::make(UTI_PNG)),
        UTI_JPEG => *JPEG.get_or_init(|| string::make(UTI_JPEG)),
        UTI_GIF => *GIF.get_or_init(|| string::make(UTI_GIF)),
        UTI_TIFF => *TIFF.get_or_init(|| string::make(UTI_TIFF)),
        UTI_BMP => *BMP.get_or_init(|| string::make(UTI_BMP)),
        UTI_ICO => *ICO.get_or_init(|| string::make(UTI_ICO)),
        UTI_ICNS => *ICNS.get_or_init(|| string::make(UTI_ICNS)),
        UTI_HEIC => *HEIC.get_or_init(|| string::make(UTI_HEIC)),
        UTI_HEIF => *HEIF.get_or_init(|| string::make(UTI_HEIF)),
        _ => 0,
    }
}

/// Extracts a local filesystem path from an `NSURL`/`CFURL`, returning `None` for non-file URLs.
pub(super) fn file_url_path(url: Id) -> Option<String> {
    if url == 0 {
        return None;
    }
    if runtime::responds(url, "isFileURL") && (runtime::send(url, "isFileURL", &[]) & 0xFF) == 0 {
        return None;
    }
    if !runtime::responds(url, "path") {
        return None;
    }
    let path_object = runtime::send(url, "path", &[]);
    if path_object == 0 {
        return None;
    }
    let path = string::get(path_object);
    (!path.is_empty()).then_some(path)
}

/// Looks up `key_name` inside an optional `CFDictionaryRef`, returning `0` if absent.
pub(super) fn dictionary_entry(dictionary: Id, key_name: &str) -> Id {
    if dictionary == 0 || !collections::is_dictionary(dictionary) {
        return 0;
    }
    for (key, value) in collections::dictionary_pairs(dictionary) {
        if string::is_string(key) && string::get(key) == key_name {
            return value;
        }
    }
    0
}

/// Reads a boolean value from `dictionary` for `key_name`, defaulting to `false`.
pub(super) fn option_bool(dictionary: Id, key_name: &str) -> bool {
    let value = dictionary_entry(dictionary, key_name);
    if value == 0 {
        return false;
    }
    if collections::is_number(value) {
        return collections::number_as_i64(value) != 0 || collections::number_as_f64(value) != 0.0;
    }
    if runtime::responds(value, "boolValue") {
        return (runtime::send(value, "boolValue", &[]) & 0xFF) != 0;
    }
    false
}

/// Reads a floating-point value from `dictionary` for `key_name`, if present.
pub(super) fn option_f64(dictionary: Id, key_name: &str) -> Option<f64> {
    let value = dictionary_entry(dictionary, key_name);
    if value == 0 {
        return None;
    }
    if collections::is_number(value) {
        return Some(collections::number_as_f64(value));
    }
    if string::is_string(value) {
        return string::get(value).trim().parse::<f64>().ok();
    }
    None
}

/// Reads a string value from `dictionary` for `key_name`, if present.
pub(super) fn option_string(dictionary: Id, key_name: &str) -> Option<String> {
    let value = dictionary_entry(dictionary, key_name);
    if value == 0 || !string::is_string(value) {
        return None;
    }
    Some(string::get(value))
}
