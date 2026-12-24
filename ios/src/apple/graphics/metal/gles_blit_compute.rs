//! OpenGL ES 3 blit copy/mipmap/fill and OpenGL ES 3.1 compute-dispatch execution helpers.
//!
//! Used by `super::gles_backend` while Metal's private EGL context is current to replay recorded
//! `BlitAction` and `ComputeAction` lists.
//!
//! Uses `super::{backend, constants, gles_backend, gles_draw, gles_symbols, gles_textures,
//! MetalRegion}` and `crate::apple::graphics::opengl`.
//!
//! Main parts, in order: barrier constant, `execute_blit_actions`, and `execute_compute_actions`.

use std::collections::HashMap;

use super::backend::{BlitAction, BoundBuffer, ComputeAction};
use super::constants::pixel_format_info;
use super::gles_backend::GlesState;
use super::gles_draw::{bind_stage_texture_and_sampler, update_buffer_offset, update_buffer_slot};
use super::gles_symbols::{
    glBindBufferRange, glBufferData, glBufferSubData, glCopyBufferSubData, texture_target_for, GL_ARRAY_BUFFER,
    GL_COPY_READ_BUFFER, GL_COPY_WRITE_BUFFER, GL_DYNAMIC_DRAW, GL_SHADER_STORAGE_BUFFER, GL_TEXTURE_TWO_DIMENSIONAL,
};
use super::gles_textures::{
    attach_texture_raw, read_texture_with_current_context, upload_texture_with_current_context,
};
use super::MetalRegion;
use crate::apple::graphics::opengl::{self, Enum};

const GL_ALL_BARRIER_BITS: u32 = 0xFFFF_FFFF;
const GL_WRITE_ONLY: Enum = 0x88B9;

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
                if let (Some(source), Some(destination)) =
                    (state.buffers.get(source_handle), state.buffers.get(destination_handle))
                {
                    let copy_size = (*size)
                        .min(source.length.saturating_sub(*source_offset))
                        .min(destination.length.saturating_sub(*destination_offset));
                    if copy_size > 0 {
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
                let (Some(source), Some(destination)) =
                    (state.textures.get(source_handle), state.buffers.get(destination_handle))
                else {
                    continue;
                };
                let format = pixel_format_info(source_spec.pixel_format);
                let row_stride = (*destination_bytes_per_row).max(source_size.width * format.bytes_per_block);
                let total = (*destination_bytes_per_image)
                    .max(row_stride.saturating_mul(source_size.height))
                    .min(destination.length.saturating_sub(*destination_offset));
                if total == 0 {
                    continue;
                }
                // Start from what the buffer holds, so bytes between and after rows survive.
                let mut pixels = buffer_bytes(destination.gl_name, *destination_offset, total);
                read_texture_with_current_context(
                    state.read_fbo,
                    source.gl_name,
                    source.target,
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
                unsafe {
                    opengl::glBindBuffer(GL_COPY_WRITE_BUFFER, destination.gl_name);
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
                if let (Some(source), Some(destination)) = (
                    state.textures.get(source_handle),
                    state.textures.get(destination_handle),
                ) {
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
                }
            }
            BlitAction::GenerateMipmaps {
                texture_handle,
                texture_type,
            } => {
                if let Some(texture) = state.textures.get(texture_handle) {
                    let target = texture_target_for(*texture_type);
                    unsafe {
                        opengl::glBindTexture(target, texture.gl_name);
                        opengl::glGenerateMipmap(target);
                        opengl::glBindTexture(target, 0);
                    }
                }
            }
            BlitAction::FillBuffer {
                buffer_handle,
                location,
                length,
                value,
                ..
            } => {
                if let Some(buffer) = state.buffers.get(buffer_handle) {
                    let fill_length = (*length).min(buffer.length.saturating_sub(*location));
                    if fill_length > 0 {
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
fn buffer_bytes(gl_name: u32, offset: usize, length: usize) -> Vec<u8> {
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

/// Binds level 0 of a texture to image unit `unit` for a compute shader to write.
fn bind_written_image(state: &GlesState, slot: Option<&(u64, usize)>, unit: u32, format: Enum) {
    let Some(texture) = slot.and_then(|(handle, _)| state.textures.get(handle)) else {
        return;
    };
    let Some(address) = opengl::core_function("glBindImageTexture") else {
        return;
    };
    // All layers of a cube, array or 3D texture are bound at once.
    let layered = u8::from(texture.target != GL_TEXTURE_TWO_DIMENSIONAL);
    unsafe {
        let bind: unsafe extern "C" fn(u32, u32, i32, u8, i32, Enum, Enum) = std::mem::transmute(address);
        bind(unit, texture.gl_name, 0, layered, 0, GL_WRITE_ONLY, format);
    }
}

/// Executes recorded Metal compute actions when OpenGL ES 3.1 compute functions exist.
pub(super) fn execute_compute_actions(state: &mut GlesState, actions: &[ComputeAction]) {
    let Some(dispatch_address) = opengl::core_function("glDispatchCompute") else {
        return;
    };
    let dispatch: unsafe extern "C" fn(u32, u32, u32) = unsafe { std::mem::transmute(dispatch_address) };
    let barrier_address = opengl::core_function("glMemoryBarrier");

    let mut pipeline_handle = 0u64;
    let mut buffers: HashMap<usize, BoundBuffer> = HashMap::new();
    let mut textures: HashMap<usize, (u64, usize)> = HashMap::new();
    let mut samplers: HashMap<usize, u64> = HashMap::new();

    for action in actions {
        match action {
            ComputeAction::SetPipeline(handle) => pipeline_handle = *handle,
            ComputeAction::SetBuffer { index, binding } => update_buffer_slot(&mut buffers, *index, binding.clone()),
            ComputeAction::SetBufferOffset { index, offset } => update_buffer_offset(&mut buffers, *index, *offset),
            ComputeAction::SetTexture {
                index,
                handle,
                texture_type,
            } => {
                textures.insert(*index, (*handle, *texture_type));
            }
            ComputeAction::SetSampler { index, handle } => {
                samplers.insert(*index, *handle);
            }
            ComputeAction::DispatchThreadgroups { grid_size, .. } => {
                let Some((program, block_list, texture_list)) =
                    state.compute_pipelines.get(&pipeline_handle).map(|pipeline| {
                        (
                            pipeline.program,
                            pipeline
                                .blocks
                                .iter()
                                .map(|block| (block.metal_index, block.binding_point))
                                .collect::<Vec<_>>(),
                            pipeline
                                .textures
                                .iter()
                                .map(|texture| {
                                    (
                                        texture.metal_index,
                                        texture.texture_unit,
                                        texture.default_target,
                                        texture.image_format,
                                    )
                                })
                                .collect::<Vec<_>>(),
                        )
                    })
                else {
                    continue;
                };
                unsafe { opengl::glUseProgram(program) };
                for (slot_index, (metal_index, binding_point)) in block_list.into_iter().enumerate() {
                    if let Some(bound) = buffers.get(&metal_index) {
                        match bound {
                            BoundBuffer::DeviceBuffer {
                                handle,
                                offset,
                                total_length,
                                ..
                            } => {
                                if let Some(gl_buffer) = state.buffers.get(handle) {
                                    let size = total_length.saturating_sub(*offset).max(4);
                                    unsafe {
                                        glBindBufferRange(
                                            GL_SHADER_STORAGE_BUFFER,
                                            binding_point,
                                            gl_buffer.gl_name,
                                            *offset as isize,
                                            size as isize,
                                        );
                                    }
                                }
                            }
                            BoundBuffer::InlineBytes(bytes) => {
                                let scratch = state.scratch_ubo(slot_index);
                                let size = bytes.len().max(16);
                                let mut padded = vec![0u8; size];
                                padded[..bytes.len()].copy_from_slice(bytes);
                                unsafe {
                                    opengl::glBindBuffer(GL_SHADER_STORAGE_BUFFER, scratch);
                                    glBufferData(
                                        GL_SHADER_STORAGE_BUFFER,
                                        size as isize,
                                        padded.as_ptr(),
                                        GL_DYNAMIC_DRAW,
                                    );
                                    glBindBufferRange(
                                        GL_SHADER_STORAGE_BUFFER,
                                        binding_point,
                                        scratch,
                                        0,
                                        size as isize,
                                    );
                                }
                            }
                        }
                    }
                }
                for (metal_index, unit, target, image_format) in texture_list {
                    match image_format {
                        Some(format) => bind_written_image(state, textures.get(&metal_index), unit, format),
                        None => bind_stage_texture_and_sampler(state, &textures, &samplers, metal_index, unit, target),
                    }
                }
                unsafe {
                    dispatch(grid_size.width as u32, grid_size.height as u32, grid_size.depth as u32);
                    if let Some(address) = barrier_address {
                        let barrier: unsafe extern "C" fn(u32) = std::mem::transmute(address);
                        barrier(GL_ALL_BARRIER_BITS);
                    }
                    opengl::glUseProgram(0);
                }
            }
        }
    }
}
