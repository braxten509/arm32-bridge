//! The asset path resolvers and the USDZ writer.
//!
//! Used by `super` (`objects`), which registers the classes. Uses what `super` imports.
//!
//! Main parts: the functions below, in the order the parent names them.

use super::*;

pub(super) fn file_url_from_path(full_path: &str) -> Id {
    let text = string::make(full_path);
    let url = runtime::send(runtime::class_named("NSURL"), "fileURLWithPath:", &[text]);
    counted::release(text);
    url
}

pub(super) fn resolve_relative_to_directory(directory: &str, name: &str) -> Option<String> {
    if name.is_empty() {
        return None;
    }
    let direct = Path::new(name);
    if direct.is_absolute() && direct.exists() {
        return Some(direct.to_string_lossy().into_owned());
    }
    let joined = Path::new(directory).join(name);
    if joined.exists() {
        return Some(joined.to_string_lossy().into_owned());
    }
    None
}

pub(super) extern "C" fn relative_init(this: Id, _: Sel, asset: Id) -> Id {
    property_set(this, "asset", asset as u64);
    this
}

pub(super) extern "C" fn relative_asset(this: Id, _: Sel) -> Id {
    property_get(this, "asset").unwrap_or(0) as Id
}

pub(super) extern "C" fn relative_set_asset(this: Id, _: Sel, asset: Id) {
    property_set(this, "asset", asset as u64);
}

pub(super) fn relative_directory(this: Id) -> String {
    let asset = relative_asset(this, 0);
    if asset == 0 {
        return String::new();
    }
    let url = runtime::send(asset, "URL", &[]);
    if url == 0 {
        return String::new();
    }
    let path_string = string::get(runtime::send(url, "path", &[]));
    Path::new(&path_string)
        .parent()
        .map(|parent| parent.to_string_lossy().into_owned())
        .unwrap_or_default()
}

pub(super) extern "C" fn relative_can_resolve(this: Id, _: Sel, name: Id) -> bool {
    resolve_relative_to_directory(&relative_directory(this), &string::get(name)).is_some()
}

pub(super) extern "C" fn relative_resolve(this: Id, _: Sel, name: Id) -> Id {
    match resolve_relative_to_directory(&relative_directory(this), &string::get(name)) {
        Some(found) => file_url_from_path(&found),
        None => 0,
    }
}

pub(super) extern "C" fn path_resolver_init(this: Id, _: Sel, path: Id) -> Id {
    path_resolver_set_path(this, 0, path);
    this
}

pub(super) extern "C" fn path_resolver_can_resolve(this: Id, _: Sel, name: Id) -> bool {
    resolve_relative_to_directory(&string::get(path_resolver_path(this, 0)), &string::get(name)).is_some()
}

pub(super) extern "C" fn path_resolver_resolve(this: Id, _: Sel, name: Id) -> Id {
    match resolve_relative_to_directory(&string::get(path_resolver_path(this, 0)), &string::get(name)) {
        Some(found) => file_url_from_path(&found),
        None => 0,
    }
}

pub(super) extern "C" fn bundle_resolver_init(this: Id, _: Sel, path: Id) -> Id {
    bundle_resolver_set_path(this, 0, path);
    this
}

pub(super) fn bundle_resolve_path(this: Id, name: &str) -> Option<String> {
    let base = string::get(bundle_resolver_path(this, 0));
    if let Some(found) = resolve_relative_to_directory(&base, name) {
        return Some(found);
    }
    let main_bundle = runtime::send(runtime::class_named("NSBundle"), "mainBundle", &[]);
    if main_bundle != 0 {
        let resource_path = string::get(runtime::send(main_bundle, "resourcePath", &[]));
        if let Some(found) = resolve_relative_to_directory(&resource_path, name) {
            return Some(found);
        }
    }
    None
}

pub(super) extern "C" fn bundle_resolver_can_resolve(this: Id, _: Sel, name: Id) -> bool {
    bundle_resolve_path(this, &string::get(name)).is_some()
}

pub(super) extern "C" fn bundle_resolver_resolve(this: Id, _: Sel, name: Id) -> Id {
    match bundle_resolve_path(this, &string::get(name)) {
        Some(found) => file_url_from_path(&found),
        None => 0,
    }
}

// ----- MDLUtility -----

/// Converts a supported asset URL into a USDZ archive (uncompressed ZIP containing the `.usda` layer).
pub(super) extern "C" fn utility_convert_usdz(_class: Class, _: Sel, source_url: Id, output_url: Id) {
    if source_url == 0 || output_url == 0 {
        return;
    }
    let asset = runtime::send(
        runtime::send(runtime::class_named("MDLAsset"), "alloc", &[]),
        "initWithURL:",
        &[source_url],
    );
    if asset == 0 {
        return;
    }
    let output_path = string::get(runtime::send(output_url, "path", &[]));
    let usda_text = super::super::formats::export_asset_to_usda(asset);
    let zip_bytes = build_uncompressed_usdz("scene.usda", usda_text.as_bytes());
    let _ = std::fs::write(&output_path, zip_bytes);
    counted::release(asset);
}

/// Builds a minimal USDZ-compliant store-only ZIP archive aligned to 64 bytes.
pub(super) fn build_uncompressed_usdz(entry_name: &str, payload: &[u8]) -> Vec<u8> {
    let name_bytes = entry_name.as_bytes();
    let crc = crc32_ieee(payload);
    let header_size = 30 + name_bytes.len();
    let pad = (64 - (header_size % 64)) % 64;
    let mut output = Vec::with_capacity(header_size + pad + payload.len() + 128);
    // Local file header.
    output.extend_from_slice(&0x0403_4B50u32.to_le_bytes());
    output.extend_from_slice(&20u16.to_le_bytes());
    output.extend_from_slice(&0u16.to_le_bytes());
    output.extend_from_slice(&0u16.to_le_bytes());
    output.extend_from_slice(&0u16.to_le_bytes());
    output.extend_from_slice(&0u16.to_le_bytes());
    output.extend_from_slice(&crc.to_le_bytes());
    output.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    output.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    output.extend_from_slice(&(name_bytes.len() as u16).to_le_bytes());
    output.extend_from_slice(&(pad as u16).to_le_bytes());
    output.extend_from_slice(name_bytes);
    output.resize(output.len() + pad, 0);
    output.extend_from_slice(payload);
    let central_offset = output.len() as u32;
    // Central directory header.
    output.extend_from_slice(&0x0201_4B50u32.to_le_bytes());
    output.extend_from_slice(&20u16.to_le_bytes());
    output.extend_from_slice(&20u16.to_le_bytes());
    output.extend_from_slice(&0u16.to_le_bytes());
    output.extend_from_slice(&0u16.to_le_bytes());
    output.extend_from_slice(&0u16.to_le_bytes());
    output.extend_from_slice(&0u16.to_le_bytes());
    output.extend_from_slice(&crc.to_le_bytes());
    output.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    output.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    output.extend_from_slice(&(name_bytes.len() as u16).to_le_bytes());
    output.extend_from_slice(&0u16.to_le_bytes());
    output.extend_from_slice(&0u16.to_le_bytes());
    output.extend_from_slice(&0u16.to_le_bytes());
    output.extend_from_slice(&0u16.to_le_bytes());
    output.extend_from_slice(&0u32.to_le_bytes());
    output.extend_from_slice(&0u32.to_le_bytes());
    output.extend_from_slice(name_bytes);
    let central_size = output.len() as u32 - central_offset;
    // End of central directory record.
    output.extend_from_slice(&0x0605_4B50u32.to_le_bytes());
    output.extend_from_slice(&0u16.to_le_bytes());
    output.extend_from_slice(&0u16.to_le_bytes());
    output.extend_from_slice(&1u16.to_le_bytes());
    output.extend_from_slice(&1u16.to_le_bytes());
    output.extend_from_slice(&central_size.to_le_bytes());
    output.extend_from_slice(&central_offset.to_le_bytes());
    output.extend_from_slice(&0u16.to_le_bytes());
    output
}

pub(super) fn crc32_ieee(bytes: &[u8]) -> u32 {
    let mut remainder = 0xFFFF_FFFFu32;
    for &byte in bytes {
        remainder ^= u32::from(byte);
        for _ in 0..8 {
            if remainder & 1 != 0 {
                remainder = (remainder >> 1) ^ 0xEDB8_8320;
            } else {
                remainder >>= 1;
            }
        }
    }
    !remainder
}

/// Helper for `BoundingBox` consumers needing plain min/max triples.
pub(crate) fn bounds_to_pair(bounds: BoundingBox) -> ([f32; 3], [f32; 3]) {
    (from_float3(bounds.min_bounds), from_float3(bounds.max_bounds))
}
