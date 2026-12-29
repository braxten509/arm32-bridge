//! OpenGL ES 3 uniform-buffer binding for Metal shader buffer arguments.
//!
//! Used by `super::gles_draw` to bind device or inline Metal buffers to GLSL uniform blocks,
//! aligning ranges or copying into a zero-padded piece of a shared uniform buffer when needed.
//!
//! Uses `super::{backend, gles_backend, gles_state, gles_symbols}` and `crate::apple::graphics::opengl`.
//!
//! Main parts, in order: `UniformStream`, `bind_uniform_block`.

use std::collections::VecDeque;

use super::backend::BoundBuffer;
use super::gles_backend::GlesState;
use super::gles_state::extension_function;
use super::gles_symbols::{
    glBindBufferRange, glBufferData, glClientWaitSync, glDeleteBuffers, glDeleteSync, glFenceSync, glGenBuffers,
    GL_COPY_READ_BUFFER, GL_DYNAMIC_DRAW, GL_UNIFORM_BUFFER,
};
use crate::apple::graphics::opengl::{self, Enum};

/// Room for the small values of many draws.
const PIECE_BYTES: usize = 512 * 1024;
/// Written by the processor, open all the time, and seen by the chip without being told.
const ALWAYS_OPEN: u32 = 0x2 | 0x40 | 0x80;
const GL_SYNC_GPU_COMMANDS_COMPLETE: Enum = 0x9117;
const GL_ALREADY_SIGNALED: Enum = 0x911A;
const GL_CONDITION_SATISFIED: Enum = 0x911C;

type MakeStorage = unsafe extern "C" fn(Enum, isize, *const u8, u32);

/// A buffer that the processor writes to without asking the driver.
struct Piece {
    gl_name: u32,
    address: usize,
}

/// Buffers that the small values of draw after draw go into, each behind the last.
///
/// A buffer of its own for every draw makes the driver find new memory every time, and opening one that
/// the chip still reads makes some drivers wait for the chip, even when told not to. So the buffers
/// stay open, and a full one is not written again before the chip is done with it.
#[derive(Default)]
pub(super) struct UniformStream {
    /// `Some(None)` on a chip that has no buffers that stay open.
    make_storage: Option<Option<MakeStorage>>,
    current: Option<Piece>,
    used: usize,
    full: Vec<Piece>,
    /// Full ones with the fence behind the last draw that reads them, oldest first.
    resting: VecDeque<(Piece, usize)>,
}

impl UniformStream {
    /// Puts a fence behind the draws that read the full buffers; called between passes.
    ///
    /// In the middle of a pass a fence would make the chip draw the pass in two halves.
    pub(super) fn rest_full_pieces(&mut self) {
        for piece in self.full.drain(..) {
            let fence = unsafe { glFenceSync(GL_SYNC_GPU_COMMANDS_COMPLETE, 0) };
            if fence == 0 {
                // Without a fence nothing says when it is free; the driver deletes it once it is.
                unsafe { glDeleteBuffers(1, &piece.gl_name) };
                continue;
            }
            self.resting.push_back((piece, fence));
        }
    }

    /// Puts bytes where the chip can read them, and gives the buffer and the place in it.
    fn put(&mut self, bytes: &[u8], alignment: usize) -> Option<(u32, usize)> {
        if bytes.len() > PIECE_BYTES {
            return None;
        }
        let mut offset = self.used.next_multiple_of(alignment);
        if self.current.is_none() || offset + bytes.len() > PIECE_BYTES {
            let next = self.next_piece()?;
            self.full.extend(self.current.replace(next));
            offset = 0;
        }
        let piece = self.current.as_ref()?;
        self.used = offset + bytes.len();
        // SAFETY: the piece is open for `PIECE_BYTES`, and no draw reads this part of it yet.
        unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), (piece.address + offset) as *mut u8, bytes.len()) };
        Some((piece.gl_name, offset))
    }

    /// The oldest resting buffer when the chip is done with it, or a new one.
    fn next_piece(&mut self) -> Option<Piece> {
        if let Some(&(_, fence)) = self.resting.front() {
            let state = unsafe { glClientWaitSync(fence, 0, 0) };
            if matches!(state, GL_ALREADY_SIGNALED | GL_CONDITION_SATISFIED) {
                unsafe { glDeleteSync(fence) };
                return self.resting.pop_front().map(|(piece, _)| piece);
            }
        }
        let make_storage = *self.make_storage.get_or_insert_with(|| {
            let address = extension_function("glBufferStorage", "buffer_storage")?;
            // SAFETY: the extension gives the function this shape.
            Some(unsafe { std::mem::transmute::<usize, MakeStorage>(address) })
        });
        let piece = new_piece(make_storage?);
        if piece.is_none() {
            self.make_storage = Some(None);
        }
        piece
    }
}

fn new_piece(make_storage: MakeStorage) -> Option<Piece> {
    let mut gl_name = 0;
    unsafe {
        glGenBuffers(1, &mut gl_name);
        opengl::glBindBuffer(GL_UNIFORM_BUFFER, gl_name);
        make_storage(GL_UNIFORM_BUFFER, PIECE_BYTES as isize, std::ptr::null(), ALWAYS_OPEN);
        let address = opengl::glMapBufferRange(GL_UNIFORM_BUFFER, 0, PIECE_BYTES as isize, ALWAYS_OPEN);
        if address == 0 {
            glDeleteBuffers(1, &gl_name);
            return None;
        }
        Some(Piece { gl_name, address })
    }
}

/// Binds a Metal stage buffer to a GLSL uniform block binding point, padding if misaligned or short.
pub(super) fn bind_uniform_block(
    state: &mut GlesState,
    slot_index: usize,
    bound: Option<&BoundBuffer>,
    binding_point: u32,
    needed_size: usize,
    alignment: usize,
) {
    let min_size = needed_size.max(16);
    let direct = match bound {
        Some(BoundBuffer::DeviceBuffer {
            handle,
            offset,
            total_length,
            ..
        }) if offset % alignment == 0 && total_length.saturating_sub(*offset) >= min_size => {
            state.buffers.get(handle).map(|buffer| (buffer.gl_name, *offset))
        }
        _ => None,
    };
    if let Some((gl_name, offset)) = direct {
        unsafe {
            glBindBufferRange(
                GL_UNIFORM_BUFFER,
                binding_point,
                gl_name,
                offset as isize,
                min_size as isize,
            )
        };
        return;
    }
    let mut padded = vec![0u8; min_size];
    match bound {
        Some(BoundBuffer::InlineBytes(bytes)) => {
            let copy_length = bytes.len().min(min_size);
            padded[..copy_length].copy_from_slice(&bytes[..copy_length]);
        }
        Some(BoundBuffer::DeviceBuffer {
            handle,
            offset,
            total_length,
            ..
        }) => {
            if let Some(source) = state.buffers.get(handle) {
                let available = total_length.saturating_sub(*offset).min(min_size);
                if available > 0 {
                    unsafe {
                        opengl::glBindBuffer(GL_COPY_READ_BUFFER, source.gl_name);
                        let mapped =
                            opengl::glMapBufferRange(GL_COPY_READ_BUFFER, *offset as isize, available as isize, 1);
                        if mapped != 0 {
                            padded[..available]
                                .copy_from_slice(std::slice::from_raw_parts(mapped as *const u8, available));
                            opengl::glUnmapBuffer(GL_COPY_READ_BUFFER);
                        }
                        opengl::glBindBuffer(GL_COPY_READ_BUFFER, 0);
                    }
                }
            }
        }
        None => {}
    }
    let place = state.uniform_stream.put(&padded, alignment);
    let (gl_name, offset) = place.unwrap_or_else(|| {
        let scratch = state.scratch_ubo(slot_index);
        unsafe {
            opengl::glBindBuffer(GL_UNIFORM_BUFFER, scratch);
            glBufferData(GL_UNIFORM_BUFFER, min_size as isize, padded.as_ptr(), GL_DYNAMIC_DRAW);
        }
        (scratch, 0)
    });
    unsafe {
        glBindBufferRange(
            GL_UNIFORM_BUFFER,
            binding_point,
            gl_name,
            offset as isize,
            min_size as isize,
        );
    }
}
