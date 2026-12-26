//! Caller-supplied memory behind a `CMBlockBuffer`, handed back when the buffer dies.
//!
//! Used by `super::samples` (as part of a block buffer) and
//! `crate::apple::media::video_toolbox::sample_buffers` when a game creates one. Uses
//! `crate::apple::core_data::core_foundation::deallocate_with` to return the memory.
//!
//! Core Media points at the caller's bytes without copying them, so what the game writes there
//! later is what the decoder reads. Main parts, in order: `MemoryRelease`, `BorrowedMemory`,
//! and its release on drop.

use crate::apple::core_data::core_foundation::deallocate_with;
use crate::apple_objects::runtime::Id;

/// Who gets the memory back.
pub(crate) enum MemoryRelease {
    /// A `CFAllocator`; `kCFAllocatorNull` leaves the memory with the caller.
    Allocator(Id),
    /// A `CMBlockBufferCustomBlockSource`'s `FreeBlock(refCon, block, size)`.
    Custom { free: usize, context: usize },
    /// A `CVPixelBufferReleasePlanarBytesCallback(refCon, data, size, count, planes)`.
    Planes {
        free: usize,
        context: usize,
        data: usize,
        size: usize,
        planes: Vec<usize>,
    },
}

/// A view of `length` bytes at `offset` into a caller's memory block.
pub(crate) struct BorrowedMemory {
    address: usize,
    block_length: usize,
    offset: usize,
    length: usize,
    release: MemoryRelease,
}

impl BorrowedMemory {
    /// Describes a block the caller keeps valid until the release runs.
    ///
    /// # Safety
    /// `address` must point to `block_length` readable and writable bytes, and `offset + length`
    /// must not exceed `block_length`.
    pub(crate) unsafe fn new(
        address: usize,
        block_length: usize,
        offset: usize,
        length: usize,
        release: MemoryRelease,
    ) -> Self {
        Self {
            address,
            block_length,
            offset,
            length,
            release,
        }
    }

    /// Leaves the block with the caller, who isn't told.
    pub(crate) fn leave(mut self) {
        self.release = MemoryRelease::Custom { free: 0, context: 0 };
    }

    pub(crate) fn bytes(&self) -> &[u8] {
        unsafe { std::slice::from_raw_parts((self.address + self.offset) as *const u8, self.length) }
    }

    pub(crate) fn bytes_mut(&mut self) -> &mut [u8] {
        unsafe { std::slice::from_raw_parts_mut((self.address + self.offset) as *mut u8, self.length) }
    }
}

impl Drop for BorrowedMemory {
    fn drop(&mut self) {
        match &self.release {
            MemoryRelease::Allocator(allocator) => deallocate_with(*allocator, self.address as *mut u8),
            MemoryRelease::Custom { free, context } => {
                if *free != 0 {
                    let free: extern "C" fn(usize, usize, usize) = unsafe { std::mem::transmute(*free) };
                    free(*context, self.address, self.block_length);
                }
            }
            MemoryRelease::Planes {
                free,
                context,
                data,
                size,
                planes,
            } => {
                if *free != 0 {
                    let free: extern "C" fn(usize, usize, usize, usize, *const usize) =
                        unsafe { std::mem::transmute(*free) };
                    free(*context, *data, *size, planes.len(), planes.as_ptr());
                }
            }
        }
    }
}
