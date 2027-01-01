//! Live synchronization between `IOSurface` planes and shared `MTLTexture` GPU storage.
//!
//! Used by `super::{commands, device_answers, pipelines, textures}`, `crate::apple::graphics::io_surface`,
//! and `crate::apple::media::core_video::metal_texture_cache` so all `MTLTexture` aliases and views
//! of one `(IOSurface, plane)` share a single backend GPU storage and stay coherent within a command
//! buffer, while GPU-to-CPU readback happens lazily only when the processor locks or reads the surface.
//!
//! Uses `super::{backend, buffers, constants, gles_views, transfer_layout}`, `crate::apple::graphics::io_surface`,
//! `crate::apple::graphics::metal_shaders`, and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: shared-plane state tables, pipeline writable-texture mask registry,
//! `acquire_plane_storage` / `register_view` / `forget`, CPU-to-GPU `follow`, GPU-write marking
//! (`note_gpu_writes`), and on-demand readback (`flush_surface` / `flush_surface_plane`).

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};

use super::backend::{backend, RecordedCommand, TextureSpec};
use super::buffers::{add_allocated_bytes, sub_allocated_bytes};
use super::constants::pixel_format_info;
use super::gles_views::ViewPlace;
use super::surface_writes::collect_written_handles;
pub(super) use super::surface_writes::{
    forget_compute_pipeline, forget_render_pipeline, register_compute_pipeline, register_render_pipeline,
};
use super::transfer_layout::texture_byte_size;
use super::{MetalOrigin, MetalRegion, MetalSize};
use crate::apple::graphics::io_surface;
use crate::apple_objects::runtime::Id;

/// Fast-path flag: `false` when no `IOSurface`-backed `MTLTexture` exists, keeping normal games lock-free.
static HAS_SURFACE_TEXTURES: AtomicBool = AtomicBool::new(false);
/// Last `io_surface::write_epoch()` observed by `follow()`.
static LAST_FOLLOW_EPOCH: AtomicU64 = AtomicU64::new(0);

type PlaneKey = (Id, usize);

struct SharedPlane {
    storage_handle: u64,
    storage_spec: TextureSpec,
    counted_bytes: usize,
    last_seed: u32,
    gpu_dirty: bool,
    ref_count: usize,
}

struct TextureBinding {
    plane: PlaneKey,
    handle: u64,
    owns_view_handle: bool,
}

#[derive(Default)]
struct SurfaceTable {
    planes: HashMap<PlaneKey, SharedPlane>,
    handle_to_plane: HashMap<u64, PlaneKey>,
    texture_to_plane: HashMap<Id, TextureBinding>,
}

static TABLE: Mutex<Option<SurfaceTable>> = Mutex::new(None);

fn table() -> MutexGuard<'static, Option<SurfaceTable>> {
    TABLE.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Result of acquiring shared GPU backing storage for one `(IOSurface, plane)`.
pub(super) struct AcquiredSurfaceHandle {
    pub(super) handle: u64,
    pub(super) owns_view_handle: bool,
}

/// Acquires or creates the shared GPU storage for `(surface, plane)` matching `spec`.
///
/// Multiple `MTLTexture` objects bound to the same `(surface, plane)` share the same backend
/// texture (or create a view over it when formats differ) so writes in one pass are visible to
/// aliases in later passes without round-tripping through CPU memory.
pub(super) fn acquire_plane_storage(surface: Id, plane: usize, spec: &TextureSpec) -> Option<AcquiredSurfaceHandle> {
    if surface == 0 {
        return None;
    }
    let key = (surface, plane);
    let existing = {
        let guard = table();
        guard
            .as_ref()
            .and_then(|state| state.planes.get(&key))
            .map(|entry| (entry.storage_handle, entry.storage_spec.clone(), entry.last_seed))
    };

    if let Some((storage_handle, storage_spec, last_seed)) = existing {
        sync_plane_in_if_changed(key, storage_handle, &storage_spec, last_seed);
        let compatible = storage_spec.pixel_format == spec.pixel_format
            && storage_spec.width == spec.width
            && storage_spec.height == spec.height
            && storage_spec.texture_type == spec.texture_type;
        let (handle, owns_view_handle) = if compatible {
            (storage_handle, false)
        } else {
            let place = ViewPlace {
                parent: storage_handle,
                level: 0,
                slice: 0,
            };
            match backend().create_view(spec, place) {
                Some(view) => (view, true),
                None => (storage_handle, false),
            }
        };
        let mut guard = table();
        let state = guard.get_or_insert_with(SurfaceTable::default);
        if let Some(entry) = state.planes.get_mut(&key) {
            entry.ref_count += 1;
            if owns_view_handle {
                state.handle_to_plane.insert(handle, key);
            }
            return Some(AcquiredSurfaceHandle {
                handle,
                owns_view_handle,
            });
        }
        if owns_view_handle {
            drop(guard);
            backend().destroy_texture(handle);
        }
    }

    let (bytes, width, height, bytes_per_row, seed) = read_plane_with_seed(surface, plane)?;
    let storage_handle = backend().create_texture(spec);
    if storage_handle == 0 {
        return None;
    }
    let counted_bytes = texture_byte_size(spec);
    add_allocated_bytes(counted_bytes);
    upload_plane(storage_handle, spec, &bytes, width, height, bytes_per_row);
    {
        let mut guard = table();
        let state = guard.get_or_insert_with(SurfaceTable::default);
        state.planes.insert(
            key,
            SharedPlane {
                storage_handle,
                storage_spec: spec.clone(),
                counted_bytes,
                last_seed: seed,
                gpu_dirty: false,
                ref_count: 1,
            },
        );
        state.handle_to_plane.insert(storage_handle, key);
        HAS_SURFACE_TEXTURES.store(true, Ordering::Release);
    }
    Some(AcquiredSurfaceHandle {
        handle: storage_handle,
        owns_view_handle: false,
    })
}

/// Binds an allocated `MTLTexture` object to its already-acquired `(surface, plane)` storage.
pub(super) fn attach_texture(texture: Id, surface: Id, plane: usize, handle: u64, owns_view_handle: bool) {
    let mut guard = table();
    let state = guard.get_or_insert_with(SurfaceTable::default);
    state.texture_to_plane.insert(
        texture,
        TextureBinding {
            plane: (surface, plane),
            handle,
            owns_view_handle,
        },
    );
}

/// Tracks a texture view created from an `IOSurface`-backed texture so writes to the view dirty the plane.
pub(super) fn register_view(parent: Id, child: Id, child_handle: u64, owns_view_handle: bool) {
    if !HAS_SURFACE_TEXTURES.load(Ordering::Relaxed) || parent == 0 || child == 0 {
        return;
    }
    let mut guard = table();
    let Some(state) = guard.as_mut() else { return };
    let Some(parent_plane) = state.texture_to_plane.get(&parent).map(|binding| binding.plane) else {
        return;
    };
    if let Some(entry) = state.planes.get_mut(&parent_plane) {
        entry.ref_count += 1;
    }
    state.handle_to_plane.insert(child_handle, parent_plane);
    state.texture_to_plane.insert(
        child,
        TextureBinding {
            plane: parent_plane,
            handle: child_handle,
            owns_view_handle,
        },
    );
}

/// Releases `texture`'s reference to its shared `IOSurface` plane, flushing dirty GPU writes if last.
pub(super) fn forget(texture: Id) {
    if !HAS_SURFACE_TEXTURES.load(Ordering::Relaxed) {
        return;
    }
    let final_release = {
        let mut guard = table();
        let Some(state) = guard.as_mut() else { return };
        let Some(binding) = state.texture_to_plane.remove(&texture) else {
            return;
        };
        if binding.owns_view_handle {
            state.handle_to_plane.remove(&binding.handle);
        }
        let mut last = None;
        if let Some(entry) = state.planes.get_mut(&binding.plane) {
            entry.ref_count = entry.ref_count.saturating_sub(1);
            if entry.ref_count == 0 {
                if let Some(removed) = state.planes.remove(&binding.plane) {
                    state.handle_to_plane.remove(&removed.storage_handle);
                    last = Some((binding.plane, removed));
                }
            }
        }
        if state.planes.is_empty() {
            HAS_SURFACE_TEXTURES.store(false, Ordering::Release);
        }
        last
    };
    if let Some(((surface, plane), removed)) = final_release {
        if removed.gpu_dirty {
            read_back_plane(removed.storage_handle, &removed.storage_spec, surface, plane);
        }
        backend().destroy_texture(removed.storage_handle);
        sub_allocated_bytes(removed.counted_bytes);
    }
}

/// Uploads any `IOSurface` plane whose CPU seed changed since its last GPU sync.
pub(super) fn follow() {
    if !HAS_SURFACE_TEXTURES.load(Ordering::Relaxed) {
        return;
    }
    let epoch = io_surface::write_epoch();
    if LAST_FOLLOW_EPOCH.load(Ordering::Acquire) == epoch {
        return;
    }
    let snapshot: Vec<(PlaneKey, u64, TextureSpec, u32)> = {
        let guard = table();
        let Some(state) = guard.as_ref() else { return };
        state
            .planes
            .iter()
            .map(|(&key, entry)| (key, entry.storage_handle, entry.storage_spec.clone(), entry.last_seed))
            .collect()
    };
    for (key, handle, spec, last_seed) in snapshot {
        sync_plane_in_if_changed(key, handle, &spec, last_seed);
    }
    LAST_FOLLOW_EPOCH.store(epoch, Ordering::Release);
}

/// Brings one `MTLTexture`'s shared plane up to date with CPU writes before `getBytes:`.
pub(super) fn follow_texture(texture: Id) {
    if !HAS_SURFACE_TEXTURES.load(Ordering::Relaxed) {
        return;
    }
    let entry = {
        let guard = table();
        let Some(state) = guard.as_ref() else { return };
        let Some(binding) = state.texture_to_plane.get(&texture) else {
            return;
        };
        let Some(plane) = state.planes.get(&binding.plane) else {
            return;
        };
        (
            binding.plane,
            plane.storage_handle,
            plane.storage_spec.clone(),
            plane.last_seed,
        )
    };
    sync_plane_in_if_changed(entry.0, entry.1, &entry.2, entry.3);
}

/// Marks any `IOSurface` plane actually written by `commands` as GPU-dirty without reading back yet.
pub(super) fn note_gpu_writes(commands: &[RecordedCommand]) {
    if !HAS_SURFACE_TEXTURES.load(Ordering::Relaxed) {
        return;
    }
    let written_handles = collect_written_handles(commands);
    if written_handles.is_empty() {
        return;
    }
    let mut guard = table();
    let Some(state) = guard.as_mut() else { return };
    for handle in written_handles {
        if let Some(&key) = state.handle_to_plane.get(&handle) {
            if let Some(plane) = state.planes.get_mut(&key) {
                plane.gpu_dirty = true;
            }
        }
    }
}

/// Flushes any GPU-dirty planes of `surface` back into its CPU memory before `IOSurfaceLock` or `CVPixelBuffer` lock.
pub(crate) fn flush_surface(surface: Id) {
    if surface == 0 || !HAS_SURFACE_TEXTURES.load(Ordering::Relaxed) {
        return;
    }
    let dirty: Vec<(usize, u64, TextureSpec)> = {
        let guard = table();
        let Some(state) = guard.as_ref() else { return };
        state
            .planes
            .iter()
            .filter(|(&(entry_surface, _), entry)| entry_surface == surface && entry.gpu_dirty)
            .map(|(&(_, plane), entry)| (plane, entry.storage_handle, entry.storage_spec.clone()))
            .collect()
    };
    for (plane, handle, spec) in dirty {
        flush_one_plane((surface, plane), handle, &spec);
    }
}

/// Flushes one specific `(surface, plane)` if GPU-dirty before a CPU plane read.
pub(crate) fn flush_surface_plane(surface: Id, plane: usize) {
    if surface == 0 || !HAS_SURFACE_TEXTURES.load(Ordering::Relaxed) {
        return;
    }
    let dirty = {
        let guard = table();
        guard
            .as_ref()
            .and_then(|state| state.planes.get(&(surface, plane)))
            .filter(|entry| entry.gpu_dirty)
            .map(|entry| (entry.storage_handle, entry.storage_spec.clone()))
    };
    if let Some((handle, spec)) = dirty {
        flush_one_plane((surface, plane), handle, &spec);
    }
}

/// Mirrors a CPU `replaceRegion:` write on an `IOSurface`-backed texture into its backing `IOSurface`.
pub(super) fn replaced(texture: Id, region: MetalRegion, bytes: &[u8], bytes_per_row: usize) {
    if !HAS_SURFACE_TEXTURES.load(Ordering::Relaxed) {
        return;
    }
    let entry = {
        let guard = table();
        let Some(state) = guard.as_ref() else { return };
        let Some(binding) = state.texture_to_plane.get(&texture) else {
            return;
        };
        let Some(plane) = state.planes.get(&binding.plane) else {
            return;
        };
        (binding.plane, plane.storage_spec.clone())
    };
    let ((surface, plane), spec) = entry;
    let format = pixel_format_info(spec.pixel_format);
    if format.is_compressed || format.bytes_per_block == 0 {
        return;
    }
    let width = region.size.width.min(spec.width.saturating_sub(region.origin.x));
    let height = region.size.height.min(spec.height.saturating_sub(region.origin.y));
    if width == 0 || height == 0 {
        return;
    }
    if let Some(new_seed) = io_surface::write_plane_region(
        surface,
        plane,
        region.origin.x,
        region.origin.y,
        width,
        height,
        format.bytes_per_block,
        bytes,
        bytes_per_row,
    ) {
        let mut guard = table();
        if let Some(shared) = guard.as_mut().and_then(|state| state.planes.get_mut(&(surface, plane))) {
            shared.last_seed = new_seed;
            shared.gpu_dirty = false;
        }
    }
}

fn read_plane_with_seed(surface: Id, plane: usize) -> Option<(Vec<u8>, usize, usize, usize, u32)> {
    let seed = io_surface::seed(surface)?;
    let (bytes, width, height, bytes_per_row) = io_surface::read_plane_raw(surface, plane)?;
    Some((bytes, width, height, bytes_per_row, seed))
}

fn upload_plane(
    handle: u64,
    spec: &TextureSpec,
    bytes: &[u8],
    plane_width: usize,
    plane_height: usize,
    bytes_per_row: usize,
) {
    let format = pixel_format_info(spec.pixel_format);
    if format.is_compressed || format.bytes_per_block == 0 {
        return;
    }
    let copy_width = plane_width.min(spec.width);
    let copy_height = plane_height.min(spec.height);
    if copy_width == 0 || copy_height == 0 {
        return;
    }
    let Some(min_row) = copy_width.checked_mul(format.bytes_per_block) else {
        return;
    };
    if bytes_per_row < min_row {
        return;
    }
    let Some(needed) = bytes_per_row
        .checked_mul(copy_height.saturating_sub(1))
        .and_then(|value| value.checked_add(min_row))
    else {
        return;
    };
    if bytes.len() < needed {
        return;
    }
    let region = MetalRegion {
        origin: MetalOrigin { x: 0, y: 0, z: 0 },
        size: MetalSize {
            width: copy_width,
            height: copy_height,
            depth: 1,
        },
    };
    backend().upload_texture(handle, spec, region, 0, 0, bytes, bytes_per_row, 0);
}

fn sync_plane_in_if_changed(key: PlaneKey, handle: u64, spec: &TextureSpec, last_seed: u32) {
    let (surface, plane) = key;
    let Some(current_seed) = io_surface::seed(surface) else {
        return;
    };
    if current_seed == last_seed {
        return;
    }
    let Some((bytes, width, height, bytes_per_row)) = io_surface::read_plane_raw(surface, plane) else {
        return;
    };
    upload_plane(handle, spec, &bytes, width, height, bytes_per_row);
    let mut guard = table();
    if let Some(shared) = guard.as_mut().and_then(|state| state.planes.get_mut(&key)) {
        shared.last_seed = current_seed;
        shared.gpu_dirty = false;
    }
}

fn flush_one_plane(key: PlaneKey, handle: u64, spec: &TextureSpec) {
    let (surface, plane) = key;
    if let Some(new_seed) = read_back_plane(handle, spec, surface, plane) {
        let mut guard = table();
        if let Some(shared) = guard.as_mut().and_then(|state| state.planes.get_mut(&key)) {
            shared.last_seed = new_seed;
            shared.gpu_dirty = false;
        }
    }
}

fn read_back_plane(handle: u64, spec: &TextureSpec, surface: Id, plane: usize) -> Option<u32> {
    let format = pixel_format_info(spec.pixel_format);
    if format.is_compressed || format.bytes_per_block == 0 {
        return None;
    }
    let (_, _, _, _, _, planes) = io_surface::inspect(surface)?;
    let plane_info = planes.get(plane).copied()?;
    let copy_width = plane_info.width.min(spec.width);
    let copy_height = plane_info.height.min(spec.height);
    if copy_width == 0 || copy_height == 0 {
        return None;
    }
    let row_bytes = copy_width.checked_mul(format.bytes_per_block)?;
    let stride = plane_info.bytes_per_row.max(row_bytes);
    let total_bytes = stride.checked_mul(copy_height)?;
    let mut staging = vec![0u8; total_bytes];
    let region = MetalRegion {
        origin: MetalOrigin { x: 0, y: 0, z: 0 },
        size: MetalSize {
            width: copy_width,
            height: copy_height,
            depth: 1,
        },
    };
    if !backend().read_texture(handle, spec, region, 0, 0, &mut staging, stride, 0) {
        return None;
    }
    io_surface::write_plane_from_gpu(
        surface,
        plane,
        copy_width,
        copy_height,
        format.bytes_per_block,
        &staging,
        stride,
    )
}
