//! Short-lived bytes: root tables, a draw's inline bytes and everything on its way to or from the chip.
//!
//! Used by `crate::apple::graphics::metal`'s `vulkan_*` files. Uses `super::{big_set, device,
//! memory, recorder}` and `ash`. Pieces are cut from mapped chunks, and a chunk is used again when
//! the chip is done with the last submission that took from it.
//!
//! Main parts, in order: `Slice`, `Transient` with `take`, `write` and `retire`.

use ash::vk;

use super::big_set::BigSet;
use super::device::Device;
use super::memory::{Allocation, Allocator, Kind};
use super::recorder::{Recorder, Trash};

const CHUNK_BYTES: u64 = 4 << 20;
/// Enough for dynamic uniform offsets, texel copies and every value a shader loads.
const ALIGNMENT: u64 = 256;
/// Chunks kept for reuse.
const MOST_KEPT: usize = 8;

/// A piece of a mapped chunk.
#[derive(Clone, Copy)]
pub(crate) struct Slice {
    pub(crate) buffer: vk::Buffer,
    pub(crate) offset: u64,
    pub(crate) mapped: *mut u8,
    pub(crate) address: u64,
    /// The set that points at the chunk for root tables; the offset is given when it is bound.
    pub(crate) root_set: vk::DescriptorSet,
}

struct Chunk {
    buffer: vk::Buffer,
    allocation: Allocation,
    address: u64,
    root_set: vk::DescriptorSet,
    pool: vk::DescriptorPool,
    used: u64,
    last_user: u64,
    size: u64,
}

/// The chunks.
#[derive(Default)]
pub(crate) struct Transient {
    chunks: Vec<Chunk>,
}

// SAFETY: the mapped addresses are plain memory that stays where it is until freed.
unsafe impl Send for Transient {}

impl Transient {
    /// A piece of `size` bytes for the submission numbered `user`. `root_bytes` is the size of a root table.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn take(
        &mut self,
        device: &Device,
        allocator: &mut Allocator,
        big_set: &mut BigSet,
        size: u64,
        user: u64,
        completed: impl FnOnce() -> u64,
        root_bytes: u64,
    ) -> Result<Slice, vk::Result> {
        let size = size.max(1);
        let fits = |used: u64, chunk: &Chunk| used.next_multiple_of(ALIGNMENT) + size <= chunk.size;
        // The chip is only asked how far it is once nothing has room left.
        let found = self
            .chunks
            .iter()
            .position(|chunk| fits(chunk.used, chunk))
            .or_else(|| {
                let completed = completed();
                let found = self
                    .chunks
                    .iter()
                    .position(|chunk| chunk.last_user <= completed && fits(0, chunk));
                if let Some(index) = found {
                    self.chunks[index].used = 0;
                }
                found
            });
        let index = match found {
            Some(index) => index,
            None => {
                // Room for a root table past the last piece, which the set's range needs.
                let chunk_size = CHUNK_BYTES.max(size.next_multiple_of(ALIGNMENT)) + root_bytes;
                let chunk = make_chunk(device, allocator, big_set, chunk_size, root_bytes)?;
                self.chunks.push(chunk);
                self.chunks.len() - 1
            }
        };
        let chunk = &mut self.chunks[index];
        let offset = chunk.used.next_multiple_of(ALIGNMENT);
        chunk.used = offset + size;
        chunk.last_user = user;
        Ok(Slice {
            buffer: chunk.buffer,
            offset,
            // SAFETY: the piece lies inside the chunk's mapping.
            mapped: unsafe { chunk.allocation.mapped.add(offset as usize) },
            address: chunk.address + offset,
            root_set: chunk.root_set,
        })
    }

    /// Lets go of chunks beyond those worth keeping, and of oversized ones.
    pub(crate) fn retire(&mut self, recorder: &mut Recorder, timeline: &super::timeline::Timeline, completed: u64) {
        let mut kept = 0;
        let mut index = 0;
        while index < self.chunks.len() {
            let chunk = &self.chunks[index];
            let idle = chunk.last_user <= completed;
            let large = chunk.size > 2 * CHUNK_BYTES;
            kept += 1;
            if idle && (large || kept > MOST_KEPT) {
                let chunk = self.chunks.swap_remove(index);
                recorder.discard(timeline, Trash::Set(chunk.pool, chunk.root_set));
                recorder.discard(timeline, Trash::Buffer(chunk.buffer, chunk.allocation));
                kept -= 1;
            } else {
                index += 1;
            }
        }
    }
}

/// Copies bytes into a piece, `at` bytes from its start. The piece must be that large.
pub(crate) fn write(slice: &Slice, at: usize, bytes: &[u8]) {
    // SAFETY: callers take a piece large enough for everything they write into it.
    unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), slice.mapped.add(at), bytes.len()) };
}

fn make_chunk(
    device: &Device,
    allocator: &mut Allocator,
    big_set: &mut BigSet,
    size: u64,
    root_bytes: u64,
) -> Result<Chunk, vk::Result> {
    use vk::BufferUsageFlags as Usage;
    let usage = Usage::UNIFORM_BUFFER
        | Usage::STORAGE_BUFFER
        | Usage::TRANSFER_SRC
        | Usage::TRANSFER_DST
        | Usage::VERTEX_BUFFER
        | Usage::INDEX_BUFFER
        | Usage::INDIRECT_BUFFER
        | Usage::SHADER_DEVICE_ADDRESS;
    let (buffer, allocation) = allocator.buffer(device, size, usage, Kind::Shared)?;
    let asked = vk::BufferDeviceAddressInfo::default().buffer(buffer);
    let address = unsafe { device.logical.get_buffer_device_address(&asked) };
    let (pool, root_set) = big_set.root_sets.take(device)?;
    let range = [vk::DescriptorBufferInfo::default().buffer(buffer).range(root_bytes)];
    let writes = [0, 1].map(|binding| {
        vk::WriteDescriptorSet::default()
            .dst_set(root_set)
            .dst_binding(binding)
            .descriptor_type(vk::DescriptorType::UNIFORM_BUFFER_DYNAMIC)
            .buffer_info(&range)
    });
    unsafe { device.logical.update_descriptor_sets(&writes, &[]) };
    Ok(Chunk {
        buffer,
        allocation,
        address,
        root_set,
        pool,
        used: 0,
        last_user: 0,
        size,
    })
}
