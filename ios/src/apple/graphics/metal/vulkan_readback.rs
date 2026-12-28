//! What a texture gives back where its picture cannot be copied out as it is.
//!
//! Used by `super::vulkan_transfer` and `super::vulkan_blit` (uploads, reads and copies) and
//! `super::vulkan_textures`, which forgets with a picture. Uses `super::{backend, vulkan_render,
//! vulkan_transfer}`.
//!
//! A packed format the chip does not know is opened into plain pixels, which cannot be packed again,
//! so the game's own blocks are kept beside the picture, level by level. A multisampled picture is
//! resolved into a plain one first: colors are averaged, depth and stencil take the first sample.
//!
//! Main parts, in order: `Place` of kept blocks, keeping, giving back, copying and forgetting them,
//! then the multisampled reads.

use super::backend::{RenderAttachmentSpec, RenderPassSpec, TextureSpec};
use super::constants::{
    pixel_format_info, STORE_ACTION_STORE_AND_MULTISAMPLE_RESOLVE, TEXTURE_TYPE_TWO_DIMENSIONAL,
    TEXTURE_USAGE_RENDER_TARGET, TEXTURE_USAGE_SHADER_READ,
};
use super::vulkan_backend::State;
use super::vulkan_formats::Opening;
use super::vulkan_render;
use super::vulkan_transfer::{self, spot, Layout, Part, Rows, Spot};

/// `MTLLoadActionLoad`.
const LOAD_ACTION_LOAD: usize = 1;

/// One image of a picture: its level, layer and depth slice.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(super) struct Place {
    picture: u64,
    mip: u32,
    layer: u32,
    deep: u32,
}

/// Where blocks of a region lie among those of a whole level.
struct Grid {
    /// Bytes of one row of the level's blocks, and how many rows it has.
    row: usize,
    rows: usize,
    /// The region's first byte in a row, and its first row.
    left: usize,
    top: usize,
}

fn picture_of(state: &State, handle: u64) -> Option<u64> {
    state.textures.get(&handle).map(|texture| texture.picture)
}

fn grid(state: &State, handle: u64, spot: &Spot) -> Option<Grid> {
    let texture = state.textures.get(&handle)?;
    let picture = state.pictures.get(&texture.picture)?;
    let format = pixel_format_info(texture.spec.pixel_format);
    let side = |full: u32| (full >> spot.mip).max(1) as usize;
    Some(Grid {
        row: side(picture.width).div_ceil(format.block_width) * format.bytes_per_block,
        rows: side(picture.height).div_ceil(format.block_height),
        left: spot.offset.x.max(0) as usize / format.block_width * format.bytes_per_block,
        top: spot.offset.y.max(0) as usize / format.block_height,
    })
}

fn place(picture: u64, spot: &Spot, image: usize) -> Place {
    Place {
        picture,
        mip: spot.mip,
        layer: spot.layer,
        deep: spot.offset.z.max(0) as u32 + image as u32,
    }
}

/// Keeps what was uploaded to an opened picture: the region's rows of blocks, or for PVRTC, which
/// has no rows, the whole level as it came.
pub(super) fn keep(state: &mut State, handle: u64, spot: &Spot, layout: &Layout, blocks: &[u8]) {
    let Some(picture) = picture_of(state, handle) else {
        return;
    };
    if matches!(spot.stored.opening, Opening::Pvrtc(_)) {
        state.originals.insert(place(picture, spot, 0), blocks.to_vec());
        return;
    }
    let Some(grid) = grid(state, handle, spot) else {
        return;
    };
    let image_bytes = (layout.row_bytes * layout.rows).max(1);
    for (image, given) in blocks.chunks_exact(image_bytes).enumerate() {
        let level = state
            .originals
            .entry(place(picture, spot, image))
            .or_insert_with(|| vec![0; grid.row * grid.rows]);
        level.resize(grid.row * grid.rows, 0);
        for (row, from) in given.chunks_exact(layout.row_bytes.max(1)).enumerate() {
            let start = (grid.top + row) * grid.row + grid.left;
            let length = from.len().min(grid.row.saturating_sub(grid.left));
            if let Some(into) = level.get_mut(start..start + length) {
                into.copy_from_slice(&from[..length]);
            }
        }
    }
}

/// The kept blocks of a region, one row right after another; zeros where none were given.
fn blocks(state: &State, handle: u64, spot: &Spot, layout: &Layout) -> Vec<u8> {
    let mut tight = vec![0; layout.tight_bytes()];
    let (Some(picture), Some(grid)) = (picture_of(state, handle), grid(state, handle, spot)) else {
        return tight;
    };
    let image_bytes = (layout.row_bytes * layout.rows).max(1);
    for (image, into) in tight.chunks_exact_mut(image_bytes).enumerate() {
        let Some(level) = state.originals.get(&place(picture, spot, image)) else {
            continue;
        };
        for (row, into) in into.chunks_exact_mut(layout.row_bytes.max(1)).enumerate() {
            let start = (grid.top + row) * grid.row + grid.left;
            let from = level.get(start..).unwrap_or_default();
            let length = into.len().min(from.len());
            into[..length].copy_from_slice(&from[..length]);
        }
    }
    tight
}

/// Gives back the game's own blocks of an opened picture.
pub(super) fn give(state: &State, handle: u64, spot: &Spot, layout: &Layout, output: &mut [u8]) {
    if matches!(spot.stored.opening, Opening::Pvrtc(_)) {
        let kept = picture_of(state, handle).and_then(|picture| state.originals.get(&place(picture, spot, 0)));
        if let Some(kept) = kept {
            let length = kept.len().min(output.len());
            output[..length].copy_from_slice(&kept[..length]);
        }
        return;
    }
    vulkan_transfer::scatter(&blocks(state, handle, spot, layout), output, layout);
}

/// Moves the kept blocks along with a copy between two opened pictures.
pub(super) fn copy(state: &mut State, (source, from): (u64, Part), (destination, to): (u64, Part)) {
    let (Some(first), Some(second)) = (spot(state, source, from), spot(state, destination, to)) else {
        return;
    };
    let Some(format) = state.textures.get(&source).map(|texture| texture.spec.pixel_format) else {
        return;
    };
    let layout = Layout::new(format, from, Rows::default());
    if matches!(first.stored.opening, Opening::Pvrtc(_)) {
        let kept = picture_of(state, source).and_then(|picture| state.originals.get(&place(picture, &first, 0)));
        if let (Some(kept), Some(picture)) = (kept.cloned(), picture_of(state, destination)) {
            state.originals.insert(place(picture, &second, 0), kept);
        }
        return;
    }
    let moved = blocks(state, source, &first, &layout);
    keep(state, destination, &second, &layout, &moved);
}

/// Drops what was kept of a picture that is gone.
pub(super) fn forget(state: &mut State, picture: u64) {
    state.originals.retain(|place, _| place.picture != picture);
}

/// Reads a multisampled texture through a plain one it is resolved into.
pub(super) fn resolved(
    state: &mut State,
    handle: u64,
    part: Part,
    output: &mut [u8],
    rows: Rows,
) -> Result<(), String> {
    let Some(texture) = state.textures.get(&handle) else {
        return Ok(());
    };
    let spec = texture.spec.clone();
    let format = pixel_format_info(spec.pixel_format);
    let plain = TextureSpec {
        texture_type: TEXTURE_TYPE_TWO_DIMENSIONAL,
        sample_count: 1,
        array_length: 1,
        mipmap_level_count: 1,
        usage: TEXTURE_USAGE_SHADER_READ | TEXTURE_USAGE_RENDER_TARGET,
        ..spec.clone()
    };
    let copy = state.make_texture(&plain)?;
    let attachment = RenderAttachmentSpec {
        texture_handle: handle,
        texture_spec: spec.clone(),
        slice: part.slice,
        resolve_handle: Some(copy),
        load_action: LOAD_ACTION_LOAD,
        store_action: STORE_ACTION_STORE_AND_MULTISAMPLE_RESOLVE,
        ..RenderAttachmentSpec::default()
    };
    let mut pass = RenderPassSpec {
        width: spec.width,
        height: spec.height,
        ..RenderPassSpec::default()
    };
    if format.is_depth || format.is_stencil {
        pass.depth_attachment = format.is_depth.then(|| attachment.clone());
        pass.stencil_attachment = format.is_stencil.then_some(attachment);
    } else {
        pass.color_attachments = vec![Some(attachment)];
    }
    // A blit encoder may be the reader; drawing needs whole barriers.
    let copying = std::mem::take(&mut state.copying);
    let drawn = vulkan_render::run(state, &pass, &[]);
    let part = Part { slice: 0, ..part };
    let read = drawn.and_then(|()| vulkan_transfer::read(state, copy, part, output, rows));
    state.copying = copying;
    state.drop_texture(copy);
    read
}
