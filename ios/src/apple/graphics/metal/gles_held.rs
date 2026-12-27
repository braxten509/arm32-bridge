//! Finds the textures, samplers and buffers that a shader takes out of argument buffers.
//!
//! An argument buffer names each of them with 8 bytes: a texture or sampler by its number in the
//! backend, a buffer by its number and how far into it to start. Before a draw or kernel runs, the
//! bytes are looked up and what they name is bound under the number the translated shader uses.
//!
//! Used by `super::{gles_draw, gles_compute}` for the lookup, and by `super::{gles_backend,
//! gles_blit, gles_compute}` when a buffer's bytes change. `super::argument_encoders` writes the
//! bytes. Uses `super::{backend, gles_backend, gles_blit}` and `metal_shaders`.
//!
//! Main parts, in order: `address_of` and `place_of`, `HeldCopies`, and `bind_held`.

use std::collections::HashMap;

use super::backend::BoundBuffer;
use super::gles_backend::GlesState;
use super::gles_blit::buffer_bytes;
use crate::apple::graphics::metal_shaders::{HeldKind, HeldResource, HELD_BYTES};

/// How many low bits of a buffer's address say where in it; the rest is the buffer's number.
const OFFSET_BITS: u32 = 40;

/// The address that stands for a place in a buffer; no buffer has address zero.
pub(super) fn address_of(handle: u64, offset: usize) -> u64 {
    if handle == 0 {
        return 0;
    }
    handle << OFFSET_BITS | offset as u64
}

/// The buffer and the place in it that an address stands for.
pub(super) fn place_of(address: u64) -> (u64, usize) {
    (address >> OFFSET_BITS, (address & ((1 << OFFSET_BITS) - 1)) as usize)
}

/// How much of a buffer is read back at once: games may keep these bytes inside a huge one.
const PAGE: usize = 1 << 16;

/// The parts of buffers looked into so far, as reading them back from the chip is slow.
#[derive(Default)]
pub(super) struct HeldCopies {
    /// By the buffer and the number of the page.
    copies: HashMap<(u64, usize), Vec<u8>>,
}

impl HeldCopies {
    /// Takes over what the game wrote into a buffer.
    pub(super) fn update(&mut self, handle: u64, offset: usize, bytes: &[u8]) {
        let end = offset + bytes.len();
        if self.copies.is_empty() || bytes.is_empty() {
            return;
        }
        for page in offset / PAGE..=(end - 1) / PAGE {
            let Some(copy) = self.copies.get_mut(&(handle, page)) else {
                continue;
            };
            let first = offset.max(page * PAGE);
            let last = end.min(page * PAGE + copy.len());
            if first < last {
                copy[first - page * PAGE..last - page * PAGE].copy_from_slice(&bytes[first - offset..last - offset]);
            }
        }
    }

    /// The 8 bytes at `offset` of the buffer that OpenGL calls `name`.
    fn name_at(&mut self, handle: u64, name: u32, length: usize, offset: usize) -> Option<u64> {
        let wanted = HELD_BYTES as usize;
        if offset.checked_add(wanted)? > length {
            return None;
        }
        let (page, inside) = (offset / PAGE, offset % PAGE);
        if inside + wanted > PAGE {
            return number(&buffer_bytes(name, offset, wanted), 0);
        }
        let start = page * PAGE;
        let copy = self.copies.entry((handle, page));
        let copy = copy.or_insert_with(|| buffer_bytes(name, start, PAGE.min(length - start)));
        number(copy, inside)
    }

    pub(super) fn forget(&mut self, handle: u64) {
        self.copies.retain(|&(known, _), _| known != handle);
    }

    /// Forgets every copy, after a kernel that may have written any buffer.
    pub(super) fn forget_all(&mut self) {
        self.copies.clear();
    }
}

/// Everything one shader stage has bound, by index.
pub(super) struct StageBindings<'a> {
    pub(super) buffers: &'a mut HashMap<usize, BoundBuffer>,
    pub(super) textures: &'a mut HashMap<usize, (u64, usize)>,
    pub(super) samplers: &'a mut HashMap<usize, u64>,
}

/// Binds what the argument buffers of a stage name; a buffer inside another is found in turn.
pub(super) fn bind_held(state: &mut GlesState, held: &[HeldResource], stage: StageBindings<'_>) {
    for item in held {
        let source = stage.buffers.get(&(item.buffer_index as usize));
        let named = source.and_then(|source| held_bytes(state, source, item.offset));
        let named = named.unwrap_or(0);
        let index = item.metal_index as usize;
        match item.kind {
            HeldKind::Texture => {
                stage.textures.insert(index, (named, 0));
            }
            HeldKind::Sampler => {
                stage.samplers.insert(index, named);
            }
            HeldKind::Buffer => {
                let (handle, offset) = place_of(named);
                match state.buffers.get(&handle) {
                    Some(buffer) => {
                        let bound = BoundBuffer::DeviceBuffer {
                            handle,
                            offset,
                            total_length: buffer.length,
                        };
                        stage.buffers.insert(index, bound);
                    }
                    None => {
                        stage.buffers.remove(&index);
                    }
                }
            }
            HeldKind::Constant => {}
        }
    }
}

/// The number that 8 bytes of a buffer hold.
fn number(bytes: &[u8], start: usize) -> Option<u64> {
    let part = bytes.get(start..start.checked_add(HELD_BYTES as usize)?)?;
    Some(u64::from_le_bytes(part.try_into().ok()?))
}

/// The 8 bytes at `offset` past where a buffer is bound.
fn held_bytes(state: &mut GlesState, source: &BoundBuffer, offset: u64) -> Option<u64> {
    match source {
        BoundBuffer::InlineBytes(bytes) => number(bytes, offset as usize),
        BoundBuffer::DeviceBuffer {
            handle, offset: start, ..
        } => {
            let buffer = state.buffers.get(handle)?;
            let (name, length) = (buffer.gl_name, buffer.length);
            let place = start.checked_add(offset as usize)?;
            state.held_copies.name_at(*handle, name, length, place)
        }
    }
}
