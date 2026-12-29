//! OpenGL ES 3 uniform-buffer binding for Metal shader buffer arguments.
//!
//! Used by `super::gles_draw` to bind device or inline Metal buffers to GLSL uniform blocks,
//! aligning ranges or copying into a zero-padded piece of a shared uniform buffer when needed.
//!
//! Uses `super::{backend, gles_backend, gles_symbols}` and `crate::apple::graphics::opengl`.
//!
//! Main parts, in order: `UniformStream`, `bind_uniform_block`.

use super::backend::BoundBuffer;
use super::gles_backend::GlesState;
use super::gles_symbols::{
    glBindBufferRange, glBufferData, glBufferSubData, glGenBuffers, GL_COPY_READ_BUFFER, GL_DYNAMIC_DRAW,
    GL_UNIFORM_BUFFER,
};
use crate::apple::graphics::opengl;

/// Room for the small values of many draws.
const STREAM_BYTES: usize = 512 * 1024;
/// Write, throw away what the range held, and do not wait for the chip.
const MAP_NEW_BYTES: u32 = 0x2 | 0x4 | 0x20;

/// One buffer that the small values of draw after draw go into, each behind the last.
///
/// A buffer of its own for every draw makes the driver find new memory every time.
#[derive(Default)]
pub(super) struct UniformStream {
    gl_name: u32,
    used: usize,
}

impl UniformStream {
    /// Puts bytes where the chip can read them, and gives the buffer and the place in it.
    ///
    /// Nothing is written over what an earlier draw may still read: a full buffer gets new memory.
    fn put(&mut self, bytes: &[u8], alignment: usize) -> (u32, usize) {
        let mut offset = self.used.next_multiple_of(alignment);
        unsafe {
            let fresh = self.gl_name == 0;
            if fresh {
                glGenBuffers(1, &mut self.gl_name);
            }
            opengl::glBindBuffer(GL_UNIFORM_BUFFER, self.gl_name);
            if fresh || offset + bytes.len() > STREAM_BYTES {
                let room = STREAM_BYTES.max(bytes.len());
                glBufferData(GL_UNIFORM_BUFFER, room as isize, std::ptr::null(), GL_DYNAMIC_DRAW);
                offset = 0;
            }
            let length = bytes.len() as isize;
            let mapped = opengl::glMapBufferRange(GL_UNIFORM_BUFFER, offset as isize, length, MAP_NEW_BYTES);
            if mapped == 0 {
                glBufferSubData(GL_UNIFORM_BUFFER, offset as isize, length, bytes.as_ptr());
            } else {
                std::ptr::copy_nonoverlapping(bytes.as_ptr(), mapped as *mut u8, bytes.len());
                opengl::glUnmapBuffer(GL_UNIFORM_BUFFER);
            }
        }
        self.used = offset + bytes.len();
        (self.gl_name, offset)
    }
}

/// Binds a Metal stage buffer to a GLSL uniform block binding point, padding if misaligned or short.
pub(super) fn bind_uniform_block(
    state: &mut GlesState,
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
    let (gl_name, offset) = state.uniform_stream.put(&padded, alignment);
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
