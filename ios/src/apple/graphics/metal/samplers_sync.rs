//! `MTLSamplerDescriptor`, `MTLSamplerState`, `MTLHeap` and `MTLFence`.
//!
//! Used by `super::{compute_encoder, device, mod, render_encoder}` to configure GPU sampler
//! objects, sub-allocate buffers and textures from heaps, and provide Metal synchronization types.
//!
//! Uses `super::{backend, buffers, textures, alloc_tracked, define_metal_class,
//! define_usize_property}`,
//! `crate::apple::core_data::string`, `crate::apple::shared::{counted, object, properties}`,
//! `crate::apple_objects::runtime`.
//!
//! Main parts, in order: state tables, `register`, sibling factories (`make_sampler`, `sampler_handle`,
//! `make_fence`, `make_heap`), sampler handlers, and heap/sync
//! Objective-C handlers.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use super::backend::{backend, SamplerSpec};
use super::buffers::{buffer_info, make_buffer_with_length};
use super::constants::{pixel_format_info, STORAGE_MODE_PRIVATE};
use super::descriptor_parts::allow_copies;
use super::device_answers::set_resource_heap;
use super::texture_descriptor::texture_descriptor_spec;
use super::textures::{make_texture_from_descriptor, texture_info};
use super::{alloc_tracked, argument_encoders, define_metal_class, define_usize_property};
use crate::apple::core_data::string;
use crate::apple::shared::counted;
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::{define_property, property_get, property_set};
use crate::apple_objects::runtime::{self, Id, Sel};

struct SamplerState {
    device: Id,
    handle: u64,
    label: String,
    spec: SamplerSpec,
    /// The same sampler with other LOD clamps, as `(min bits, max bits, handle)`.
    clamped: Vec<(u32, u32, u64)>,
}

struct HeapState {
    device: Id,
    size: usize,
    used_size: usize,
    storage_mode: usize,
    cpu_cache_mode: usize,
    label: String,
    /// The buffers and textures made from it with their backend's names, which are never used
    /// twice; some may be gone again.
    made: Vec<(Id, u64)>,
}

static SAMPLER_DESCRIPTORS: OnceLock<Mutex<HashMap<Id, SamplerSpec>>> = OnceLock::new();
static SAMPLERS: OnceLock<Mutex<HashMap<Id, SamplerState>>> = OnceLock::new();
static HEAPS: OnceLock<Mutex<HashMap<Id, HeapState>>> = OnceLock::new();

fn sampler_descriptors() -> &'static Mutex<HashMap<Id, SamplerSpec>> {
    SAMPLER_DESCRIPTORS.get_or_init(|| Mutex::new(HashMap::new()))
}

fn samplers() -> &'static Mutex<HashMap<Id, SamplerState>> {
    SAMPLERS.get_or_init(|| Mutex::new(HashMap::new()))
}

fn heaps() -> &'static Mutex<HashMap<Id, HeapState>> {
    HEAPS.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Registers sampler, heap, fence, and event Metal Objective-C classes.
pub(super) fn register() {
    let descriptor = define_metal_class("MTLSamplerDescriptor", "NSObject", &[]);
    methods(
        descriptor,
        &[
            ("init", sampler_descriptor_init as usize),
            ("copyWithZone:", sampler_descriptor_copy as usize),
            ("minFilter", sampler_min_filter as usize),
            ("setMinFilter:", sampler_set_min_filter as usize),
            ("magFilter", sampler_mag_filter as usize),
            ("setMagFilter:", sampler_set_mag_filter as usize),
            ("mipFilter", sampler_mip_filter as usize),
            ("setMipFilter:", sampler_set_mip_filter as usize),
            ("maxAnisotropy", sampler_max_anisotropy as usize),
            ("setMaxAnisotropy:", sampler_set_max_anisotropy as usize),
            ("sAddressMode", sampler_address_horizontal as usize),
            ("setSAddressMode:", sampler_set_address_horizontal as usize),
            ("tAddressMode", sampler_address_vertical as usize),
            ("setTAddressMode:", sampler_set_address_vertical as usize),
            ("rAddressMode", sampler_address_depth as usize),
            ("setRAddressMode:", sampler_set_address_depth as usize),
            ("borderColor", sampler_border as usize),
            ("setBorderColor:", sampler_set_border as usize),
            ("normalizedCoordinates", sampler_normalized as usize),
            ("setNormalizedCoordinates:", sampler_set_normalized as usize),
            ("lodMinClamp", sampler_lod_min as usize),
            ("setLodMinClamp:", sampler_set_lod_min as usize),
            ("lodMaxClamp", sampler_lod_max as usize),
            ("setLodMaxClamp:", sampler_set_lod_max as usize),
            ("lodAverage", sampler_lod_average as usize),
            ("setLodAverage:", sampler_set_lod_average as usize),
            ("compareFunction", sampler_compare as usize),
            ("setCompareFunction:", sampler_set_compare as usize),
            ("label", property_label as usize),
            ("setLabel:", property_set_label as usize),
            ("supportArgumentBuffers", sampler_for_arguments as usize),
            ("setSupportArgumentBuffers:", sampler_set_for_arguments as usize),
        ],
    );

    let state = define_metal_class("MTLSamplerState", "NSObject", &["MTLSamplerState"]);
    methods(
        state,
        &[
            ("gpuResourceID", argument_encoders::sampler_resource as usize),
            ("device", sampler_state_device as usize),
            ("label", sampler_state_label as usize),
        ],
    );

    let heap_descriptor = define_metal_class("MTLHeapDescriptor", "NSObject", &[]);
    methods(
        heap_descriptor,
        &[
            ("size", heap_desc_size as usize),
            ("setSize:", heap_desc_set_size as usize),
            ("storageMode", heap_desc_storage_mode as usize),
            ("setStorageMode:", heap_desc_set_storage_mode as usize),
            ("cpuCacheMode", heap_desc_cpu_cache_mode as usize),
            ("setCpuCacheMode:", heap_desc_set_cpu_cache_mode as usize),
        ],
    );
    allow_copies(&["MTLHeapDescriptor"]);

    let heap = define_metal_class("MTLHeap", "NSObject", &["MTLHeap"]);
    methods(
        heap,
        &[
            ("device", heap_device as usize),
            ("size", heap_size as usize),
            ("usedSize", heap_used_size as usize),
            ("currentAllocatedSize", heap_used_size as usize),
            ("storageMode", heap_storage_mode as usize),
            ("cpuCacheMode", heap_cpu_cache_mode as usize),
            ("label", heap_label as usize),
            ("setLabel:", heap_set_label as usize),
            ("maxAvailableSizeWithAlignment:", heap_max_available as usize),
            ("newBufferWithLength:options:", heap_new_buffer as usize),
            ("newBufferWithLength:options:offset:", heap_new_buffer_offset as usize),
            ("newTextureWithDescriptor:", heap_new_texture as usize),
            ("newTextureWithDescriptor:offset:", heap_new_texture_offset as usize),
        ],
    );

    let fence = define_metal_class("MTLFence", "NSObject", &["MTLFence"]);
    methods(
        fence,
        &[
            ("device", property_device as usize),
            ("label", property_label as usize),
            ("setLabel:", property_set_label as usize),
        ],
    );
}

/// Creates a new `+1` `MTLSamplerState` from an `MTLSamplerDescriptor`.
pub(super) fn make_sampler(device: Id, descriptor: Id) -> Id {
    let spec = sampler_descriptors()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&descriptor)
        .cloned()
        .unwrap_or_default();
    let handle = backend().create_sampler(&spec);
    let object = runtime::alloc_instance(runtime::class_named("MTLSamplerState"));
    samplers()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(
            object,
            SamplerState {
                device,
                handle,
                label: String::new(),
                spec,
                clamped: Vec::new(),
            },
        );
    counted::track(object, |dead| {
        if let Some(state) = samplers().lock().unwrap().remove(&dead) {
            backend().destroy_sampler(state.handle);
            for (_, _, handle) in state.clamped {
                backend().destroy_sampler(handle);
            }
        }
    });
    object
}

/// Returns the backend sampler handle for an `MTLSamplerState`, or `0`.
pub(super) fn sampler_handle(object: Id) -> u64 {
    samplers()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&object)
        .map(|state| state.handle)
        .unwrap_or(0)
}

/// The handle to bind when an encoder is given its own LOD clamps with a sampler, or `0`.
///
/// Those clamps take the place of the sampler's own, so another pair needs another backend sampler.
pub(super) fn clamped_sampler_handle(object: Id, lowest: f32, highest: f32) -> u64 {
    let mut table = samplers().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let Some(state) = table.get_mut(&object) else {
        return 0;
    };
    let wanted = (lowest.to_bits(), highest.to_bits());
    if wanted == (state.spec.lod_min_clamp.to_bits(), state.spec.lod_max_clamp.to_bits()) {
        return state.handle;
    }
    if let Some(&(_, _, handle)) = state.clamped.iter().find(|&&(low, high, _)| (low, high) == wanted) {
        return handle;
    }
    let spec = SamplerSpec {
        lod_min_clamp: lowest,
        lod_max_clamp: highest,
        ..state.spec.clone()
    };
    let handle = backend().create_sampler(&spec);
    state.clamped.push((wanted.0, wanted.1, handle));
    handle
}

/// The sampler whose `gpuResourceID` is `name`, or 0.
pub(super) fn sampler_with_handle(name: u64) -> Id {
    let handle = backend().sampler_of_name(name);
    let table = samplers().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let found = table.iter().find(|(_, state)| state.handle == handle);
    found.map_or(0, |(&object, _)| object)
}

pub(super) fn make_fence(device: Id) -> Id {
    let object = alloc_tracked("MTLFence");
    property_set(object, "device", device as u64);
    object
}

pub(super) fn make_heap(device: Id, descriptor: Id) -> Id {
    let size = property_get(descriptor, "size").unwrap_or(0) as usize;
    let storage_mode = property_get(descriptor, "storageMode").map_or(STORAGE_MODE_PRIVATE, |mode| mode as usize);
    let cpu_cache_mode = property_get(descriptor, "cpuCacheMode").unwrap_or(0) as usize;
    let object = runtime::alloc_instance(runtime::class_named("MTLHeap"));
    heaps().lock().unwrap().insert(
        object,
        HeapState {
            device,
            size,
            used_size: 0,
            storage_mode,
            cpu_cache_mode,
            label: String::new(),
            made: Vec::new(),
        },
    );
    counted::track(object, |dead| {
        heaps().lock().unwrap().remove(&dead);
    });
    object
}

fn with_sampler_descriptor<Output>(this: Id, action: impl FnOnce(&mut SamplerSpec) -> Output) -> Output {
    let mut guard = sampler_descriptors()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    action(guard.entry(this).or_default())
}

extern "C" fn sampler_descriptor_init(this: Id, _: Sel) -> Id {
    with_sampler_descriptor(this, |_| ());
    counted::track(this, |dead| {
        sampler_descriptors().lock().unwrap().remove(&dead);
    });
    this
}

extern "C" fn sampler_descriptor_copy(this: Id, _: Sel, _zone: usize) -> Id {
    let spec = with_sampler_descriptor(this, |spec| spec.clone());
    let copy = runtime::alloc_instance(runtime::class_named("MTLSamplerDescriptor"));
    sampler_descriptors().lock().unwrap().insert(copy, spec);
    counted::track(copy, |dead| {
        sampler_descriptors().lock().unwrap().remove(&dead);
    });
    copy
}

extern "C" fn sampler_for_arguments(this: Id, _: Sel) -> bool {
    property_get(this, "supportArgumentBuffers").unwrap_or(0) != 0
}
extern "C" fn sampler_set_for_arguments(this: Id, _: Sel, value: bool) {
    property_set(this, "supportArgumentBuffers", u64::from(value));
}
extern "C" fn sampler_min_filter(this: Id, _: Sel) -> usize {
    with_sampler_descriptor(this, |spec| spec.min_filter)
}
extern "C" fn sampler_set_min_filter(this: Id, _: Sel, value: usize) {
    with_sampler_descriptor(this, |spec| spec.min_filter = value);
}
extern "C" fn sampler_mag_filter(this: Id, _: Sel) -> usize {
    with_sampler_descriptor(this, |spec| spec.mag_filter)
}
extern "C" fn sampler_set_mag_filter(this: Id, _: Sel, value: usize) {
    with_sampler_descriptor(this, |spec| spec.mag_filter = value);
}
extern "C" fn sampler_mip_filter(this: Id, _: Sel) -> usize {
    with_sampler_descriptor(this, |spec| spec.mip_filter)
}
extern "C" fn sampler_set_mip_filter(this: Id, _: Sel, value: usize) {
    with_sampler_descriptor(this, |spec| spec.mip_filter = value);
}
extern "C" fn sampler_max_anisotropy(this: Id, _: Sel) -> usize {
    with_sampler_descriptor(this, |spec| spec.max_anisotropy)
}
extern "C" fn sampler_set_max_anisotropy(this: Id, _: Sel, value: usize) {
    with_sampler_descriptor(this, |spec| spec.max_anisotropy = value.max(1));
}
extern "C" fn sampler_address_horizontal(this: Id, _: Sel) -> usize {
    with_sampler_descriptor(this, |spec| spec.address_s)
}
extern "C" fn sampler_set_address_horizontal(this: Id, _: Sel, value: usize) {
    with_sampler_descriptor(this, |spec| spec.address_s = value);
}
extern "C" fn sampler_address_vertical(this: Id, _: Sel) -> usize {
    with_sampler_descriptor(this, |spec| spec.address_t)
}
extern "C" fn sampler_set_address_vertical(this: Id, _: Sel, value: usize) {
    with_sampler_descriptor(this, |spec| spec.address_t = value);
}
extern "C" fn sampler_address_depth(this: Id, _: Sel) -> usize {
    with_sampler_descriptor(this, |spec| spec.address_r)
}
extern "C" fn sampler_set_address_depth(this: Id, _: Sel, value: usize) {
    with_sampler_descriptor(this, |spec| spec.address_r = value);
}
extern "C" fn sampler_border(this: Id, _: Sel) -> usize {
    with_sampler_descriptor(this, |spec| spec.border_color)
}
extern "C" fn sampler_set_border(this: Id, _: Sel, value: usize) {
    with_sampler_descriptor(this, |spec| spec.border_color = value);
}
extern "C" fn sampler_normalized(this: Id, _: Sel) -> bool {
    with_sampler_descriptor(this, |spec| spec.normalized_coordinates)
}
extern "C" fn sampler_set_normalized(this: Id, _: Sel, value: bool) {
    with_sampler_descriptor(this, |spec| spec.normalized_coordinates = value);
}
extern "C" fn sampler_lod_min(this: Id, _: Sel) -> f32 {
    with_sampler_descriptor(this, |spec| spec.lod_min_clamp)
}
extern "C" fn sampler_set_lod_min(this: Id, _: Sel, value: f32) {
    with_sampler_descriptor(this, |spec| spec.lod_min_clamp = value);
}
extern "C" fn sampler_lod_max(this: Id, _: Sel) -> f32 {
    with_sampler_descriptor(this, |spec| spec.lod_max_clamp)
}
extern "C" fn sampler_set_lod_max(this: Id, _: Sel, value: f32) {
    with_sampler_descriptor(this, |spec| spec.lod_max_clamp = value);
}
extern "C" fn sampler_lod_average(this: Id, _: Sel) -> bool {
    property_get(this, "lodAverage").unwrap_or(0) != 0
}
extern "C" fn sampler_set_lod_average(this: Id, _: Sel, value: bool) {
    property_set(this, "lodAverage", u64::from(value));
}
extern "C" fn sampler_compare(this: Id, _: Sel) -> usize {
    with_sampler_descriptor(this, |spec| spec.compare_function)
}
extern "C" fn sampler_set_compare(this: Id, _: Sel, value: usize) {
    with_sampler_descriptor(this, |spec| spec.compare_function = value);
}

extern "C" fn sampler_state_device(this: Id, _: Sel) -> Id {
    samplers()
        .lock()
        .unwrap()
        .get(&this)
        .map(|state| state.device)
        .unwrap_or(0)
}
extern "C" fn sampler_state_label(this: Id, _: Sel) -> Id {
    samplers()
        .lock()
        .unwrap()
        .get(&this)
        .filter(|state| !state.label.is_empty())
        .map(|state| string::make(&state.label))
        .unwrap_or(0)
}

define_property!(property_label, property_set_label, "label", copy, 0);
define_usize_property!(heap_desc_size, heap_desc_set_size, "size", 0);
define_usize_property!(
    heap_desc_storage_mode,
    heap_desc_set_storage_mode,
    "storageMode",
    STORAGE_MODE_PRIVATE
);
define_usize_property!(
    heap_desc_cpu_cache_mode,
    heap_desc_set_cpu_cache_mode,
    "cpuCacheMode",
    0
);

extern "C" fn property_device(this: Id, _: Sel) -> Id {
    property_get(this, "device").unwrap_or(0) as Id
}

extern "C" fn heap_device(this: Id, _: Sel) -> Id {
    heaps()
        .lock()
        .unwrap()
        .get(&this)
        .map(|state| state.device)
        .unwrap_or(0)
}
extern "C" fn heap_size(this: Id, _: Sel) -> usize {
    heaps().lock().unwrap().get(&this).map(|state| state.size).unwrap_or(0)
}
extern "C" fn heap_used_size(this: Id, _: Sel) -> usize {
    heaps()
        .lock()
        .unwrap()
        .get(&this)
        .map(|state| state.used_size)
        .unwrap_or(0)
}
extern "C" fn heap_storage_mode(this: Id, _: Sel) -> usize {
    heaps()
        .lock()
        .unwrap()
        .get(&this)
        .map(|state| state.storage_mode)
        .unwrap_or(0)
}
extern "C" fn heap_cpu_cache_mode(this: Id, _: Sel) -> usize {
    heaps()
        .lock()
        .unwrap()
        .get(&this)
        .map(|state| state.cpu_cache_mode)
        .unwrap_or(0)
}
extern "C" fn heap_max_available(this: Id, _: Sel, _alignment: usize) -> usize {
    heaps()
        .lock()
        .unwrap()
        .get(&this)
        .map(|state| state.size.saturating_sub(state.used_size))
        .unwrap_or(0)
}
extern "C" fn heap_label(this: Id, _: Sel) -> Id {
    heaps()
        .lock()
        .unwrap()
        .get(&this)
        .filter(|state| !state.label.is_empty())
        .map(|state| string::make(&state.label))
        .unwrap_or(0)
}
extern "C" fn heap_set_label(this: Id, _: Sel, label: Id) {
    let text = if label != 0 { string::get(label) } else { String::new() };
    if let Some(state) = heaps().lock().unwrap().get_mut(&this) {
        state.label = text;
    }
}
const HEAP_ALIGNMENT_BYTES: usize = 256;

fn heap_texture_bytes(descriptor: Id) -> usize {
    let spec = texture_descriptor_spec(descriptor);
    let format = pixel_format_info(spec.pixel_format);
    let blocks_x = spec.width.max(1).div_ceil(format.block_width);
    let blocks_y = spec.height.max(1).div_ceil(format.block_height);
    let base_bytes = blocks_x * blocks_y * spec.depth.max(1) * spec.array_length.max(1) * format.bytes_per_block;
    let total = if spec.mipmap_level_count > 1 {
        base_bytes + base_bytes / 2
    } else {
        base_bytes
    };
    total.max(HEAP_ALIGNMENT_BYTES).next_multiple_of(HEAP_ALIGNMENT_BYTES)
}

extern "C" fn heap_new_buffer(this: Id, _: Sel, length: usize, options: usize) -> Id {
    let aligned_length = length.max(1).next_multiple_of(HEAP_ALIGNMENT_BYTES);
    let (device, offset) = {
        let mut guard = heaps().lock().unwrap();
        let Some(state) = guard.get_mut(&this) else { return 0 };
        let offset = state.used_size.next_multiple_of(HEAP_ALIGNMENT_BYTES);
        state.used_size = offset.saturating_add(aligned_length);
        (state.device, offset)
    };
    let buffer = make_buffer_with_length(device, length, options);
    if buffer != 0 {
        set_resource_heap(buffer, this, offset);
        remember_made(this, buffer);
    }
    buffer
}

extern "C" fn heap_new_buffer_offset(this: Id, _: Sel, length: usize, options: usize, offset: usize) -> Id {
    let device = {
        let mut guard = heaps().lock().unwrap();
        let Some(state) = guard.get_mut(&this) else { return 0 };
        let end = offset.saturating_add(length.max(1).next_multiple_of(HEAP_ALIGNMENT_BYTES));
        state.used_size = state.used_size.max(end);
        state.device
    };
    let buffer = make_buffer_with_length(device, length, options);
    if buffer != 0 {
        set_resource_heap(buffer, this, offset);
        remember_made(this, buffer);
    }
    buffer
}

/// The backend's name of a buffer or a texture that is still there.
fn resource_handle(resource: Id) -> Option<u64> {
    let buffer = buffer_info(resource).map(|(handle, _)| handle);
    buffer.or_else(|| texture_info(resource).map(|(handle, _)| handle))
}

fn remember_made(heap: Id, resource: Id) {
    let Some(handle) = resource_handle(resource) else {
        return;
    };
    let mut made = heap_made(heap);
    made.push((resource, handle));
    if let Some(state) = heaps().lock().unwrap().get_mut(&heap) {
        state.made = made;
    }
}

/// What a game made from a heap and still has.
fn heap_made(heap: Id) -> Vec<(Id, u64)> {
    let made = heaps().lock().unwrap().get(&heap).map(|state| state.made.clone());
    let made = made.unwrap_or_default().into_iter();
    made.filter(|&(resource, handle)| resource_handle(resource) == Some(handle))
        .collect()
}

pub(super) fn heap_resources(heap: Id) -> Vec<Id> {
    heap_made(heap).into_iter().map(|(resource, _)| resource).collect()
}

extern "C" fn heap_new_texture(this: Id, _: Sel, descriptor: Id) -> Id {
    let bytes = heap_texture_bytes(descriptor);
    let (device, offset) = {
        let mut guard = heaps().lock().unwrap();
        let Some(state) = guard.get_mut(&this) else { return 0 };
        let offset = state.used_size.next_multiple_of(HEAP_ALIGNMENT_BYTES);
        state.used_size = offset.saturating_add(bytes);
        (state.device, offset)
    };
    if device == 0 {
        return 0;
    }
    let texture = make_texture_from_descriptor(device, descriptor);
    if texture != 0 {
        set_resource_heap(texture, this, offset);
        remember_made(this, texture);
    }
    texture
}

extern "C" fn heap_new_texture_offset(this: Id, _: Sel, descriptor: Id, offset: usize) -> Id {
    let bytes = heap_texture_bytes(descriptor);
    let device = {
        let mut guard = heaps().lock().unwrap();
        let Some(state) = guard.get_mut(&this) else { return 0 };
        state.used_size = state.used_size.max(offset.saturating_add(bytes));
        state.device
    };
    if device == 0 {
        return 0;
    }
    let texture = make_texture_from_descriptor(device, descriptor);
    if texture != 0 {
        set_resource_heap(texture, this, offset);
        remember_made(this, texture);
    }
    texture
}
