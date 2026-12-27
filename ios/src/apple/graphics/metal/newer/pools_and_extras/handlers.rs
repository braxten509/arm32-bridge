//! What the view pool, texture view, attachment map and tensor plane methods do.
//!
//! Used by `super` (`pools_and_extras`), which registers the classes. Uses what `super` imports.
//!
//! Main parts: the functions below, in the order the parent names them.

use super::*;

pub(super) extern "C" fn arch_name(this: Id, _: Sel) -> Id {
    let existing = property_get(this, "name").unwrap_or(0) as Id;
    if existing != 0 {
        existing
    } else {
        counted::autorelease(string::make("applegpu_g13g"))
    }
}

pub(super) extern "C" fn device_architecture(_this: Id, _: Sel) -> Id {
    let arch = alloc_tracked("MTLArchitecture");
    let name = string::make("applegpu_g13g");
    property_set_object(arch, "name", name);
    counted::release(name);
    counted::autorelease(arch)
}

pub(super) extern "C" fn texture_new_shared_handle(this: Id, _: Sel) -> Id {
    let handle = alloc_tracked("MTLSharedTextureHandle");
    property_set_object(handle, "device", runtime::send(this, "device", &[]));
    property_set_object(handle, "label", runtime::send(this, "label", &[]));
    property_set_object(handle, "texture", this);
    handle
}

pub(super) extern "C" fn device_new_shared_texture(_this: Id, _: Sel, handle: Id) -> Id {
    let texture = property_get(handle, "texture").unwrap_or(0) as Id;
    if texture != 0 {
        counted::retain(texture)
    } else {
        0
    }
}

pub(super) extern "C" fn tvd_level_range(this: Id, _: Sel) -> MetalRange {
    MetalRange {
        location: property_get(this, "levelLocation").unwrap_or(0) as usize,
        length: property_get(this, "levelLength").unwrap_or(1) as usize,
    }
}
pub(super) extern "C" fn tvd_set_level_range(this: Id, _: Sel, range: MetalRange) {
    property_set(this, "levelLocation", range.location as u64);
    property_set(this, "levelLength", range.length as u64);
}
pub(super) extern "C" fn tvd_slice_range(this: Id, _: Sel) -> MetalRange {
    MetalRange {
        location: property_get(this, "sliceLocation").unwrap_or(0) as usize,
        length: property_get(this, "sliceLength").unwrap_or(1) as usize,
    }
}
pub(super) extern "C" fn tvd_set_slice_range(this: Id, _: Sel, range: MetalRange) {
    property_set(this, "sliceLocation", range.location as u64);
    property_set(this, "sliceLength", range.length as u64);
}
pub(super) extern "C" fn tvd_swizzle(this: Id, _: Sel) -> u32 {
    property_get(this, "swizzle").unwrap_or(u64::from(u32::from_le_bytes([2, 3, 4, 5]))) as u32
}
pub(super) extern "C" fn tvd_set_swizzle(this: Id, _: Sel, value: u32) {
    property_set(this, "swizzle", u64::from(value));
}
pub(super) extern "C" fn tvd_min_lod(this: Id, _: Sel) -> f32 {
    f32::from_bits(property_get(this, "minLOD").unwrap_or(0) as u32)
}
pub(super) extern "C" fn tvd_set_min_lod(this: Id, _: Sel, value: f32) {
    property_set(this, "minLOD", u64::from(value.to_bits()));
}

pub(super) extern "C" fn texture_new_view_with_descriptor(this: Id, _: Sel, descriptor: Id) -> Id {
    if descriptor == 0 {
        return 0;
    }
    let format = tvd_pixel_format(descriptor, 0);
    let texture_type = tvd_texture_type(descriptor, 0);
    let levels = tvd_level_range(descriptor, 0);
    let slices = tvd_slice_range(descriptor, 0);
    let swizzle = tvd_swizzle(descriptor, 0);
    let selector = runtime::sel("newTextureViewWithPixelFormat:textureType:levels:slices:swizzle:");
    let Some(implementation) = runtime::imp_for(this, selector) else {
        return 0;
    };
    let call: extern "C" fn(Id, Sel, usize, usize, MetalRange, MetalRange, u32) -> Id =
        unsafe { std::mem::transmute(implementation) };
    call(this, selector, format, texture_type, levels, slices, swizzle)
}

// ----- Texture view pool -----

pub(super) extern "C" fn device_new_view_pool(this: Id, _: Sel, descriptor: Id, _error: *mut Id) -> Id {
    let count = if descriptor != 0 {
        property_get(descriptor, "resourceViewCount").unwrap_or(0) as usize
    } else {
        0
    };
    let pool = alloc_tracked("MTLTextureViewPool");
    property_set_object(pool, "device", this);
    if descriptor != 0 {
        property_set_object(pool, "label", property_get(descriptor, "label").unwrap_or(0) as Id);
    }
    let base_id = NEXT_POOL_BASE_ID.fetch_add(count.max(1) as u64, Ordering::Relaxed);
    VIEW_POOLS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_or_insert_with(FxHashMap::default)
        .insert(
            pool,
            PoolState {
                base_id,
                views: vec![0; count],
            },
        );
    pool
}

pub(super) extern "C" fn pool_base_id(this: Id, _: Sel) -> u64 {
    VIEW_POOLS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|map| map.get(&this))
        .map_or(0, |state| state.base_id)
}

pub(super) extern "C" fn pool_count(this: Id, _: Sel) -> usize {
    VIEW_POOLS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|map| map.get(&this))
        .map_or(0, |state| state.views.len())
}

pub(super) fn store_pool_slot(pool: Id, index: usize, view: Id) -> u64 {
    let retained = if view != 0 { counted::retain(view) } else { 0 };
    let (result, displaced) = {
        let mut guard = VIEW_POOLS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let Some(state) = guard.as_mut().and_then(|map| map.get_mut(&pool)) else {
            drop(guard);
            if retained != 0 {
                counted::release(retained);
            }
            return 0;
        };
        if index >= state.views.len() {
            drop(guard);
            if retained != 0 {
                counted::release(retained);
            }
            return 0;
        }
        let previous = std::mem::replace(&mut state.views[index], retained);
        (state.base_id + index as u64, previous)
    };
    if displaced != 0 {
        counted::release(displaced);
    }
    result
}

pub(super) extern "C" fn pool_set_texture(this: Id, _: Sel, texture: Id, index: usize) -> u64 {
    store_pool_slot(this, index, texture)
}

pub(super) extern "C" fn pool_set_texture_desc(this: Id, _: Sel, texture: Id, descriptor: Id, index: usize) -> u64 {
    let view = if texture != 0 && descriptor != 0 {
        texture_new_view_with_descriptor(texture, 0, descriptor)
    } else {
        0
    };
    let result = store_pool_slot(this, index, if view != 0 { view } else { texture });
    if view != 0 {
        counted::release(view);
    }
    result
}

pub(super) extern "C" fn pool_set_from_buffer(
    this: Id,
    _: Sel,
    buffer: Id,
    descriptor: Id,
    offset: usize,
    bytes_per_row: usize,
    index: usize,
) -> u64 {
    let view = if buffer != 0 && descriptor != 0 {
        runtime::send(
            buffer,
            "newTextureWithDescriptor:offset:bytesPerRow:",
            &[descriptor, offset, bytes_per_row],
        )
    } else {
        0
    };
    let result = store_pool_slot(this, index, view);
    if view != 0 {
        counted::release(view);
    }
    result
}

pub(super) extern "C" fn pool_copy_views(
    this: Id,
    _: Sel,
    source_pool: Id,
    source_range: MetalRange,
    destination_index: usize,
) -> u64 {
    let copied: Vec<Id> = VIEW_POOLS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|map| map.get(&source_pool))
        .map(|state| {
            let start = source_range.location.min(state.views.len());
            let end = source_range
                .location
                .saturating_add(source_range.length)
                .min(state.views.len());
            state.views[start..end]
                .iter()
                .map(|&view| if view != 0 { counted::retain(view) } else { 0 })
                .collect()
        })
        .unwrap_or_default();
    let mut last_id = pool_base_id(this, 0) + destination_index as u64;
    for (offset, view) in copied.into_iter().enumerate() {
        last_id = store_pool_slot(this, destination_index + offset, view);
        if view != 0 {
            counted::release(view);
        }
    }
    last_id
}

// ----- Attachment map, tensor plane maps, and pipeline arrays -----

pub(super) extern "C" fn map_set_physical(this: Id, _: Sel, physical: usize, logical: usize) {
    ATTACHMENT_MAPS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_or_insert_with(FxHashMap::default)
        .entry(this)
        .or_default()
        .mapping
        .insert(logical, physical);
}

pub(super) extern "C" fn map_get_physical(this: Id, _: Sel, logical: usize) -> usize {
    ATTACHMENT_MAPS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|map| map.get(&this))
        .and_then(|state| state.mapping.get(&logical).copied())
        .unwrap_or(logical)
}

pub(super) extern "C" fn map_reset(this: Id, _: Sel) {
    if let Some(state) = ATTACHMENT_MAPS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_mut()
        .and_then(|map| map.get_mut(&this))
    {
        state.mapping.clear();
    }
}

pub(super) extern "C" fn map_copy(this: Id, _: Sel, _zone: usize) -> Id {
    let cloned = alloc_tracked("MTLLogicalToPhysicalColorAttachmentMap");
    let entries = ATTACHMENT_MAPS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|map| map.get(&this))
        .map(|state| state.mapping.clone())
        .unwrap_or_default();
    ATTACHMENT_MAPS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_or_insert_with(FxHashMap::default)
        .insert(cloned, AttachmentMapState { mapping: entries });
    cloned
}

pub(super) extern "C" fn plane_get_descriptor(this: Id, _: Sel, plane: usize) -> Id {
    PLANE_MAPS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|map| map.get(&this))
        .and_then(|state| state.planes.get(&plane).copied())
        .unwrap_or(0)
}

pub(super) extern "C" fn plane_set_descriptor(this: Id, _: Sel, descriptor: Id, plane: usize) {
    let retained = if descriptor != 0 {
        counted::retain(descriptor)
    } else {
        0
    };
    let displaced = {
        let mut guard = PLANE_MAPS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let state = guard.get_or_insert_with(FxHashMap::default).entry(this).or_default();
        state.planes.insert(plane, retained)
    };
    if let Some(previous) = displaced {
        if previous != 0 {
            counted::release(previous);
        }
    }
}

pub(super) extern "C" fn plane_get_offset(this: Id, _: Sel, plane: usize) -> usize {
    PLANE_MAPS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|map| map.get(&this))
        .and_then(|state| state.offsets.get(&plane).copied())
        .unwrap_or(0)
}

pub(super) extern "C" fn plane_set_buffer(this: Id, _: Sel, buffer: Id, offset: usize, plane: usize) {
    plane_set_descriptor(this, 0, buffer, plane);
    PLANE_MAPS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_or_insert_with(FxHashMap::default)
        .entry(this)
        .or_default()
        .offsets
        .insert(plane, offset);
}

pub(super) extern "C" fn plane_reset(this: Id, _: Sel) {
    let removed: Vec<Id> = {
        let mut guard = PLANE_MAPS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(state) = guard.as_mut().and_then(|map| map.get_mut(&this)) {
            state.offsets.clear();
            state.planes.drain().map(|(_, value)| value).collect()
        } else {
            Vec::new()
        }
    };
    for object in removed {
        if object != 0 {
            counted::release(object);
        }
    }
}

pub(super) extern "C" fn tile_color_attachments(this: Id, _: Sel) -> Id {
    ensure_child_array(
        this,
        "colorAttachments",
        "MTLTileRenderPipelineColorAttachmentDescriptorArray",
        "MTLTileRenderPipelineColorAttachmentDescriptor",
        MAX_ATTACHMENTS,
    )
}
pub(super) extern "C" fn mesh_color_attachments(this: Id, _: Sel) -> Id {
    ensure_child_array(
        this,
        "colorAttachments",
        "MTLRenderPipelineColorAttachmentDescriptorArray",
        "MTLRenderPipelineColorAttachmentDescriptor",
        MAX_ATTACHMENTS,
    )
}
pub(super) extern "C" fn tile_buffers(this: Id, _: Sel) -> Id {
    ensure_child_array(
        this,
        "tileBuffers",
        "MTLPipelineBufferDescriptorArray",
        "MTLPipelineBufferDescriptor",
        MAX_BUFFERS,
    )
}
pub(super) extern "C" fn object_buffers(this: Id, _: Sel) -> Id {
    ensure_child_array(
        this,
        "objectBuffers",
        "MTLPipelineBufferDescriptorArray",
        "MTLPipelineBufferDescriptor",
        MAX_BUFFERS,
    )
}
pub(super) extern "C" fn mesh_buffers(this: Id, _: Sel) -> Id {
    ensure_child_array(
        this,
        "meshBuffers",
        "MTLPipelineBufferDescriptorArray",
        "MTLPipelineBufferDescriptor",
        MAX_BUFFERS,
    )
}
pub(super) extern "C" fn fragment_buffers(this: Id, _: Sel) -> Id {
    ensure_child_array(
        this,
        "fragmentBuffers",
        "MTLPipelineBufferDescriptorArray",
        "MTLPipelineBufferDescriptor",
        MAX_BUFFERS,
    )
}

pub(super) extern "C" fn noop(_: Id, _: Sel) {}
pub(super) extern "C" fn ignore_four(_: Id, _: Sel, _first: usize, _second: usize, _third: usize, _fourth: usize) {}
pub(super) extern "C" fn copy_retain(this: Id, _: Sel, _zone: usize) -> Id {
    counted::retain(this)
}
