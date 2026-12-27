//! Bridge between `UIImage` and `CGImage`: orientation, 9-slice drawing, PNG/JPEG encoding, and providers.
//!
//! Used by `super` (`apple::graphics::drawing`), `context_calls`, `generated_images`, `picture_files`,
//! `render`, `keychain`, `uikit`, and `storyboard_tests` to draw oriented/stretchable `UIImage`s,
//! extract straight RGBA pixels, encode PNG/JPEG representations, and retain/release providers.
//!
//! Uses `super::canvas_state`, `super::context_calls`, `super::image_decode`, `super::image_objects`,
//! `super::picture_files`, `super::pixel_format`, `super::shapes`, `crate::apple::core_data`,
//! `crate::apple::services::extras`, `crate::apple::shared`, `crate::apple_objects::runtime`,
//! `crate::apple::screens::views`, and `crate::loader::symbols`.
//!
//! Main parts, in order: `ShownImage` struct, public orientation/PNG/provider functions, shared
//! `UIImage` draw/conversion/registration helpers, and private Objective-C/C image methods.

use std::sync::{Arc, OnceLock};

use super::canvas_state::{standard, Canvas};
use super::context_calls::{canvas, current_context};
use super::image_decode::decode;
use super::image_objects::{drawable, image, make_image, set_image_type};
use super::picture_files::{cuts, image_cg};
use super::pixel_format::Bitmap;
use super::shapes;
use crate::apple::core_data::{data, run_loop};
use crate::apple::graphics::geometry::{Point, Rect};
use crate::apple::screens::views;
use crate::apple::services::extras;
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, methods};
use crate::apple_objects::runtime::{self, lock, Class, Id, Sel};
use crate::loader::symbols::Registry;

/// Everything needed to draw a `UIImage`: pixels, orientation, cap insets, scale, and tiling mode.
pub(in crate::apple::graphics) struct ShownImage {
    pub(super) bitmap: Arc<Bitmap>,
    pub(super) orientation: i64,
    pub(super) caps: Option<[f64; 4]>,
    pub(super) scale: f64,
    pub(super) tile: bool,
}

/// Maps normalized display coordinates `(across, down)` into stored bitmap coordinates for `orientation`.
pub fn orient(orientation: i64, across: f64, down: f64) -> (f64, f64) {
    match orientation {
        1 => (1.0 - across, 1.0 - down), // down
        2 => (1.0 - down, across),       // left: turned a quarter counter-clockwise
        3 => (down, 1.0 - across),       // right: turned a quarter clockwise
        4 => (1.0 - across, down),       // up, mirrored
        5 => (across, 1.0 - down),       // down, mirrored
        6 => (down, across),             // left, mirrored: rows become columns (EXIF 5)
        7 => (1.0 - down, 1.0 - across), // right, mirrored (EXIF 7)
        _ => (across, down),
    }
}

/// Returns a `CGImage`'s pixels as packed straight RGBA rows from top to bottom.
pub fn straight_pixels(picture: Id) -> Option<Vec<u8>> {
    image(picture)?.straight_rgba()
}

/// Encodes packed straight RGBA pixels into a fast-compressed PNG byte buffer.
pub fn encode_png(width: usize, height: usize, rgba: &[u8], alpha: bool) -> Option<Vec<u8>> {
    use image::ImageEncoder;
    let mut out = Vec::new();
    // Fast compression keeps main-thread encoding snappy with identical decoded pixels.
    let encoder = image::codecs::png::PngEncoder::new_with_quality(
        &mut out,
        image::codecs::png::CompressionType::Fast,
        image::codecs::png::FilterType::Adaptive,
    );
    if alpha {
        encoder
            .write_image(rgba, width as u32, height as u32, image::ExtendedColorType::Rgba8)
            .ok()?;
    } else {
        let rgb: Vec<u8> = rgba
            .chunks(4)
            .flat_map(|pixel| [pixel[0], pixel[1], pixel[2]])
            .collect();
        encoder
            .write_image(&rgb, width as u32, height as u32, image::ExtendedColorType::Rgb8)
            .ok()?;
    }
    Some(out)
}

/// Retains `object` if it is a `CGDataProvider` (used by `CFRetain`), returning whether it matched.
pub fn cf_retain_provider(object: Id) -> bool {
    shapes::retain_provider(object)
}

/// Releases `object` if it is a `CGDataProvider` (used by `CFRelease`), returning whether it matched.
pub fn cf_release_provider(object: Id) -> bool {
    shapes::release_provider(object)
}

pub(in crate::apple::graphics) fn shown_image(picture: Id) -> Option<ShownImage> {
    let bitmap = drawable(image_cg(picture))?;
    let info = views::image_info(picture)?;
    let caps = info.caps.filter(|caps| caps.iter().any(|&cap| cap > 0.0));
    Some(ShownImage {
        bitmap,
        orientation: info.orientation,
        caps,
        scale: if info.scale > 0.0 { info.scale } else { 1.0 },
        tile: info.tile,
    })
}

/// Draws a `UIImage` into `rect` of `canvas_mut`, honoring orientation, 9-slice caps, and tiling.
///
/// Images without cap insets draw directly; stretchable images split into nine cropped slices so
/// corners keep their native size while edges and middle stretch or tile independently.
pub(in crate::apple::graphics) fn draw_shown(canvas_mut: &mut Canvas, shown: &ShownImage, rect: Rect) {
    let (bitmap, orientation) = (&shown.bitmap, shown.orientation);
    let Some(caps) = shown.caps else {
        canvas_mut.draw_bitmap(rect, bitmap, &|across, down| orient(orientation, across, 1.0 - down));
        return;
    };
    let (scale, tile) = (shown.scale, shown.tile);
    let turned = matches!(orientation, 2 | 3 | 6 | 7);
    let (width, height) = if turned {
        (bitmap.height, bitmap.width)
    } else {
        (bitmap.width, bitmap.height)
    };
    let [top, left, bottom, right] = caps.map(|cap| (cap * scale).round().max(0.0) as usize);
    let rect = standard(rect);
    // Caps retain their native point size (shrunk proportionally if larger than `length`).
    let places = |parts: [(usize, usize); 3], start: f64, length: f64| {
        let (first, last) = (parts[0].1 as f64 / scale, parts[2].1 as f64 / scale);
        let ratio = if first + last > length && first + last > 0.0 {
            length / (first + last)
        } else {
            1.0
        };
        let (first, last) = (first * ratio, last * ratio);
        [
            (start, first),
            (start + first, length - first - last),
            (start + length - last, last),
        ]
    };
    let (columns, rows) = (cuts(width, left, right), cuts(height, top, bottom));
    let (across, down) = (
        places(columns, rect.origin.x, rect.size.width),
        places(rows, rect.origin.y, rect.size.height),
    );
    for (j, (&(y, h), &(dest_y, dest_h))) in rows.iter().zip(&down).enumerate() {
        for (i, (&(x, w), &(dest_x, dest_w))) in columns.iter().zip(&across).enumerate() {
            if w == 0 || h == 0 || dest_w <= 0.0 || dest_h <= 0.0 {
                continue;
            }
            let Some(part) = crop_upright(bitmap, orientation, (width, height), (x, y, w, h)) else {
                continue;
            };
            let map = |sample_x: f64, sample_y: f64| orient(orientation, sample_x, 1.0 - sample_y);
            let target = Rect::new(dest_x, dest_y, dest_w, dest_h);
            // A middle of one pixel looks the same stretched.
            let (repeats_across, repeats_down) = (tile && i == 1 && w > 1, tile && j == 1 && h > 1);
            if repeats_across || repeats_down {
                // Tile at the slice's native point size starting from its top-left corner.
                let (tile_w, tile_h) = (
                    if repeats_across { w as f64 / scale } else { dest_w },
                    if repeats_down { h as f64 / scale } else { dest_h },
                );
                let saved = canvas_mut.state.clip.clone();
                let mut outline = shapes::Outline::default();
                outline.rect(target, &canvas_mut.to_device());
                canvas_mut.clip_to(&outline, false);
                let mut tile_y = dest_y;
                while tile_y < dest_y + dest_h - 1e-9 {
                    let mut tile_x = dest_x;
                    while tile_x < dest_x + dest_w - 1e-9 {
                        canvas_mut.draw_bitmap(Rect::new(tile_x, tile_y, tile_w, tile_h), &part, &map);
                        tile_x += tile_w;
                    }
                    tile_y += tile_h;
                }
                canvas_mut.state.clip = saved;
            } else {
                canvas_mut.draw_bitmap(target, &part, &map);
            }
        }
    }
}

/// Creates a retained `UIImage` wrapping an existing `CGImage` handle with `scale` and `orientation`.
pub fn uikit_image_from_cg(picture: Id, scale: f64, orientation: i64) -> Id {
    let Some(bitmap) = image(picture) else { return 0 };
    counted::retain(picture);
    let info = views::ImageInfo {
        path: String::new(),
        pixels: (bitmap.width as u32, bitmap.height as u32),
        scale: if scale > 0.0 { scale } else { 1.0 },
        orientation,
        cg: OnceLock::from(picture),
        ..Default::default()
    };
    views::make_image(info)
}

/// Extracts `picture` rotated upright into straight RGBA rows plus its `has_alpha` flag.
pub(super) fn upright_rgba(picture: Id) -> Option<(usize, usize, Vec<u8>, bool)> {
    let bitmap = image(image_cg(picture))?;
    let layout = bitmap.layout()?;
    let orientation = ui_image_orientation(picture, 0);
    let rgba = bitmap.straight_rgba()?;
    if orientation == 0 {
        return Some((bitmap.width, bitmap.height, rgba, layout.has_alpha()));
    }
    let turned = matches!(orientation, 2 | 3 | 6 | 7);
    let (w, h) = if turned {
        (bitmap.height, bitmap.width)
    } else {
        (bitmap.width, bitmap.height)
    };
    let mut out = vec![0u8; w * h * 4];
    for y in 0..h {
        for x in 0..w {
            let (sample_x, sample_y) = orient(orientation, (x as f64 + 0.5) / w as f64, (y as f64 + 0.5) / h as f64);
            let source_x = ((sample_x * bitmap.width as f64) as usize).min(bitmap.width - 1);
            let source_y = ((sample_y * bitmap.height as f64) as usize).min(bitmap.height - 1);
            let from = (source_y * bitmap.width + source_x) * 4;
            out[(y * w + x) * 4..(y * w + x) * 4 + 4].copy_from_slice(&rgba[from..from + 4]);
        }
    }
    Some((w, h, out, layout.has_alpha()))
}

/// Registers `UIImage` Objective-C bridge methods and PNG/JPEG/Photos C entry points.
pub(super) fn register(ui_image: Class, registry: &mut Registry) {
    class_methods(
        ui_image,
        &[
            ("imageWithCGImage:", ui_image_with_cg as usize),
            (
                "imageWithCGImage:scale:orientation:",
                ui_image_with_cg_scale_orientation as usize,
            ),
            ("imageWithData:", ui_image_with_data as usize),
            ("imageWithData:scale:", ui_image_with_data_scale as usize),
        ],
    );
    methods(
        ui_image,
        &[
            ("CGImage", ui_image_cg as usize),
            ("imageOrientation", ui_image_orientation as usize),
            ("initWithCGImage:", ui_image_init_with_cg as usize),
            (
                "initWithCGImage:scale:orientation:",
                ui_image_init_with_cg_scale_orientation as usize,
            ),
            ("initWithData:", ui_image_init_with_data as usize),
            ("initWithData:scale:", ui_image_init_with_data_scale as usize),
            ("drawInRect:", ui_image_draw_in_rect as usize),
            ("drawInRect:blendMode:alpha:", ui_image_draw_in_rect_blend as usize),
            ("drawAtPoint:", ui_image_draw_at_point as usize),
            ("drawAtPoint:blendMode:alpha:", ui_image_draw_at_point_blend as usize),
        ],
    );
    registry.function("UIImagePNGRepresentation", ui_image_png_representation as usize);
    registry.function("UIImageJPEGRepresentation", ui_image_jpeg_representation as usize);
    registry.function(
        "UIImageWriteToSavedPhotosAlbum",
        ui_image_write_to_saved_photos_album as usize,
    );
    registry.function(
        "UISaveVideoAtPathToSavedPhotosAlbum",
        save_video_to_photos_album as usize,
    );
    registry.function(
        "UIVideoAtPathIsCompatibleWithSavedPhotosAlbum",
        fits_photos_album as usize,
    );
}

/// Crops the stored bitmap sub-rectangle corresponding to upright slice `(x, y, w, h)`.
fn crop_upright(
    bitmap: &Bitmap,
    orientation: i64,
    upright: (usize, usize),
    (x, y, w, h): (usize, usize, usize, usize),
) -> Option<Bitmap> {
    let source = bitmap.layout()?;
    let corner = |across: usize, down: usize| {
        orient(
            orientation,
            across as f64 / upright.0 as f64,
            down as f64 / upright.1 as f64,
        )
    };
    let ((first_x, first_y), (second_x, second_y)) = (corner(x, y), corner(x + w, y + h));
    let column = |sample_x: f64| (sample_x * bitmap.width as f64).round() as usize;
    let row = |sample_y: f64| (sample_y * bitmap.height as f64).round() as usize;
    let (x0, x1) = (
        column(first_x.min(second_x)),
        column(first_x.max(second_x)).min(bitmap.width),
    );
    let (y0, y1) = (
        row(first_y.min(second_y)),
        row(first_y.max(second_y)).min(bitmap.height),
    );
    if x0 >= x1 || y0 >= y1 {
        return None;
    }
    let mut data = Vec::with_capacity((x1 - x0) * (y1 - y0) * source.bytes);
    for row_index in y0..y1 {
        let at = row_index * bitmap.bytes_per_row;
        data.extend_from_slice(&bitmap.data[at + x0 * source.bytes..at + x1 * source.bytes]);
    }
    let bytes_per_row = (x1 - x0) * source.bytes;
    Some(Bitmap {
        width: x1 - x0,
        height: y1 - y0,
        bits_per_pixel: bitmap.bits_per_pixel,
        bytes_per_row,
        info: bitmap.info,
        space: bitmap.space,
        data,
    })
}

fn ui_image_from_data(bytes: Id, scale: f64) -> Id {
    let file = data::bytes(bytes);
    match decode(&file) {
        Some((bitmap, orientation)) => {
            let picture = make_image(bitmap);
            set_image_type(picture, &file);
            let made = uikit_image_from_cg(picture, scale, orientation);
            counted::release(picture);
            made
        }
        None => 0,
    }
}

/// Draws `picture` into `rect` of the current UIKit context using explicit `blend_mode` and `alpha`.
fn ui_image_draw(picture: Id, rect: Rect, blend_mode: i32, alpha: f64) {
    // Resolve the picture before locking the canvas in case decoding calls into the runtime.
    let Some(shown) = shown_image(picture) else { return };
    if let Some(mut canvas_guard) = canvas("-[UIImage drawInRect:]", current_context()) {
        let saved = (canvas_guard.state.alpha, canvas_guard.state.blend_mode);
        (canvas_guard.state.alpha, canvas_guard.state.blend_mode) = (alpha.clamp(0.0, 1.0), blend_mode);
        canvas_guard.shadowed(
            |canvas_ref| canvas_ref.rect_area(rect),
            |canvas_mut, _| draw_shown(canvas_mut, &shown, rect),
        );
        (canvas_guard.state.alpha, canvas_guard.state.blend_mode) = saved;
    }
}

extern "C" fn ui_image_cg(this: Id, _: Sel) -> Id {
    image_cg(this)
}

extern "C" fn ui_image_orientation(this: Id, _: Sel) -> i64 {
    views::image_info(this).map_or(0, |info| info.orientation)
}

extern "C" fn ui_image_with_cg(_: Class, _: Sel, picture: Id) -> Id {
    counted::autorelease(uikit_image_from_cg(picture, 1.0, 0))
}

extern "C" fn ui_image_with_cg_scale_orientation(_: Class, _: Sel, picture: Id, scale: f64, orientation: i64) -> Id {
    counted::autorelease(uikit_image_from_cg(picture, scale, orientation))
}

extern "C" fn ui_image_init_with_cg(_this: Id, _: Sel, picture: Id) -> Id {
    uikit_image_from_cg(picture, 1.0, 0)
}

extern "C" fn ui_image_init_with_cg_scale_orientation(
    _this: Id,
    _: Sel,
    picture: Id,
    scale: f64,
    orientation: i64,
) -> Id {
    uikit_image_from_cg(picture, scale, orientation)
}

extern "C" fn ui_image_with_data(_: Class, _: Sel, bytes: Id) -> Id {
    counted::autorelease(ui_image_from_data(bytes, 1.0))
}

extern "C" fn ui_image_with_data_scale(_: Class, _: Sel, bytes: Id, scale: f64) -> Id {
    counted::autorelease(ui_image_from_data(bytes, scale))
}

extern "C" fn ui_image_init_with_data(_this: Id, _: Sel, bytes: Id) -> Id {
    ui_image_from_data(bytes, 1.0)
}

extern "C" fn ui_image_init_with_data_scale(_this: Id, _: Sel, bytes: Id, scale: f64) -> Id {
    ui_image_from_data(bytes, scale)
}

extern "C" fn ui_image_draw_in_rect(this: Id, _: Sel, rect: Rect) {
    ui_image_draw(this, rect, 0, 1.0);
}

extern "C" fn ui_image_draw_in_rect_blend(this: Id, _: Sel, rect: Rect, blend_mode: i32, alpha: f64) {
    ui_image_draw(this, rect, blend_mode, alpha);
}

extern "C" fn ui_image_draw_at_point(this: Id, _: Sel, point: Point) {
    ui_image_draw(
        this,
        Rect {
            origin: point,
            size: views::image_points(this),
        },
        0,
        1.0,
    );
}

extern "C" fn ui_image_draw_at_point_blend(this: Id, _: Sel, point: Point, blend_mode: i32, alpha: f64) {
    ui_image_draw(
        this,
        Rect {
            origin: point,
            size: views::image_points(this),
        },
        blend_mode,
        alpha,
    );
}

pub(crate) extern "C" fn ui_image_png_representation(picture: Id) -> Id {
    // PNG stores raw orientation pixels without rotating, matching UIImagePNGRepresentation.
    let Some(bitmap) = image(image_cg(picture)) else {
        return 0;
    };
    let Some(layout) = bitmap.layout() else { return 0 };
    match bitmap
        .straight_rgba()
        .and_then(|rgba| encode_png(bitmap.width, bitmap.height, &rgba, layout.has_alpha()))
    {
        Some(bytes) => counted::autorelease(data::make(&bytes)),
        None => 0,
    }
}

pub(crate) extern "C" fn ui_image_jpeg_representation(picture: Id, quality: f64) -> Id {
    let Some((width, height, rgba, _)) = upright_rgba(picture) else {
        return 0;
    };
    // JPEG has no alpha channel: premultiply colors over black.
    let rgb: Vec<u8> = rgba
        .chunks(4)
        .flat_map(|pixel| [0, 1, 2].map(|i| ((pixel[i] as u32 * pixel[3] as u32 + 127) / 255) as u8))
        .collect();
    let mut out = Vec::new();
    let quality = (quality.clamp(0.0, 1.0) * 100.0).round().max(1.0) as u8;
    let mut encoder = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, quality);
    match encoder.encode(&rgb, width as u32, height as u32, image::ExtendedColorType::Rgb8) {
        Ok(()) => counted::autorelease(data::make(&out)),
        Err(error) => {
            crate::log!("UIImageJPEGRepresentation: {error}");
            0
        }
    }
}

/// Reports denied photo-library access asynchronously via the completion selector, as on iOS.
extern "C" fn ui_image_write_to_saved_photos_album(picture: Id, target: Id, selector: Sel, context: usize) {
    crate::log!("UIImageWriteToSavedPhotosAlbum: no photo library here; telling the game access was denied");
    tell_not_saved(picture, target, selector, context);
}

/// A film is not saved either; the game hears so in the same way, with the file's path.
extern "C" fn save_video_to_photos_album(path: Id, target: Id, selector: Sel, context: usize) {
    crate::log!("UISaveVideoAtPathToSavedPhotosAlbum: no photo library here; telling the game access was denied");
    tell_not_saved(path, target, selector, context);
}

extern "C" fn fits_photos_album(_path: Id) -> bool {
    false
}

fn tell_not_saved(picture: Id, target: Id, selector: Sel, context: usize) {
    if target == 0 || selector == 0 {
        return;
    }
    // Retain what was to be saved until the completion callback finishes.
    counted::retain(picture);
    run_loop::post(run_loop::Work::Native(Box::new(move || {
        let error = extras::error_autoreleased("ALAssetsLibraryErrorDomain", -3311, "User denied access");
        let name = lock().sel_name(selector);
        if runtime::responds(target, &name) {
            runtime::send(target, &name, &[picture, error, context]);
        }
        counted::release(picture);
    })));
}
