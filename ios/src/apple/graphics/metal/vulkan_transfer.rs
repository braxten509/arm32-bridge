//! Bytes into and out of textures, through memory the processor and the chip both see.
//!
//! Used by `super::vulkan_backend` (uploads and reads), `super::vulkan_blit` and the files that draw or
//! compute into textures linked to buffers. Uses `super::{vulkan_formats, vulkan_textures}` and
//! `crate::apple::graphics::vulkan`.
//!
//! Main parts, in order: `Part`, `Rows`, the game's layout of a region, `upload`, `read`, and the
//! textures that follow a buffer.

use ash::vk;

use super::constants::pixel_format_info;
use super::transfer_layout::TransferLayout;
use super::vulkan_backend::State;
use super::vulkan_formats::{open_packed, Opening, Stored};
use super::vulkan_textures::TEXTURE_TYPE_THREE_DIMENSIONAL;
use super::vulkan_widening::{narrow, widen};
use super::{vulkan_blit, vulkan_readback, MetalRegion};
use crate::apple::graphics::pvrtc;
use crate::apple::graphics::vulkan::transient;

const DEPTH24_STENCIL8: usize = 255;
const DEPTH32_STENCIL8: usize = 260;
const MOST_DEPTH24: f32 = 16_777_215.0;

/// A region of one level and slice of a texture.
#[derive(Clone, Copy)]
pub(super) struct Part {
    pub(super) level: usize,
    pub(super) slice: usize,
    pub(super) region: MetalRegion,
}

/// How a game laid the rows and images out; 0 means one right after another.
#[derive(Clone, Copy, Default)]
pub(super) struct Rows {
    pub(super) bytes_per_row: usize,
    pub(super) bytes_per_image: usize,
}

/// Where in a picture a copy goes, and what it holds there.
#[derive(Clone, Copy)]
pub(super) struct Spot {
    pub(super) image: vk::Image,
    pub(super) stored: Stored,
    pub(super) mip: u32,
    pub(super) layer: u32,
    pub(super) offset: vk::Offset3D,
    pub(super) extent: vk::Extent3D,
}

impl Spot {
    /// One copy of `aspect` between this place and `buffer`, whose rows are `row_length` pixels apart.
    pub(super) fn copy(
        &self,
        aspect: vk::ImageAspectFlags,
        buffer_offset: u64,
        row_length: usize,
        image_height: usize,
    ) -> vk::BufferImageCopy {
        vk::BufferImageCopy {
            buffer_offset,
            buffer_row_length: row_length as u32,
            buffer_image_height: image_height as u32,
            image_subresource: vk::ImageSubresourceLayers {
                aspect_mask: aspect,
                mip_level: self.mip,
                base_array_layer: self.layer,
                layer_count: 1,
            },
            image_offset: self.offset,
            image_extent: self.extent,
        }
    }
}

/// Finds the place in a picture, clipped to the level; `None` if nothing of it lies inside.
pub(super) fn spot(state: &State, handle: u64, part: Part) -> Option<Spot> {
    let texture = state.textures.get(&handle)?;
    let picture = state.pictures.get(&texture.picture)?;
    if part.level as u32 >= texture.levels {
        return None;
    }
    let mip = texture.base_level + part.level as u32;
    let deep = texture.spec.texture_type == TEXTURE_TYPE_THREE_DIMENSIONAL;
    let (origin, size) = (part.region.origin, part.region.size);
    let side = |full: u32| (full >> mip).max(1) as usize;
    let inside = |start: usize, length: usize, limit: usize| length.min(limit.saturating_sub(start)) as u32;
    let slice = if deep { 0 } else { u32::try_from(part.slice).ok()? };
    if slice >= texture.layers.max(1) {
        return None;
    }
    let extent = vk::Extent3D {
        width: inside(origin.x, size.width, side(picture.width)),
        height: inside(origin.y, size.height, side(picture.height)),
        depth: inside(origin.z, size.depth.max(1), side(picture.depth)),
    };
    if extent.width == 0 || extent.height == 0 || extent.depth == 0 {
        return None;
    }
    Some(Spot {
        image: picture.image,
        stored: picture.stored,
        mip,
        layer: texture.base_layer + slice,
        offset: vk::Offset3D {
            x: origin.x as i32,
            y: origin.y as i32,
            z: origin.z as i32,
        },
        extent,
    })
}

/// How a region lies in the game's memory, without the gaps.
pub(super) struct Layout {
    pub(super) row_bytes: usize,
    pub(super) rows: usize,
    pub(super) images: usize,
    shared: TransferLayout,
}

impl Layout {
    pub(super) fn new(pixel_format: usize, part: Part, given: Rows) -> Self {
        let shared = TransferLayout::new(
            pixel_format,
            part.region.size,
            given.bytes_per_row,
            given.bytes_per_image,
        );
        Self {
            row_bytes: shared.row_bytes,
            rows: shared.rows,
            images: shared.images,
            shared,
        }
    }

    pub(super) fn checked(pixel_format: usize, part: Part, given: Rows) -> Result<Self, String> {
        let shared = TransferLayout::checked(
            pixel_format,
            part.region.size,
            given.bytes_per_row,
            given.bytes_per_image,
        )
        .ok_or_else(|| "Vulkan: invalid buffer-texture copy stride or size".to_string())?;
        Ok(Self {
            row_bytes: shared.row_bytes,
            rows: shared.rows,
            images: shared.images,
            shared,
        })
    }

    pub(super) fn tight_bytes(&self) -> usize {
        self.row_bytes * self.rows * self.images
    }

    pub(super) fn span_bytes(&self) -> Result<usize, String> {
        self.shared
            .span_bytes()
            .ok_or_else(|| "Vulkan: copy span exceeds slice limit".to_string())
    }

    pub(super) fn start_of(&self, row: usize) -> usize {
        self.shared.start_of(row)
    }
}

/// Collects the rows of a region without their gaps; what the game's bytes lack stays zero.
fn gather(bytes: &[u8], layout: &Layout) -> Vec<u8> {
    let mut tight = vec![0u8; layout.tight_bytes()];
    for (row, into) in tight.chunks_exact_mut(layout.row_bytes.max(1)).enumerate() {
        let from = bytes.get(layout.shared.start_of(row)..).unwrap_or_default();
        let length = from.len().min(into.len());
        into[..length].copy_from_slice(&from[..length]);
    }
    tight
}

pub(super) fn scatter(tight: &[u8], output: &mut [u8], layout: &Layout) {
    for (row, from) in tight.chunks_exact(layout.row_bytes.max(1)).enumerate() {
        let Some(into) = output.get_mut(layout.shared.start_of(row)..) else {
            break;
        };
        let length = into.len().min(from.len());
        into[..length].copy_from_slice(&from[..length]);
    }
}

/// One aspect's bytes, laid out as Vulkan copies them.
struct Plane {
    aspect: vk::ImageAspectFlags,
    bytes: Vec<u8>,
}

/// Whether a picture keeps depth and stencil, which are copied one after the other.
pub(super) fn has_both(stored: Stored) -> bool {
    stored
        .aspect
        .contains(vk::ImageAspectFlags::DEPTH | vk::ImageAspectFlags::STENCIL)
}

/// Splits the pixels of a depth and stencil format into the two parts Vulkan copies.
fn split(pixel_format: usize, stored: Stored, tight: &[u8]) -> Vec<Plane> {
    let size = if pixel_format == DEPTH32_STENCIL8 { 8 } else { 4 };
    let stencil_at = if pixel_format == DEPTH32_STENCIL8 { 4 } else { 3 };
    let to_float = pixel_format == DEPTH24_STENCIL8 && stored.format == vk::Format::D32_SFLOAT_S8_UINT;
    let mut depth = Vec::with_capacity(tight.len() / size * 4);
    let mut stencil = Vec::with_capacity(tight.len() / size);
    for pixel in tight.chunks_exact(size) {
        let word = [pixel[0], pixel[1], pixel[2], pixel[3]];
        if to_float {
            let value = (u32::from_le_bytes(word) & 0x00FF_FFFF) as f32 / MOST_DEPTH24;
            depth.extend_from_slice(&value.to_le_bytes());
        } else {
            depth.extend_from_slice(&word);
        }
        stencil.push(pixel[stencil_at]);
    }
    vec![
        Plane {
            aspect: vk::ImageAspectFlags::DEPTH,
            bytes: depth,
        },
        Plane {
            aspect: vk::ImageAspectFlags::STENCIL,
            bytes: stencil,
        },
    ]
}

/// The reverse of `split`.
fn join(pixel_format: usize, stored: Stored, depth: &[u8], stencil: &[u8]) -> Vec<u8> {
    let size = if pixel_format == DEPTH32_STENCIL8 { 8 } else { 4 };
    let stencil_at = if pixel_format == DEPTH32_STENCIL8 { 4 } else { 3 };
    let from_float = pixel_format == DEPTH24_STENCIL8 && stored.format == vk::Format::D32_SFLOAT_S8_UINT;
    let mut joined = vec![0u8; stencil.len() * size];
    for ((pixel, value), &mark) in joined.chunks_exact_mut(size).zip(depth.chunks_exact(4)).zip(stencil) {
        let mut word = [value[0], value[1], value[2], value[3]];
        if from_float {
            let value = f32::from_le_bytes(word).clamp(0.0, 1.0);
            word = ((value * MOST_DEPTH24).round() as u32).to_le_bytes();
        }
        pixel[..4].copy_from_slice(&word);
        pixel[stencil_at] = mark;
    }
    joined
}

/// Writes the game's bytes into a region of a texture, in its turn among the recorded commands.
pub(super) fn upload(state: &mut State, handle: u64, part: Part, bytes: &[u8], rows: Rows) -> Result<(), String> {
    let Some(texture) = state.textures.get(&handle) else {
        return Ok(());
    };
    let pixel_format = texture.spec.pixel_format;
    if texture.picture == 0 {
        return write_texels(state, handle, part, bytes);
    }
    let Some(spot) = spot(state, handle, part) else {
        return Ok(());
    };
    let format = pixel_format_info(pixel_format);
    let layout = Layout::new(pixel_format, part, rows);
    let size = part.region.size;
    // The rows as the buffer given to Vulkan holds them, in pixels.
    let mut row_length = size.width.div_ceil(format.block_width) * format.block_width;
    let mut image_height = layout.rows * format.block_height;
    let planes = match spot.stored.opening {
        Opening::None => {
            let tight = gather(bytes, &layout);
            if has_both(spot.stored) {
                split(pixel_format, spot.stored, &tight)
            } else {
                vec![Plane {
                    aspect: spot.stored.aspect,
                    bytes: tight,
                }]
            }
        }
        Opening::Widened(wider) => {
            (row_length, image_height) = (size.width, size.height);
            vec![Plane {
                aspect: spot.stored.aspect,
                bytes: widen(wider, &gather(bytes, &layout)),
            }]
        }
        opening => {
            (row_length, image_height) = (size.width, size.height);
            let block = (format.block_width, format.block_height);
            let mut opened = Vec::new();
            if let Opening::Pvrtc(two_bits) = opening {
                // PVRTC has no rows: the whole image comes at once.
                let needed = pvrtc::size(size.width as u32, size.height as u32, two_bits);
                let given = bytes
                    .get(..needed)
                    .ok_or_else(|| "Vulkan: PVRTC bytes too few".to_string())?;
                opened = open_packed(opening, given, size.width, size.height, block)
                    .ok_or_else(|| "Vulkan: a packed texture does not open".to_string())?;
                vulkan_readback::keep(state, handle, &spot, &layout, given);
            } else {
                let tight = gather(bytes, &layout);
                if opening != Opening::Alpha {
                    vulkan_readback::keep(state, handle, &spot, &layout, &tight);
                }
                let image_bytes = (layout.row_bytes * layout.rows).max(1);
                for image in tight.chunks_exact(image_bytes) {
                    let pixels = open_packed(opening, image, size.width, size.height, block)
                        .ok_or_else(|| "Vulkan: a packed texture does not open".to_string())?;
                    opened.extend_from_slice(&pixels);
                }
            }
            vec![Plane {
                aspect: spot.stored.aspect,
                bytes: opened,
            }]
        }
    };
    for plane in planes {
        let slice = state.slice(plane.bytes.len() as u64)?;
        transient::write(&slice, 0, &plane.bytes);
        let commands = state.barrier()?;
        let region = [spot.copy(plane.aspect, slice.offset, row_length, image_height)];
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
    }
    Ok(())
}

/// Reads a region of a texture into the game's memory, once everything recorded so far has run.
pub(super) fn read(state: &mut State, handle: u64, part: Part, output: &mut [u8], rows: Rows) -> Result<(), String> {
    let Some(texture) = state.textures.get(&handle) else {
        return Ok(());
    };
    let pixel_format = texture.spec.pixel_format;
    if texture.picture == 0 {
        return read_texels(state, handle, part, output);
    }
    if texture.spec.sample_count > 1 {
        return vulkan_readback::resolved(state, handle, part, output, rows);
    }
    let Some(spot) = spot(state, handle, part) else {
        return Ok(());
    };
    let layout = Layout::new(pixel_format, part, rows);
    // An opened format cannot be packed again: its blocks were kept. Alpha alone is kept as four
    // channels, of which the last is read.
    let alpha = spot.stored.opening == Opening::Alpha;
    let wider = match spot.stored.opening {
        Opening::Widened(wider) => Some(wider),
        _ => None,
    };
    if spot.stored.opening.keeps_blocks() {
        vulkan_readback::give(state, handle, &spot, &layout, output);
        return Ok(());
    }
    let format = pixel_format_info(pixel_format);
    let size = part.region.size;
    let row_length = size.width.div_ceil(format.block_width) * format.block_width;
    let image_height = layout.rows * format.block_height;
    let pixels = size.width * size.height * layout.images;
    let both = has_both(spot.stored);
    let (first_bytes, second_bytes) = if both {
        (pixels * 4, pixels)
    } else if alpha {
        (pixels * 4, 0)
    } else if wider.is_some() {
        (pixels * spot.stored.bytes, 0)
    } else {
        (layout.tight_bytes(), 0)
    };
    let second_at = (first_bytes as u64).next_multiple_of(16);
    let slice = state.slice(second_at + second_bytes as u64)?;
    let commands = state.barrier()?;
    let mut regions = Vec::new();
    if both {
        regions.push(spot.copy(vk::ImageAspectFlags::DEPTH, slice.offset, row_length, image_height));
        let offset = slice.offset + second_at;
        regions.push(spot.copy(vk::ImageAspectFlags::STENCIL, offset, row_length, image_height));
    } else {
        regions.push(spot.copy(spot.stored.aspect, slice.offset, row_length, image_height));
    }
    unsafe {
        state.device.logical.cmd_copy_image_to_buffer(
            commands,
            spot.image,
            vk::ImageLayout::GENERAL,
            slice.buffer,
            &regions,
        );
    }
    state.finish()?;
    // SAFETY: the slice holds that many bytes, and the chip is done writing them.
    let held = |at: u64, length: usize| unsafe { std::slice::from_raw_parts(slice.mapped.add(at as usize), length) };
    if both {
        let joined = join(
            pixel_format,
            spot.stored,
            held(0, first_bytes),
            held(second_at, second_bytes),
        );
        scatter(&joined, output, &layout);
    } else if alpha {
        let last: Vec<u8> = held(0, first_bytes).chunks_exact(4).map(|pixel| pixel[3]).collect();
        scatter(&last, output, &layout);
    } else if let Some(wider) = wider {
        scatter(&narrow(wider, held(0, first_bytes)), output, &layout);
    } else {
        scatter(held(0, first_bytes), output, &layout);
    }
    Ok(())
}

/// A texture buffer's pixels are the bytes themselves.
fn write_texels(state: &mut State, handle: u64, part: Part, bytes: &[u8]) -> Result<(), String> {
    let Some((buffer, start, length)) = texel_range(state, handle, part) else {
        return Ok(());
    };
    let given = &bytes[..bytes.len().min(length)];
    match buffer {
        Some(buffer) => state.write_buffer(buffer, start, given),
        None => {
            let Some(own) = state.own_texel_bytes(handle) else {
                return Ok(());
            };
            state.finish()?;
            let length = given.len().min((own.length as usize).saturating_sub(start));
            // SAFETY: the range lies inside the mapping, and the chip is idle.
            unsafe { std::ptr::copy_nonoverlapping(given.as_ptr(), own.allocation.mapped.add(start), length) };
            Ok(())
        }
    }
}

fn read_texels(state: &mut State, handle: u64, part: Part, output: &mut [u8]) -> Result<(), String> {
    let Some((buffer, start, length)) = texel_range(state, handle, part) else {
        return Ok(());
    };
    let length = length.min(output.len());
    match buffer {
        Some(buffer) => state.read_buffer(buffer, start, &mut output[..length]),
        None => {
            let Some(own) = state.own_texel_bytes(handle) else {
                return Ok(());
            };
            state.finish()?;
            let length = length.min((own.length as usize).saturating_sub(start));
            // SAFETY: the range lies inside the mapping, and the chip is idle.
            unsafe { std::ptr::copy(own.allocation.mapped.add(start), output.as_mut_ptr(), length) };
            Ok(())
        }
    }
}

/// The game's buffer a texture buffer shows (or `None` for its own), with where the region starts.
fn texel_range(state: &State, handle: u64, part: Part) -> Option<(Option<u64>, usize, usize)> {
    let texture = state.textures.get(&handle)?;
    let pixel = pixel_format_info(texture.spec.pixel_format).bytes_per_block;
    let start = part.region.origin.x.checked_mul(pixel)?;
    let length = part.region.size.width.checked_mul(pixel)?;
    Some(match texture.linked {
        Some(linked) => (Some(linked.buffer), linked.offset.checked_add(start)?, length),
        None => (None, start, length),
    })
}

/// The textures that follow a buffer, each with its whole first level.
fn linked(state: &State) -> Vec<(u64, u64, usize, Part, Rows)> {
    state
        .textures
        .iter()
        .filter(|(_, texture)| texture.picture != 0)
        .filter_map(|(&handle, texture)| {
            let linked = texture.linked?;
            let part = whole_level(texture.spec.width, texture.spec.height);
            let rows = Rows {
                bytes_per_row: linked.bytes_per_row,
                bytes_per_image: 0,
            };
            Some((handle, linked.buffer, linked.offset, part, rows))
        })
        .collect()
}

fn whole_level(width: usize, height: usize) -> Part {
    let mut region = MetalRegion::default();
    region.size.width = width;
    region.size.height = height;
    region.size.depth = 1;
    Part {
        level: 0,
        slice: 0,
        region,
    }
}

/// Copies every linked buffer's bytes into its texture, before commands that may sample it.
pub(super) fn refresh_linked(state: &mut State) -> Result<(), String> {
    for (handle, buffer, offset, part, rows) in linked(state) {
        vulkan_blit::buffer_to_texture(state, buffer, offset, rows, handle, part)?;
    }
    Ok(())
}

/// Copies a texture the chip wrote back into the buffer it follows, if it follows one.
pub(super) fn written(state: &mut State, handle: u64) -> Result<(), String> {
    let Some(texture) = state.textures.get(&handle) else {
        return Ok(());
    };
    let (Some(link), true) = (texture.linked, texture.picture != 0) else {
        return Ok(());
    };
    let part = whole_level(texture.spec.width, texture.spec.height);
    let rows = Rows {
        bytes_per_row: link.bytes_per_row,
        bytes_per_image: 0,
    };
    vulkan_blit::texture_to_buffer(state, handle, part, link.buffer, link.offset, rows)
}
