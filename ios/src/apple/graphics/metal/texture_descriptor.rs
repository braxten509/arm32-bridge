//! `MTLTextureDescriptor` Objective-C class and `TextureSpec` builder.
//!
//! Used by `super::{buffers, device, mod, textures}` so callers can configure 2D, cube, array,
//! 3D, and multisample texture descriptors before allocating `MTLTexture` resources.
//!
//! Uses `super::{backend, constants, define_metal_class}`, `crate::apple::shared::{counted,
//! object}`, and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: descriptor state table, `register`, `texture_descriptor_spec`, and
//! `MTLTextureDescriptor` class/instance handlers.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use super::backend::TextureSpec;
use super::constants::{
    PIXEL_FORMAT_RGBA8_UNORM, RESOURCE_STORAGE_MODE_MASK, RESOURCE_STORAGE_MODE_SHIFT, TEXTURE_TYPE_CUBE,
    TEXTURE_TYPE_TWO_DIMENSIONAL,
};
use super::define_metal_class;
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, methods};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

static TEXTURE_DESCRIPTORS: OnceLock<Mutex<HashMap<Id, TextureSpec>>> = OnceLock::new();

fn texture_descriptors() -> &'static Mutex<HashMap<Id, TextureSpec>> {
    TEXTURE_DESCRIPTORS.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Registers the `MTLTextureDescriptor` Objective-C class.
pub(super) fn register() {
    let descriptor = define_metal_class("MTLTextureDescriptor", "NSObject", &[]);
    class_methods(
        descriptor,
        &[
            (
                "texture2DDescriptorWithPixelFormat:width:height:mipmapped:",
                descriptor_two_dimensional as usize,
            ),
            (
                "textureCubeDescriptorWithPixelFormat:size:mipmapped:",
                descriptor_cube as usize,
            ),
        ],
    );
    methods(
        descriptor,
        &[
            ("init", descriptor_init as usize),
            ("copyWithZone:", descriptor_copy as usize),
            ("textureType", descriptor_type as usize),
            ("setTextureType:", descriptor_set_type as usize),
            ("pixelFormat", descriptor_pixel_format as usize),
            ("setPixelFormat:", descriptor_set_pixel_format as usize),
            ("width", descriptor_width as usize),
            ("setWidth:", descriptor_set_width as usize),
            ("height", descriptor_height as usize),
            ("setHeight:", descriptor_set_height as usize),
            ("depth", descriptor_depth as usize),
            ("setDepth:", descriptor_set_depth as usize),
            ("mipmapLevelCount", descriptor_mipmap_count as usize),
            ("setMipmapLevelCount:", descriptor_set_mipmap_count as usize),
            ("sampleCount", descriptor_sample_count as usize),
            ("setSampleCount:", descriptor_set_sample_count as usize),
            ("arrayLength", descriptor_array_length as usize),
            ("setArrayLength:", descriptor_set_array_length as usize),
            ("usage", descriptor_usage as usize),
            ("setUsage:", descriptor_set_usage as usize),
            // Apple's own object answers these older names too, and .NET games use them.
            ("textureUsage", descriptor_usage as usize),
            ("setTextureUsage:", descriptor_set_usage as usize),
            ("storageMode", descriptor_storage_mode as usize),
            ("setStorageMode:", descriptor_set_storage_mode as usize),
            ("resourceOptions", descriptor_resource_options as usize),
            ("setResourceOptions:", descriptor_set_resource_options as usize),
            ("cpuCacheMode", descriptor_zero as usize),
            ("setCpuCacheMode:", descriptor_noop_usize as usize),
            ("allowGPUOptimizedContents", descriptor_yes as usize),
            ("swizzle", descriptor_channels as usize),
            ("setSwizzle:", descriptor_set_channels as usize),
            ("setAllowGPUOptimizedContents:", descriptor_noop_bool as usize),
        ],
    );
}

/// Reads the `TextureSpec` stored in an `MTLTextureDescriptor`.
pub(super) fn texture_descriptor_spec(descriptor: Id) -> TextureSpec {
    texture_descriptors()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&descriptor)
        .cloned()
        .unwrap_or_else(descriptor_defaults)
}

/// A new descriptor's values: unlike this module's own textures, Apple starts with RGBA.
fn descriptor_defaults() -> TextureSpec {
    TextureSpec {
        pixel_format: PIXEL_FORMAT_RGBA8_UNORM,
        ..TextureSpec::default()
    }
}

fn mip_levels_for(width: usize, height: usize, mipmapped: bool) -> usize {
    if !mipmapped {
        return 1;
    }
    let largest = width.max(height).max(1);
    (usize::BITS - largest.leading_zeros()) as usize
}

fn alloc_texture_descriptor(spec: TextureSpec) -> Id {
    let object = runtime::alloc_instance(runtime::class_named("MTLTextureDescriptor"));
    texture_descriptors().lock().unwrap().insert(object, spec);
    counted::track(object, |dead| {
        texture_descriptors().lock().unwrap().remove(&dead);
    });
    object
}

fn with_descriptor<Output>(this: Id, action: impl FnOnce(&mut TextureSpec) -> Output) -> Output {
    let mut guard = texture_descriptors()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    action(guard.entry(this).or_insert_with(descriptor_defaults))
}

extern "C" fn descriptor_init(this: Id, _: Sel) -> Id {
    with_descriptor(this, |_| ());
    counted::track(this, |dead| {
        texture_descriptors().lock().unwrap().remove(&dead);
    });
    this
}

extern "C" fn descriptor_copy(this: Id, _: Sel, _zone: usize) -> Id {
    alloc_texture_descriptor(texture_descriptor_spec(this))
}

extern "C" fn descriptor_two_dimensional(
    _class: Class,
    _: Sel,
    pixel_format: usize,
    width: usize,
    height: usize,
    mipmapped: bool,
) -> Id {
    let spec = TextureSpec {
        texture_type: TEXTURE_TYPE_TWO_DIMENSIONAL,
        pixel_format,
        width: width.max(1),
        height: height.max(1),
        mipmap_level_count: mip_levels_for(width, height, mipmapped),
        ..TextureSpec::default()
    };
    counted::autorelease(alloc_texture_descriptor(spec))
}

extern "C" fn descriptor_cube(_class: Class, _: Sel, pixel_format: usize, size: usize, mipmapped: bool) -> Id {
    let spec = TextureSpec {
        texture_type: TEXTURE_TYPE_CUBE,
        pixel_format,
        width: size.max(1),
        height: size.max(1),
        mipmap_level_count: mip_levels_for(size, size, mipmapped),
        ..TextureSpec::default()
    };
    counted::autorelease(alloc_texture_descriptor(spec))
}

extern "C" fn descriptor_type(this: Id, _: Sel) -> usize {
    with_descriptor(this, |spec| spec.texture_type)
}
extern "C" fn descriptor_set_type(this: Id, _: Sel, value: usize) {
    with_descriptor(this, |spec| spec.texture_type = value);
}
extern "C" fn descriptor_pixel_format(this: Id, _: Sel) -> usize {
    with_descriptor(this, |spec| spec.pixel_format)
}
extern "C" fn descriptor_set_pixel_format(this: Id, _: Sel, value: usize) {
    with_descriptor(this, |spec| spec.pixel_format = value);
}
extern "C" fn descriptor_width(this: Id, _: Sel) -> usize {
    with_descriptor(this, |spec| spec.width)
}
extern "C" fn descriptor_set_width(this: Id, _: Sel, value: usize) {
    with_descriptor(this, |spec| spec.width = value.max(1));
}
extern "C" fn descriptor_height(this: Id, _: Sel) -> usize {
    with_descriptor(this, |spec| spec.height)
}
extern "C" fn descriptor_set_height(this: Id, _: Sel, value: usize) {
    with_descriptor(this, |spec| spec.height = value.max(1));
}
extern "C" fn descriptor_depth(this: Id, _: Sel) -> usize {
    with_descriptor(this, |spec| spec.depth)
}
extern "C" fn descriptor_set_depth(this: Id, _: Sel, value: usize) {
    with_descriptor(this, |spec| spec.depth = value.max(1));
}
extern "C" fn descriptor_mipmap_count(this: Id, _: Sel) -> usize {
    with_descriptor(this, |spec| spec.mipmap_level_count)
}
extern "C" fn descriptor_set_mipmap_count(this: Id, _: Sel, value: usize) {
    with_descriptor(this, |spec| spec.mipmap_level_count = value.max(1));
}
extern "C" fn descriptor_sample_count(this: Id, _: Sel) -> usize {
    with_descriptor(this, |spec| spec.sample_count)
}
extern "C" fn descriptor_set_sample_count(this: Id, _: Sel, value: usize) {
    with_descriptor(this, |spec| spec.sample_count = value.max(1));
}
extern "C" fn descriptor_array_length(this: Id, _: Sel) -> usize {
    with_descriptor(this, |spec| spec.array_length)
}
extern "C" fn descriptor_set_array_length(this: Id, _: Sel, value: usize) {
    with_descriptor(this, |spec| spec.array_length = value.max(1));
}
extern "C" fn descriptor_usage(this: Id, _: Sel) -> usize {
    with_descriptor(this, |spec| spec.usage)
}
extern "C" fn descriptor_set_usage(this: Id, _: Sel, value: usize) {
    with_descriptor(this, |spec| spec.usage = value);
}
extern "C" fn descriptor_storage_mode(this: Id, _: Sel) -> usize {
    with_descriptor(this, |spec| spec.storage_mode)
}
extern "C" fn descriptor_set_storage_mode(this: Id, _: Sel, value: usize) {
    with_descriptor(this, |spec| spec.storage_mode = value);
}
extern "C" fn descriptor_channels(this: Id, _: Sel) -> u32 {
    u32::from_le_bytes(with_descriptor(this, |spec| spec.channels))
}
extern "C" fn descriptor_set_channels(this: Id, _: Sel, value: u32) {
    with_descriptor(this, |spec| spec.channels = value.to_le_bytes());
}
extern "C" fn descriptor_resource_options(this: Id, _: Sel) -> usize {
    with_descriptor(this, |spec| spec.storage_mode << RESOURCE_STORAGE_MODE_SHIFT)
}
extern "C" fn descriptor_set_resource_options(this: Id, _: Sel, value: usize) {
    let storage = (value & RESOURCE_STORAGE_MODE_MASK) >> RESOURCE_STORAGE_MODE_SHIFT;
    with_descriptor(this, |spec| spec.storage_mode = storage);
}
extern "C" fn descriptor_zero(_this: Id, _: Sel) -> usize {
    0
}
extern "C" fn descriptor_noop_usize(_this: Id, _: Sel, _value: usize) {}
extern "C" fn descriptor_noop_bool(_this: Id, _: Sel, _value: bool) {}
extern "C" fn descriptor_yes(_this: Id, _: Sel) -> bool {
    true
}
