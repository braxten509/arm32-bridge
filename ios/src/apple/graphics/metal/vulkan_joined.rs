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

use super::backend::{RenderAttachmentSpec, RenderPassSpec, TextureSpec};
use super::constants::{
    LOAD_ACTION_LOAD, STORE_ACTION_DONT_CARE, STORE_ACTION_MULTISAMPLE_RESOLVE,
    STORE_ACTION_STORE_AND_MULTISAMPLE_RESOLVE,
};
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

/// Builds a `Side` from a render pass attachment's texture handle, mip level, and slice.
pub(super) fn side_of(target: &RenderAttachmentSpec) -> Side {
    Side {
        handle: target.texture_handle,
        level: target.level,
        slice: target.slice,
    }
}

/// Reports whether `target` resolves multisampled data in a pass with `samples > 1`.
pub(super) fn resolves_attachment(samples: u32, target: &RenderAttachmentSpec) -> bool {
    samples > 1
        && target.resolve_handle.is_some()
        && matches!(
            target.store_action,
            STORE_ACTION_MULTISAMPLE_RESOLVE | STORE_ACTION_STORE_AND_MULTISAMPLE_RESOLVE
        )
}

/// Plans a single-sample intermediate resolve target when depth and stencil resolve differently.
#[allow(clippy::too_many_arguments)]
pub(super) fn resolve_split_plan(
    state: &State,
    pass: &RenderPassSpec,
    deep_format: vk::Format,
    has_depth: bool,
    has_stencil: bool,
    width: u32,
    height: u32,
    layers: u32,
    samples: u32,
) -> Option<(JoinedKey, usize)> {
    let depth_resolve = pass
        .depth_attachment
        .as_ref()
        .filter(|_| has_depth)
        .filter(|target| resolves_attachment(samples, target));
    let stencil_resolve = pass
        .stencil_attachment
        .as_ref()
        .filter(|_| has_stencil)
        .filter(|target| resolves_attachment(samples, target));
    let resolve_place = |target: &RenderAttachmentSpec| -> Option<(u64, u32, u32, vk::Format)> {
        let handle = target.resolve_handle?;
        let texture = state.textures.get(&handle)?;
        Some((
            texture.picture,
            texture.base_level + target.resolve_level as u32,
            texture.base_layer + target.resolve_slice as u32,
            texture.format,
        ))
    };
    let needs_intermediate = match (depth_resolve, stencil_resolve) {
        (Some(first), Some(second)) => {
            let first_place = resolve_place(first);
            let second_place = resolve_place(second);
            first_place != second_place || first_place.is_none_or(|(_, _, _, format)| format != deep_format)
        }
        (Some(single), None) | (None, Some(single)) => {
            resolve_place(single).is_none_or(|(_, _, _, format)| format != deep_format)
        }
        (None, None) => false,
    };
    if !needs_intermediate {
        return None;
    }
    let source_spec = if has_depth {
        pass.depth_attachment.as_ref()?
    } else {
        pass.stencil_attachment.as_ref()?
    };
    let source_pixel_format = state.textures.get(&source_spec.texture_handle)?.spec.pixel_format;
    let source_side = side_of(source_spec);
    Some((
        JoinedKey {
            depth: source_side,
            stencil: source_side,
            width,
            height,
            layers,
            samples,
        },
        source_pixel_format,
    ))
}

/// Prepares joined or split-resolve depth/stencil textures before the render pass begins.
pub(super) fn fill_joined_targets(
    state: &mut State,
    pass: &RenderPassSpec,
    samples: u32,
    apart: Option<JoinedKey>,
    resolve_split: Option<(JoinedKey, usize)>,
    joined: &mut Joined,
) -> Result<(), String> {
    if let Some((key, pixel_format)) = resolve_split {
        joined.resolve = state.resolve_intermediate(&key, pixel_format)?;
        return Ok(());
    }
    let Some(key) = apart else {
        return Ok(());
    };
    let depth = pass.depth_attachment.as_ref();
    let stencil = pass.stencil_attachment.as_ref();
    let resolving = [depth, stencil]
        .into_iter()
        .flatten()
        .any(|target| resolves_attachment(samples, target));
    *joined = state.joined(&key, resolving)?;
    if samples > 1 {
        return Ok(());
    }
    let joined_side = Side {
        handle: joined.texture,
        level: 0,
        slice: 0,
    };
    for (target, is_stencil) in [(depth, false), (stencil, true)] {
        if let Some(target) = target.filter(|target| target.load_action == LOAD_ACTION_LOAD) {
            carry(state, side_of(target), joined_side, is_stencil, &key)?;
        }
    }
    Ok(())
}

/// Copies stored or resolved aspects out of joined or intermediate depth/stencil targets.
pub(super) fn empty_joined_targets(
    state: &mut State,
    pass: &RenderPassSpec,
    samples: u32,
    apart: Option<JoinedKey>,
    resolve_split: Option<(JoinedKey, usize)>,
    joined: Joined,
) -> Result<(), String> {
    let targets = [
        (pass.depth_attachment.as_ref(), false),
        (pass.stencil_attachment.as_ref(), true),
    ];
    if let Some((key, _)) = resolve_split {
        for (target, is_stencil) in targets {
            let Some(target) = target else {
                continue;
            };
            if let (true, Some(handle)) = (resolves_attachment(samples, target), target.resolve_handle) {
                let from = Side {
                    handle: joined.resolve,
                    level: 0,
                    slice: 0,
                };
                let into = Side {
                    handle,
                    level: target.resolve_level,
                    slice: target.resolve_slice,
                };
                carry(state, from, into, is_stencil, &key)?;
            }
        }
        return Ok(());
    }
    let Some(key) = apart else {
        return Ok(());
    };
    for (target, is_stencil) in targets {
        let Some(target) = target else {
            continue;
        };
        let kept = matches!(target.store_action, STORE_ACTION_STORE_AND_MULTISAMPLE_RESOLVE)
            || !matches!(
                target.store_action,
                STORE_ACTION_DONT_CARE | STORE_ACTION_MULTISAMPLE_RESOLVE
            );
        if kept && samples == 1 {
            let joined_side = Side {
                handle: joined.texture,
                level: 0,
                slice: 0,
            };
            carry(state, joined_side, side_of(target), is_stencil, &key)?;
        }
        if let (true, Some(handle)) = (resolves_attachment(samples, target), target.resolve_handle) {
            let from = Side {
                handle: joined.resolve,
                level: 0,
                slice: 0,
            };
            let into = Side {
                handle,
                level: target.resolve_level,
                slice: target.resolve_slice,
            };
            carry(state, from, into, is_stencil, &key)?;
        }
    }
    Ok(())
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

    /// Creates or reuses a single-sample intermediate resolve texture matching `pixel_format`.
    pub(super) fn resolve_intermediate(&mut self, key: &JoinedKey, pixel_format: usize) -> Result<u64, String> {
        let mut found = self.joined.get(key).copied().unwrap_or_default();
        if found.resolve == 0 {
            let layered = key.layers > 1;
            let spec = TextureSpec {
                texture_type: if layered {
                    TEXTURE_TYPE_TWO_DIMENSIONAL_ARRAY
                } else {
                    TEXTURE_TYPE_TWO_DIMENSIONAL
                },
                pixel_format,
                width: key.width as usize,
                height: key.height as usize,
                sample_count: 1,
                array_length: key.layers as usize,
                storage_mode: STORAGE_MODE_PRIVATE,
                usage: USAGE_RENDER_TARGET,
                ..TextureSpec::default()
            };
            found.resolve = self.make_texture(&spec)?;
            self.joined.insert(*key, found);
        }
        Ok(found.resolve)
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
