//! OpenGL ES 3 uniform-buffer binding for Metal shader buffer arguments.
//!
//! Used by `super::gles_draw` to bind device or inline Metal buffers to GLSL uniform blocks,
//! aligning ranges or copying into a zero-padded scratch uniform buffer when needed.
//!
//! Uses `super::{backend, gles_backend, gles_symbols}` and `crate::apple::graphics::opengl`.
//!
//! Main parts, in order: `bind_uniform_block`.

use super::backend::BoundBuffer;
use super::gles_backend::GlesState;
use super::gles_symbols::{glBindBufferRange, glBufferData, GL_COPY_READ_BUFFER, GL_DYNAMIC_DRAW, GL_UNIFORM_BUFFER};
use crate::apple::graphics::opengl;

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
    let scratch = state.scratch_ubo(slot_index);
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
    unsafe {
        opengl::glBindBuffer(GL_UNIFORM_BUFFER, scratch);
        glBufferData(GL_UNIFORM_BUFFER, min_size as isize, padded.as_ptr(), GL_DYNAMIC_DRAW);
        glBindBufferRange(GL_UNIFORM_BUFFER, binding_point, scratch, 0, min_size as isize);
    }
}
