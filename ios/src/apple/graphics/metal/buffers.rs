//! `MTLBuffer` CPU-accessible memory storage, GPU synchronization, and Objective-C methods.
//!
//! Used by `super::{blit_encoder, commands, compute_encoder, device, render_encoder, samplers_sync}`
//! to allocate linear GPU buffers, return stable CPU `contents` pointers, and synchronize Shared
//! buffer bytes to and from the backend across command buffer commits.
//!
//! Uses `super::{backend, constants, textures, define_metal_class, MetalOrigin, MetalRange,
//! MetalRegion, MetalSize}`, `crate::apple::core_data::string`, `crate::apple::shared::{counted,
//! object}`, `crate::apple_objects::runtime`, and `crate::apple_system::mach`.
//!
//! Main parts, in order: buffer memory types and table, `register`, sibling factory/sync helpers,
//! and `MTLBuffer` Objective-C method handlers.

use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use super::backend::backend;
use super::constants::{
    RESOURCE_CPU_CACHE_MODE_MASK, RESOURCE_STORAGE_MODE_MASK, RESOURCE_STORAGE_MODE_SHIFT, STORAGE_MODE_PRIVATE,
};
use super::texture_descriptor::texture_descriptor_spec;
use super::textures::create_texture_backed_by_buffer;
use super::{argument_encoders, define_metal_class, MetalOrigin, MetalRange, MetalRegion, MetalSize};
use crate::apple::core_data::string;
use crate::apple::shared::counted;
use crate::apple::shared::object::methods;
use crate::apple_objects::runtime::{self, Id, Sel};
use crate::apple_system::mach::{block_copy, block_release, BlockHeader};

/// Largest buffer a device hands out; a bigger request returns `nil`.
pub(super) const MAX_BUFFER_LENGTH_BYTES: usize = 256 * 1024 * 1024;
const PURGEABLE_STATE_NON_VOLATILE: usize = 2;

/// Lock-free total of standalone buffers, standalone textures, and heaps currently alive.
static ALLOCATED_BYTES: AtomicUsize = AtomicUsize::new(0);

/// Adds `bytes` to `MTLDevice.currentAllocatedSize`.
pub(super) fn add_allocated_bytes(bytes: usize) {
    if bytes > 0 {
        ALLOCATED_BYTES.fetch_add(bytes, Ordering::Relaxed);
    }
}

/// Subtracts `bytes` from `MTLDevice.currentAllocatedSize` without underflow.
pub(super) fn sub_allocated_bytes(bytes: usize) {
    if bytes > 0 {
        let _ = ALLOCATED_BYTES.fetch_update(Ordering::Relaxed, Ordering::Relaxed, |current| {
            Some(current.saturating_sub(bytes))
        });
    }
}

/// Returns the current device allocation total in bytes without locking.
pub(super) fn current_allocated_bytes() -> usize {
    ALLOCATED_BYTES.load(Ordering::Relaxed)
}

/// The bytes behind a buffer. Owned memory is kept as a raw pointer because the game writes to it.
enum BufferMemory {
    Owned(Arc<OwnedBytes>),
    /// The very bytes the chip reads, where the way offers them: nothing is copied over.
    Mapped(*mut u8),
    External {
        pointer: *mut u8,
        deallocator: usize,
    },
}

unsafe impl Send for BufferMemory {}

/// Bytes that go when the buffer and every upload that reads them are done with them.
struct OwnedBytes(*mut [u8]);

unsafe impl Send for OwnedBytes {}
unsafe impl Sync for OwnedBytes {}

impl Drop for OwnedBytes {
    fn drop(&mut self) {
        drop(unsafe { Box::from_raw(self.0) });
    }
}

/// What an upload reads after the table of buffers is free for others again.
enum UploadBytes {
    Kept(Arc<OwnedBytes>),
    /// Memory of the game's own may go at any time once the game lets go of the buffer.
    Copied(Vec<u8>),
}

impl UploadBytes {
    fn as_slice(&self) -> &[u8] {
        match self {
            Self::Kept(bytes) => unsafe { &*bytes.0 },
            Self::Copied(bytes) => bytes,
        }
    }
}

fn owned_memory(bytes: Vec<u8>) -> BufferMemory {
    BufferMemory::Owned(Arc::new(OwnedBytes(Box::into_raw(bytes.into_boxed_slice()))))
}

/// The chip's own bytes where the processor can see them, and a copy of `bytes` where it cannot.
fn memory_of(handle: u64, bytes: impl FnOnce() -> Vec<u8>) -> BufferMemory {
    match backend().buffer_contents(handle) {
        Some(pointer) => BufferMemory::Mapped(pointer),
        None => owned_memory(bytes()),
    }
}

fn valid_length(length: usize) -> bool {
    length > 0 && length <= MAX_BUFFER_LENGTH_BYTES
}

struct BufferState {
    device: Id,
    handle: u64,
    length: usize,
    counted_bytes: usize,
    storage_mode: usize,
    cpu_cache_mode: usize,
    resource_options: usize,
    memory: BufferMemory,
    label: String,
}

impl BufferState {
    fn raw_pointer(&self) -> *mut u8 {
        match &self.memory {
            BufferMemory::Owned(bytes) => bytes.0.cast::<u8>(),
            BufferMemory::Mapped(pointer) => *pointer,
            BufferMemory::External { pointer, .. } => *pointer,
        }
    }

    fn as_slice(&self) -> &[u8] {
        let pointer = self.raw_pointer();
        if pointer.is_null() || self.length == 0 {
            &[]
        } else {
            unsafe { std::slice::from_raw_parts(pointer, self.length) }
        }
    }

    fn as_mut_slice(&mut self) -> &mut [u8] {
        let pointer = self.raw_pointer();
        if pointer.is_null() || self.length == 0 {
            &mut []
        } else {
            unsafe { std::slice::from_raw_parts_mut(pointer, self.length) }
        }
    }
}

static BUFFERS: OnceLock<Mutex<HashMap<Id, BufferState>>> = OnceLock::new();

fn buffers() -> &'static Mutex<HashMap<Id, BufferState>> {
    BUFFERS.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Registers the `MTLBuffer` Objective-C class.
pub(super) fn register() {
    let buffer = define_metal_class("MTLBuffer", "NSObject", &["MTLBuffer", "MTLResource"]);
    methods(
        buffer,
        &[
            ("length", buffer_length as usize),
            ("allocatedSize", buffer_length as usize),
            ("contents", buffer_contents as usize),
            ("didModifyRange:", buffer_did_modify_range as usize),
            ("addDebugMarker:range:", buffer_noop_marker as usize),
            ("removeAllDebugMarkers", buffer_noop as usize),
            (
                "newTextureWithDescriptor:offset:bytesPerRow:",
                buffer_new_texture as usize,
            ),
            ("device", buffer_device as usize),
            ("storageMode", buffer_storage_mode as usize),
            ("cpuCacheMode", buffer_cpu_cache_mode as usize),
            ("resourceOptions", buffer_resource_options as usize),
            ("hazardTrackingMode", buffer_zero as usize),
            ("gpuAddress", argument_encoders::gpu_address as usize),
            ("setPurgeableState:", buffer_purgeable as usize),
            ("label", buffer_label as usize),
            ("setLabel:", buffer_set_label as usize),
        ],
    );
}

/// Creates a new `+1` `MTLBuffer` zero-initialized to `length` bytes.
pub(super) fn make_buffer_with_length(device: Id, length: usize, options: usize) -> Id {
    if !valid_length(length) {
        return 0;
    }
    let storage_mode = (options & RESOURCE_STORAGE_MODE_MASK) >> RESOURCE_STORAGE_MODE_SHIFT;
    let cpu_cache_mode = options & RESOURCE_CPU_CACHE_MODE_MASK;
    let handle = backend().create_buffer(length, None);
    store_buffer(BufferState {
        device,
        handle,
        length,
        counted_bytes: length,
        storage_mode,
        cpu_cache_mode,
        resource_options: options,
        memory: memory_of(handle, || vec![0u8; length]),
        label: String::new(),
    })
}

/// Creates a new `+1` `MTLBuffer` copying `length` bytes from `pointer`.
pub(super) fn make_buffer_with_bytes(device: Id, pointer: *const u8, length: usize, options: usize) -> Id {
    if !valid_length(length) {
        return 0;
    }
    let storage_mode = (options & RESOURCE_STORAGE_MODE_MASK) >> RESOURCE_STORAGE_MODE_SHIFT;
    let cpu_cache_mode = options & RESOURCE_CPU_CACHE_MODE_MASK;
    let mut backing = vec![0u8; length];
    if !pointer.is_null() {
        backing.copy_from_slice(unsafe { std::slice::from_raw_parts(pointer, length) });
    }
    let handle = backend().create_buffer(length, Some(&backing));
    store_buffer(BufferState {
        device,
        handle,
        length,
        counted_bytes: length,
        storage_mode,
        cpu_cache_mode,
        resource_options: options,
        memory: memory_of(handle, || backing),
        label: String::new(),
    })
}

/// Creates a new `+1` `MTLBuffer` wrapping an external CPU pointer with an optional deallocator block.
pub(super) fn make_buffer_with_bytes_no_copy(
    device: Id,
    pointer: *mut u8,
    length: usize,
    options: usize,
    deallocator: usize,
) -> Id {
    if pointer.is_null() || !valid_length(length) {
        return 0;
    }
    let storage_mode = (options & RESOURCE_STORAGE_MODE_MASK) >> RESOURCE_STORAGE_MODE_SHIFT;
    let cpu_cache_mode = options & RESOURCE_CPU_CACHE_MODE_MASK;
    let initial = unsafe { std::slice::from_raw_parts(pointer, length) };
    let handle = backend().create_buffer(length, Some(initial));
    let copied_deallocator = if deallocator != 0 {
        block_copy(deallocator as *mut BlockHeader) as usize
    } else {
        0
    };
    store_buffer(BufferState {
        device,
        handle,
        length,
        counted_bytes: length,
        storage_mode,
        cpu_cache_mode,
        resource_options: options,
        memory: BufferMemory::External {
            pointer,
            deallocator: copied_deallocator,
        },
        label: String::new(),
    })
}

/// Stops counting `object` as a standalone buffer once it belongs to an `MTLHeap`.
pub(super) fn move_buffer_to_heap(object: Id) {
    let removed = {
        let mut guard = buffers().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        guard
            .get_mut(&object)
            .map(|state| std::mem::take(&mut state.counted_bytes))
            .unwrap_or(0)
    };
    sub_allocated_bytes(removed);
}

/// Returns `(backend_handle, length)` for an `MTLBuffer`, if valid.
pub(super) fn buffer_info(object: Id) -> Option<(u64, usize)> {
    buffers()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&object)
        .map(|state| (state.handle, state.length))
}

/// The address of the bytes behind an `MTLBuffer` in the game's memory, and how many there are.
pub(super) fn buffer_memory(object: Id) -> Option<(usize, usize)> {
    let table = buffers().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let state = table.get(&object)?;
    Some((state.raw_pointer() as usize, state.length))
}

/// The buffer that an address made from its `gpuAddress` lies in, and how far in it is.
pub(super) fn buffer_at(address: u64) -> Option<(Id, usize)> {
    let (handle, offset) = backend().place_of_address(address);
    let table = buffers().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let (&object, _) = table
        .iter()
        .find(|(_, state)| state.handle == handle && offset < state.length)?;
    Some((object, offset))
}

impl BufferState {
    /// Whether bytes have to be carried between the game's memory and the chip's.
    fn keeps_own_copy(&self) -> bool {
        !matches!(self.memory, BufferMemory::Mapped(_))
    }
}

/// Uploads CPU-accessible `MTLBuffer` bytes to the backend GPU buffer before GPU execution.
pub(super) fn sync_buffer_to_gpu(object: Id) {
    sync_buffers_to_gpu(std::iter::once(object));
}

/// Uploads the bytes of several buffers at once, straight from the memory they share with the game.
pub(super) fn sync_buffers_to_gpu(objects: impl Iterator<Item = Id>) {
    let uploads: Vec<(u64, UploadBytes)> = {
        let guard = buffers().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        objects
            .filter_map(|object| guard.get(&object))
            .filter(|state| state.keeps_own_copy() && state.storage_mode != STORAGE_MODE_PRIVATE && state.length > 0)
            .map(|state| {
                let bytes = match &state.memory {
                    BufferMemory::Owned(bytes) => UploadBytes::Kept(bytes.clone()),
                    _ => UploadBytes::Copied(state.as_slice().to_vec()),
                };
                (state.handle, bytes)
            })
            .collect()
    };
    if !uploads.is_empty() {
        let updates: Vec<_> = uploads
            .iter()
            .map(|(handle, bytes)| (*handle, 0, bytes.as_slice()))
            .collect();
        backend().update_buffers(&updates);
    }
}

/// Reads backend GPU buffer bytes back into CPU-accessible `MTLBuffer` memory after GPU writes.
pub(super) fn sync_buffer_from_gpu(object: Id) {
    let target = {
        let guard = buffers().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        guard.get(&object).and_then(|state| {
            let copied = state.keeps_own_copy() && state.storage_mode != STORAGE_MODE_PRIVATE;
            (copied && state.length > 0).then_some((state.handle, state.length))
        })
    };
    let Some((handle, length)) = target else { return };
    let mut bytes = vec![0u8; length];
    backend().read_buffer(handle, 0, &mut bytes);
    let mut guard = buffers().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(state) = guard.get_mut(&object) {
        let copy_length = state.length.min(bytes.len());
        state.as_mut_slice()[..copy_length].copy_from_slice(&bytes[..copy_length]);
    }
}

fn store_buffer(state: BufferState) -> Id {
    let counted_bytes = state.counted_bytes;
    let object = runtime::alloc_instance(runtime::class_named("MTLBuffer"));
    buffers()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(object, state);
    add_allocated_bytes(counted_bytes);
    counted::track(object, free_buffer);
    object
}

fn free_buffer(object: Id) {
    let removed = buffers()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .remove(&object);
    if let Some(state) = removed {
        sub_allocated_bytes(state.counted_bytes);
        backend().destroy_buffer(state.handle);
        if let BufferMemory::External { pointer, deallocator } = state.memory {
            if deallocator != 0 {
                let invoke = unsafe { (*(deallocator as *const BlockHeader)).invoke };
                let function: extern "C" fn(usize, *mut u8, usize) = unsafe { std::mem::transmute(invoke) };
                function(deallocator, pointer, state.length);
                block_release(deallocator as *mut BlockHeader);
            }
        }
    }
}

extern "C" fn buffer_length(this: Id, _selector: Sel) -> usize {
    buffers()
        .lock()
        .unwrap()
        .get(&this)
        .map(|state| state.length)
        .unwrap_or(0)
}

extern "C" fn buffer_contents(this: Id, _selector: Sel) -> usize {
    buffers()
        .lock()
        .unwrap()
        .get(&this)
        .filter(|state| state.storage_mode != STORAGE_MODE_PRIVATE)
        .map(|state| state.raw_pointer() as usize)
        .unwrap_or(0)
}

extern "C" fn buffer_did_modify_range(this: Id, _selector: Sel, range: MetalRange) {
    let update = {
        let guard = buffers().lock().unwrap();
        guard
            .get(&this)
            .filter(|state| state.keeps_own_copy())
            .and_then(|state| {
                let start = range.location.min(state.length);
                let end = range.location.saturating_add(range.length).min(state.length);
                (end > start).then(|| (state.handle, start, state.as_slice()[start..end].to_vec()))
            })
    };
    if let Some((handle, offset, bytes)) = update {
        backend().update_buffer(handle, offset, &bytes);
    }
}

extern "C" fn buffer_new_texture(this: Id, _selector: Sel, descriptor: Id, offset: usize, bytes_per_row: usize) -> Id {
    let (device, initial_bytes) = {
        let guard = buffers().lock().unwrap();
        let Some(state) = guard.get(&this) else { return 0 };
        let start = offset.min(state.length);
        (state.device, state.as_slice()[start..].to_vec())
    };
    let spec = texture_descriptor_spec(descriptor);
    let texture = create_texture_backed_by_buffer(device, spec.clone(), this, offset, bytes_per_row);
    if texture != 0 && !initial_bytes.is_empty() {
        let region = MetalRegion {
            origin: MetalOrigin { x: 0, y: 0, z: 0 },
            size: MetalSize {
                width: spec.width.max(1),
                height: spec.height.max(1),
                depth: spec.depth.max(1),
            },
        };
        super::textures::upload_texture_region(texture, region, 0, 0, &initial_bytes, bytes_per_row, 0);
    }
    texture
}

extern "C" fn buffer_device(this: Id, _: Sel) -> Id {
    buffers()
        .lock()
        .unwrap()
        .get(&this)
        .map(|state| state.device)
        .unwrap_or(0)
}

extern "C" fn buffer_storage_mode(this: Id, _: Sel) -> usize {
    buffers()
        .lock()
        .unwrap()
        .get(&this)
        .map(|state| state.storage_mode)
        .unwrap_or(0)
}

extern "C" fn buffer_cpu_cache_mode(this: Id, _: Sel) -> usize {
    buffers()
        .lock()
        .unwrap()
        .get(&this)
        .map(|state| state.cpu_cache_mode)
        .unwrap_or(0)
}

extern "C" fn buffer_resource_options(this: Id, _: Sel) -> usize {
    buffers()
        .lock()
        .unwrap()
        .get(&this)
        .map(|state| state.resource_options)
        .unwrap_or(0)
}

extern "C" fn buffer_label(this: Id, _: Sel) -> Id {
    buffers()
        .lock()
        .unwrap()
        .get(&this)
        .filter(|state| !state.label.is_empty())
        .map(|state| string::make(&state.label))
        .unwrap_or(0)
}

extern "C" fn buffer_set_label(this: Id, _: Sel, label: Id) {
    let text = if label != 0 { string::get(label) } else { String::new() };
    if let Some(state) = buffers().lock().unwrap().get_mut(&this) {
        state.label = text;
    }
}

extern "C" fn buffer_noop_marker(_this: Id, _: Sel, _marker: Id, _range: MetalRange) {}
extern "C" fn buffer_noop(_this: Id, _: Sel) {}
extern "C" fn buffer_zero(_this: Id, _: Sel) -> usize {
    0
}
extern "C" fn buffer_purgeable(_this: Id, _: Sel, _state: usize) -> usize {
    // The previous state: memory here is never discarded.
    PURGEABLE_STATE_NON_VOLATILE
}
