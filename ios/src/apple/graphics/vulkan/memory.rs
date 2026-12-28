//! The one memory allocator: large blocks cut into pieces, and memory of their own for big things.
//!
//! Used by the parts here and by `crate::apple::graphics::metal`'s `vulkan_*` files for every buffer
//! and picture. Uses `super::device` and `ash`. Chips allow only a few thousand allocations, so small
//! things share blocks; buffers and pictures never share one, which keeps them apart as chips ask.
//!
//! Main parts, in order: `Kind`, `Allocation`, `Allocator` with `buffer`, `image` and `free`.

use ash::vk;

use super::device::Device;

/// Memory taken from the system at once.
const BLOCK_BYTES: u64 = 64 << 20;
/// Things from this size on get memory of their own.
const OWN_BYTES: u64 = BLOCK_BYTES / 4;

/// What the memory is for.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Kind {
    /// Only the chip looks at it.
    Chip,
    /// The processor and the chip both look at it; it is always mapped.
    Shared,
    /// Attachments that never leave the chip's tiles.
    Passing,
}

/// A piece of memory.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Allocation {
    pub(crate) memory: vk::DeviceMemory,
    pub(crate) offset: u64,
    pub(crate) size: u64,
    /// Where the processor sees the piece, or null.
    pub(crate) mapped: *mut u8,
    /// The block it was cut from; `None` for memory of its own.
    block: Option<usize>,
}

impl Allocation {
    /// No memory at all, for what is filled in later.
    pub(crate) fn none() -> Self {
        Self {
            memory: vk::DeviceMemory::null(),
            offset: 0,
            size: 0,
            mapped: std::ptr::null_mut(),
            block: None,
        }
    }
}

struct Block {
    memory: vk::DeviceMemory,
    kind_index: u32,
    holds_buffers: bool,
    mapped: *mut u8,
    /// Free stretches as (start, length), in order.
    free: Vec<(u64, u64)>,
}

/// Every block taken so far.
#[derive(Default)]
pub(crate) struct Allocator {
    blocks: Vec<Block>,
}

// SAFETY: the mapped addresses are plain memory that stays where it is until freed.
unsafe impl Send for Allocator {}
unsafe impl Send for Allocation {}
unsafe impl Sync for Allocation {}

impl Allocator {
    /// Makes a buffer and gives it memory of the wanted kind.
    pub(crate) fn buffer(
        &mut self,
        device: &Device,
        size: u64,
        usage: vk::BufferUsageFlags,
        kind: Kind,
    ) -> Result<(vk::Buffer, Allocation), vk::Result> {
        let made = vk::BufferCreateInfo::default()
            .size(size.max(1))
            .usage(usage)
            .sharing_mode(vk::SharingMode::EXCLUSIVE);
        let buffer = unsafe { device.logical.create_buffer(&made, None) }?;
        let needs = unsafe { device.logical.get_buffer_memory_requirements(buffer) };
        let allocation = match self.take(device, needs, kind, true) {
            Ok(allocation) => allocation,
            Err(error) => {
                unsafe { device.logical.destroy_buffer(buffer, None) };
                return Err(error);
            }
        };
        let bound = unsafe {
            device
                .logical
                .bind_buffer_memory(buffer, allocation.memory, allocation.offset)
        };
        if let Err(error) = bound {
            unsafe { device.logical.destroy_buffer(buffer, None) };
            self.free(device, allocation);
            return Err(error);
        }
        Ok((buffer, allocation))
    }

    /// Makes a picture and gives it memory.
    pub(crate) fn image(
        &mut self,
        device: &Device,
        made: &vk::ImageCreateInfo<'_>,
        kind: Kind,
    ) -> Result<(vk::Image, Allocation), vk::Result> {
        let image = unsafe { device.logical.create_image(made, None) }?;
        let needs = unsafe { device.logical.get_image_memory_requirements(image) };
        let allocation = match self.take(device, needs, kind, false) {
            Ok(allocation) => allocation,
            Err(error) => {
                unsafe { device.logical.destroy_image(image, None) };
                return Err(error);
            }
        };
        let bound = unsafe {
            device
                .logical
                .bind_image_memory(image, allocation.memory, allocation.offset)
        };
        if let Err(error) = bound {
            unsafe { device.logical.destroy_image(image, None) };
            self.free(device, allocation);
            return Err(error);
        }
        Ok((image, allocation))
    }

    /// Gives a piece back. Nothing on the chip may still use it.
    pub(crate) fn free(&mut self, device: &Device, allocation: Allocation) {
        let Some(index) = allocation.block else {
            unsafe { device.logical.free_memory(allocation.memory, None) };
            return;
        };
        let Some(block) = self.blocks.get_mut(index) else {
            return;
        };
        let place = block.free.partition_point(|&(start, _)| start < allocation.offset);
        block.free.insert(place, (allocation.offset, allocation.size));
        // Join with the stretches that touch it.
        if let Some(&(next_start, next_length)) = block.free.get(place + 1) {
            if allocation.offset + allocation.size == next_start {
                block.free[place].1 += next_length;
                block.free.remove(place + 1);
            }
        }
        if place > 0 {
            let (start, length) = block.free[place - 1];
            if start + length == block.free[place].0 {
                block.free[place - 1].1 += block.free[place].1;
                block.free.remove(place);
            }
        }
    }

    fn take(
        &mut self,
        device: &Device,
        needs: vk::MemoryRequirements,
        kind: Kind,
        holds_buffers: bool,
    ) -> Result<Allocation, vk::Result> {
        let kind_index =
            memory_kind(device, needs.memory_type_bits, kind).ok_or(vk::Result::ERROR_OUT_OF_DEVICE_MEMORY)?;
        let flags = device.memory.memory_types[kind_index as usize].property_flags;
        let seen = flags.contains(vk::MemoryPropertyFlags::HOST_VISIBLE);
        let alignment = needs.alignment.max(1);
        // Whole multiples keep every piece of a block aligned for what comes after it.
        let size = needs.size.next_multiple_of(alignment);
        if size >= OWN_BYTES || kind == Kind::Passing {
            let memory = allocate(device, size, kind_index, holds_buffers)?;
            let mapped = map(device, memory, seen)?;
            return Ok(Allocation {
                memory,
                offset: 0,
                size,
                mapped,
                block: None,
            });
        }
        let fits = self.blocks.iter_mut().enumerate().find_map(|(index, block)| {
            if block.kind_index != kind_index || block.holds_buffers != holds_buffers {
                return None;
            }
            cut(&mut block.free, size, alignment).map(|offset| (index, offset))
        });
        let (index, offset) = match fits {
            Some(found) => found,
            None => {
                let memory = allocate(device, BLOCK_BYTES, kind_index, holds_buffers)?;
                let mapped = map(device, memory, seen)?;
                let mut free = vec![(0, BLOCK_BYTES)];
                let offset = cut(&mut free, size, alignment).ok_or(vk::Result::ERROR_OUT_OF_DEVICE_MEMORY)?;
                self.blocks.push(Block {
                    memory,
                    kind_index,
                    holds_buffers,
                    mapped,
                    free,
                });
                (self.blocks.len() - 1, offset)
            }
        };
        let block = &self.blocks[index];
        let mapped = if block.mapped.is_null() {
            block.mapped
        } else {
            unsafe { block.mapped.add(offset as usize) }
        };
        Ok(Allocation {
            memory: block.memory,
            offset,
            size,
            mapped,
            block: Some(index),
        })
    }
}

/// Takes `size` bytes at a multiple of `alignment` out of the free stretches.
fn cut(free: &mut Vec<(u64, u64)>, size: u64, alignment: u64) -> Option<u64> {
    let (place, start) = free.iter().enumerate().find_map(|(place, &(start, length))| {
        let aligned = start.next_multiple_of(alignment);
        (aligned + size <= start + length).then_some((place, aligned))
    })?;
    let (old_start, old_length) = free.remove(place);
    let after = old_start + old_length - (start + size);
    if after > 0 {
        free.insert(place, (start + size, after));
    }
    if start > old_start {
        free.insert(place, (old_start, start - old_start));
    }
    Some(start)
}

/// The best kind of memory the thing may lie in.
fn memory_kind(device: &Device, allowed: u32, kind: Kind) -> Option<u32> {
    use vk::MemoryPropertyFlags as Flags;
    let visible = Flags::HOST_VISIBLE | Flags::HOST_COHERENT;
    let wanted: &[Flags] = match kind {
        Kind::Chip => &[Flags::DEVICE_LOCAL, Flags::empty()],
        Kind::Shared => &[
            Flags::from_raw(visible.as_raw() | Flags::DEVICE_LOCAL.as_raw() | Flags::HOST_CACHED.as_raw()),
            Flags::from_raw(visible.as_raw() | Flags::HOST_CACHED.as_raw()),
            Flags::from_raw(visible.as_raw() | Flags::DEVICE_LOCAL.as_raw()),
            visible,
        ],
        Kind::Passing => &[Flags::LAZILY_ALLOCATED, Flags::DEVICE_LOCAL, Flags::empty()],
    };
    wanted.iter().find_map(|&flags| {
        (0..device.memory.memory_type_count).find(|&index| {
            let found = device.memory.memory_types[index as usize].property_flags;
            // Lazy memory only for what asked for it.
            let lazy = found.contains(Flags::LAZILY_ALLOCATED) && kind != Kind::Passing;
            allowed & (1 << index) != 0 && found.contains(flags) && !lazy
        })
    })
}

fn allocate(device: &Device, size: u64, kind_index: u32, for_buffers: bool) -> Result<vk::DeviceMemory, vk::Result> {
    let mut address = vk::MemoryAllocateFlagsInfo::default().flags(vk::MemoryAllocateFlags::DEVICE_ADDRESS);
    let mut made = vk::MemoryAllocateInfo::default()
        .allocation_size(size)
        .memory_type_index(kind_index);
    if for_buffers {
        made = made.push_next(&mut address);
    }
    unsafe { device.logical.allocate_memory(&made, None) }
}

fn map(device: &Device, memory: vk::DeviceMemory, seen: bool) -> Result<*mut u8, vk::Result> {
    if !seen {
        return Ok(std::ptr::null_mut());
    }
    let mapped = unsafe {
        device
            .logical
            .map_memory(memory, 0, vk::WHOLE_SIZE, vk::MemoryMapFlags::empty())
    };
    match mapped {
        Ok(pointer) => Ok(pointer.cast()),
        Err(error) => {
            unsafe { device.logical.free_memory(memory, None) };
            Err(error)
        }
    }
}
