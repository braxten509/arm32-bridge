//! `SKTexture` image loading, raw pixel ingestion, sub-texture slicing, and preloading.
//!
//! Used by `sprite_kit::register`, `texture_atlas`, `sprites`, `emitters`, `render_nodes`, and
//! `view` to load bundle images, wrap `UIImage`/`CGImage` or raw RGBA buffers, and slice textures.
//!
//! Uses `super::{bridge, state}`, `crate::apple::core_data::{data, run_loop, string}`,
//! `crate::apple::graphics::{drawing, geometry}`, `crate::apple::screens::views`,
//! `crate::apple::shared::{counted, object}`, `crate::apple_objects::runtime`, and
//! `crate::loader::app_folder`.
//!
//! Main parts, in order: shared texture helpers (`texture_state`, `texture_size`,
//! `make_texture_from_bitmap`, `build_from_ui_image`, `load_texture_from_file`,
//! `sub_texture_from`, `schedule_completion`), `register`, and Objective-C methods.

use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

use super::bridge::{attach_protocols, RetainedBlock};
use super::state::{TextureState, FULL_UNIT_RECT, TEXTURES};
use super::texture_atlas::texture_in_any_atlas;
use super::{bounded, FILTERING_LINEAR, OBJECT_INSTANCE_SIZE};
use crate::apple::core_data::{data, run_loop, string};
use crate::apple::graphics::drawing::{self, Bitmap, Space, PREMULTIPLIED_LAST};
use crate::apple::graphics::geometry::{Rect, Size};
use crate::apple::screens::views;
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::loader::app_folder;

/// Longest side accepted for a texture built from raw bytes.
const MAX_RAW_SIDE: usize = 8192;

/// Returns a cloned snapshot of `texture`'s backing state, if valid.
pub(super) fn texture_state(texture: Id) -> Option<TextureState> {
    if texture == 0 {
        return None;
    }
    TEXTURES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|map| map.get(&texture).cloned())
}

/// The picture of a whole `SKTexture`, for other kits.
pub(crate) fn picture_of_texture(texture: Id) -> Option<Arc<Bitmap>> {
    let state = texture_state(texture)?;
    state.bitmap.or_else(|| drawing::image_bitmap(state.cg_image))
}

/// Returns the point size of `texture`, or zero size when nil.
pub(super) fn texture_size(texture: Id) -> Size {
    texture_state(texture).map_or_else(Size::default, |state| state.size)
}

/// Builds a new `SKTexture` backed by `bitmap` at `scale` pixels per point.
pub(super) fn make_texture_from_bitmap(bitmap: Bitmap, scale: f64) -> Id {
    let texture = runtime::alloc_instance(runtime::class_named("SKTexture"));
    make_texture_of_class(texture, bitmap, scale)
}

/// Gives a texture that was only made room for its picture.
pub(super) fn make_texture_of_class(texture: Id, bitmap: Bitmap, scale: f64) -> Id {
    let scale = if scale > 0.0 { scale } else { 1.0 };
    let size = Size {
        width: bitmap.width as f64 / scale,
        height: bitmap.height as f64 / scale,
    };
    let shared = Arc::new(bitmap);
    let cg_image = drawing::make_image_shared(shared.clone());
    store_texture(
        texture,
        TextureState {
            cg_image,
            bitmap: Some(shared),
            size,
            texture_rect: FULL_UNIT_RECT,
            filtering_mode: FILTERING_LINEAR,
            uses_mipmaps: false,
        },
    )
}

/// Puts another picture of the same size into a texture.
pub(super) fn change_texture(texture: Id, bitmap: Arc<Bitmap>) {
    let picture = drawing::make_image_shared(bitmap.clone());
    let old = {
        let mut guard = TEXTURES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let Some(state) = guard.as_mut().and_then(|map| map.get_mut(&texture)) else {
            return;
        };
        state.bitmap = Some(bitmap);
        std::mem::replace(&mut state.cg_image, picture)
    };
    counted::release(old);
}

/// Creates an `SKTexture` wrapping a `UIImage`.
pub(super) fn build_from_ui_image(ui_image: Id) -> Id {
    if ui_image == 0 {
        let texture = runtime::alloc_instance(runtime::class_named("SKTexture"));
        return store_texture(texture, TextureState::default());
    }
    let points = views::image_points(ui_image);
    let cg_image = drawing::image_cg(ui_image);
    let texture = runtime::alloc_instance(runtime::class_named("SKTexture"));
    if cg_image != 0 {
        counted::retain(cg_image);
    }
    let bitmap = if cg_image != 0 {
        drawing::image_bitmap(cg_image)
    } else {
        None
    };
    let size = if points.width > 0.0 || points.height > 0.0 {
        points
    } else {
        bitmap
            .as_ref()
            .map(|pixels| Size {
                width: pixels.width as f64,
                height: pixels.height as f64,
            })
            .unwrap_or_default()
    };
    store_texture(
        texture,
        TextureState {
            cg_image,
            bitmap,
            size,
            texture_rect: FULL_UNIT_RECT,
            filtering_mode: FILTERING_LINEAR,
            uses_mipmaps: false,
        },
    )
}

/// Decodes an image file from disk into a new `SKTexture`.
pub(super) fn load_texture_from_file(path: &Path) -> Option<Id> {
    let bytes = std::fs::read(path).ok()?;
    let (bitmap, _orientation) = drawing::decode(&bytes)?;
    let path_text = path.to_string_lossy();
    let scale = if path_text.contains("@3x") {
        3.0
    } else if path_text.contains("@2x") {
        2.0
    } else {
        1.0
    };
    Some(make_texture_from_bitmap(bitmap, scale))
}

/// Creates a sub-texture viewing `unit_rect` inside `parent_texture`.
pub(super) fn sub_texture_from(unit_rect: Rect, parent_texture: Id) -> Id {
    let Some(parent) = texture_state(parent_texture) else {
        let texture = runtime::alloc_instance(runtime::class_named("SKTexture"));
        return store_texture(texture, TextureState::default());
    };
    let clamped_x = bounded(unit_rect.origin.x, 0.0, 1.0);
    let clamped_y = bounded(unit_rect.origin.y, 0.0, 1.0);
    let clamped_w = bounded(unit_rect.size.width, 0.0, 1.0 - clamped_x);
    let clamped_h = bounded(unit_rect.size.height, 0.0, 1.0 - clamped_y);
    let combined = Rect::new(
        parent.texture_rect.origin.x + clamped_x * parent.texture_rect.size.width,
        parent.texture_rect.origin.y + clamped_y * parent.texture_rect.size.height,
        clamped_w * parent.texture_rect.size.width,
        clamped_h * parent.texture_rect.size.height,
    );
    let size = Size {
        width: parent.size.width * clamped_w,
        height: parent.size.height * clamped_h,
    };
    if parent.cg_image != 0 {
        counted::retain(parent.cg_image);
    }
    let texture = runtime::alloc_instance(runtime::class_named("SKTexture"));
    store_texture(
        texture,
        TextureState {
            cg_image: parent.cg_image,
            bitmap: parent.bitmap,
            size,
            texture_rect: combined,
            filtering_mode: parent.filtering_mode,
            uses_mipmaps: parent.uses_mipmaps,
        },
    )
}

/// Schedules a preload completion block on the main run loop.
pub(super) fn schedule_completion(completion: usize) {
    if let Some(block) = RetainedBlock::capture(completion) {
        run_loop::post(run_loop::Work::Native(Box::new(move || {
            block.call_void();
        })));
    }
}

/// Builds a 1x1 magenta fallback texture when an atlas entry is missing.
pub(super) fn placeholder_texture() -> Id {
    let bitmap = Bitmap {
        width: 1,
        height: 1,
        bits_per_pixel: 32,
        bytes_per_row: 4,
        info: PREMULTIPLIED_LAST,
        space: Space::Rgb,
        data: vec![255, 0, 255, 255],
    };
    make_texture_from_bitmap(bitmap, 1.0)
}

/// Looks up an image by bundle name and wraps it in a new `SKTexture`.
pub(super) extern "C" fn texture_with_image_named(_class: Class, _selector: Sel, name: Id) -> Id {
    let image_name = string::get(name);
    let ui_image = runtime::send(runtime::class_named("UIImage"), "imageNamed:", &[name]);
    if ui_image != 0 {
        return build_from_ui_image(ui_image);
    }
    let folder = app_folder();
    let candidate = Path::new(&folder).join(&image_name);
    if let Some(texture) = load_texture_from_file(&candidate) {
        return texture;
    }
    if !image_name.contains('.') {
        let png_candidate = Path::new(&folder).join(format!("{image_name}.png"));
        if let Some(texture) = load_texture_from_file(&png_candidate) {
            return texture;
        }
    }
    if let Some(texture) = texture_in_any_atlas(&image_name) {
        return texture_copy_with_zone(texture, 0, 0);
    }
    let texture = runtime::alloc_instance(runtime::class_named("SKTexture"));
    store_texture(texture, TextureState::default())
}

/// Registers `SKTexture` and its Objective-C methods.
pub(super) fn register() {
    let texture_class = define_class("SKTexture", "NSObject", OBJECT_INSTANCE_SIZE);
    attach_protocols(texture_class, &["NSCopying", "NSCoding"]);
    class_methods(
        texture_class,
        &[
            ("textureWithImageNamed:", texture_with_image_named as usize),
            ("textureWithImage:", texture_with_ui_image as usize),
            ("textureWithCGImage:", texture_with_cg_image as usize),
            ("textureWithData:size:", texture_with_data_size as usize),
            ("textureWithData:size:flipped:", texture_with_data_size_flipped as usize),
            (
                "textureWithData:size:rowLength:alignment:",
                texture_with_data_row_alignment as usize,
            ),
            ("textureWithRect:inTexture:", texture_with_rect_in_texture as usize),
            ("preloadTextures:withCompletionHandler:", texture_preload_list as usize),
        ],
    );
    methods(
        texture_class,
        &[
            ("size", texture_get_size as usize),
            ("textureRect", texture_get_rect as usize),
            ("filteringMode", texture_filtering_mode as usize),
            ("setFilteringMode:", texture_set_filtering_mode as usize),
            ("usesMipmaps", texture_uses_mipmaps as usize),
            ("setUsesMipmaps:", texture_set_uses_mipmaps as usize),
            ("preloadWithCompletionHandler:", texture_preload_single as usize),
            ("CGImage", texture_cg_image as usize),
            ("copyWithZone:", texture_copy_with_zone as usize),
        ],
    );
}

fn store_texture(texture: Id, state: TextureState) -> Id {
    TEXTURES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_or_insert_with(HashMap::new)
        .insert(texture, state);
    texture
}

fn build_from_cg_image(cg_image: Id, scale: f64) -> Id {
    let scale = if scale > 0.0 { scale } else { 1.0 };
    let texture = runtime::alloc_instance(runtime::class_named("SKTexture"));
    if cg_image == 0 {
        return store_texture(texture, TextureState::default());
    }
    counted::retain(cg_image);
    let bitmap = drawing::image_bitmap(cg_image);
    let size = bitmap
        .as_ref()
        .map(|pixels| Size {
            width: pixels.width as f64 / scale,
            height: pixels.height as f64 / scale,
        })
        .unwrap_or_default();
    store_texture(
        texture,
        TextureState {
            cg_image,
            bitmap,
            size,
            texture_rect: FULL_UNIT_RECT,
            filtering_mode: FILTERING_LINEAR,
            uses_mipmaps: false,
        },
    )
}

fn build_from_raw_rgba(pixel_data: Id, size: Size, flipped: bool, row_length: usize, alignment: usize) -> Id {
    let width = size.width.round().max(0.0) as usize;
    let height = size.height.round().max(0.0) as usize;
    if width == 0 || height == 0 || width > MAX_RAW_SIDE || height > MAX_RAW_SIDE {
        let texture = runtime::alloc_instance(runtime::class_named("SKTexture"));
        return store_texture(texture, TextureState::default());
    }
    let source = data::bytes(pixel_data);
    let row_pixels = if row_length > 0 { row_length } else { width };
    let align = alignment.max(1);
    let raw_stride = row_pixels.saturating_mul(4);
    let source_stride = raw_stride.div_ceil(align) * align;
    let target_stride = width * 4;
    let mut pixels = vec![0u8; target_stride * height];
    for row in 0..height {
        // SpriteKit's raw data starts at the bottom row unless the caller says it is flipped.
        let source_row = if flipped { row } else { height - 1 - row };
        let source_offset = source_row.saturating_mul(source_stride);
        let target_offset = row * target_stride;
        if source_offset < source.len() {
            let available = (source.len() - source_offset).min(target_stride);
            pixels[target_offset..target_offset + available]
                .copy_from_slice(&source[source_offset..source_offset + available]);
        }
    }
    let bitmap = Bitmap {
        width,
        height,
        bits_per_pixel: 32,
        bytes_per_row: target_stride,
        info: PREMULTIPLIED_LAST,
        space: Space::Rgb,
        data: pixels,
    };
    make_texture_from_bitmap(bitmap, 1.0)
}

extern "C" fn texture_with_ui_image(_class: Class, _selector: Sel, ui_image: Id) -> Id {
    build_from_ui_image(ui_image)
}

extern "C" fn texture_with_cg_image(_class: Class, _selector: Sel, cg_image: Id) -> Id {
    build_from_cg_image(cg_image, 1.0)
}

extern "C" fn texture_with_data_size(_class: Class, _selector: Sel, pixel_data: Id, size: Size) -> Id {
    build_from_raw_rgba(pixel_data, size, false, 0, 1)
}

extern "C" fn texture_with_data_size_flipped(
    _class: Class,
    _selector: Sel,
    pixel_data: Id,
    size: Size,
    flipped: u8,
) -> Id {
    build_from_raw_rgba(pixel_data, size, flipped != 0, 0, 1)
}

extern "C" fn texture_with_data_row_alignment(
    _class: Class,
    _selector: Sel,
    pixel_data: Id,
    size: Size,
    row_length: u32,
    alignment: u32,
) -> Id {
    build_from_raw_rgba(pixel_data, size, false, row_length as usize, alignment as usize)
}

extern "C" fn texture_with_rect_in_texture(_class: Class, _selector: Sel, rect: Rect, texture: Id) -> Id {
    sub_texture_from(rect, texture)
}

extern "C" fn texture_preload_list(_class: Class, _selector: Sel, _textures: Id, completion: usize) {
    schedule_completion(completion);
}

extern "C" fn texture_preload_single(_this: Id, _selector: Sel, completion: usize) {
    schedule_completion(completion);
}

extern "C" fn texture_get_size(this: Id, _selector: Sel) -> Size {
    texture_size(this)
}

extern "C" fn texture_get_rect(this: Id, _selector: Sel) -> Rect {
    texture_state(this).map_or(FULL_UNIT_RECT, |state| state.texture_rect)
}

extern "C" fn texture_filtering_mode(this: Id, _selector: Sel) -> isize {
    texture_state(this).map_or(FILTERING_LINEAR, |state| state.filtering_mode)
}

extern "C" fn texture_set_filtering_mode(this: Id, _selector: Sel, mode: isize) {
    let mut guard = TEXTURES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    guard
        .get_or_insert_with(HashMap::new)
        .entry(this)
        .or_default()
        .filtering_mode = mode;
}

extern "C" fn texture_uses_mipmaps(this: Id, _selector: Sel) -> bool {
    texture_state(this).is_some_and(|state| state.uses_mipmaps)
}

extern "C" fn texture_set_uses_mipmaps(this: Id, _selector: Sel, enabled: u8) {
    let mut guard = TEXTURES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    guard
        .get_or_insert_with(HashMap::new)
        .entry(this)
        .or_default()
        .uses_mipmaps = enabled != 0;
}

extern "C" fn texture_cg_image(this: Id, _selector: Sel) -> Id {
    let Some(state) = texture_state(this) else {
        return 0;
    };
    if state.cg_image != 0 {
        counted::retain(state.cg_image);
        return counted::autorelease(state.cg_image);
    }
    0
}

extern "C" fn texture_copy_with_zone(this: Id, _selector: Sel, _zone: usize) -> Id {
    let Some(state) = texture_state(this) else {
        return runtime::alloc_instance(runtime::class_named("SKTexture"));
    };
    if state.cg_image != 0 {
        counted::retain(state.cg_image);
    }
    let copy = runtime::alloc_instance(runtime::class_named("SKTexture"));
    store_texture(copy, state)
}
