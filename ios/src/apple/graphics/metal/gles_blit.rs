//! Metal's copy commands on OpenGL ES 3: buffers, textures, mipmaps and fills.
//!
//! Used by `super::gles_backend` while Metal's private EGL context is current to replay recorded
//! `BlitAction` lists.
//!
//! Uses `super::{backend, constants, gles_backend, gles_readback, gles_symbols, gles_textures,
//! MetalRegion}` and `crate::apple::graphics::opengl`.
//!
//! Main parts, in order: `execute_blit_actions`, `buffer_bytes`, and `copy_exactly` (copies between
//! textures without changing a bit).

use super::backend::BlitAction;
use super::constants::pixel_format_info;
use super::gles_backend::{GlesState, GlesTexture};
use super::gles_compute::{
    GL_BUFFER_UPDATE_BARRIER_BIT, GL_FRAMEBUFFER_BARRIER_BIT, GL_TEXTURE_FETCH_BARRIER_BIT,
    GL_TEXTURE_UPDATE_BARRIER_BIT,
};
use super::gles_joined_depth::copy_joined_depth;
use super::gles_readback::read_texture;
use super::gles_symbols::{
    glBufferSubData, glCopyBufferSubData, GL_ARRAY_BUFFER, GL_COPY_READ_BUFFER, GL_COPY_WRITE_BUFFER,
};
use super::gles_textures::{attach_texture_raw, upload_texture_with_current_context};
use super::gles_views::{refresh, written};
use super::{MetalOrigin, MetalRegion, MetalSize};
use crate::apple::graphics::opengl;

/// Executes recorded Metal blit actions on GLES 3.
pub(super) fn execute_blit_actions(state: &mut GlesState, actions: &[BlitAction]) {
    for action in actions {
        match action {
            BlitAction::CopyBufferToBuffer {
                source_handle,
                source_offset,
                destination_handle,
                destination_offset,
                size,
                ..
            } => {
                state.sync_writes(GL_BUFFER_UPDATE_BARRIER_BIT);
                if let (Some(source), Some(destination)) =
                    (state.buffers.get(source_handle), state.buffers.get(destination_handle))
                {
                    let copy_size = (*size)
                        .min(source.length.saturating_sub(*source_offset))
                        .min(destination.length.saturating_sub(*destination_offset));
                    if copy_size > 0 {
                        state.turned_draws.forget(*destination_handle);
                        state.held_copies.forget(*destination_handle);
                        unsafe {
                            opengl::glBindBuffer(GL_COPY_READ_BUFFER, source.gl_name);
                            opengl::glBindBuffer(GL_COPY_WRITE_BUFFER, destination.gl_name);
                            glCopyBufferSubData(
                                GL_COPY_READ_BUFFER,
                                GL_COPY_WRITE_BUFFER,
                                *source_offset as isize,
                                *destination_offset as isize,
                                copy_size as isize,
                            );
                            opengl::glBindBuffer(GL_COPY_READ_BUFFER, 0);
                            opengl::glBindBuffer(GL_COPY_WRITE_BUFFER, 0);
                        }
                    }
                }
            }
            BlitAction::CopyBufferToTexture {
                source_handle,
                source_offset,
                source_bytes_per_row,
                source_bytes_per_image,
                source_size,
                destination_handle,
                destination_spec,
                destination_slice,
                destination_level,
                destination_origin,
                ..
            } => {
                state.sync_writes(GL_BUFFER_UPDATE_BARRIER_BIT | GL_TEXTURE_UPDATE_BARRIER_BIT);
                refresh(state, *destination_handle);
                let (Some(source), Some(destination)) =
                    (state.buffers.get(source_handle), state.textures.get(destination_handle))
                else {
                    continue;
                };
                let available = source.length.saturating_sub(*source_offset);
                if available == 0 {
                    continue;
                }
                let staging = buffer_bytes(source.gl_name, *source_offset, available);
                upload_texture_with_current_context(
                    destination.gl_name,
                    destination.target,
                    destination_spec,
                    MetalRegion {
                        origin: *destination_origin,
                        size: *source_size,
                    },
                    *destination_level,
                    *destination_slice,
                    &staging,
                    *source_bytes_per_row,
                    *source_bytes_per_image,
                );
                written(state, *destination_handle);
            }
            BlitAction::CopyTextureToBuffer {
                source_handle,
                source_spec,
                source_slice,
                source_level,
                source_origin,
                source_size,
                destination_handle,
                destination_offset,
                destination_bytes_per_row,
                destination_bytes_per_image,
                ..
            } => {
                state.sync_writes(
                    GL_FRAMEBUFFER_BARRIER_BIT
                        | GL_TEXTURE_FETCH_BARRIER_BIT
                        | GL_TEXTURE_UPDATE_BARRIER_BIT
                        | GL_BUFFER_UPDATE_BARRIER_BIT,
                );
                refresh(state, *source_handle);
                let Some(destination) = state.buffers.get(destination_handle) else {
                    continue;
                };
                let destination_name = destination.gl_name;
                let format = pixel_format_info(source_spec.pixel_format);
                let row_stride = (*destination_bytes_per_row).max(source_size.width * format.bytes_per_block);
                let total = (*destination_bytes_per_image)
                    .max(row_stride.saturating_mul(source_size.height))
                    .min(destination.length.saturating_sub(*destination_offset));
                if total == 0 {
                    continue;
                }
                // Start from what the buffer holds, so bytes between and after rows survive.
                let mut pixels = buffer_bytes(destination_name, *destination_offset, total);
                read_texture(
                    state,
                    *source_handle,
                    source_spec,
                    MetalRegion {
                        origin: *source_origin,
                        size: *source_size,
                    },
                    *source_level,
                    *source_slice,
                    &mut pixels,
                    row_stride,
                );
                state.turned_draws.forget(*destination_handle);
                state.held_copies.forget(*destination_handle);
                unsafe {
                    opengl::glBindBuffer(GL_COPY_WRITE_BUFFER, destination_name);
                    glBufferSubData(
                        GL_COPY_WRITE_BUFFER,
                        *destination_offset as isize,
                        total as isize,
                        pixels.as_ptr(),
                    );
                    opengl::glBindBuffer(GL_COPY_WRITE_BUFFER, 0);
                }
            }
            BlitAction::CopyTextureToTexture {
                source_handle,
                source_slice,
                source_level,
                source_origin,
                source_size,
                destination_handle,
                destination_slice,
                destination_level,
                destination_origin,
                ..
            } => {
                state.sync_writes(
                    GL_FRAMEBUFFER_BARRIER_BIT | GL_TEXTURE_FETCH_BARRIER_BIT | GL_TEXTURE_UPDATE_BARRIER_BIT,
                );
                refresh(state, *source_handle);
                refresh(state, *destination_handle);
                let from = (*source_handle, *source_level, *source_slice, *source_origin);
                let to = (
                    *destination_handle,
                    *destination_level,
                    *destination_slice,
                    *destination_origin,
                );
                if copy_joined_depth(state, from, to, *source_size) {
                    written(state, *destination_handle);
                    continue;
                }
                if let (Some(source), Some(destination)) = (
                    state.textures.get(source_handle),
                    state.textures.get(destination_handle),
                ) {
                    let from = (source, *source_level, *source_slice, *source_origin);
                    let to = (destination, *destination_level, *destination_slice, *destination_origin);
                    if copy_exactly(state, from, to, *source_size) {
                        written(state, *destination_handle);
                        continue;
                    }
                    let (source_name, source_target) = (source.gl_name, source.target);
                    let (destination_name, destination_target) = (destination.gl_name, destination.target);
                    unsafe {
                        opengl::glBindFramebuffer(opengl::READ_FRAMEBUFFER, state.read_fbo);
                        attach_texture_raw(
                            opengl::READ_FRAMEBUFFER,
                            opengl::COLOR_ATTACHMENT0,
                            source_name,
                            source_target,
                            *source_level,
                            *source_slice,
                        );
                        opengl::glBindFramebuffer(opengl::DRAW_FRAMEBUFFER, state.draw_fbo);
                        attach_texture_raw(
                            opengl::DRAW_FRAMEBUFFER,
                            opengl::COLOR_ATTACHMENT0,
                            destination_name,
                            destination_target,
                            *destination_level,
                            *destination_slice,
                        );
                        opengl::glDisable(opengl::SCISSOR_TEST);
                        opengl::glBlitFramebuffer(
                            source_origin.x as i32,
                            source_origin.y as i32,
                            (source_origin.x + source_size.width) as i32,
                            (source_origin.y + source_size.height) as i32,
                            destination_origin.x as i32,
                            destination_origin.y as i32,
                            (destination_origin.x + source_size.width) as i32,
                            (destination_origin.y + source_size.height) as i32,
                            opengl::COLOR_BUFFER_BIT,
                            opengl::NEAREST,
                        );
                        opengl::glBindFramebuffer(opengl::READ_FRAMEBUFFER, 0);
                        opengl::glBindFramebuffer(opengl::DRAW_FRAMEBUFFER, 0);
                    }
                    written(state, *destination_handle);
                }
            }
            BlitAction::GenerateMipmaps { texture_handle } => {
                state.sync_writes(GL_TEXTURE_UPDATE_BARRIER_BIT | GL_TEXTURE_FETCH_BARRIER_BIT);
                refresh(state, *texture_handle);
                if let Some(texture) = state.textures.get(texture_handle) {
                    let target = texture.target;
                    unsafe {
                        opengl::glBindTexture(target, texture.gl_name);
                        opengl::glGenerateMipmap(target);
                        opengl::glBindTexture(target, 0);
                    }
                    written(state, *texture_handle);
                }
            }
            BlitAction::FillBuffer {
                buffer_handle,
                location,
                length,
                value,
                ..
            } => {
                state.sync_writes(GL_BUFFER_UPDATE_BARRIER_BIT);
                if let Some(buffer) = state.buffers.get(buffer_handle) {
                    let fill_length = (*length).min(buffer.length.saturating_sub(*location));
                    if fill_length > 0 {
                        state.turned_draws.forget(*buffer_handle);
                        state.held_copies.forget(*buffer_handle);
                        let filled = vec![*value; fill_length];
                        unsafe {
                            opengl::glBindBuffer(GL_ARRAY_BUFFER, buffer.gl_name);
                            glBufferSubData(
                                GL_ARRAY_BUFFER,
                                *location as isize,
                                fill_length as isize,
                                filled.as_ptr(),
                            );
                            opengl::glBindBuffer(GL_ARRAY_BUFFER, 0);
                        }
                    }
                }
            }
        }
    }
}

/// Copies `length` bytes, starting at `offset`, out of a GL buffer.
pub(super) fn buffer_bytes(gl_name: u32, offset: usize, length: usize) -> Vec<u8> {
    let mut bytes = vec![0u8; length];
    unsafe {
        opengl::glBindBuffer(GL_COPY_READ_BUFFER, gl_name);
        let mapped = opengl::glMapBufferRange(GL_COPY_READ_BUFFER, offset as isize, length as isize, 1);
        if mapped != 0 {
            bytes.copy_from_slice(std::slice::from_raw_parts(mapped as *const u8, length));
            opengl::glUnmapBuffer(GL_COPY_READ_BUFFER);
        }
        opengl::glBindBuffer(GL_COPY_READ_BUFFER, 0);
    }
    bytes
}

/// One side of a copy between textures: the texture, its level and slice, and where to start.
type CopyEnd<'a> = (&'a GlesTexture, usize, usize, MetalOrigin);

/// Copies pixels of any format, also depth and compressed ones, when the system can.
fn copy_exactly(state: &GlesState, from: CopyEnd<'_>, to: CopyEnd<'_>, size: MetalSize) -> bool {
    let Some(copy) = state.draw_abilities.copy_image else {
        return false;
    };
    // A slice of an array or a cube's face is OpenGL's third coordinate.
    let place = |(texture, level, slice, origin): CopyEnd<'_>| {
        let start = [origin.x, origin.y, origin.z + slice].map(|at| at as i32);
        (texture.gl_name, texture.target, level as i32, start)
    };
    let (from_name, from_target, from_level, [from_x, from_y, from_z]) = place(from);
    let (to_name, to_target, to_level, [to_x, to_y, to_z]) = place(to);
    let [width, height, depth] = [size.width, size.height, size.depth.max(1)].map(|side| side as i32);
    unsafe {
        while opengl::glGetError() != 0 {}
        copy(
            from_name,
            from_target,
            from_level,
            from_x,
            from_y,
            from_z,
            to_name,
            to_target,
            to_level,
            to_x,
            to_y,
            to_z,
            width,
            height,
            depth,
        );
        opengl::glGetError() == 0
    }
}
