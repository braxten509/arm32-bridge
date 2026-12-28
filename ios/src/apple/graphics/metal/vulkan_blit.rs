//! The copies, fills and mipmaps of an `MTLBlitCommandEncoder` over Vulkan.
//!
//! Used by `super::vulkan_backend` and `super::vulkan_transfer` (textures that follow buffers). Uses
//! `super::{backend, vulkan_formats, vulkan_transfer}` and `crate::apple::graphics::vulkan`.
//!
//! Main parts, in order: `run`, buffer copies and fills, `buffer_to_texture`, `texture_to_buffer`,
//! texture copies and mipmaps.

use ash::vk;

use super::backend::BlitAction;
use super::constants::pixel_format_info;
use super::vulkan_backend::State;
use super::vulkan_formats::Opening;
use super::vulkan_transfer::{self, has_both, spot, Layout, Part, Rows, Spot};
use super::{vulkan_readback, MetalRegion};
use crate::apple::graphics::vulkan::transient;

pub(super) fn run(state: &mut State, actions: &[BlitAction]) -> Result<(), String> {
    for action in actions {
        one(state, action)?;
    }
    Ok(())
}

fn one(state: &mut State, action: &BlitAction) -> Result<(), String> {
    match *action {
        BlitAction::CopyBufferToBuffer {
            source_handle,
            source_offset,
            destination_handle,
            destination_offset,
            size,
        } => copy_bytes(
            state,
            (source_handle, source_offset),
            (destination_handle, destination_offset),
            size,
        ),
        BlitAction::CopyBufferToTexture {
            source_handle,
            source_offset,
            source_bytes_per_row,
            source_bytes_per_image,
            source_size,
            destination_handle,
            destination_slice,
            destination_level,
            destination_origin,
            ..
        } => {
            let rows = Rows {
                bytes_per_row: source_bytes_per_row,
                bytes_per_image: source_bytes_per_image,
            };
            let part = Part {
                level: destination_level,
                slice: destination_slice,
                region: MetalRegion {
                    origin: destination_origin,
                    size: source_size,
                },
            };
            buffer_to_texture(state, source_handle, source_offset, rows, destination_handle, part)?;
            vulkan_transfer::written(state, destination_handle)
        }
        BlitAction::CopyTextureToBuffer {
            source_handle,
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
            let rows = Rows {
                bytes_per_row: destination_bytes_per_row,
                bytes_per_image: destination_bytes_per_image,
            };
            let part = Part {
                level: source_level,
                slice: source_slice,
                region: MetalRegion {
                    origin: source_origin,
                    size: source_size,
                },
            };
            texture_to_buffer(state, source_handle, part, destination_handle, destination_offset, rows)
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
        } => {
            let from = Part {
                level: source_level,
                slice: source_slice,
                region: MetalRegion {
                    origin: source_origin,
                    size: source_size,
                },
            };
            let to = Part {
                level: destination_level,
                slice: destination_slice,
                region: MetalRegion {
                    origin: destination_origin,
                    size: source_size,
                },
            };
            copy_texture(state, source_handle, from, destination_handle, to)?;
            vulkan_transfer::written(state, destination_handle)
        }
        BlitAction::GenerateMipmaps { texture_handle } => mipmaps(state, texture_handle),
        BlitAction::FillBuffer {
            buffer_handle,
            location,
            length,
            value,
        } => fill(state, buffer_handle, location, length, value),
    }
}

/// Copies between buffers; ranges that overlap go through a third place.
fn copy_bytes(state: &mut State, from: (u64, usize), to: (u64, usize), size: usize) -> Result<(), String> {
    let (Some(&source), Some(&destination)) = (state.buffers.get(&from.0), state.buffers.get(&to.0)) else {
        return Ok(());
    };
    let size = size
        .min((source.length as usize).saturating_sub(from.1))
        .min((destination.length as usize).saturating_sub(to.1)) as u64;
    if size == 0 {
        return Ok(());
    }
    let (from_offset, to_offset) = (from.1 as u64, to.1 as u64);
    let overlaps = from.0 == to.0 && from_offset < to_offset + size && to_offset < from_offset + size;
    let steps = if overlaps {
        let aside = state.slice(size)?;
        vec![
            (source.buffer, from_offset, aside.buffer, aside.offset),
            (aside.buffer, aside.offset, destination.buffer, to_offset),
        ]
    } else {
        vec![(source.buffer, from_offset, destination.buffer, to_offset)]
    };
    for (from_buffer, src_offset, to_buffer, dst_offset) in steps {
        let commands = state.barrier()?;
        let region = [vk::BufferCopy {
            src_offset,
            dst_offset,
            size,
        }];
        unsafe {
            state
                .device
                .logical
                .cmd_copy_buffer(commands, from_buffer, to_buffer, &region);
        }
    }
    state.barrier()?;
    Ok(())
}

fn fill(state: &mut State, handle: u64, location: usize, length: usize, value: u8) -> Result<(), String> {
    let Some(&buffer) = state.buffers.get(&handle) else {
        return Ok(());
    };
    let start = (location as u64).min(buffer.length);
    let end = (location as u64).saturating_add(length as u64).min(buffer.length);
    // Vulkan fills whole words; the odd bytes at either end are copied.
    let words_start = start.next_multiple_of(4).min(end);
    let words_end = words_start + (end - words_start) / 4 * 4;
    let commands = state.barrier()?;
    if words_end > words_start {
        let word = u32::from_le_bytes([value; 4]);
        unsafe {
            state
                .device
                .logical
                .cmd_fill_buffer(commands, buffer.buffer, words_start, words_end - words_start, word);
        }
    }
    let edges = [(start, words_start), (words_end, end)];
    for (first, past) in edges.into_iter().filter(|(first, past)| past > first) {
        let slice = state.slice(past - first)?;
        transient::write(&slice, 0, &vec![value; (past - first) as usize]);
        let commands = state.barrier()?;
        let region = [vk::BufferCopy {
            src_offset: slice.offset,
            dst_offset: first,
            size: past - first,
        }];
        unsafe {
            state
                .device
                .logical
                .cmd_copy_buffer(commands, slice.buffer, buffer.buffer, &region);
        }
    }
    state.barrier()?;
    Ok(())
}

/// Whether a copy between these needs the processor: packed bytes to open, or two aspects to take apart.
fn needs_processor(spot: &Spot) -> bool {
    spot.stored.opening != Opening::None || has_both(spot.stored)
}

/// The bytes a region takes in a buffer, from `offset` on.
fn span(layout: &Layout) -> usize {
    let rows = layout.rows * layout.images;
    if rows == 0 {
        return 0;
    }
    layout.start_of(rows - 1).saturating_add(layout.row_bytes)
}

pub(super) fn buffer_to_texture(
    state: &mut State,
    buffer: u64,
    offset: usize,
    rows: Rows,
    texture: u64,
    part: Part,
) -> Result<(), String> {
    let Some(&source) = state.buffers.get(&buffer) else {
        return Ok(());
    };
    let Some(found) = state.textures.get(&texture) else {
        return Ok(());
    };
    let pixel_format = found.spec.pixel_format;
    let layout = Layout::new(pixel_format, part, rows);
    let room = (source.length as usize).saturating_sub(offset);
    if found.picture == 0 {
        let link = found.linked;
        let format = pixel_format_info(pixel_format);
        let start = part.region.origin.x * format.bytes_per_block;
        return match (link, state.own_texel_bytes(texture)) {
            (Some(link), _) => copy_bytes(
                state,
                (buffer, offset),
                (link.buffer, link.offset + start),
                layout.row_bytes,
            ),
            (None, Some(own)) => {
                let length = layout
                    .row_bytes
                    .min(room)
                    .min((own.length as usize).saturating_sub(start)) as u64;
                if length == 0 {
                    return Ok(());
                }
                let commands = state.barrier()?;
                let region = [vk::BufferCopy {
                    src_offset: offset as u64,
                    dst_offset: start as u64,
                    size: length,
                }];
                unsafe {
                    state
                        .device
                        .logical
                        .cmd_copy_buffer(commands, source.buffer, own.buffer, &region);
                }
                state.barrier()?;
                Ok(())
            }
            (None, None) => Ok(()),
        };
    }
    let Some(spot) = spot(state, texture, part) else {
        return Ok(());
    };
    if needs_processor(&spot) || matches!(spot.stored.opening, Opening::Pvrtc(_)) {
        state.finish()?;
        let length = if let Opening::Pvrtc(_) = spot.stored.opening {
            room
        } else {
            span(&layout).min(room)
        };
        // SAFETY: the range lies inside the mapping, and the chip is idle.
        let bytes = unsafe {
            std::slice::from_raw_parts(source.allocation.mapped.add(offset.min(source.length as usize)), length)
        };
        return vulkan_transfer::upload(state, texture, part, bytes, rows);
    }
    if span(&layout) > room {
        return Err("Vulkan: a copy reads past its source buffer".to_string());
    }
    let format = pixel_format_info(pixel_format);
    let slice = state.slice(layout.tight_bytes() as u64)?;
    let regions: Vec<vk::BufferCopy> = (0..layout.rows * layout.images)
        .map(|row| vk::BufferCopy {
            src_offset: (offset + layout.start_of(row)) as u64,
            dst_offset: slice.offset + (row * layout.row_bytes) as u64,
            size: layout.row_bytes as u64,
        })
        .collect();
    let commands = state.barrier()?;
    unsafe {
        state
            .device
            .logical
            .cmd_copy_buffer(commands, source.buffer, slice.buffer, &regions);
    }
    let commands = state.barrier()?;
    let row_length = part.region.size.width.div_ceil(format.block_width) * format.block_width;
    let region = [spot.copy(
        spot.stored.aspect,
        slice.offset,
        row_length,
        layout.rows * format.block_height,
    )];
    unsafe {
        state.device.logical.cmd_copy_buffer_to_image(
            commands,
            slice.buffer,
            spot.image,
            vk::ImageLayout::GENERAL,
            &region,
        );
    }
    state.barrier()?;
    Ok(())
}

pub(super) fn texture_to_buffer(
    state: &mut State,
    texture: u64,
    part: Part,
    buffer: u64,
    offset: usize,
    rows: Rows,
) -> Result<(), String> {
    let Some(&destination) = state.buffers.get(&buffer) else {
        return Ok(());
    };
    let Some(found) = state.textures.get(&texture) else {
        return Ok(());
    };
    let pixel_format = found.spec.pixel_format;
    let multisampled = found.spec.sample_count > 1;
    let layout = Layout::new(pixel_format, part, rows);
    let room = (destination.length as usize).saturating_sub(offset);
    let found_spot = spot(state, texture, part);
    let direct = found_spot.filter(|spot| !needs_processor(spot) && !multisampled);
    let Some(spot) = direct else {
        state.finish()?;
        let length = span(&layout).min(room);
        if length == 0 {
            return Ok(());
        }
        let mut bytes = vec![0; length];
        // SAFETY: the range lies inside the mapping, and the chip is idle.
        unsafe {
            std::ptr::copy_nonoverlapping(destination.allocation.mapped.add(offset), bytes.as_mut_ptr(), length);
        }
        vulkan_transfer::read(state, texture, part, &mut bytes, rows)?;
        state.finish()?;
        unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), destination.allocation.mapped.add(offset), length) };
        return Ok(());
    };
    if span(&layout) > room {
        return Err("Vulkan: a copy writes past its destination buffer".to_string());
    }
    let format = pixel_format_info(pixel_format);
    let slice = state.slice(layout.tight_bytes() as u64)?;
    let row_length = part.region.size.width.div_ceil(format.block_width) * format.block_width;
    let region = [spot.copy(
        spot.stored.aspect,
        slice.offset,
        row_length,
        layout.rows * format.block_height,
    )];
    let commands = state.barrier()?;
    unsafe {
        state.device.logical.cmd_copy_image_to_buffer(
            commands,
            spot.image,
            vk::ImageLayout::GENERAL,
            slice.buffer,
            &region,
        );
    }
    let regions: Vec<vk::BufferCopy> = (0..layout.rows * layout.images)
        .map(|row| vk::BufferCopy {
            src_offset: slice.offset + (row * layout.row_bytes) as u64,
            dst_offset: (offset + layout.start_of(row)) as u64,
            size: layout.row_bytes as u64,
        })
        .collect();
    let commands = state.barrier()?;
    unsafe {
        state
            .device
            .logical
            .cmd_copy_buffer(commands, slice.buffer, destination.buffer, &regions);
    }
    state.barrier()?;
    Ok(())
}

fn copy_texture(state: &mut State, source: u64, from: Part, destination: u64, to: Part) -> Result<(), String> {
    let (Some(first), Some(second)) = (spot(state, source, from), spot(state, destination, to)) else {
        return Ok(());
    };
    let samples = |handle: u64| {
        state
            .textures
            .get(&handle)
            .map_or(1, |texture| texture.spec.sample_count)
    };
    let same = first.stored.format == second.stored.format;
    let sized = first.stored.opening == second.stored.opening
        && first.stored.bytes == second.stored.bytes
        && first.stored.block == second.stored.block
        && first.stored.aspect == vk::ImageAspectFlags::COLOR
        && second.stored.aspect == vk::ImageAspectFlags::COLOR;
    if (same || sized) && samples(source) == samples(destination) {
        let extent = vk::Extent3D {
            width: first.extent.width.min(second.extent.width),
            height: first.extent.height.min(second.extent.height),
            depth: first.extent.depth.min(second.extent.depth),
        };
        let layers = |spot: &Spot| vk::ImageSubresourceLayers {
            aspect_mask: spot.stored.aspect,
            mip_level: spot.mip,
            base_array_layer: spot.layer,
            layer_count: 1,
        };
        let region = [vk::ImageCopy {
            src_subresource: layers(&first),
            src_offset: first.offset,
            dst_subresource: layers(&second),
            dst_offset: second.offset,
            extent,
        }];
        let commands = state.barrier()?;
        unsafe {
            state.device.logical.cmd_copy_image(
                commands,
                first.image,
                vk::ImageLayout::GENERAL,
                second.image,
                vk::ImageLayout::GENERAL,
                &region,
            );
        }
        state.barrier()?;
        if first.stored.opening.keeps_blocks() {
            vulkan_readback::copy(state, (source, from), (destination, to));
        }
        return Ok(());
    }
    // Different kinds of pixels: through the game's own layout on the processor.
    let Some(format) = state.textures.get(&source).map(|texture| texture.spec.pixel_format) else {
        return Ok(());
    };
    let layout = Layout::new(format, from, Rows::default());
    let mut bytes = vec![0; layout.tight_bytes()];
    vulkan_transfer::read(state, source, from, &mut bytes, Rows::default())?;
    vulkan_transfer::upload(state, destination, to, &bytes, Rows::default())
}

/// Fills every level below the first from the one above it.
fn mipmaps(state: &mut State, handle: u64) -> Result<(), String> {
    let Some(texture) = state.textures.get(&handle) else {
        return Ok(());
    };
    let Some(picture) = state.pictures.get(&texture.picture) else {
        return Ok(());
    };
    let uses = state.device.format_uses(texture.format);
    let blits = vk::FormatFeatureFlags::BLIT_SRC | vk::FormatFeatureFlags::BLIT_DST;
    if !uses.contains(blits) || picture.stored.aspect != vk::ImageAspectFlags::COLOR {
        return Ok(());
    }
    let filter = if uses.contains(vk::FormatFeatureFlags::SAMPLED_IMAGE_FILTER_LINEAR) {
        vk::Filter::LINEAR
    } else {
        vk::Filter::NEAREST
    };
    let (image, width, height, depth) = (picture.image, picture.width, picture.height, picture.depth);
    let (base_level, levels) = (texture.base_level, texture.levels);
    let (base_layer, layers) = (texture.base_layer, texture.layers);
    for level in base_level + 1..base_level + levels {
        let corner = |level: u32| vk::Offset3D {
            x: (width >> level).max(1) as i32,
            y: (height >> level).max(1) as i32,
            z: (depth >> level).max(1) as i32,
        };
        let part = |level: u32| vk::ImageSubresourceLayers {
            aspect_mask: vk::ImageAspectFlags::COLOR,
            mip_level: level,
            base_array_layer: base_layer,
            layer_count: layers,
        };
        let blit = [vk::ImageBlit {
            src_subresource: part(level - 1),
            src_offsets: [vk::Offset3D::default(), corner(level - 1)],
            dst_subresource: part(level),
            dst_offsets: [vk::Offset3D::default(), corner(level)],
        }];
        let commands = state.barrier()?;
        unsafe {
            state.device.logical.cmd_blit_image(
                commands,
                image,
                vk::ImageLayout::GENERAL,
                image,
                vk::ImageLayout::GENERAL,
                &blit,
                filter,
            );
        }
    }
    state.barrier()?;
    Ok(())
}
