//! Tile kernels, which work on the pass's colour attachments or its imageblock in the middle of it.
//!
//! Used by `super::vulkan_render`, between two instances of its pass. Uses `super::{vulkan_compute,
//! vulkan_joined, vulkan_textures, vulkan_transfer}` and `crate::apple::graphics::vulkan`.
//!
//! A shader finds attachment `n` as a storage image at set 2, binding `n`. Each one it reads is copied
//! into a picture that may be written, and back after the kernel; an sRGB one as its plain twin, so
//! that no byte changes on the way. An imageblock a shader lays out itself is a buffer with a record
//! for each sample of each pixel, which tile kernels of one pass share.
//!
//! Main parts, in order: `run`, the imageblock, the copies that stand in, and the set that names them.

use ash::vk;

use super::backend::{ComputeAction, TextureSpec};
use super::constants::{TEXTURE_TYPE_TWO_DIMENSIONAL, TEXTURE_USAGE_SHADER_READ, TEXTURE_USAGE_SHADER_WRITE};
use super::vulkan_backend::{said, State};
use super::vulkan_bindings::Imageblock;
use super::vulkan_compute::Tile;
use super::vulkan_joined::Side;
use super::vulkan_textures::TEXTURE_TYPE_THREE_DIMENSIONAL;
use super::vulkan_transfer::{spot, Part};
use super::{vulkan_compute, MetalRegion};
use crate::apple::graphics::vulkan::recorder::Trash;

/// An attachment and the picture standing in for it.
struct Stand {
    place: usize,
    side: Side,
    copy: u64,
}

/// Bytes of a sample's record when the pass names no length: an assumption, as Metal asks for one.
const USUAL_RECORD_BYTES: u64 = 64;
/// The largest imageblock kept for one pass.
const MOST_IMAGEBLOCK_BYTES: u64 = 1 << 30;

/// What the pass draws into, as far as a tile kernel sees it.
pub(super) struct Pass {
    /// The pass's `imageblockSampleLength`, 0 when it names none.
    pub(super) imageblock_length: usize,
    /// By colour place.
    pub(super) colors: Vec<Option<Side>>,
    pub(super) width: u32,
    pub(super) height: u32,
    pub(super) samples: u32,
}

/// Runs a tile dispatch of the pass, with tiles of `tile` pixels, outside its render pass.
pub(super) fn run(state: &mut State, pass: &Pass, tile: [u32; 2], actions: &[ComputeAction]) -> Result<(), String> {
    let brought = Tile {
        colors: None,
        size: tile,
        samples: pass.samples,
        imageblock: imageblock(state, pass, actions)?,
    };
    let reading = read_by(state, actions);
    if reading == 0 {
        return vulkan_compute::run(state, actions, Some(brought));
    }
    if pass.samples > 1 {
        return Err("Vulkan: tile kernels on multisampled targets are not supported".to_string());
    }
    let mut stands = Vec::new();
    let mut outcome = Ok(());
    for (place, side) in pass.colors.iter().enumerate() {
        let Some(side) = side.filter(|_| reading & (1 << place.min(31)) != 0) else {
            continue;
        };
        match stand_in(state, pass, side) {
            Ok(copy) => stands.push(Stand { place, side, copy }),
            Err(message) => outcome = Err(message),
        }
    }
    let outcome = outcome.and_then(|()| run_on(state, pass, brought, &stands, actions));
    for stand in stands {
        state.drop_texture(stand.copy);
    }
    outcome
}

/// The buffer for the imageblock, when a kernel of these actions lays one out.
fn imageblock(state: &mut State, pass: &Pass, actions: &[ComputeAction]) -> Result<Imageblock, String> {
    let laid_out = actions.iter().any(|action| match action {
        ComputeAction::SetPipeline(handle) => state
            .compute_pipelines
            .get(handle)
            .is_some_and(|pipeline| pipeline.imageblock),
        _ => false,
    });
    if !laid_out {
        return Ok(Imageblock::default());
    }
    let stride = match pass.imageblock_length {
        0 => USUAL_RECORD_BYTES,
        length => length as u64,
    };
    let records = u64::from(pass.width) * u64::from(pass.height) * u64::from(pass.samples.max(1));
    let bytes = records.saturating_mul(stride);
    if bytes > MOST_IMAGEBLOCK_BYTES {
        return Err("Vulkan: an imageblock larger than is kept".to_string());
    }
    Ok(Imageblock {
        address: state.tile_memory(bytes)?,
        row: pass.width,
        stride: stride as u32,
    })
}

/// The colour places the kernels of these actions read or write, one bit each.
fn read_by(state: &State, actions: &[ComputeAction]) -> u32 {
    actions.iter().fold(0, |places, action| match action {
        ComputeAction::SetPipeline(handle) => {
            let pipeline = state.compute_pipelines.get(handle);
            places | pipeline.map_or(0, |pipeline| pipeline.shader.reads_colors)
        }
        _ => places,
    })
}

/// A plain picture of the attachment's size and pixels, which a shader may write.
fn stand_in(state: &mut State, pass: &Pass, side: Side) -> Result<u64, String> {
    let texture = state
        .textures
        .get(&side.handle)
        .ok_or_else(|| "Vulkan: a target texture is gone".to_string())?;
    // The sRGB formats sit right after their plain twins.
    let pixel_format = match texture.spec.pixel_format {
        srgb @ (11 | 31 | 71 | 81) => srgb - 1,
        plain => plain,
    };
    let spec = TextureSpec {
        texture_type: TEXTURE_TYPE_TWO_DIMENSIONAL,
        pixel_format,
        width: pass.width as usize,
        height: pass.height as usize,
        usage: TEXTURE_USAGE_SHADER_READ | TEXTURE_USAGE_SHADER_WRITE,
        ..TextureSpec::default()
    };
    let copy = state.make_texture(&spec)?;
    let stores = state
        .textures
        .get(&copy)
        .is_some_and(|texture| texture.storage_view != vk::ImageView::null());
    if stores {
        return Ok(copy);
    }
    state.drop_texture(copy);
    Err(format!(
        "Vulkan: a tile kernel cannot write pixel format {pixel_format} on this chip"
    ))
}

fn run_on(
    state: &mut State,
    pass: &Pass,
    brought: Tile,
    stands: &[Stand],
    actions: &[ComputeAction],
) -> Result<(), String> {
    for stand in stands {
        let into = Side {
            handle: stand.copy,
            level: 0,
            slice: 0,
        };
        move_pixels(state, pass, stand.side, into)?;
    }
    state.barrier()?;
    let set = tile_set(state, stands)?;
    let brought = Tile {
        colors: Some(set),
        ..brought
    };
    vulkan_compute::run(state, actions, Some(brought))?;
    state.barrier()?;
    for stand in stands {
        let from = Side {
            handle: stand.copy,
            level: 0,
            slice: 0,
        };
        move_pixels(state, pass, from, stand.side)?;
    }
    state.barrier()?;
    Ok(())
}

fn part(state: &State, pass: &Pass, side: Side) -> Part {
    let deep = state
        .textures
        .get(&side.handle)
        .is_some_and(|texture| texture.spec.texture_type == TEXTURE_TYPE_THREE_DIMENSIONAL);
    let mut region = MetalRegion::default();
    region.origin.z = if deep { side.slice } else { 0 };
    region.size.width = pass.width as usize;
    region.size.height = pass.height as usize;
    region.size.depth = 1;
    Part {
        level: side.level,
        slice: side.slice,
        region,
    }
}

/// Copies the pixels of the pass's size from one side to the other, byte for byte.
fn move_pixels(state: &mut State, pass: &Pass, from: Side, to: Side) -> Result<(), String> {
    let first = spot(state, from.handle, part(state, pass, from));
    let second = spot(state, to.handle, part(state, pass, to));
    let (Some(first), Some(second)) = (first, second) else {
        return Ok(());
    };
    let extent = vk::Extent3D {
        width: first.extent.width.min(second.extent.width),
        height: first.extent.height.min(second.extent.height),
        depth: 1,
    };
    let layers = |mip: u32, layer: u32| vk::ImageSubresourceLayers {
        aspect_mask: vk::ImageAspectFlags::COLOR,
        mip_level: mip,
        base_array_layer: layer,
        layer_count: 1,
    };
    let region = [vk::ImageCopy {
        src_subresource: layers(first.mip, first.layer),
        src_offset: first.offset,
        dst_subresource: layers(second.mip, second.layer),
        dst_offset: second.offset,
        extent,
    }];
    let commands = state.barrier()?;
    unsafe {
        state.device.logical.cmd_copy_image(
            commands,
            first.image,
            vk::ImageLayout::GENERAL,
            second.image,
            vk::ImageLayout::GENERAL,
            &region,
        );
    }
    Ok(())
}

/// The set that names the stand-ins at their places, gone once the chip is done with it.
fn tile_set(state: &mut State, stands: &[Stand]) -> Result<vk::DescriptorSet, String> {
    let device = std::sync::Arc::clone(&state.device);
    let (pool, set) = state.big_set.tile_sets.take(&device).map_err(said)?;
    for stand in stands {
        let Some(texture) = state.textures.get(&stand.copy) else {
            continue;
        };
        let image = [vk::DescriptorImageInfo::default()
            .image_view(texture.storage_view)
            .image_layout(vk::ImageLayout::GENERAL)];
        let write = [vk::WriteDescriptorSet::default()
            .dst_set(set)
            .dst_binding(stand.place as u32)
            .descriptor_type(vk::DescriptorType::STORAGE_IMAGE)
            .image_info(&image)];
        unsafe { device.logical.update_descriptor_sets(&write, &[]) };
    }
    state.discard(Trash::Set(pool, set));
    Ok(set)
}
