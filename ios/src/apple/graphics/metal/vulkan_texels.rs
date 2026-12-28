//! Texture buffers, and textures that show the bytes a game's buffer holds.
//!
//! Used by `super::vulkan_textures` (making), `super::vulkan_backend` (linking) and
//! `super::vulkan_transfer` (writing and reading). Uses `super::{vulkan_formats, vulkan_textures}` and
//! `crate::apple::graphics::vulkan`.
//!
//! Main parts, in order: making a texture buffer, pointing it at bytes, linking a texture to a buffer.

use std::collections::HashMap;
use std::sync::Arc;

use ash::vk;

use super::backend::TextureSpec;
use super::vulkan_backend::{said, State};
use super::vulkan_buffers::Buffer;
use super::vulkan_formats::stored;
use super::vulkan_textures::{Linked, Texture};
use crate::apple::graphics::vulkan::recorder::Trash;

impl State {
    pub(super) fn make_texel_texture(&mut self, spec: &TextureSpec) -> Result<u64, String> {
        let device = Arc::clone(&self.device);
        let kept = stored(&device, spec.pixel_format)
            .filter(|kept| kept.block == (1, 1) && kept.aspect == vk::ImageAspectFlags::COLOR)
            .ok_or_else(|| format!("Vulkan: no texture buffer of pixel format {}", spec.pixel_format))?;
        let bytes = self.new_buffer((spec.width.max(1) * kept.bytes) as u64, &[])?;
        let Some(place) = self.big_set.take_texture_place() else {
            self.discard(Trash::Buffer(bytes.buffer, bytes.allocation));
            return Err("Vulkan: no room for another texture".to_string());
        };
        let texture = Texture {
            spec: spec.clone(),
            picture: 0,
            format: kept.format,
            base_level: 0,
            base_layer: 0,
            levels: 1,
            layers: 1,
            place,
            view: vk::ImageView::null(),
            storage_view: vk::ImageView::null(),
            texels: vk::BufferView::null(),
            own_bytes: Some(bytes),
            linked: None,
            attachments: HashMap::new(),
        };
        let handle = self.take_handle();
        self.texture_places.insert(place, handle);
        self.textures.insert(handle, texture);
        self.show_texels(handle, bytes.buffer, 0, bytes.length)?;
        Ok(handle)
    }

    /// The stand-in's zeros as texels at place 0, which nil texture buffers read.
    pub(super) fn make_stand_in_texels(&mut self) -> Result<(), String> {
        let made = vk::BufferViewCreateInfo::default()
            .buffer(self.nothing.buffer)
            .format(vk::Format::R32_SFLOAT)
            .range(self.nothing.length);
        let view = unsafe { self.device.logical.create_buffer_view(&made, None) }.map_err(said)?;
        for storage in [false, true] {
            self.big_set.put_texels(&self.device, 0, view, storage);
        }
        Ok(())
    }

    /// Points a texture buffer at `length` bytes of a buffer.
    fn show_texels(&mut self, handle: u64, buffer: vk::Buffer, offset: u64, length: u64) -> Result<(), String> {
        let device = Arc::clone(&self.device);
        let Some(texture) = self.textures.get(&handle) else {
            return Ok(());
        };
        let (format, place) = (texture.format, texture.place);
        let found = unsafe {
            device
                .instance
                .get_physical_device_format_properties(device.physical, format)
        };
        let stores = found
            .buffer_features
            .contains(vk::FormatFeatureFlags::STORAGE_TEXEL_BUFFER);
        let samples = found
            .buffer_features
            .contains(vk::FormatFeatureFlags::UNIFORM_TEXEL_BUFFER);
        let alignment = device.properties.limits.min_texel_buffer_offset_alignment.max(1);
        if !(samples || stores) || !offset.is_multiple_of(alignment) {
            return Err("Vulkan: the chip cannot read these bytes as texels".to_string());
        }
        let made = vk::BufferViewCreateInfo::default()
            .buffer(buffer)
            .format(format)
            .offset(offset)
            .range(length);
        let view = unsafe { device.logical.create_buffer_view(&made, None) }.map_err(said)?;
        if samples {
            self.big_set.put_texels(&device, place, view, false);
        }
        if stores {
            self.big_set.put_texels(&device, place, view, true);
        }
        let old = self
            .textures
            .get_mut(&handle)
            .map(|texture| std::mem::replace(&mut texture.texels, view));
        if let Some(old) = old.filter(|&old| old != vk::BufferView::null()) {
            self.discard(Trash::BufferView(old));
        }
        Ok(())
    }

    /// Has a texture show the bytes a buffer holds, as Metal's textures made from a buffer do.
    pub(super) fn link_texture(
        &mut self,
        handle: u64,
        buffer: u64,
        offset: usize,
        bytes_per_row: usize,
    ) -> Result<(), String> {
        let Some(&found) = self.buffers.get(&buffer) else {
            return Ok(());
        };
        let Some(texture) = self.textures.get_mut(&handle) else {
            return Ok(());
        };
        texture.linked = Some(Linked {
            buffer,
            offset,
            bytes_per_row,
        });
        if texture.picture != 0 {
            return Ok(());
        }
        let width = texture.spec.width.max(1);
        let pixel = stored(&self.device, texture.spec.pixel_format).map_or(4, |kept| kept.bytes);
        let room = (found.length as usize).saturating_sub(offset);
        let length = (width * pixel).min(room / pixel * pixel);
        if length == 0 {
            return Err("Vulkan: a texture buffer past its buffer's end".to_string());
        }
        self.show_texels(handle, found.buffer, offset as u64, length as u64)
    }

    /// The bytes a texture buffer shows, when it has its own.
    pub(super) fn own_texel_bytes(&self, handle: u64) -> Option<Buffer> {
        self.textures.get(&handle).and_then(|texture| texture.own_bytes)
    }
}
