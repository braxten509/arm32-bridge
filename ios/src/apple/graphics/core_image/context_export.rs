//! `CIContext` image export helpers (`TIFF`, `HEIF`, `PNG`, `JPEG`, and honest errors for unsupported formats).
//!
//! Used by `super::context_render`. Uses `super::{image, raster, recipe, render_target}`,
//! `core_data::{data, string}`, `graphics::image_files`, `services::extras`, `shared::counted`,
//! and `apple_objects::runtime`.
//!
//! Main parts, in order: `render_straight_rgba`, `write_data_to_url`, representation builders,
//! and URL file writers.

use super::image::recipe_of;
use super::raster::to_encoded;
use super::recipe::{covering, is_empty, is_endless};
use super::render_target::{FORMAT_ARGB8, FORMAT_BGRA8, FORMAT_RGBA8, FORMAT_RGBAF, RENDER_ERROR_DOMAIN};
use crate::apple::core_data::{data, string};
use crate::apple::graphics::geometry::Point;
use crate::apple::graphics::{image_files, metal};
use crate::apple::services::extras;
use crate::apple::shared::counted;
use crate::apple_objects::runtime::{self, Id, Sel};
use crate::apple_system::mach::BlockHeader;

const MTL_FORMAT_RGBA8_UNORM: usize = 70;
const MTL_FORMAT_RGBA8_SRGB: usize = 71;
const MTL_FORMAT_BGRA8_UNORM: usize = 80;
const MTL_FORMAT_BGRA8_SRGB: usize = 81;
const MTL_FORMAT_RGBA32_FLOAT: usize = 125;

fn checked_bitmap_layout(
    pointer: usize,
    width: usize,
    height: usize,
    bytes_per_row: usize,
    format: i32,
) -> Result<(usize, usize), String> {
    if pointer == 0 {
        return Err("null bitmap destination pointer".to_string());
    }
    let bytes_per_pixel = match format {
        FORMAT_RGBA8 | FORMAT_BGRA8 | FORMAT_ARGB8 => 4usize,
        FORMAT_RGBAF => 16usize,
        _ => return Err(format!("unsupported bitmap pixel format {format}")),
    };
    let min_row = width
        .checked_mul(bytes_per_pixel)
        .ok_or_else(|| "bitmap row width overflow".to_string())?;
    if bytes_per_row < min_row {
        return Err("bitmap bytesPerRow is smaller than width * bytesPerPixel".to_string());
    }
    let total = bytes_per_row
        .checked_mul(height)
        .ok_or_else(|| "bitmap allocation size overflow".to_string())?;
    if total > isize::MAX as usize {
        return Err("bitmap size exceeds address space".to_string());
    }
    Ok((bytes_per_pixel, total))
}

fn clip_copy(source_length: usize, target_length: usize, offset: f64) -> Option<(usize, usize, usize)> {
    if !offset.is_finite() {
        return None;
    }
    let offset = offset.trunc() as i128;
    let source_signed = source_length as i128;
    let target_signed = target_length as i128;
    let target_start = offset.max(0);
    let target_end = (offset + source_signed).min(target_signed);
    if target_end <= target_start {
        return Some((0, 0, 0));
    }
    let source_start = (target_start - offset) as usize;
    let count = (target_end - target_start) as usize;
    Some((source_start, target_start as usize, count))
}

#[allow(clippy::too_many_arguments)]
pub(super) fn write_bitmap(
    pointer: usize,
    target_width: usize,
    target_height: usize,
    bytes_per_row: usize,
    format: i32,
    encoded: &[u8],
    linear_rows: &[[f32; 4]],
    source_width: usize,
    source_height: usize,
    at_point: Point,
) -> Result<(), String> {
    let (pixel_bytes, total_bytes) =
        checked_bitmap_layout(pointer, target_width, target_height, bytes_per_row, format)?;
    let (source_start_x, target_start_x, copy_width) =
        clip_copy(source_width, target_width, at_point.x).ok_or_else(|| "non-finite destination x".to_string())?;
    let (source_start_y, target_start_y, copy_height) =
        clip_copy(source_height, target_height, at_point.y).ok_or_else(|| "non-finite destination y".to_string())?;
    if copy_width == 0 || copy_height == 0 {
        return Ok(());
    }
    let base = pointer as *mut u8;
    let copy_bytes = copy_width
        .checked_mul(pixel_bytes)
        .ok_or_else(|| "copy byte width overflow".to_string())?;
    for row in 0..copy_height {
        let target_offset = (target_start_y + row)
            .checked_mul(bytes_per_row)
            .and_then(|value| value.checked_add(target_start_x.checked_mul(pixel_bytes)?))
            .ok_or_else(|| "destination offset overflow".to_string())?;
        let target_end = target_offset
            .checked_add(copy_bytes)
            .ok_or_else(|| "destination end overflow".to_string())?;
        if target_end > total_bytes {
            return Err("destination write exceeds bitmap bounds".to_string());
        }
        let target_row = unsafe { std::slice::from_raw_parts_mut(base.add(target_offset), copy_bytes) };
        if format == FORMAT_RGBAF {
            let source_offset = (source_start_y + row) * source_width + source_start_x;
            let source_pixels = linear_rows
                .get(source_offset..source_offset + copy_width)
                .ok_or_else(|| "source float row out of bounds".to_string())?;
            for (stored, pixel) in target_row.chunks_exact_mut(16).zip(source_pixels) {
                for (lane, channel) in pixel.iter().enumerate() {
                    stored[lane * 4..lane * 4 + 4].copy_from_slice(&channel.to_le_bytes());
                }
            }
        } else {
            let order = match format {
                FORMAT_BGRA8 => [2, 1, 0, 3],
                FORMAT_ARGB8 => [3, 0, 1, 2],
                _ => [0, 1, 2, 3],
            };
            let source_offset = ((source_start_y + row) * source_width + source_start_x) * 4;
            let source_row = encoded
                .get(source_offset..source_offset + copy_bytes)
                .ok_or_else(|| "source rgba row out of bounds".to_string())?;
            for (stored, pixel) in target_row.chunks_exact_mut(4).zip(source_row.chunks_exact(4)) {
                for (byte, &lane) in stored.iter_mut().zip(&order) {
                    *byte = pixel[lane];
                }
            }
        }
    }
    Ok(())
}

pub(super) fn clear_bitmap(
    pointer: usize,
    width: usize,
    height: usize,
    bytes_per_row: usize,
    format: i32,
) -> Result<(), String> {
    let (pixel_bytes, total_bytes) = checked_bitmap_layout(pointer, width, height, bytes_per_row, format)?;
    let row_bytes = width
        .checked_mul(pixel_bytes)
        .ok_or_else(|| "clear row width overflow".to_string())?;
    if row_bytes > 0 && height > 0 {
        let base = pointer as *mut u8;
        for row in 0..height {
            let offset = row
                .checked_mul(bytes_per_row)
                .ok_or_else(|| "clear offset overflow".to_string())?;
            if offset.checked_add(row_bytes).is_none_or(|end| end > total_bytes) {
                return Err("clear exceeds bitmap bounds".to_string());
            }
            let slice = unsafe { std::slice::from_raw_parts_mut(base.add(offset), row_bytes) };
            slice.fill(0);
        }
    }
    Ok(())
}

pub(super) fn upload_to_metal_texture(
    texture: Id,
    encoded: &[u8],
    linear_rows: &[[f32; 4]],
    source_width: usize,
    source_height: usize,
    at_point: Point,
) -> Result<(), String> {
    if texture == 0 {
        return Err("nil MTLTexture destination".to_string());
    }
    let texture_width = runtime::send(texture, "width", &[]);
    let texture_height = runtime::send(texture, "height", &[]);
    let pixel_format = runtime::send(texture, "pixelFormat", &[]);
    let (source_start_x, target_start_x, copy_width) =
        clip_copy(source_width, texture_width, at_point.x).ok_or_else(|| "non-finite destination x".to_string())?;
    let (source_start_y, target_start_y, copy_height) =
        clip_copy(source_height, texture_height, at_point.y).ok_or_else(|| "non-finite destination y".to_string())?;
    let (pixel_bytes, bytes) = match pixel_format {
        MTL_FORMAT_RGBA8_UNORM | MTL_FORMAT_RGBA8_SRGB => {
            let mut packed = Vec::with_capacity(copy_width.saturating_mul(copy_height).saturating_mul(4));
            for row in 0..copy_height {
                let start = ((source_start_y + row) * source_width + source_start_x) * 4;
                if let Some(slice) = encoded.get(start..start + copy_width * 4) {
                    packed.extend_from_slice(slice);
                }
            }
            (4usize, packed)
        }
        MTL_FORMAT_BGRA8_UNORM | MTL_FORMAT_BGRA8_SRGB => {
            let mut packed = Vec::with_capacity(copy_width.saturating_mul(copy_height).saturating_mul(4));
            for row in 0..copy_height {
                let start = ((source_start_y + row) * source_width + source_start_x) * 4;
                if let Some(slice) = encoded.get(start..start + copy_width * 4) {
                    for pixel in slice.chunks_exact(4) {
                        packed.extend_from_slice(&[pixel[2], pixel[1], pixel[0], pixel[3]]);
                    }
                }
            }
            (4usize, packed)
        }
        MTL_FORMAT_RGBA32_FLOAT => {
            let mut packed = Vec::with_capacity(copy_width.saturating_mul(copy_height).saturating_mul(16));
            for row in 0..copy_height {
                let start = (source_start_y + row) * source_width + source_start_x;
                if let Some(slice) = linear_rows.get(start..start + copy_width) {
                    for pixel in slice {
                        for channel in pixel {
                            packed.extend_from_slice(&channel.to_le_bytes());
                        }
                    }
                }
            }
            (16usize, packed)
        }
        _ => return Err(format!("unsupported MTLPixelFormat {pixel_format}")),
    };
    if copy_width == 0 || copy_height == 0 {
        return Ok(());
    }
    let selector = runtime::sel("replaceRegion:mipmapLevel:withBytes:bytesPerRow:");
    let implementation =
        runtime::imp_for(texture, selector).ok_or_else(|| "MTLTexture missing replaceRegion".to_string())?;
    let upload: extern "C" fn(Id, Sel, metal::MetalRegion, usize, *const u8, usize) =
        unsafe { std::mem::transmute(implementation) };
    let region = metal::MetalRegion {
        origin: metal::MetalOrigin {
            x: target_start_x,
            y: target_start_y,
            z: 0,
        },
        size: metal::MetalSize {
            width: copy_width,
            height: copy_height,
            depth: 1,
        },
    };
    upload(texture, selector, region, 0, bytes.as_ptr(), copy_width * pixel_bytes);
    Ok(())
}

pub(super) fn invoke_texture_provider(provider: usize) -> Id {
    if provider == 0 {
        return 0;
    }
    let invoke = unsafe { (*(provider as *const BlockHeader)).invoke };
    let call: extern "C" fn(usize) -> Id = unsafe { std::mem::transmute(invoke) };
    call(provider)
}

pub(super) fn set_error(error_out: *mut Id, code: isize, message: &str) {
    if !error_out.is_null() {
        unsafe {
            *error_out = counted::autorelease(extras::error(RENDER_ERROR_DOMAIN, code, message));
        }
    }
}

fn render_straight_rgba(image: Id) -> Option<(usize, usize, Vec<u8>)> {
    let recipe = recipe_of(image)?;
    let extent = recipe.extent();
    if is_empty(extent) || is_endless(extent) {
        return None;
    }
    let area = covering(extent);
    let raster = recipe.render(area, true)?;
    let mut straight = Vec::with_capacity(area.width.checked_mul(area.height)?.checked_mul(4)?);
    for row in raster.pixels.chunks_exact(area.width).rev() {
        for &pixel in row {
            let alpha = pixel[3].clamp(0.0, 1.0);
            let channel = |value: f32| {
                let unprem = if alpha > 0.0 {
                    to_encoded((value / alpha).clamp(0.0, 1.0))
                } else {
                    0.0
                };
                (unprem.clamp(0.0, 1.0) * 255.0 + 0.5) as u8
            };
            straight.extend_from_slice(&[
                channel(pixel[0]),
                channel(pixel[1]),
                channel(pixel[2]),
                (alpha * 255.0 + 0.5) as u8,
            ]);
        }
    }
    Some((area.width, area.height, straight))
}

fn write_data_to_url(encoded: Id, url: Id, error_out: *mut Id) -> bool {
    if encoded == 0 || url == 0 {
        set_error(error_out, 2, "unable to encode image");
        return false;
    }
    let path = string::get(runtime::send(url, "path", &[]));
    match std::fs::write(&path, data::bytes(encoded)) {
        Ok(()) => true,
        Err(failure) => {
            set_error(error_out, 3, &failure.to_string());
            false
        }
    }
}

pub(super) extern "C" fn context_tiff_data(_this: Id, _: Sel, image: Id, _format: i32, _space: Id, _options: Id) -> Id {
    let Some((width, height, rgba)) = render_straight_rgba(image) else {
        return 0;
    };
    let Some(bytes) = image_files::encode_rgba("public.tiff", width, height, &rgba, true, 1.0) else {
        return 0;
    };
    counted::autorelease(data::make(&bytes))
}

pub(super) extern "C" fn context_heif_data(_this: Id, _: Sel, image: Id, _format: i32, _space: Id, _options: Id) -> Id {
    let Some((width, height, rgba)) = render_straight_rgba(image) else {
        return 0;
    };
    let Some(bytes) = image_files::encode_rgba("public.heif", width, height, &rgba, false, 0.85) else {
        return 0;
    };
    counted::autorelease(data::make(&bytes))
}

pub(super) extern "C" fn context_heif10_data(
    _this: Id,
    _: Sel,
    _image: Id,
    _space: Id,
    _options: Id,
    error_out: *mut Id,
) -> Id {
    set_error(error_out, 4, "HEIF10 encoding is not supported");
    0
}

pub(super) extern "C" fn context_openexr_data(_this: Id, _: Sel, _image: Id, _options: Id, error_out: *mut Id) -> Id {
    set_error(error_out, 4, "OpenEXR encoding is not supported");
    0
}

pub(super) extern "C" fn context_write_png(
    this: Id,
    _: Sel,
    image: Id,
    url: Id,
    format: i32,
    space: Id,
    options: Id,
    error_out: *mut Id,
) -> bool {
    let encoded = runtime::send(
        this,
        "PNGRepresentationOfImage:format:colorSpace:options:",
        &[image, format as usize, space, options],
    );
    write_data_to_url(encoded, url, error_out)
}

pub(super) extern "C" fn context_write_jpeg(
    this: Id,
    _: Sel,
    image: Id,
    url: Id,
    space: Id,
    options: Id,
    error_out: *mut Id,
) -> bool {
    let encoded = runtime::send(
        this,
        "JPEGRepresentationOfImage:colorSpace:options:",
        &[image, space, options],
    );
    write_data_to_url(encoded, url, error_out)
}

pub(super) extern "C" fn context_write_tiff(
    this: Id,
    selector: Sel,
    image: Id,
    url: Id,
    format: i32,
    space: Id,
    options: Id,
    error_out: *mut Id,
) -> bool {
    let encoded = context_tiff_data(this, selector, image, format, space, options);
    write_data_to_url(encoded, url, error_out)
}

pub(super) extern "C" fn context_write_heif(
    this: Id,
    selector: Sel,
    image: Id,
    url: Id,
    format: i32,
    space: Id,
    options: Id,
    error_out: *mut Id,
) -> bool {
    let encoded = context_heif_data(this, selector, image, format, space, options);
    if encoded == 0 {
        set_error(error_out, 4, "HEIF encoding is not available on this host");
        return false;
    }
    write_data_to_url(encoded, url, error_out)
}

pub(super) extern "C" fn context_write_heif10(
    this: Id,
    selector: Sel,
    image: Id,
    url: Id,
    space: Id,
    options: Id,
    error_out: *mut Id,
) -> bool {
    let _ = (this, selector, image, url, space, options);
    set_error(error_out, 4, "HEIF10 encoding is not supported");
    false
}

pub(super) extern "C" fn context_write_openexr(
    this: Id,
    selector: Sel,
    image: Id,
    url: Id,
    options: Id,
    error_out: *mut Id,
) -> bool {
    let _ = (this, selector, image, url, options);
    set_error(error_out, 4, "OpenEXR encoding is not supported");
    false
}
