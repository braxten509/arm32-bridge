//! `MTLTexture` view creation (`newTextureViewWithPixelFormat:*`) and swizzle queries.
//!
//! Used by `super::textures` when registering `MTLTexture` Objective-C view methods. Builds child
//! `MTLTexture` objects over subranges of mip levels, array/cube slices, pixel formats, and
//! channel swizzles while registering views with `super::surface_textures`.
//!
//! Uses `super::{backend, constants, gles_views, surface_textures, textures, MetalRange}`,
//! `crate::apple::shared::counted`, and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: Objective-C view factory handlers, slice-count helpers, and `make_view`.

use super::backend::{backend, channels_within, Channels, TextureSpec, OWN_CHANNELS};
use super::constants::{TEXTURE_TYPE_CUBE, TEXTURE_TYPE_CUBE_ARRAY};
use super::gles_views::ViewPlace;
use super::surface_textures;
use super::textures::{store_texture, texture_info, textures, TextureState};
use super::MetalRange;
use crate::apple::shared::counted;
use crate::apple_objects::runtime::{Id, Sel};

const CUBE_FACES: usize = 6;

pub(super) extern "C" fn texture_new_view_format(this: Id, _: Sel, pixel_format: usize) -> Id {
    let Some((_, spec)) = texture_info(this) else {
        return 0;
    };
    let whole = |length: usize| MetalRange { location: 0, length };
    let layers = layer_count(&spec);
    make_view(
        this,
        pixel_format,
        spec.texture_type,
        whole(spec.mipmap_level_count),
        whole(layers),
        OWN_CHANNELS,
    )
}

pub(super) extern "C" fn texture_new_view_full(
    this: Id,
    _: Sel,
    pixel_format: usize,
    texture_type: usize,
    levels: MetalRange,
    slices: MetalRange,
) -> Id {
    make_view(this, pixel_format, texture_type, levels, slices, OWN_CHANNELS)
}

pub(super) extern "C" fn texture_new_view_channels(
    this: Id,
    _: Sel,
    pixel_format: usize,
    texture_type: usize,
    levels: MetalRange,
    slices: MetalRange,
    channels: u32,
) -> Id {
    make_view(this, pixel_format, texture_type, levels, slices, channels.to_le_bytes())
}

pub(super) extern "C" fn texture_channels(this: Id, _: Sel) -> u32 {
    let channels = texture_info(this).map_or(OWN_CHANNELS, |(_, spec)| spec.channels);
    u32::from_le_bytes(channels)
}

fn is_of_cubes(texture_type: usize) -> bool {
    matches!(texture_type, TEXTURE_TYPE_CUBE | TEXTURE_TYPE_CUBE_ARRAY)
}

/// How many slices a texture has, as a game counts them: six for each cube.
fn layer_count(spec: &TextureSpec) -> usize {
    let faces = if is_of_cubes(spec.texture_type) { CUBE_FACES } else { 1 };
    spec.array_length.max(1) * faces
}

/// A `+1` texture that shows some levels and slices of another, or 0 if it has no such ones.
fn make_view(
    parent: Id,
    pixel_format: usize,
    texture_type: usize,
    levels: MetalRange,
    slices: MetalRange,
    channels: Channels,
) -> Id {
    let known = textures()
        .lock()
        .unwrap()
        .get(&parent)
        .map(|state| (state.device, state.handle, state.spec.clone(), state.framebuffer_only));
    let Some((device, parent_handle, mut spec, framebuffer_only)) = known else {
        return 0;
    };
    let inside = |range: MetalRange, count: usize| {
        let end = range.location.checked_add(range.length);
        range.length > 0 && end.is_some_and(|end| end <= count)
    };
    if !inside(levels, spec.mipmap_level_count) || !inside(slices, layer_count(&spec)) {
        return 0;
    }
    let side = |full: usize| (full >> levels.location).max(1);
    spec.width = side(spec.width);
    spec.height = side(spec.height);
    spec.depth = side(spec.depth);
    spec.pixel_format = pixel_format;
    spec.texture_type = texture_type;
    spec.channels = channels_within(channels, spec.channels);
    spec.mipmap_level_count = levels.length;
    let is_cube = is_of_cubes(texture_type);
    let whole = if texture_type == TEXTURE_TYPE_CUBE {
        slices.length == CUBE_FACES
    } else {
        slices.length.is_multiple_of(CUBE_FACES)
    };
    if is_cube && !whole {
        return 0;
    }
    spec.array_length = if is_cube {
        slices.length / CUBE_FACES
    } else {
        slices.length
    }
    .max(1);
    let place = ViewPlace {
        parent: parent_handle,
        level: levels.location,
        slice: slices.location,
    };
    // Without a way to make views, showing the whole parent is still better than nothing.
    let view = backend().create_view(&spec, place);
    let child_handle = view.unwrap_or(parent_handle);
    let owns_view_handle = view.is_some();
    let child = store_texture(TextureState {
        device,
        handle: child_handle,
        spec,
        owns_handle: owns_view_handle,
        counted_bytes: 0,
        framebuffer_only,
        parent_texture: counted::retain(parent),
        parent_level: levels.location,
        parent_slice: slices.location,
        buffer: 0,
        buffer_offset: 0,
        buffer_bytes_per_row: 0,
        label: String::new(),
    });
    surface_textures::register_view(parent, child, child_handle, owns_view_handle);
    child
}
