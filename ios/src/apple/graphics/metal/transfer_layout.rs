//! Shared block-aware memory layout for Metal texture transfers and GLES compressed-block readback.
//!
//! Used by `super::{textures, gles_backend, gles_blit, gles_readback, vulkan_transfer}` so CPU
//! uploads/readbacks and GPU buffer-texture blits compute identical row strides, image strides,
//! depth-plane offsets, and compressed block spans.
//!
//! Uses `super::{backend::TextureSpec, constants::pixel_format_info, MetalRegion, MetalSize}` and
//! `crate::apple::graphics::pvrtc`.
//!
//! Main parts, in order: `TransferLayout` (gather/scatter/span math) and `CompressedBlocks`
//! (shadow storage for compressed and PVRTC textures on OpenGL ES, which lacks compressed readback).

use std::collections::HashMap;

use super::backend::TextureSpec;
use super::constants::{pixel_format_info, TEXTURE_TYPE_CUBE, TEXTURE_TYPE_CUBE_ARRAY, TEXTURE_TYPE_THREE_DIMENSIONAL};
use super::{MetalOrigin, MetalRegion, MetalSize};
use crate::apple::graphics::pvrtc;

/// Computes the total byte storage of `spec` across all mip levels, array/cube slices, and MSAA samples.
pub(super) fn texture_byte_size(spec: &TextureSpec) -> usize {
    let format = pixel_format_info(spec.pixel_format);
    let block_width = format.block_width.max(1);
    let block_height = format.block_height.max(1);
    let levels = spec.mipmap_level_count.max(1);
    let mut single_slice = 0usize;
    for level in 0..levels {
        let width = (spec.width.max(1) >> level).max(1);
        let height = (spec.height.max(1) >> level).max(1);
        let depth = (spec.depth.max(1) >> level).max(1);
        let level_bytes = if let Some(two_bits) = format.pvrtc_two_bits {
            pvrtc::size(width as u32, height as u32, two_bits).saturating_mul(depth)
        } else {
            let blocks_x = width.div_ceil(block_width);
            let blocks_y = height.div_ceil(block_height);
            blocks_x
                .saturating_mul(blocks_y)
                .saturating_mul(depth)
                .saturating_mul(format.bytes_per_block)
        };
        single_slice = single_slice.saturating_add(level_bytes);
    }
    let faces = if matches!(spec.texture_type, TEXTURE_TYPE_CUBE | TEXTURE_TYPE_CUBE_ARRAY) {
        6
    } else {
        1
    };
    single_slice
        .saturating_mul(spec.array_length.max(1) * faces)
        .saturating_mul(spec.sample_count.max(1))
}

/// Reports whether `region` is non-empty and lies inside mip `level` of the texture.
pub(super) fn region_fits(spec: &TextureSpec, region: MetalRegion, level: usize) -> bool {
    let format = pixel_format_info(spec.pixel_format);
    let (origin, size) = (region.origin, region.size);
    if level >= spec.mipmap_level_count || size.width == 0 || size.height == 0 || size.depth == 0 {
        return false;
    }
    let side = |full: usize| (full >> level).max(1);
    let inside = |start: usize, length: usize, limit: usize| start.checked_add(length).is_some_and(|end| end <= limit);
    let across = side(spec.width).next_multiple_of(format.block_width);
    let down = side(spec.height).next_multiple_of(format.block_height);
    inside(origin.x, size.width, across)
        && inside(origin.y, size.height, down)
        && inside(origin.z, size.depth, side(spec.depth))
}

/// CPU buffer strides and byte span for a `replaceRegion:` / `getBytes:` call.
pub(super) struct RegionLayout {
    pub row_stride: usize,
    pub image_stride: usize,
    pub total_bytes: usize,
}

/// Lays out `region` in CPU memory, returning `None` when empty, out of bounds, or exceeding slice limits.
pub(super) fn region_layout(
    spec: &TextureSpec,
    region: MetalRegion,
    level: usize,
    bytes_per_row: usize,
    bytes_per_image: usize,
) -> Option<RegionLayout> {
    if !region_fits(spec, region, level) {
        return None;
    }
    let layout = TransferLayout::checked(spec.pixel_format, region.size, bytes_per_row, bytes_per_image)?;
    let total_bytes = layout.span_bytes()?;
    Some(RegionLayout {
        row_stride: layout.row_stride,
        image_stride: layout.image_stride,
        total_bytes,
    })
}

/// Block-aware CPU or buffer memory layout for one 2D or 3D texture region.
#[derive(Clone, Copy, Debug)]
pub(super) struct TransferLayout {
    pub(super) row_bytes: usize,
    pub(super) rows: usize,
    pub(super) images: usize,
    pub(super) row_stride: usize,
    pub(super) image_stride: usize,
    pvrtc_bytes: Option<usize>,
}

impl TransferLayout {
    /// Computes the block-aware layout for `size`, rejecting overlapping strides or overflow past `isize::MAX`.
    pub(super) fn checked(
        pixel_format: usize,
        size: MetalSize,
        bytes_per_row: usize,
        bytes_per_image: usize,
    ) -> Option<Self> {
        let format = pixel_format_info(pixel_format);
        let width = size.width.max(1);
        let height = size.height.max(1);
        let images = size.depth.max(1);
        let pvrtc_bytes = format
            .pvrtc_two_bits
            .map(|two_bits| pvrtc::size(width as u32, height as u32, two_bits));
        let row_bytes = width
            .div_ceil(format.block_width.max(1))
            .checked_mul(format.bytes_per_block)?;
        let rows = height.div_ceil(format.block_height.max(1));
        if pvrtc_bytes.is_none() && bytes_per_row > 0 && bytes_per_row < row_bytes {
            return None;
        }
        let row_stride = if bytes_per_row > 0 { bytes_per_row } else { row_bytes };
        let min_image = row_stride.checked_mul(rows)?;
        if pvrtc_bytes.is_none() && images > 1 && bytes_per_image > 0 && bytes_per_image < min_image {
            return None;
        }
        let image_stride = if bytes_per_image > 0 {
            bytes_per_image
        } else {
            min_image
        };
        let layout = Self {
            row_bytes,
            rows,
            images,
            row_stride,
            image_stride,
            pvrtc_bytes,
        };
        layout.span_bytes()?;
        Some(layout)
    }

    /// Computes the block-aware layout for `size` of `pixel_format` with optional row/image strides.
    pub(super) fn new(pixel_format: usize, size: MetalSize, bytes_per_row: usize, bytes_per_image: usize) -> Self {
        let format = pixel_format_info(pixel_format);
        let width = size.width.max(1);
        let height = size.height.max(1);
        let images = size.depth.max(1);
        let row_bytes = width.div_ceil(format.block_width.max(1)) * format.bytes_per_block;
        let rows = height.div_ceil(format.block_height.max(1));
        let row_stride = if bytes_per_row > 0 {
            bytes_per_row.max(row_bytes)
        } else {
            row_bytes
        };
        let min_image = row_stride.saturating_mul(rows);
        let image_stride = if bytes_per_image > 0 {
            bytes_per_image.max(min_image)
        } else {
            min_image
        };
        let pvrtc_bytes = format
            .pvrtc_two_bits
            .map(|two_bits| pvrtc::size(width as u32, height as u32, two_bits));
        Self {
            row_bytes,
            rows,
            images,
            row_stride,
            image_stride,
            pvrtc_bytes,
        }
    }

    /// Bytes of all rows and planes packed tightly with no padding.
    pub(super) fn tight_bytes(&self) -> usize {
        self.pvrtc_bytes
            .unwrap_or_else(|| self.row_bytes.saturating_mul(self.rows).saturating_mul(self.images))
    }

    /// Exact byte span reached by the last block row of the last depth plane, bounded by `isize::MAX`.
    pub(super) fn span_bytes(&self) -> Option<usize> {
        let span = if let Some(bytes) = self.pvrtc_bytes {
            bytes
        } else if self.rows == 0 || self.images == 0 {
            0
        } else {
            self.image_stride
                .checked_mul(self.images - 1)?
                .checked_add(self.row_stride.checked_mul(self.rows - 1)?)?
                .checked_add(self.row_bytes)?
        };
        (span <= isize::MAX as usize).then_some(span)
    }

    /// Byte offset of `row_index` (across all depth planes) inside strided memory.
    pub(super) fn start_of(&self, row_index: usize) -> usize {
        let rows = self.rows.max(1);
        let image = row_index / rows;
        let within = row_index % rows;
        image
            .saturating_mul(self.image_stride)
            .saturating_add(within.saturating_mul(self.row_stride))
    }

    /// Gathers strided `bytes` into a tightly packed buffer; missing trailing bytes stay zero.
    pub(super) fn gather(&self, bytes: &[u8]) -> Vec<u8> {
        if let Some(pvrtc_size) = self.pvrtc_bytes {
            let mut packed = vec![0u8; pvrtc_size];
            let length = packed.len().min(bytes.len());
            packed[..length].copy_from_slice(&bytes[..length]);
            return packed;
        }
        let mut tight = vec![0u8; self.tight_bytes()];
        for (row, into) in tight.chunks_exact_mut(self.row_bytes.max(1)).enumerate() {
            let from = bytes.get(self.start_of(row)..).unwrap_or_default();
            let length = from.len().min(into.len());
            into[..length].copy_from_slice(&from[..length]);
        }
        tight
    }

    /// Scatters tightly packed `tight` bytes into strided `output`.
    pub(super) fn scatter(&self, tight: &[u8], output: &mut [u8]) {
        if self.pvrtc_bytes.is_some() {
            let length = output.len().min(tight.len());
            output[..length].copy_from_slice(&tight[..length]);
            return;
        }
        for (row, from) in tight.chunks_exact(self.row_bytes.max(1)).enumerate() {
            let Some(into) = output.get_mut(self.start_of(row)..) else {
                break;
            };
            let length = into.len().min(from.len());
            into[..length].copy_from_slice(&from[..length]);
        }
    }
}

/// Identifies one compressed image plane in GLES shadow storage.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct PlaneKey {
    handle: u64,
    level: usize,
    slice: usize,
    depth_plane: usize,
}

/// Shadow storage for compressed and PVRTC texture blocks on OpenGL ES (which lacks compressed readback).
#[derive(Default)]
pub(super) struct CompressedBlocks {
    planes: HashMap<PlaneKey, Vec<u8>>,
}

struct LevelGrid {
    row_bytes: usize,
    rows: usize,
    left_bytes: usize,
    top_row: usize,
}

fn level_grid(spec: &TextureSpec, level: usize, origin: MetalOrigin) -> LevelGrid {
    let format = pixel_format_info(spec.pixel_format);
    let level_width = (spec.width >> level).max(1);
    let level_height = (spec.height >> level).max(1);
    LevelGrid {
        row_bytes: level_width.div_ceil(format.block_width) * format.bytes_per_block,
        rows: level_height.div_ceil(format.block_height),
        left_bytes: (origin.x / format.block_width) * format.bytes_per_block,
        top_row: origin.y / format.block_height,
    }
}

impl CompressedBlocks {
    /// Stores uploaded compressed or PVRTC blocks for later readback or texture-to-buffer copy.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn keep(
        &mut self,
        handle: u64,
        spec: &TextureSpec,
        region: MetalRegion,
        level: usize,
        slice: usize,
        bytes: &[u8],
        bytes_per_row: usize,
        bytes_per_image: usize,
    ) {
        let format = pixel_format_info(spec.pixel_format);
        if !format.is_compressed && format.pvrtc_two_bits.is_none() {
            return;
        }
        let layout = TransferLayout::new(spec.pixel_format, region.size, bytes_per_row, bytes_per_image);
        let tight = layout.gather(bytes);
        let stored_slice = if spec.texture_type == TEXTURE_TYPE_THREE_DIMENSIONAL {
            0
        } else {
            slice
        };
        if format.pvrtc_two_bits.is_some() {
            self.planes.insert(
                PlaneKey {
                    handle,
                    level,
                    slice: stored_slice,
                    depth_plane: 0,
                },
                tight,
            );
            return;
        }
        let grid = level_grid(spec, level, region.origin);
        let plane_bytes = (layout.row_bytes * layout.rows).max(1);
        for (plane, given) in tight.chunks_exact(plane_bytes).enumerate() {
            let key = PlaneKey {
                handle,
                level,
                slice: stored_slice,
                depth_plane: region.origin.z + plane,
            };
            let level_bytes = self
                .planes
                .entry(key)
                .or_insert_with(|| vec![0u8; grid.row_bytes * grid.rows]);
            if level_bytes.len() < grid.row_bytes * grid.rows {
                level_bytes.resize(grid.row_bytes * grid.rows, 0);
            }
            for (row, from) in given.chunks_exact(layout.row_bytes.max(1)).enumerate() {
                let start = (grid.top_row + row) * grid.row_bytes + grid.left_bytes;
                let length = from.len().min(grid.row_bytes.saturating_sub(grid.left_bytes));
                if let Some(into) = level_bytes.get_mut(start..start + length) {
                    into.copy_from_slice(&from[..length]);
                }
            }
        }
    }

    /// Reads stored compressed or PVRTC blocks into strided `output` using `layout`, returning whether any existed.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn read(
        &self,
        handle: u64,
        spec: &TextureSpec,
        region: MetalRegion,
        level: usize,
        slice: usize,
        layout: &TransferLayout,
        output: &mut [u8],
    ) -> bool {
        let format = pixel_format_info(spec.pixel_format);
        let stored_slice = if spec.texture_type == TEXTURE_TYPE_THREE_DIMENSIONAL {
            0
        } else {
            slice
        };
        if format.pvrtc_two_bits.is_some() {
            let key = PlaneKey {
                handle,
                level,
                slice: stored_slice,
                depth_plane: 0,
            };
            if let Some(stored) = self.planes.get(&key) {
                layout.scatter(stored, output);
                return true;
            }
            return false;
        }
        let Some(tight) = self.extract_tight(handle, spec, region, level, stored_slice, layout) else {
            return false;
        };
        layout.scatter(&tight, output);
        true
    }

    /// Copies stored compressed or PVRTC blocks along with a texture-to-texture blit.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn copy(
        &mut self,
        source_handle: u64,
        source_spec: &TextureSpec,
        source_level: usize,
        source_slice: usize,
        source_origin: MetalOrigin,
        destination_handle: u64,
        destination_spec: &TextureSpec,
        destination_level: usize,
        destination_slice: usize,
        destination_origin: MetalOrigin,
        size: MetalSize,
    ) -> Option<Vec<u8>> {
        let format = pixel_format_info(source_spec.pixel_format);
        if !format.is_compressed && format.pvrtc_two_bits.is_none() {
            return None;
        }
        let layout = TransferLayout::checked(source_spec.pixel_format, size, 0, 0)?;
        let mut tight = vec![0u8; layout.tight_bytes()];
        let found = self.read(
            source_handle,
            source_spec,
            MetalRegion {
                origin: source_origin,
                size,
            },
            source_level,
            source_slice,
            &layout,
            &mut tight,
        );
        if !found {
            return None;
        }
        self.keep(
            destination_handle,
            destination_spec,
            MetalRegion {
                origin: destination_origin,
                size,
            },
            destination_level,
            destination_slice,
            &tight,
            layout.row_bytes,
            layout.row_bytes * layout.rows,
        );
        Some(tight)
    }

    /// Removes all shadow blocks belonging to a destroyed texture handle.
    pub(super) fn forget(&mut self, handle: u64) {
        self.planes.retain(|key, _| key.handle != handle);
    }

    fn extract_tight(
        &self,
        handle: u64,
        spec: &TextureSpec,
        region: MetalRegion,
        level: usize,
        stored_slice: usize,
        layout: &TransferLayout,
    ) -> Option<Vec<u8>> {
        let mut tight = vec![0u8; layout.tight_bytes()];
        let grid = level_grid(spec, level, region.origin);
        let plane_bytes = (layout.row_bytes * layout.rows).max(1);
        let mut any = false;
        for (plane, into_plane) in tight.chunks_exact_mut(plane_bytes).enumerate() {
            let key = PlaneKey {
                handle,
                level,
                slice: stored_slice,
                depth_plane: region.origin.z + plane,
            };
            let Some(level_bytes) = self.planes.get(&key) else {
                continue;
            };
            any = true;
            for (row, into_row) in into_plane.chunks_exact_mut(layout.row_bytes.max(1)).enumerate() {
                let start = (grid.top_row + row) * grid.row_bytes + grid.left_bytes;
                let from = level_bytes.get(start..).unwrap_or_default();
                let length = into_row.len().min(from.len());
                into_row[..length].copy_from_slice(&from[..length]);
            }
        }
        any.then_some(tight)
    }
}
