//! The textures of the Vulkan way: pictures, the textures that show them or a part, and their places.
//!
//! Used by `super::vulkan_backend` and the files that sample, write, draw into or copy textures. Uses
//! `super::{backend, vulkan_formats}` and `crate::apple::graphics::vulkan`.
//!
//! A picture is the Vulkan image with its memory; several textures (views) may show one. All pictures
//! stay in the general layout. A texture buffer has no picture: it shows bytes of a buffer.
//!
//! Main parts, in order: `Picture` and `Texture`, making them and views of them, attachment views,
//! and dropping them. Texture buffers and linking to a buffer are in `super::vulkan_texels`.

use std::collections::HashMap;
use std::sync::Arc;

use ash::vk;

use super::backend::{Channels, TextureSpec};
use super::constants::{
    TEXTURE_TYPE_CUBE, TEXTURE_TYPE_CUBE_ARRAY, TEXTURE_TYPE_TWO_DIMENSIONAL, TEXTURE_USAGE_RENDER_TARGET,
    TEXTURE_USAGE_SHADER_READ,
};
use super::gles_views::ViewPlace;
use super::vulkan_backend::{said, State};
use super::vulkan_buffers::Buffer;
use super::vulkan_formats::{alpha_in_four, stored, Opening, Stored};
use super::vulkan_readback;
use super::vulkan_widening::{held, wider_formats, Wanted};
use crate::apple::graphics::vulkan::memory::{Allocation, Kind};
use crate::apple::graphics::vulkan::recorder::Trash;

const TEXTURE_TYPE_ONE_DIMENSIONAL: usize = 0;
const TEXTURE_TYPE_ONE_DIMENSIONAL_ARRAY: usize = 1;
const TEXTURE_TYPE_TWO_DIMENSIONAL_ARRAY: usize = 3;
pub(super) const TEXTURE_TYPE_THREE_DIMENSIONAL: usize = 7;
const TEXTURE_TYPE_TWO_DIMENSIONAL_MULTISAMPLE_ARRAY: usize = 8;
const TEXTURE_TYPE_TEXTURE_BUFFER: usize = 9;
const STORAGE_MODE_MEMORYLESS: usize = 3;
const USAGE_SHADER_WRITE: usize = 2;
const CUBE_FACES: u32 = 6;
const PIXEL_FORMAT_ALPHA8: usize = 1;

/// A Vulkan image that one or more textures show.
pub(super) struct Picture {
    pub(super) image: vk::Image,
    allocation: Allocation,
    pub(super) stored: Stored,
    pub(super) width: u32,
    pub(super) height: u32,
    pub(super) depth: u32,
    pub(super) samples: vk::SampleCountFlags,
    usage: vk::ImageUsageFlags,
    /// How many textures show it.
    users: usize,
}

/// The bytes of a buffer a texture shows.
#[derive(Clone, Copy)]
pub(super) struct Linked {
    pub(super) buffer: u64,
    pub(super) offset: usize,
    pub(super) bytes_per_row: usize,
}

pub(super) struct Texture {
    pub(super) spec: TextureSpec,
    /// The picture it shows; 0 for a texture buffer.
    pub(super) picture: u64,
    pub(super) format: vk::Format,
    pub(super) base_level: u32,
    pub(super) base_layer: u32,
    pub(super) levels: u32,
    pub(super) layers: u32,
    pub(super) place: u32,
    pub(super) view: vk::ImageView,
    pub(super) storage_view: vk::ImageView,
    pub(super) texels: vk::BufferView,
    /// A texture buffer's own bytes, until it is linked to a game's buffer.
    pub(super) own_bytes: Option<Buffer>,
    pub(super) linked: Option<Linked>,
    /// Views of single levels and layers to draw into, by level, first layer and count.
    pub(super) attachments: HashMap<(u32, u32, u32), vk::ImageView>,
}

impl State {
    pub(super) fn make_texture(&mut self, spec: &TextureSpec) -> Result<u64, String> {
        if spec.texture_type == TEXTURE_TYPE_TEXTURE_BUFFER {
            return self.make_texel_texture(spec);
        }
        let (picture, layers) = self.make_picture(spec)?;
        let shown = Shown {
            format: picture.stored.format,
            aspect: picture.stored.aspect,
            base_level: 0,
            base_layer: 0,
            levels: spec.mipmap_level_count as u32,
            layers,
        };
        let key = self.take_handle();
        self.pictures.insert(key, picture);
        let made = self.show(spec, key, &shown);
        if made.is_err() {
            self.release_picture(key);
        }
        made
    }

    fn make_picture(&mut self, spec: &TextureSpec) -> Result<(Picture, u32), String> {
        let device = Arc::clone(&self.device);
        let unknown = || format!("Vulkan: this chip keeps no pixel format {}", spec.pixel_format);
        let written_to = spec.usage == 0 || spec.usage & (TEXTURE_USAGE_RENDER_TARGET | USAGE_SHADER_WRITE) != 0;
        // Levels below the first may be filled by drawing: `generateMipmaps`.
        let wanted = Wanted {
            drawn_into: spec.usage == 0 || spec.usage & TEXTURE_USAGE_RENDER_TARGET != 0 || spec.mipmap_level_count > 1,
            written: spec.usage == 0 || spec.usage & USAGE_SHADER_WRITE != 0,
        };
        let kept = if spec.pixel_format == PIXEL_FORMAT_ALPHA8 && written_to {
            alpha_in_four()
        } else {
            held(&device, spec.pixel_format, wanted).ok_or_else(unknown)?
        };
        let uses = device.format_uses(kept.format);
        let color = kept.aspect == vk::ImageAspectFlags::COLOR;
        let multisampled = spec.sample_count > 1;
        // A memoryless colour target of one sample is kept, so that tile kernels can be given its pixels.
        let memoryless = spec.storage_mode == STORAGE_MODE_MEMORYLESS && (multisampled || !color);
        let mut usage = vk::ImageUsageFlags::empty();
        if uses.contains(vk::FormatFeatureFlags::COLOR_ATTACHMENT) {
            usage |= vk::ImageUsageFlags::COLOR_ATTACHMENT | vk::ImageUsageFlags::INPUT_ATTACHMENT;
        }
        if uses.contains(vk::FormatFeatureFlags::DEPTH_STENCIL_ATTACHMENT) {
            usage |= vk::ImageUsageFlags::DEPTH_STENCIL_ATTACHMENT;
        }
        if memoryless {
            usage |= vk::ImageUsageFlags::TRANSIENT_ATTACHMENT;
        } else {
            usage |= vk::ImageUsageFlags::TRANSFER_SRC | vk::ImageUsageFlags::TRANSFER_DST;
            if uses.contains(vk::FormatFeatureFlags::SAMPLED_IMAGE) {
                usage |= vk::ImageUsageFlags::SAMPLED;
            }
            // A shader writes only what says so, or what names no use at all.
            let written = spec.usage & USAGE_SHADER_WRITE != 0 || spec.usage == 0;
            if written && !multisampled && uses.contains(vk::FormatFeatureFlags::STORAGE_IMAGE) {
                usage |= vk::ImageUsageFlags::STORAGE;
            }
        }
        let cubes = matches!(spec.texture_type, TEXTURE_TYPE_CUBE | TEXTURE_TYPE_CUBE_ARRAY);
        let kind = match spec.texture_type {
            TEXTURE_TYPE_ONE_DIMENSIONAL | TEXTURE_TYPE_ONE_DIMENSIONAL_ARRAY => vk::ImageType::TYPE_1D,
            TEXTURE_TYPE_THREE_DIMENSIONAL => vk::ImageType::TYPE_3D,
            _ => vk::ImageType::TYPE_2D,
        };
        let deep = kind == vk::ImageType::TYPE_3D;
        let width = spec.width as u32;
        let height = if kind == vk::ImageType::TYPE_1D {
            1
        } else {
            spec.height as u32
        };
        let depth = if deep { spec.depth as u32 } else { 1 };
        let layers = match spec.texture_type {
            _ if cubes => spec.array_length as u32 * CUBE_FACES,
            TEXTURE_TYPE_THREE_DIMENSIONAL => 1,
            _ => spec.array_length as u32,
        };
        let mut flags = vk::ImageCreateFlags::empty();
        if color && kept.block == (1, 1) {
            flags |= vk::ImageCreateFlags::MUTABLE_FORMAT | vk::ImageCreateFlags::EXTENDED_USAGE;
        }
        let square_stack = kind == vk::ImageType::TYPE_2D && width == height && layers >= CUBE_FACES;
        if cubes || (square_stack && !multisampled) {
            flags |= vk::ImageCreateFlags::CUBE_COMPATIBLE;
        }
        if deep && usage.contains(vk::ImageUsageFlags::COLOR_ATTACHMENT) {
            flags |= vk::ImageCreateFlags::TYPE_2D_ARRAY_COMPATIBLE;
        }
        if multisampled && kept.aspect.contains(vk::ImageAspectFlags::DEPTH) && device.features.sample_locations {
            flags |= vk::ImageCreateFlags::SAMPLE_LOCATIONS_COMPATIBLE_DEPTH_EXT;
        }
        let limits = self.limits_of(kept.format, kind, usage, flags)?;
        let samples = sample_flag(spec.sample_count, limits.sample_counts);
        if width > limits.max_extent.width
            || height > limits.max_extent.height
            || depth > limits.max_extent.depth
            || layers > limits.max_array_layers
        {
            return Err("Vulkan: the chip takes no texture that large".to_string());
        }
        let levels = (spec.mipmap_level_count as u32).min(limits.max_mip_levels);
        let made = vk::ImageCreateInfo::default()
            .flags(flags)
            .image_type(kind)
            .format(kept.format)
            .extent(vk::Extent3D { width, height, depth })
            .mip_levels(levels)
            .array_layers(layers)
            .samples(samples)
            .tiling(vk::ImageTiling::OPTIMAL)
            .usage(usage)
            .sharing_mode(vk::SharingMode::EXCLUSIVE)
            .initial_layout(vk::ImageLayout::UNDEFINED);
        let memory = if memoryless { Kind::Passing } else { Kind::Chip };
        let (image, allocation) = self.allocator.image(&device, &made, memory).map_err(said)?;
        if let Err(message) = self.settle_layout(image, kept.aspect) {
            // Nothing has used it yet.
            unsafe { device.logical.destroy_image(image, None) };
            self.allocator.free(&device, allocation);
            return Err(message);
        }
        let picture = Picture {
            image,
            allocation,
            stored: kept,
            width,
            height,
            depth,
            samples,
            usage,
            users: 0,
        };
        Ok((picture, layers))
    }

    fn limits_of(
        &self,
        format: vk::Format,
        kind: vk::ImageType,
        usage: vk::ImageUsageFlags,
        flags: vk::ImageCreateFlags,
    ) -> Result<vk::ImageFormatProperties, String> {
        let found = unsafe {
            self.device.instance.get_physical_device_image_format_properties(
                self.device.physical,
                format,
                kind,
                vk::ImageTiling::OPTIMAL,
                usage,
                flags,
            )
        };
        found.map_err(|_| format!("Vulkan: the chip keeps {format:?} in no way the texture needs"))
    }

    /// Moves a new image to the layout it stays in.
    fn settle_layout(&mut self, image: vk::Image, aspect: vk::ImageAspectFlags) -> Result<(), String> {
        let commands = self.commands()?;
        let range = vk::ImageSubresourceRange {
            aspect_mask: aspect,
            base_mip_level: 0,
            level_count: vk::REMAINING_MIP_LEVELS,
            base_array_layer: 0,
            layer_count: vk::REMAINING_ARRAY_LAYERS,
        };
        let moved = [vk::ImageMemoryBarrier::default()
            .dst_access_mask(vk::AccessFlags::MEMORY_READ | vk::AccessFlags::MEMORY_WRITE)
            .old_layout(vk::ImageLayout::UNDEFINED)
            .new_layout(vk::ImageLayout::GENERAL)
            .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
            .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
            .image(image)
            .subresource_range(range)];
        unsafe {
            self.device.logical.cmd_pipeline_barrier(
                commands,
                vk::PipelineStageFlags::ALL_COMMANDS,
                vk::PipelineStageFlags::ALL_COMMANDS,
                vk::DependencyFlags::empty(),
                &[],
                &[],
                &moved,
            );
        }
        Ok(())
    }

    pub(super) fn make_view(&mut self, spec: &TextureSpec, place: ViewPlace) -> Result<u64, String> {
        let parent = self
            .textures
            .get(&place.parent)
            .ok_or_else(|| "Vulkan: a view of a texture that is gone".to_string())?;
        let (key, parent_format) = (parent.picture, parent.format);
        let base_level = parent.base_level + place.level as u32;
        let base_layer = parent.base_layer + place.slice as u32;
        let picture = self
            .pictures
            .get(&key)
            .ok_or_else(|| "Vulkan: a view of a texture without a picture".to_string())?;
        let asked = stored(&self.device, spec.pixel_format)
            .ok_or_else(|| format!("Vulkan: no view as pixel format {}", spec.pixel_format))?;
        let color = picture.stored.aspect == vk::ImageAspectFlags::COLOR;
        let held_alpha = picture.stored.opening == Opening::Alpha && spec.pixel_format == PIXEL_FORMAT_ALPHA8;
        let (format, aspect) = if held_alpha {
            (parent_format, picture.stored.aspect)
        } else if let Opening::Widened(kept) = picture.stored.opening {
            // The view's own format kept the same way, such as the sRGB twin.
            let found = wider_formats(spec.pixel_format)
                .into_iter()
                .find(|&(_, own)| own == kept);
            let unfit = || format!("Vulkan: pixel format {} does not fit its parent", spec.pixel_format);
            (found.ok_or_else(unfit)?.0, picture.stored.aspect)
        } else if color {
            let fits = asked.aspect == vk::ImageAspectFlags::COLOR
                && asked.bytes == picture.stored.bytes
                && asked.block == picture.stored.block;
            if !fits {
                return Err(format!(
                    "Vulkan: pixel format {} does not fit its parent",
                    spec.pixel_format
                ));
            }
            (asked.format, asked.aspect)
        } else {
            // A view of a depth picture keeps its format and may show the stencil alone.
            (parent_format, asked.aspect & picture.stored.aspect)
        };
        let layers = match spec.texture_type {
            TEXTURE_TYPE_CUBE | TEXTURE_TYPE_CUBE_ARRAY => spec.array_length as u32 * CUBE_FACES,
            TEXTURE_TYPE_THREE_DIMENSIONAL => 1,
            _ => spec.array_length as u32,
        };
        let shown = Shown {
            format,
            aspect,
            base_level,
            base_layer,
            levels: spec.mipmap_level_count as u32,
            layers,
        };
        self.show(spec, key, &shown)
    }

    /// A texture that shows part of a picture, at a new place of the big set.
    fn show(&mut self, spec: &TextureSpec, key: u64, shown: &Shown) -> Result<u64, String> {
        let device = Arc::clone(&self.device);
        let picture = self
            .pictures
            .get(&key)
            .ok_or_else(|| "Vulkan: the picture is gone".to_string())?;
        let (image, usage, kept) = (picture.image, picture.usage, picture.stored);
        let multisampled = picture.samples != vk::SampleCountFlags::TYPE_1;
        let uses = device.format_uses(shown.format);
        let kind = view_type(spec.texture_type, device.features.cube_array);
        // A shader sees one of a depth picture's two parts: the depth, or the stencil where asked for.
        let sampled_aspect = if shown.aspect.contains(vk::ImageAspectFlags::DEPTH) {
            vk::ImageAspectFlags::DEPTH
        } else {
            shown.aspect
        };
        let range = vk::ImageSubresourceRange {
            aspect_mask: sampled_aspect,
            base_mip_level: shown.base_level,
            level_count: shown.levels,
            base_array_layer: shown.base_layer,
            layer_count: shown.layers,
        };
        let samples =
            usage.contains(vk::ImageUsageFlags::SAMPLED) && uses.contains(vk::FormatFeatureFlags::SAMPLED_IMAGE);
        let stores = usage.contains(vk::ImageUsageFlags::STORAGE)
            && uses.contains(vk::FormatFeatureFlags::STORAGE_IMAGE)
            && !multisampled;
        let mut view = vk::ImageView::null();
        if samples {
            let mut only = vk::ImageViewUsageCreateInfo::default().usage(vk::ImageUsageFlags::SAMPLED);
            let made = vk::ImageViewCreateInfo::default()
                .image(image)
                .view_type(kind)
                .format(shown.format)
                .components(components(spec.channels, kept))
                .subresource_range(range)
                .push_next(&mut only);
            view = unsafe { device.logical.create_image_view(&made, None) }.map_err(said)?;
        }
        let mut storage_view = vk::ImageView::null();
        if stores {
            // Written through one level, with every channel its own; cubes as their layers.
            let kind = match kind {
                vk::ImageViewType::CUBE | vk::ImageViewType::CUBE_ARRAY => vk::ImageViewType::TYPE_2D_ARRAY,
                other => other,
            };
            let mut only = vk::ImageViewUsageCreateInfo::default().usage(vk::ImageUsageFlags::STORAGE);
            let made = vk::ImageViewCreateInfo::default()
                .image(image)
                .view_type(kind)
                .format(shown.format)
                .subresource_range(vk::ImageSubresourceRange {
                    level_count: 1,
                    ..range
                })
                .push_next(&mut only);
            match unsafe { device.logical.create_image_view(&made, None) } {
                Ok(made) => storage_view = made,
                Err(error) => {
                    unsafe { device.logical.destroy_image_view(view, None) };
                    return Err(said(error));
                }
            }
        }
        let Some(place) = self.big_set.take_texture_place() else {
            unsafe {
                device.logical.destroy_image_view(view, None);
                device.logical.destroy_image_view(storage_view, None);
            }
            return Err("Vulkan: no room for another texture".to_string());
        };
        if view != vk::ImageView::null() {
            self.big_set.put_image(&device, place, view, false);
        }
        if storage_view != vk::ImageView::null() {
            self.big_set.put_image(&device, place, storage_view, true);
        }
        if let Some(picture) = self.pictures.get_mut(&key) {
            picture.users += 1;
        }
        let texture = Texture {
            spec: spec.clone(),
            picture: key,
            format: shown.format,
            base_level: shown.base_level,
            base_layer: shown.base_layer,
            levels: shown.levels,
            layers: shown.layers,
            place,
            view,
            storage_view,
            texels: vk::BufferView::null(),
            own_bytes: None,
            linked: None,
            attachments: HashMap::new(),
        };
        let handle = self.take_handle();
        self.texture_places.insert(place, handle);
        self.textures.insert(handle, texture);
        Ok(handle)
    }

    /// A view to draw into: one level, and `count` layers (or depth planes) from `layer` on.
    pub(super) fn attachment_view(
        &mut self,
        handle: u64,
        level: usize,
        layer: usize,
        count: usize,
    ) -> Result<vk::ImageView, String> {
        let gone = || "Vulkan: a target texture is gone".to_string();
        let texture = self.textures.get(&handle).ok_or_else(gone)?;
        let picture = self.pictures.get(&texture.picture).ok_or_else(gone)?;
        let targets = vk::ImageUsageFlags::COLOR_ATTACHMENT | vk::ImageUsageFlags::DEPTH_STENCIL_ATTACHMENT;
        if !picture.usage.intersects(targets) {
            return Err(format!("Vulkan: this chip draws into no {:?}", texture.format));
        }
        let level = texture.base_level + level as u32;
        let first = texture.base_layer + layer as u32;
        let count = count.max(1) as u32;
        let deep = picture.depth > 1 || texture.spec.texture_type == TEXTURE_TYPE_THREE_DIMENSIONAL;
        let available = if deep {
            (picture.depth >> level).max(1)
        } else {
            texture.base_layer + texture.layers
        };
        if first.saturating_add(count) > available {
            return Err("Vulkan: a target slice is past the texture's end".to_string());
        }
        if let Some(&view) = texture.attachments.get(&(level, first, count)) {
            return Ok(view);
        }
        let one_dimensional = matches!(
            texture.spec.texture_type,
            TEXTURE_TYPE_ONE_DIMENSIONAL | TEXTURE_TYPE_ONE_DIMENSIONAL_ARRAY
        );
        let kind = match (one_dimensional, count) {
            (false, 1) => vk::ImageViewType::TYPE_2D,
            (false, _) => vk::ImageViewType::TYPE_2D_ARRAY,
            (true, 1) => vk::ImageViewType::TYPE_1D,
            (true, _) => vk::ImageViewType::TYPE_1D_ARRAY,
        };
        let uses = vk::ImageUsageFlags::COLOR_ATTACHMENT
            | vk::ImageUsageFlags::DEPTH_STENCIL_ATTACHMENT
            | vk::ImageUsageFlags::INPUT_ATTACHMENT
            | vk::ImageUsageFlags::TRANSIENT_ATTACHMENT;
        let mut only = vk::ImageViewUsageCreateInfo::default().usage(picture.usage & uses);
        let made = vk::ImageViewCreateInfo::default()
            .image(picture.image)
            .view_type(kind)
            .format(texture.format)
            .subresource_range(vk::ImageSubresourceRange {
                aspect_mask: picture.stored.aspect,
                base_mip_level: level,
                level_count: 1,
                base_array_layer: first,
                layer_count: count,
            })
            .push_next(&mut only);
        let view = unsafe { self.device.logical.create_image_view(&made, None) }.map_err(said)?;
        if let Some(texture) = self.textures.get_mut(&handle) {
            texture.attachments.insert((level, first, count), view);
        }
        Ok(view)
    }

    pub(super) fn drop_texture(&mut self, handle: u64) {
        let Some(texture) = self.textures.remove(&handle) else {
            return;
        };
        self.texture_places.remove(&texture.place);
        self.forget_joined(handle);
        for view in [texture.view, texture.storage_view] {
            if view != vk::ImageView::null() {
                self.discard(Trash::ImageView(view));
            }
        }
        for &view in texture.attachments.values() {
            self.discard(Trash::ImageView(view));
        }
        if texture.texels != vk::BufferView::null() {
            self.discard(Trash::BufferView(texture.texels));
        }
        if let Some(bytes) = texture.own_bytes {
            self.discard(Trash::Buffer(bytes.buffer, bytes.allocation));
        }
        self.discard(Trash::TexturePlace(texture.place));
        if texture.picture != 0 {
            self.release_picture(texture.picture);
        }
    }

    fn release_picture(&mut self, key: u64) {
        let Some(picture) = self.pictures.get_mut(&key) else {
            return;
        };
        picture.users = picture.users.saturating_sub(1);
        if picture.users == 0 {
            if let Some(picture) = self.pictures.remove(&key) {
                self.discard(Trash::Image(picture.image, picture.allocation));
            }
            vulkan_readback::forget(self, key);
        }
    }

    /// The place of a texture, or the stand-in's.
    pub(super) fn texture_place(&self, handle: u64) -> u32 {
        self.textures.get(&handle).map_or(0, |texture| texture.place)
    }

    /// An empty picture of one pixel at place 0, which unset slots read.
    pub(super) fn make_stand_in_texture(&mut self) -> Result<(), String> {
        let spec = TextureSpec {
            texture_type: TEXTURE_TYPE_TWO_DIMENSIONAL,
            pixel_format: super::constants::PIXEL_FORMAT_RGBA8_UNORM,
            usage: TEXTURE_USAGE_SHADER_READ | TEXTURE_USAGE_RENDER_TARGET | USAGE_SHADER_WRITE,
            ..TextureSpec::default()
        };
        let handle = self.make_texture(&spec)?;
        let Some(texture) = self.textures.get(&handle) else {
            return Ok(());
        };
        let (view, storage_view, key) = (texture.view, texture.storage_view, texture.picture);
        let device = Arc::clone(&self.device);
        self.big_set.put_image(&device, 0, view, false);
        if storage_view != vk::ImageView::null() {
            self.big_set.put_image(&device, 0, storage_view, true);
        }
        if let Some(image) = self.pictures.get(&key).map(|picture| picture.image) {
            let commands = self.barrier()?;
            let range = [vk::ImageSubresourceRange {
                aspect_mask: vk::ImageAspectFlags::COLOR,
                base_mip_level: 0,
                level_count: 1,
                base_array_layer: 0,
                layer_count: 1,
            }];
            unsafe {
                device.logical.cmd_clear_color_image(
                    commands,
                    image,
                    vk::ImageLayout::GENERAL,
                    &vk::ClearColorValue::default(),
                    &range,
                );
            }
            self.make_stand_in_texels()?;
            self.barrier()?;
        }
        Ok(())
    }
}

/// What of a picture a texture shows.
struct Shown {
    format: vk::Format,
    aspect: vk::ImageAspectFlags,
    base_level: u32,
    base_layer: u32,
    levels: u32,
    layers: u32,
}

fn view_type(texture_type: usize, cube_array: bool) -> vk::ImageViewType {
    match texture_type {
        TEXTURE_TYPE_ONE_DIMENSIONAL => vk::ImageViewType::TYPE_1D,
        TEXTURE_TYPE_ONE_DIMENSIONAL_ARRAY => vk::ImageViewType::TYPE_1D_ARRAY,
        TEXTURE_TYPE_TWO_DIMENSIONAL_ARRAY | TEXTURE_TYPE_TWO_DIMENSIONAL_MULTISAMPLE_ARRAY => {
            vk::ImageViewType::TYPE_2D_ARRAY
        }
        TEXTURE_TYPE_CUBE => vk::ImageViewType::CUBE,
        TEXTURE_TYPE_CUBE_ARRAY if cube_array => vk::ImageViewType::CUBE_ARRAY,
        TEXTURE_TYPE_CUBE_ARRAY => vk::ImageViewType::TYPE_2D_ARRAY,
        TEXTURE_TYPE_THREE_DIMENSIONAL => vk::ImageViewType::TYPE_3D,
        _ => vk::ImageViewType::TYPE_2D,
    }
}

/// Where a shader gets each channel from, as `MTLTextureSwizzleChannels` says.
fn components(channels: Channels, kept: Stored) -> vk::ComponentMapping {
    use vk::ComponentSwizzle as Swizzle;
    // `A8Unorm` has no colors; its alpha lies in the red of its picture, or in the alpha.
    let alpha_only = kept.red_is_alpha || kept.opening == Opening::Alpha;
    // A widened picture has channels the game's format lacks, whatever was drawn into them.
    let own = match kept.opening {
        Opening::Widened(wider) => wider.channels(),
        _ => 4,
    };
    let from = |channel: u8| match channel {
        0 => Swizzle::ZERO,
        1 => Swizzle::ONE,
        2..=4 if alpha_only => Swizzle::ZERO,
        5 if kept.red_is_alpha => Swizzle::R,
        3 if own < 2 => Swizzle::ZERO,
        4 if own < 3 => Swizzle::ZERO,
        5 if own < 4 => Swizzle::ONE,
        2 => Swizzle::R,
        3 => Swizzle::G,
        4 => Swizzle::B,
        _ => Swizzle::A,
    };
    let [red, green, blue, alpha] = channels;
    vk::ComponentMapping {
        r: from(red),
        g: from(green),
        b: from(blue),
        a: from(alpha),
    }
}

/// The largest sample count that is supported and no more than asked for.
fn sample_flag(asked: usize, supported: vk::SampleCountFlags) -> vk::SampleCountFlags {
    [16, 8, 4, 2]
        .into_iter()
        .filter(|&count| count as usize <= asked)
        .map(vk::SampleCountFlags::from_raw)
        .find(|&flag| supported.contains(flag))
        .unwrap_or(vk::SampleCountFlags::TYPE_1)
}
