//! The samplers of the Vulkan way, each at a place of the big set.
//!
//! Used by `super::vulkan_backend`, `super::vulkan_pipelines` (samplers written in a shader) and
//! `super::vulkan_textures`'s stand-in. Uses `super::{backend, constants}` and
//! `crate::apple::graphics::vulkan`.
//!
//! Main parts, in order: `Sampler`, making one from a `SamplerSpec`, dropping it, and the settings' words.

use std::sync::Arc;

use ash::vk;

use super::backend::SamplerSpec;
use super::constants::{
    COMPARE_NEVER, SAMPLER_ADDRESS_CLAMP_TO_BORDER, SAMPLER_ADDRESS_CLAMP_TO_ZERO,
    SAMPLER_ADDRESS_MIRROR_CLAMP_TO_EDGE, SAMPLER_ADDRESS_MIRROR_REPEAT, SAMPLER_ADDRESS_REPEAT,
    SAMPLER_BORDER_OPAQUE_BLACK, SAMPLER_BORDER_OPAQUE_WHITE, SAMPLER_FILTER_LINEAR, SAMPLER_MIP_LINEAR,
    SAMPLER_MIP_NOT_MIPMAPPED,
};
use super::vulkan_backend::{said, State};
use crate::apple::graphics::metal_shaders::root_table::PLAIN_SAMPLERS_FROM;
use crate::apple::graphics::vulkan::recorder::Trash;

#[derive(Clone, Copy)]
pub(super) struct Sampler {
    sampler: vk::Sampler,
    /// The same without its comparison, for one that compares.
    plain: Option<vk::Sampler>,
    pub(super) place: u32,
}

impl State {
    pub(super) fn make_sampler(&mut self, spec: &SamplerSpec) -> Result<u64, String> {
        let place = self
            .big_set
            .take_sampler_place()
            .ok_or_else(|| "Vulkan: no room for another sampler".to_string())?;
        match self.sampler_at(spec, place) {
            Ok((sampler, plain)) => {
                let handle = self.take_handle();
                self.samplers.insert(handle, Sampler { sampler, plain, place });
                Ok(handle)
            }
            Err(message) => {
                self.big_set.give_sampler_place(place);
                Err(message)
            }
        }
    }

    /// Puts the sampler at its place and, without its comparison, at the plain one.
    ///
    /// Vulkan leaves a lookup that compares nothing undefined with a comparing sampler, while Metal
    /// ignores the comparison there.
    fn sampler_at(&mut self, spec: &SamplerSpec, place: u32) -> Result<(vk::Sampler, Option<vk::Sampler>), String> {
        let device = Arc::clone(&self.device);
        let features = device.features;
        let border = border_color(spec);
        let address = |mode: usize| match mode {
            SAMPLER_ADDRESS_REPEAT => vk::SamplerAddressMode::REPEAT,
            SAMPLER_ADDRESS_MIRROR_REPEAT => vk::SamplerAddressMode::MIRRORED_REPEAT,
            SAMPLER_ADDRESS_MIRROR_CLAMP_TO_EDGE if features.mirror_clamp => {
                vk::SamplerAddressMode::MIRROR_CLAMP_TO_EDGE
            }
            SAMPLER_ADDRESS_CLAMP_TO_ZERO | SAMPLER_ADDRESS_CLAMP_TO_BORDER => vk::SamplerAddressMode::CLAMP_TO_BORDER,
            _ => vk::SamplerAddressMode::CLAMP_TO_EDGE,
        };
        let filter = |mode: usize| {
            if mode == SAMPLER_FILTER_LINEAR {
                vk::Filter::LINEAR
            } else {
                vk::Filter::NEAREST
            }
        };
        let mips = if spec.mip_filter == SAMPLER_MIP_LINEAR {
            vk::SamplerMipmapMode::LINEAR
        } else {
            vk::SamplerMipmapMode::NEAREST
        };
        // Without mipmaps only the first level is looked at; a little above 0 keeps both filters in play.
        let (least, most) = if spec.mip_filter == SAMPLER_MIP_NOT_MIPMAPPED {
            (0.0, 0.25)
        } else {
            let least = spec.lod_min_clamp.max(0.0);
            (least, spec.lod_max_clamp.min(vk::LOD_CLAMP_NONE).max(least))
        };
        let most_anisotropy = device.properties.limits.max_sampler_anisotropy;
        let anisotropy = (spec.max_anisotropy as f32).min(most_anisotropy);
        let compares = spec.compare_function != COMPARE_NEVER;
        let mut made = vk::SamplerCreateInfo::default()
            .mag_filter(filter(spec.mag_filter))
            .min_filter(filter(spec.min_filter))
            .mipmap_mode(mips)
            .address_mode_u(address(spec.address_s))
            .address_mode_v(address(spec.address_t))
            .address_mode_w(address(spec.address_r))
            .border_color(border)
            .min_lod(least)
            .max_lod(most)
            .anisotropy_enable(features.anisotropy && anisotropy > 1.0)
            .max_anisotropy(anisotropy.max(1.0))
            .compare_enable(compares)
            // `MTLCompareFunction` numbers its functions as Vulkan does.
            .compare_op(vk::CompareOp::from_raw(spec.compare_function.min(7) as i32));
        if !spec.normalized_coordinates {
            // Vulkan allows coordinates in texels only with these settings.
            let edge = |mode: vk::SamplerAddressMode| {
                if mode == vk::SamplerAddressMode::CLAMP_TO_BORDER {
                    mode
                } else {
                    vk::SamplerAddressMode::CLAMP_TO_EDGE
                }
            };
            made = made
                .unnormalized_coordinates(true)
                .min_filter(made.mag_filter)
                .mipmap_mode(vk::SamplerMipmapMode::NEAREST)
                .address_mode_u(edge(made.address_mode_u))
                .address_mode_v(edge(made.address_mode_v))
                .min_lod(0.0)
                .max_lod(0.0)
                .anisotropy_enable(false)
                .compare_enable(false);
        }
        let sampler = unsafe { device.logical.create_sampler(&made, None) }.map_err(said)?;
        let plain = if made.compare_enable == vk::TRUE {
            let made = made.compare_enable(false);
            match unsafe { device.logical.create_sampler(&made, None) } {
                Ok(plain) => Some(plain),
                Err(error) => {
                    unsafe { device.logical.destroy_sampler(sampler, None) };
                    return Err(said(error));
                }
            }
        } else {
            None
        };
        self.big_set.put_sampler(&device, place, sampler);
        let twin = PLAIN_SAMPLERS_FROM + place;
        self.big_set.put_sampler(&device, twin, plain.unwrap_or(sampler));
        Ok((sampler, plain))
    }

    pub(super) fn drop_sampler(&mut self, handle: u64) {
        if let Some(sampler) = self.samplers.remove(&handle) {
            self.discard(Trash::Sampler(sampler.sampler));
            if let Some(plain) = sampler.plain {
                self.discard(Trash::Sampler(plain));
            }
            self.discard(Trash::SamplerPlace(sampler.place));
        }
    }

    /// The sampler that unset slots read, at place 0.
    pub(super) fn make_stand_in_sampler(&mut self) -> Result<(), String> {
        self.sampler_at(&SamplerSpec::default(), 0)?;
        Ok(())
    }

    /// The place of a sampler, or the stand-in's.
    pub(super) fn sampler_place(&self, handle: u64) -> u32 {
        self.samplers.get(&handle).map_or(0, |sampler| sampler.place)
    }
}

fn border_color(spec: &SamplerSpec) -> vk::BorderColor {
    if spec.address_s == SAMPLER_ADDRESS_CLAMP_TO_ZERO {
        return vk::BorderColor::FLOAT_TRANSPARENT_BLACK;
    }
    match spec.border_color {
        SAMPLER_BORDER_OPAQUE_BLACK => vk::BorderColor::FLOAT_OPAQUE_BLACK,
        SAMPLER_BORDER_OPAQUE_WHITE => vk::BorderColor::FLOAT_OPAQUE_WHITE,
        _ => vk::BorderColor::FLOAT_TRANSPARENT_BLACK,
    }
}
