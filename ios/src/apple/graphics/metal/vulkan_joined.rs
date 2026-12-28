//! A depth texture and a stencil texture that one pass draws into, joined into one picture.
//!
//! Used by `super::vulkan_frame` and, when textures go, `super::vulkan_textures`. Uses
//! `super::{vulkan_helpers, vulkan_transfer}`.
//!
//! Vulkan takes depth and stencil from one picture. The joined one is kept for each pair, filled from
//! the two textures when a pass loads them and written back when it stores them. Samples cannot be
//! copied out of or into a picture, so with several samples a pixel they stay in the joined one.
//!
//! Main parts, in order: `Side`, `JoinedKey`, `Joined`, making and forgetting one, and `carry`.

use ash::vk;

use super::backend::TextureSpec;
use super::vulkan_backend::State;
use super::vulkan_formats::stored;
use super::vulkan_helpers::{DepthWords, Job};
use super::vulkan_transfer::{spot, Part};
use super::MetalRegion;
use crate::apple::graphics::vulkan::device::Device;

const DEPTH24_STENCIL8: usize = 255;
const DEPTH32_FLOAT_STENCIL8: usize = 260;
const TEXTURE_TYPE_TWO_DIMENSIONAL: usize = 2;
const TEXTURE_TYPE_TWO_DIMENSIONAL_ARRAY: usize = 3;
const TEXTURE_TYPE_TWO_DIMENSIONAL_MULTISAMPLE: usize = 4;
const TEXTURE_TYPE_TWO_DIMENSIONAL_MULTISAMPLE_ARRAY: usize = 8;
const STORAGE_MODE_PRIVATE: usize = 2;
const STORAGE_MODE_MEMORYLESS: usize = 3;
const USAGE_RENDER_TARGET: usize = 4;

/// One level and slice of a texture.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(super) struct Side {
    pub(super) handle: u64,
    pub(super) level: usize,
    pub(super) slice: usize,
}

/// What a joined picture stands in for.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(super) struct JoinedKey {
    pub(super) depth: Side,
    pub(super) stencil: Side,
    pub(super) width: u32,
    pub(super) height: u32,
    pub(super) layers: u32,
    pub(super) samples: u32,
}

/// The textures of this backend's own that hold the joined picture.
#[derive(Clone, Copy, Default)]
pub(super) struct Joined {
    pub(super) texture: u64,
    /// The picture of one sample a pixel that resolving fills; 0 until one is wanted.
    pub(super) resolve: u64,
}

/// The Metal pixel format the joined picture has on this chip.
pub(super) fn joined_format(device: &Device) -> usize {
    let attachable = stored(device, DEPTH32_FLOAT_STENCIL8).is_some_and(|kept| {
        device
            .format_uses(kept.format)
            .contains(vk::FormatFeatureFlags::DEPTH_STENCIL_ATTACHMENT)
    });
    if attachable {
        DEPTH32_FLOAT_STENCIL8
    } else {
        DEPTH24_STENCIL8
    }
}

impl State {
    /// The joined picture for `key`, with one to resolve into when `resolving`.
    pub(super) fn joined(&mut self, key: &JoinedKey, resolving: bool) -> Result<Joined, String> {
        let mut found = self.joined.get(key).copied().unwrap_or_default();
        if found.texture == 0 {
            found.texture = self.make_joined(key, key.samples)?;
        }
        if resolving && key.samples > 1 && found.resolve == 0 {
            found.resolve = self.make_joined(key, 1)?;
        }
        self.joined.insert(*key, found);
        Ok(found)
    }

    fn make_joined(&mut self, key: &JoinedKey, samples: u32) -> Result<u64, String> {
        let layered = key.layers > 1;
        let spec = TextureSpec {
            texture_type: match (samples > 1, layered) {
                (false, false) => TEXTURE_TYPE_TWO_DIMENSIONAL,
                (false, true) => TEXTURE_TYPE_TWO_DIMENSIONAL_ARRAY,
                (true, false) => TEXTURE_TYPE_TWO_DIMENSIONAL_MULTISAMPLE,
                (true, true) => TEXTURE_TYPE_TWO_DIMENSIONAL_MULTISAMPLE_ARRAY,
            },
            pixel_format: joined_format(&self.device),
            width: key.width as usize,
            height: key.height as usize,
            sample_count: samples as usize,
            array_length: key.layers as usize,
            storage_mode: STORAGE_MODE_PRIVATE,
            usage: USAGE_RENDER_TARGET,
            ..TextureSpec::default()
        };
        self.make_texture(&spec)
    }

    /// Lets go of the joined pictures that stand in for a texture that is going.
    pub(super) fn forget_joined(&mut self, handle: u64) {
        let gone: Vec<JoinedKey> = self
            .joined
            .keys()
            .filter(|key| key.depth.handle == handle || key.stencil.handle == handle)
            .copied()
            .collect();
        for key in gone {
            if let Some(joined) = self.joined.remove(&key) {
                self.drop_texture(joined.texture);
                if joined.resolve != 0 {
                    self.drop_texture(joined.resolve);
                }
            }
        }
    }
}

fn depth_words(format: vk::Format) -> DepthWords {
    match format {
        vk::Format::D16_UNORM => DepthWords::Sixteen,
        vk::Format::D24_UNORM_S8_UINT => DepthWords::TwentyFour,
        _ => DepthWords::Float,
    }
}

/// Copies the depth, or with `stencil` the stencil, of one texture into another, `layers` slices of
/// `key`'s size. Both have one sample a pixel. A memoryless texture has nothing to copy.
pub(super) fn carry(state: &mut State, from: Side, to: Side, stencil: bool, key: &JoinedKey) -> Result<(), String> {
    let memoryless = |state: &State, handle: u64| {
        state
            .textures
            .get(&handle)
            .is_none_or(|texture| texture.spec.storage_mode == STORAGE_MODE_MEMORYLESS)
    };
    if memoryless(state, from.handle) || memoryless(state, to.handle) {
        return Ok(());
    }
    let mut region = MetalRegion::default();
    region.size.width = key.width as usize;
    region.size.height = key.height as usize;
    region.size.depth = 1;
    let texels = key.width * key.height;
    let aspect = if stencil {
        vk::ImageAspectFlags::STENCIL
    } else {
        vk::ImageAspectFlags::DEPTH
    };
    for layer in 0..key.layers as usize {
        let part = |side: Side| Part {
            level: side.level,
            slice: side.slice + layer,
            region,
        };
        let (Some(source), Some(target)) = (spot(state, from.handle, part(from)), spot(state, to.handle, part(to)))
        else {
            return Ok(());
        };
        let taken = state.slice(u64::from(texels) * 4)?;
        let commands = state.barrier()?;
        let region = [source.copy(aspect, taken.offset, 0, 0)];
        unsafe {
            state.device.logical.cmd_copy_image_to_buffer(
                commands,
                source.image,
                vk::ImageLayout::GENERAL,
                taken.buffer,
                &region,
            );
        }
        let mut held = taken;
        let (read, written) = (depth_words(source.stored.format), depth_words(target.stored.format));
        if !stencil && read != written {
            held = state.slice(u64::from(texels) * 4)?;
            state.run_helper(Job::depth(taken.address, held.address, read, written, texels))?;
        }
        let commands = state.barrier()?;
        let region = [target.copy(aspect, held.offset, 0, 0)];
        unsafe {
            state.device.logical.cmd_copy_buffer_to_image(
                commands,
                held.buffer,
                target.image,
                vk::ImageLayout::GENERAL,
                &region,
            );
        }
        state.barrier()?;
    }
    Ok(())
}
