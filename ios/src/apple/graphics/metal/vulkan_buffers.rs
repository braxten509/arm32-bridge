//! The buffers of the Vulkan way: plain memory that the processor and the chip both see, found by address.
//!
//! Used by `super::vulkan_backend` and the files that bind or copy buffers. Uses
//! `crate::apple::graphics::vulkan`'s memory, recorder and device.
//!
//! Main parts, in order: `Buffer`, making, writing, reading and dropping one, finding one by address,
//! and the stand-ins for what a game leaves unset.

use std::sync::Arc;

use ash::vk;

use super::vulkan_backend::{said, State};
use crate::apple::graphics::vulkan::memory::{Allocation, Kind};
use crate::apple::graphics::vulkan::recorder::Trash;

/// Large enough for whatever a shader reads from a slot nothing was bound to.
const STAND_IN_BYTES: u64 = 64 << 10;

#[derive(Clone, Copy)]
pub(super) struct Buffer {
    pub(super) buffer: vk::Buffer,
    pub(super) allocation: Allocation,
    pub(super) address: u64,
    pub(super) length: u64,
}

impl Buffer {
    /// What stands in until the stand-ins are made.
    pub(super) fn none() -> Self {
        Self {
            buffer: vk::Buffer::null(),
            allocation: Allocation::none(),
            address: 0,
            length: 0,
        }
    }
}

impl State {
    /// The address of at least `bytes` in the chip's own memory that stand for tile memory, kept for
    /// later passes. What they hold is nobody's once a pass ends.
    pub(super) fn tile_memory(&mut self, bytes: u64) -> Result<u64, String> {
        if self.tile_buffer.length >= bytes {
            return Ok(self.tile_buffer.address);
        }
        let old = std::mem::replace(&mut self.tile_buffer, Buffer::none());
        if old.length > 0 {
            self.discard(Trash::Buffer(old.buffer, old.allocation));
        }
        let device = Arc::clone(&self.device);
        let usage = vk::BufferUsageFlags::STORAGE_BUFFER | vk::BufferUsageFlags::SHADER_DEVICE_ADDRESS;
        let (buffer, allocation) = self.allocator.buffer(&device, bytes, usage, Kind::Chip).map_err(said)?;
        let asked = vk::BufferDeviceAddressInfo::default().buffer(buffer);
        let address = unsafe { device.logical.get_buffer_device_address(&asked) };
        self.tile_buffer = Buffer {
            buffer,
            allocation,
            address,
            length: bytes,
        };
        Ok(address)
    }

    /// A buffer of `length` bytes, all zero but for what `initial` gives.
    pub(super) fn new_buffer(&mut self, length: u64, initial: &[u8]) -> Result<Buffer, String> {
        use vk::BufferUsageFlags as Usage;
        let usage = Usage::STORAGE_BUFFER
            | Usage::UNIFORM_BUFFER
            | Usage::VERTEX_BUFFER
            | Usage::INDEX_BUFFER
            | Usage::INDIRECT_BUFFER
            | Usage::TRANSFER_SRC
            | Usage::TRANSFER_DST
            | Usage::UNIFORM_TEXEL_BUFFER
            | Usage::STORAGE_TEXEL_BUFFER
            | Usage::SHADER_DEVICE_ADDRESS;
        let device = Arc::clone(&self.device);
        let length = length.max(1);
        // Room past the end keeps the last element of an odd length whole.
        let size = length.next_multiple_of(16);
        let (buffer, allocation) = self
            .allocator
            .buffer(&device, size, usage, Kind::Shared)
            .map_err(said)?;
        if allocation.mapped.is_null() {
            unsafe { device.logical.destroy_buffer(buffer, None) };
            self.allocator.free(&device, allocation);
            return Err("Vulkan: the chip offers no memory the processor sees".to_string());
        }
        let given = initial.len().min(length as usize);
        // SAFETY: the mapping holds at least `size` bytes, and nothing else knows the buffer yet.
        unsafe {
            std::ptr::write_bytes(allocation.mapped, 0, size as usize);
            std::ptr::copy_nonoverlapping(initial.as_ptr(), allocation.mapped, given);
        }
        let asked = vk::BufferDeviceAddressInfo::default().buffer(buffer);
        let address = unsafe { device.logical.get_buffer_device_address(&asked) };
        Ok(Buffer {
            buffer,
            allocation,
            address,
            length,
        })
    }

    pub(super) fn make_buffer(&mut self, length: usize, initial: Option<&[u8]>) -> Result<u64, String> {
        let buffer = self.new_buffer(length as u64, initial.unwrap_or_default())?;
        let handle = self.take_handle();
        self.addresses.insert(buffer.address, handle);
        self.buffers.insert(handle, buffer);
        Ok(handle)
    }

    pub(super) fn drop_buffer(&mut self, handle: u64) {
        if let Some(buffer) = self.buffers.remove(&handle) {
            self.addresses.remove(&buffer.address);
            self.discard(Trash::Buffer(buffer.buffer, buffer.allocation));
        }
    }

    /// The buffer an address points into, and how far in.
    pub(super) fn buffer_at(&self, address: u64) -> Option<(u64, usize)> {
        let (&first, &handle) = self.addresses.range(..=address).next_back()?;
        let buffer = self.buffers.get(&handle)?;
        let offset = address - first;
        (offset < buffer.length).then_some((handle, offset as usize))
    }

    /// Whether the chip has nothing left to do with what was handed to it.
    fn chip_is_idle(&self) -> bool {
        !self.recorder.has_open() && self.timeline.completed(&self.device) >= self.timeline.submitted
    }

    /// Writes into a buffer in its turn among the recorded commands.
    pub(super) fn write_buffer(&mut self, handle: u64, offset: usize, bytes: &[u8]) -> Result<(), String> {
        let Some(&buffer) = self.buffers.get(&handle) else {
            return Ok(());
        };
        let length = bytes.len().min((buffer.length as usize).saturating_sub(offset));
        if length == 0 {
            return Ok(());
        }
        let bytes = &bytes[..length];
        if self.chip_is_idle() {
            // SAFETY: the range lies inside the mapping, and the chip is not using the buffer.
            unsafe {
                std::ptr::copy_nonoverlapping(bytes.as_ptr(), buffer.allocation.mapped.add(offset), length);
            }
            return Ok(());
        }
        let slice = self.slice(length as u64)?;
        crate::apple::graphics::vulkan::transient::write(&slice, 0, bytes);
        let commands = self.barrier()?;
        let region = [vk::BufferCopy {
            src_offset: slice.offset,
            dst_offset: offset as u64,
            size: length as u64,
        }];
        unsafe {
            self.device
                .logical
                .cmd_copy_buffer(commands, slice.buffer, buffer.buffer, &region);
        }
        self.barrier()?;
        Ok(())
    }

    /// Reads what a buffer holds once everything recorded so far has run.
    pub(super) fn read_buffer(&mut self, handle: u64, offset: usize, output: &mut [u8]) -> Result<(), String> {
        let Some(&buffer) = self.buffers.get(&handle) else {
            return Ok(());
        };
        let length = output.len().min((buffer.length as usize).saturating_sub(offset));
        if length == 0 {
            return Ok(());
        }
        self.finish()?;
        // SAFETY: the range lies inside the mapping, and `output` is a separate place.
        unsafe {
            std::ptr::copy(buffer.allocation.mapped.add(offset), output.as_mut_ptr(), length);
        }
        Ok(())
    }

    /// The buffer, texture and sampler that unset slots read.
    pub(super) fn make_stand_ins(&mut self) -> Result<(), String> {
        self.nothing = self.new_buffer(STAND_IN_BYTES, &[])?;
        self.make_stand_in_texture()?;
        self.make_stand_in_sampler()
    }
}
