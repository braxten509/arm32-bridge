//! `MTLTexture` allocation, CPU region upload/readback, and texture view creation.
//!
//! Used by `super::{blit_encoder, buffers, compute_encoder, device, metal_layer, metal_view,
//! pass_descriptors, render_encoder, samplers_sync}` and `core_video::metal_texture_cache`.
//!
//! Uses `super::{backend, constants, texture_descriptor, define_metal_class, MetalRange,
//! MetalRegion}`, `crate::apple::core_data::string`, `crate::apple::shared::{counted, object}`,
//! and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: texture state table, `register`, public and sibling factory/upload/read
//! helpers, and `MTLTexture` Objective-C method handlers.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use super::backend::{backend, TextureSpec};
use super::buffers::{add_allocated_bytes, buffer_info, sub_allocated_bytes};
use super::linear_textures::{self, OverBuffer};
use super::surface_textures;
use super::texture_descriptor::texture_descriptor_spec;
use super::texture_views::{
    texture_channels, texture_new_view_channels, texture_new_view_format, texture_new_view_full,
};
pub(super) use super::transfer_layout::{region_fits, region_layout, texture_byte_size};
use super::{argument_encoders, define_metal_class, MetalRegion};
use crate::apple::core_data::string;
use crate::apple::shared::counted;
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::{property_set, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};

/// Apple GPUs' largest texture side; a larger request returns `nil`.
const MAX_TEXTURE_SIDE: usize = 16384;
const MAX_TEXTURE_LAYERS: usize = 2048;
const PURGEABLE_STATE_NON_VOLATILE: usize = 2;

pub(super) struct TextureState {
    pub(super) device: Id,
    pub(super) handle: u64,
    pub(super) spec: TextureSpec,
    pub(super) owns_handle: bool,
    pub(super) counted_bytes: usize,
    pub(super) framebuffer_only: bool,
    pub(super) parent_texture: Id,
    pub(super) parent_level: usize,
    pub(super) parent_slice: usize,
    pub(super) buffer: Id,
    pub(super) buffer_offset: usize,
    pub(super) buffer_bytes_per_row: usize,
    pub(super) label: String,
}

static TEXTURES: OnceLock<Mutex<HashMap<Id, TextureState>>> = OnceLock::new();

pub(super) fn textures() -> &'static Mutex<HashMap<Id, TextureState>> {
    TEXTURES.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Registers the `MTLTexture` Objective-C class.
pub(super) fn register() {
    let texture = define_metal_class("MTLTexture", "NSObject", &["MTLTexture", "MTLResource"]);
    methods(
        texture,
        &[
            ("textureType", texture_type as usize),
            ("pixelFormat", texture_pixel_format as usize),
            ("width", texture_width as usize),
            ("height", texture_height as usize),
            ("depth", texture_depth as usize),
            ("mipmapLevelCount", texture_mipmap_count as usize),
            ("sampleCount", texture_sample_count as usize),
            ("arrayLength", texture_array_length as usize),
            ("usage", texture_usage as usize),
            ("storageMode", texture_storage_mode as usize),
            ("cpuCacheMode", texture_zero as usize),
            ("device", texture_device as usize),
            ("label", texture_label as usize),
            ("setLabel:", texture_set_label as usize),
            ("isFramebufferOnly", texture_framebuffer_only as usize),
            ("parentTexture", texture_parent as usize),
            ("parentRelativeLevel", texture_parent_level as usize),
            ("parentRelativeSlice", texture_parent_slice as usize),
            ("buffer", texture_buffer as usize),
            ("bufferOffset", texture_buffer_offset as usize),
            ("bufferBytesPerRow", texture_buffer_bytes_per_row as usize),
            (
                "replaceRegion:mipmapLevel:withBytes:bytesPerRow:",
                texture_replace_two_dimensional as usize,
            ),
            (
                "replaceRegion:mipmapLevel:slice:withBytes:bytesPerRow:bytesPerImage:",
                texture_replace_slice as usize,
            ),
            (
                "getBytes:bytesPerRow:fromRegion:mipmapLevel:",
                texture_get_bytes_two_dimensional as usize,
            ),
            (
                "getBytes:bytesPerRow:bytesPerImage:fromRegion:mipmapLevel:slice:",
                texture_get_bytes_slice as usize,
            ),
            ("newTextureViewWithPixelFormat:", texture_new_view_format as usize),
            (
                "newTextureViewWithPixelFormat:textureType:levels:slices:",
                texture_new_view_full as usize,
            ),
            (
                "newTextureViewWithPixelFormat:textureType:levels:slices:swizzle:",
                texture_new_view_channels as usize,
            ),
            ("swizzle", texture_channels as usize),
            ("setPurgeableState:", texture_purgeable as usize),
            ("allocatedSize", texture_allocated_size as usize),
            ("gpuResourceID", argument_encoders::texture_resource as usize),
        ],
    );
}

fn as_over_buffer(state: &TextureState) -> Option<OverBuffer> {
    (state.buffer != 0).then(|| OverBuffer {
        handle: state.handle,
        spec: state.spec.clone(),
        buffer: state.buffer,
        offset: state.buffer_offset,
        bytes_per_row: state.buffer_bytes_per_row,
    })
}

pub(super) fn over_buffer(object: Id) -> Option<OverBuffer> {
    let table = textures().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    table.get(&object).and_then(as_over_buffer)
}

pub(super) fn over_buffers() -> Vec<OverBuffer> {
    let table = textures().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    table.values().filter_map(as_over_buffer).collect()
}

/// Creates a new `+1` `MTLTexture` from an `MTLTextureDescriptor`.
pub(super) fn make_texture_from_descriptor(device: Id, descriptor: Id) -> Id {
    create_texture_with_spec(device, texture_descriptor_spec(descriptor), false)
}

/// Creates a new `+1` `MTLTexture` backed by a `TextureSpec` (also used by `CAMetalLayer` and CoreVideo).
pub(crate) fn create_texture_with_spec(device: Id, mut spec: TextureSpec, framebuffer_only: bool) -> Id {
    if !normalize_spec(&mut spec) || !backend().keeps_format(spec.pixel_format) {
        return 0;
    }
    let handle = backend().create_texture(&spec);
    let counted_bytes = texture_byte_size(&spec);
    store_texture(TextureState {
        device,
        handle,
        spec,
        owns_handle: true,
        counted_bytes,
        framebuffer_only,
        parent_texture: 0,
        parent_level: 0,
        parent_slice: 0,
        buffer: 0,
        buffer_offset: 0,
        buffer_bytes_per_row: 0,
        label: String::new(),
    })
}

/// Creates a new `+1` `MTLTexture` sharing GPU backing storage for `plane` of `surface`.
pub(crate) fn create_texture_for_surface(device: Id, mut spec: TextureSpec, surface: Id, plane: usize) -> Id {
    if surface == 0 || !normalize_spec(&mut spec) || !backend().keeps_format(spec.pixel_format) {
        return 0;
    }
    let Some(acquired) = surface_textures::acquire_plane_storage(surface, plane, &spec) else {
        return 0;
    };
    let object = store_texture(TextureState {
        device,
        handle: acquired.handle,
        spec,
        owns_handle: acquired.owns_view_handle,
        counted_bytes: 0,
        framebuffer_only: false,
        parent_texture: 0,
        parent_level: 0,
        parent_slice: 0,
        buffer: 0,
        buffer_offset: 0,
        buffer_bytes_per_row: 0,
        label: String::new(),
    });
    property_set_object(object, "iosurface", surface);
    property_set(object, "iosurfacePlane", plane as u64);
    surface_textures::attach_texture(object, surface, plane, acquired.handle, acquired.owns_view_handle);
    object
}

/// Creates a new `+1` `MTLTexture` associated with an `MTLBuffer` range.
pub(super) fn create_texture_backed_by_buffer(
    device: Id,
    mut spec: TextureSpec,
    buffer: Id,
    buffer_offset: usize,
    buffer_bytes_per_row: usize,
) -> Id {
    if !normalize_spec(&mut spec) || !backend().keeps_format(spec.pixel_format) {
        return 0;
    }
    let handle = backend().create_texture(&spec);
    if let Some((buffer_handle, _)) = buffer_info(buffer) {
        backend().link_texture(handle, buffer_handle, buffer_offset, buffer_bytes_per_row);
    }
    store_texture(TextureState {
        device,
        handle,
        spec,
        owns_handle: true,
        counted_bytes: 0,
        framebuffer_only: false,
        parent_texture: 0,
        parent_level: 0,
        parent_slice: 0,
        buffer: counted::retain(buffer),
        buffer_offset,
        buffer_bytes_per_row,
        label: String::new(),
    })
}

/// Stops counting `object` as a standalone texture once it belongs to an `MTLHeap`.
pub(super) fn move_texture_to_heap(object: Id) {
    let removed = {
        let mut table = textures().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        table
            .get_mut(&object)
            .map(|state| std::mem::take(&mut state.counted_bytes))
            .unwrap_or(0)
    };
    sub_allocated_bytes(removed);
}

/// Returns `(backend_handle, texture_type)` for an `MTLTexture`, if valid.
pub(crate) fn texture_handle_and_type(object: Id) -> Option<(u64, usize)> {
    textures()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&object)
        .map(|state| (state.handle, state.spec.texture_type))
}

/// Returns `(backend_handle, TextureSpec)` for an `MTLTexture`, if valid.
pub(super) fn texture_info(object: Id) -> Option<(u64, TextureSpec)> {
    textures()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&object)
        .map(|state| (state.handle, state.spec.clone()))
}

/// The texture whose `gpuResourceID` is `name`, or 0.
pub(super) fn texture_with_handle(name: u64) -> Id {
    let handle = backend().texture_of_name(name);
    let table = textures().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let found = table.iter().find(|(_, state)| state.handle == handle);
    found.map_or(0, |(&object, _)| object)
}

/// Uploads CPU pixel bytes into a region of an `MTLTexture`.
pub(crate) fn upload_texture_region(
    object: Id,
    region: MetalRegion,
    level: usize,
    slice: usize,
    bytes: &[u8],
    bytes_per_row: usize,
    bytes_per_image: usize,
) {
    let Some((handle, spec)) = texture_info(object) else {
        return;
    };
    backend().upload_texture(
        handle,
        &spec,
        region,
        level,
        slice,
        bytes,
        bytes_per_row,
        bytes_per_image,
    );
    if level == 0 {
        linear_textures::replaced(object, region, bytes, bytes_per_row);
        surface_textures::replaced(object, region, bytes, bytes_per_row);
    }
}

/// Reads pixel bytes from a region of an `MTLTexture` into `output`.
pub(crate) fn read_texture_region(
    object: Id,
    region: MetalRegion,
    level: usize,
    slice: usize,
    output: &mut [u8],
    bytes_per_row: usize,
    bytes_per_image: usize,
) {
    let Some((handle, spec)) = texture_info(object) else {
        return;
    };
    linear_textures::follow_texture(object);
    surface_textures::follow_texture(object);
    backend().read_texture(
        handle,
        &spec,
        region,
        level,
        slice,
        output,
        bytes_per_row,
        bytes_per_image,
    );
}

/// Raises zero counts to one and limits the mip chain; `false` if the size is impossible.
fn normalize_spec(spec: &mut TextureSpec) -> bool {
    spec.width = spec.width.max(1);
    spec.height = spec.height.max(1);
    spec.depth = spec.depth.max(1);
    spec.sample_count = spec.sample_count.max(1);
    spec.array_length = spec.array_length.max(1);
    let longest = spec.width.max(spec.height).max(spec.depth);
    let full_chain = (usize::BITS - longest.leading_zeros()) as usize;
    spec.mipmap_level_count = spec.mipmap_level_count.clamp(1, full_chain);
    spec.width <= MAX_TEXTURE_SIDE
        && spec.height <= MAX_TEXTURE_SIDE
        && spec.depth <= MAX_TEXTURE_LAYERS
        && spec.array_length <= MAX_TEXTURE_LAYERS
}

pub(super) fn store_texture(state: TextureState) -> Id {
    let counted_bytes = state.counted_bytes;
    let object = runtime::alloc_instance(runtime::class_named("MTLTexture"));
    textures()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(object, state);
    add_allocated_bytes(counted_bytes);
    counted::track(object, free_texture);
    object
}

fn free_texture(object: Id) {
    surface_textures::forget(object);
    let removed = textures()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .remove(&object);
    if let Some(state) = removed {
        sub_allocated_bytes(state.counted_bytes);
        if state.owns_handle {
            backend().destroy_texture(state.handle);
        }
        if state.parent_texture != 0 {
            counted::release(state.parent_texture);
        }
        if state.buffer != 0 {
            counted::release(state.buffer);
        }
    }
}

fn read_texture<Output: Default>(this: Id, action: impl FnOnce(&TextureState) -> Output) -> Output {
    textures()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&this)
        .map(action)
        .unwrap_or_default()
}

extern "C" fn texture_type(this: Id, _: Sel) -> usize {
    read_texture(this, |state| state.spec.texture_type)
}
extern "C" fn texture_pixel_format(this: Id, _: Sel) -> usize {
    read_texture(this, |state| state.spec.pixel_format)
}
extern "C" fn texture_width(this: Id, _: Sel) -> usize {
    read_texture(this, |state| state.spec.width)
}
extern "C" fn texture_height(this: Id, _: Sel) -> usize {
    read_texture(this, |state| state.spec.height)
}
extern "C" fn texture_depth(this: Id, _: Sel) -> usize {
    read_texture(this, |state| state.spec.depth)
}
extern "C" fn texture_mipmap_count(this: Id, _: Sel) -> usize {
    read_texture(this, |state| state.spec.mipmap_level_count)
}
extern "C" fn texture_sample_count(this: Id, _: Sel) -> usize {
    read_texture(this, |state| state.spec.sample_count)
}
extern "C" fn texture_array_length(this: Id, _: Sel) -> usize {
    read_texture(this, |state| state.spec.array_length)
}
extern "C" fn texture_usage(this: Id, _: Sel) -> usize {
    read_texture(this, |state| state.spec.usage)
}
extern "C" fn texture_storage_mode(this: Id, _: Sel) -> usize {
    read_texture(this, |state| state.spec.storage_mode)
}
extern "C" fn texture_device(this: Id, _: Sel) -> Id {
    read_texture(this, |state| state.device)
}
extern "C" fn texture_framebuffer_only(this: Id, _: Sel) -> bool {
    read_texture(this, |state| state.framebuffer_only)
}
extern "C" fn texture_parent(this: Id, _: Sel) -> Id {
    read_texture(this, |state| state.parent_texture)
}
extern "C" fn texture_parent_level(this: Id, _: Sel) -> usize {
    read_texture(this, |state| state.parent_level)
}
extern "C" fn texture_parent_slice(this: Id, _: Sel) -> usize {
    read_texture(this, |state| state.parent_slice)
}
extern "C" fn texture_buffer(this: Id, _: Sel) -> Id {
    read_texture(this, |state| state.buffer)
}
extern "C" fn texture_buffer_offset(this: Id, _: Sel) -> usize {
    read_texture(this, |state| state.buffer_offset)
}
extern "C" fn texture_buffer_bytes_per_row(this: Id, _: Sel) -> usize {
    read_texture(this, |state| state.buffer_bytes_per_row)
}
extern "C" fn texture_zero(_this: Id, _: Sel) -> usize {
    0
}
extern "C" fn texture_purgeable(_this: Id, _: Sel, _state: usize) -> usize {
    // The previous state: memory here is never discarded.
    PURGEABLE_STATE_NON_VOLATILE
}
extern "C" fn texture_allocated_size(this: Id, _: Sel) -> usize {
    read_texture(this, |state| texture_byte_size(&state.spec))
}
extern "C" fn texture_label(this: Id, _: Sel) -> Id {
    read_texture(this, |state| {
        if state.label.is_empty() {
            0
        } else {
            string::make(&state.label)
        }
    })
}
extern "C" fn texture_set_label(this: Id, _: Sel, label: Id) {
    let text = if label != 0 { string::get(label) } else { String::new() };
    if let Some(state) = textures().lock().unwrap().get_mut(&this) {
        state.label = text;
    }
}

extern "C" fn texture_replace_two_dimensional(
    this: Id,
    _: Sel,
    region: MetalRegion,
    level: usize,
    bytes: *const u8,
    bytes_per_row: usize,
) {
    texture_replace_slice(this, 0, region, level, 0, bytes, bytes_per_row, 0);
}

extern "C" fn texture_replace_slice(
    this: Id,
    _: Sel,
    region: MetalRegion,
    level: usize,
    slice: usize,
    bytes: *const u8,
    bytes_per_row: usize,
    bytes_per_image: usize,
) {
    if bytes.is_null() {
        return;
    }
    let Some((handle, spec)) = texture_info(this) else {
        return;
    };
    let Some(layout) = region_layout(&spec, region, level, bytes_per_row, bytes_per_image) else {
        return;
    };
    if (bytes as usize).checked_add(layout.total_bytes).is_none() {
        return;
    }
    let slice_bytes = unsafe { std::slice::from_raw_parts(bytes, layout.total_bytes) };
    backend().upload_texture(
        handle,
        &spec,
        region,
        level,
        slice,
        slice_bytes,
        layout.row_stride,
        layout.image_stride,
    );
    if level == 0 {
        linear_textures::replaced(this, region, slice_bytes, layout.row_stride);
        surface_textures::replaced(this, region, slice_bytes, layout.row_stride);
    }
}

extern "C" fn texture_get_bytes_two_dimensional(
    this: Id,
    _: Sel,
    output: *mut u8,
    bytes_per_row: usize,
    region: MetalRegion,
    level: usize,
) {
    texture_get_bytes_slice(this, 0, output, bytes_per_row, 0, region, level, 0);
}

extern "C" fn texture_get_bytes_slice(
    this: Id,
    _: Sel,
    output: *mut u8,
    bytes_per_row: usize,
    bytes_per_image: usize,
    region: MetalRegion,
    level: usize,
    slice: usize,
) {
    if output.is_null() {
        return;
    }
    let Some((handle, spec)) = texture_info(this) else {
        return;
    };
    let Some(layout) = region_layout(&spec, region, level, bytes_per_row, bytes_per_image) else {
        return;
    };
    if (output as usize).checked_add(layout.total_bytes).is_none() {
        return;
    }
    let destination = unsafe { std::slice::from_raw_parts_mut(output, layout.total_bytes) };
    linear_textures::follow_texture(this);
    surface_textures::follow_texture(this);
    backend().read_texture(
        handle,
        &spec,
        region,
        level,
        slice,
        destination,
        layout.row_stride,
        layout.image_stride,
    );
}
