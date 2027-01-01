//! All `IOSurface*` C API entry points: creation, lookup, locks, plane queries, and attachments.
//!
//! Used by `super::register` and `super::methods`. Uses `super` surface storage and constants,
//! `crate::apple::core_data::{collections, string}`, `crate::apple::shared::counted`, and
//! `crate::loader::symbols`.
//!
//! Main parts, in order: `register`, creation/lookup/lock functions, dimension and plane queries,
//! component metadata queries, attachment value functions, and alignment/port/XPC helpers.

use std::sync::Mutex;

use super::{
    build_from_properties, register_surface_id, BY_ID, FORMAT_BGRA, FORMAT_RGBA, FORMAT_YUV420_FULL,
    FORMAT_YUV420_VIDEO, LOCK_READ_ONLY, MAX_ALLOC_BYTES, MAX_DIMENSION, MEMORY_ALIGNMENT, PURGEABLE_KEEP_CURRENT,
    RETURN_BAD_ARGUMENT, RETURN_SUCCESS, ROW_ALIGNMENT, SURFACES, SURFACE_TYPE_ID,
};
use crate::apple::core_data::{collections, string};
use crate::apple::shared::counted;
use crate::apple_objects::runtime::Id;
use crate::loader::symbols::Registry;

/// Registers every `IOSurface*` C symbol into `registry`.
pub(super) fn register(registry: &mut Registry) {
    for (name, function) in [
        ("IOSurfaceGetTypeID", surface_get_type_id as usize),
        ("IOSurfaceCreate", surface_create as usize),
        ("IOSurfaceLookup", surface_lookup as usize),
        ("IOSurfaceGetID", surface_get_id as usize),
        ("IOSurfaceLock", surface_lock as usize),
        ("IOSurfaceUnlock", surface_unlock as usize),
        ("IOSurfaceGetAllocSize", surface_alloc_size as usize),
        ("IOSurfaceGetWidth", surface_width as usize),
        ("IOSurfaceGetHeight", surface_height as usize),
        ("IOSurfaceGetBytesPerElement", surface_bytes_per_element as usize),
        ("IOSurfaceGetBytesPerRow", surface_bytes_per_row as usize),
        ("IOSurfaceGetBaseAddress", surface_base_address as usize),
        ("IOSurfaceGetElementWidth", surface_element_width as usize),
        ("IOSurfaceGetElementHeight", surface_element_height as usize),
        ("IOSurfaceGetPixelFormat", surface_pixel_format as usize),
        ("IOSurfaceGetSeed", surface_seed as usize),
        ("IOSurfaceGetPlaneCount", surface_plane_count as usize),
        ("IOSurfaceGetWidthOfPlane", surface_plane_width as usize),
        ("IOSurfaceGetHeightOfPlane", surface_plane_height as usize),
        (
            "IOSurfaceGetBytesPerElementOfPlane",
            surface_plane_bytes_per_element as usize,
        ),
        ("IOSurfaceGetBytesPerRowOfPlane", surface_plane_bytes_per_row as usize),
        ("IOSurfaceGetBaseAddressOfPlane", surface_plane_base_address as usize),
        ("IOSurfaceGetElementWidthOfPlane", surface_plane_element_width as usize),
        (
            "IOSurfaceGetElementHeightOfPlane",
            surface_plane_element_height as usize,
        ),
        (
            "IOSurfaceGetNumberOfComponentsOfPlane",
            surface_plane_component_count as usize,
        ),
        (
            "IOSurfaceGetNameOfComponentOfPlane",
            surface_plane_component_name as usize,
        ),
        (
            "IOSurfaceGetTypeOfComponentOfPlane",
            surface_plane_component_type as usize,
        ),
        (
            "IOSurfaceGetRangeOfComponentOfPlane",
            surface_plane_component_range as usize,
        ),
        ("IOSurfaceGetBitDepthOfPlane", surface_plane_bit_depth as usize),
        (
            "IOSurfaceGetBitDepthOfComponentOfPlane",
            surface_plane_component_bit_depth as usize,
        ),
        (
            "IOSurfaceGetBitOffsetOfComponentOfPlane",
            surface_plane_component_bit_offset as usize,
        ),
        ("IOSurfaceGetSubsampling", surface_subsampling as usize),
        ("IOSurfaceSetValue", surface_set_value as usize),
        ("IOSurfaceCopyValue", surface_copy_value as usize),
        ("IOSurfaceRemoveValue", surface_remove_value as usize),
        ("IOSurfaceSetValues", surface_set_values as usize),
        ("IOSurfaceCopyAllValues", surface_copy_all_values as usize),
        ("IOSurfaceRemoveAllValues", surface_remove_all_values as usize),
        ("IOSurfaceIncrementUseCount", surface_increment_use as usize),
        ("IOSurfaceDecrementUseCount", surface_decrement_use as usize),
        ("IOSurfaceGetUseCount", surface_use_count as usize),
        ("IOSurfaceIsInUse", surface_is_in_use as usize),
        ("IOSurfaceSetPurgeable", surface_set_purgeable as usize),
        ("IOSurfaceAllowsPixelSizeCasting", surface_allows_casting as usize),
        ("IOSurfaceGetPropertyMaximum", surface_property_maximum as usize),
        ("IOSurfaceGetPropertyAlignment", surface_property_alignment as usize),
        ("IOSurfaceAlignProperty", surface_align_property as usize),
        ("IOSurfaceCreateMachPort", surface_create_port as usize),
        ("IOSurfaceLookupFromMachPort", surface_lookup_port as usize),
        ("IOSurfaceCreateXPCObject", surface_create_xpc as usize),
        ("IOSurfaceLookupFromXPCObject", surface_lookup_xpc as usize),
    ] {
        registry.function(name, function);
    }
}

extern "C" fn surface_get_type_id() -> usize {
    SURFACE_TYPE_ID.get().copied().unwrap_or(0)
}

extern "C" fn surface_create(properties: Id) -> Id {
    let Some(data) = build_from_properties(properties) else {
        return 0;
    };
    let id = data.id;
    let object = SURFACES.make(Mutex::new(data));
    register_surface_id(id, object);
    object
}

extern "C" fn surface_lookup(surface_id: u32) -> Id {
    let found = BY_ID
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|table| table.get(&surface_id).copied())
        .unwrap_or(0);
    if found != 0 {
        counted::retain(found)
    } else {
        0
    }
}

extern "C" fn surface_get_id(surface: Id) -> u32 {
    SURFACES.value(surface).map_or(0, |lock| {
        lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).id
    })
}

pub(super) extern "C" fn surface_lock(surface: Id, _options: u32, seed: *mut u32) -> i32 {
    crate::apple::graphics::metal::flush_surface(surface);
    let Some(lock) = SURFACES.value(surface) else {
        return RETURN_BAD_ARGUMENT;
    };
    let mut state = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    state.locks = state.locks.saturating_add(1);
    if !seed.is_null() {
        unsafe { *seed = state.seed };
    }
    RETURN_SUCCESS
}

pub(super) extern "C" fn surface_unlock(surface: Id, options: u32, seed: *mut u32) -> i32 {
    let Some(lock) = SURFACES.value(surface) else {
        return RETURN_BAD_ARGUMENT;
    };
    let mut state = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    state.locks = state.locks.saturating_sub(1);
    if options & LOCK_READ_ONLY == 0 {
        state.seed = state.seed.wrapping_add(1);
        super::note_cpu_write();
    }
    if !seed.is_null() {
        unsafe { *seed = state.seed };
    }
    RETURN_SUCCESS
}

pub(super) extern "C" fn surface_alloc_size(surface: Id) -> usize {
    SURFACES.value(surface).map_or(0, |lock| {
        lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).alloc_size
    })
}

pub(super) extern "C" fn surface_width(surface: Id) -> usize {
    SURFACES.value(surface).map_or(0, |lock| {
        lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).width
    })
}

pub(super) extern "C" fn surface_height(surface: Id) -> usize {
    SURFACES.value(surface).map_or(0, |lock| {
        lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).height
    })
}

pub(super) extern "C" fn surface_bytes_per_element(surface: Id) -> usize {
    SURFACES.value(surface).map_or(0, |lock| {
        lock.lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .bytes_per_element
    })
}

pub(super) extern "C" fn surface_bytes_per_row(surface: Id) -> usize {
    SURFACES.value(surface).map_or(0, |lock| {
        lock.lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .bytes_per_row
    })
}

pub(super) extern "C" fn surface_base_address(surface: Id) -> usize {
    SURFACES.value(surface).map_or(0, |lock| {
        let state = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        state.base_address() as usize + state.offset
    })
}

pub(super) extern "C" fn surface_element_width(surface: Id) -> usize {
    SURFACES.value(surface).map_or(0, |lock| {
        lock.lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .element_width
    })
}

pub(super) extern "C" fn surface_element_height(surface: Id) -> usize {
    SURFACES.value(surface).map_or(0, |lock| {
        lock.lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .element_height
    })
}

pub(super) extern "C" fn surface_pixel_format(surface: Id) -> u32 {
    SURFACES.value(surface).map_or(0, |lock| {
        lock.lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .pixel_format
    })
}

pub(super) extern "C" fn surface_seed(surface: Id) -> u32 {
    SURFACES.value(surface).map_or(0, |lock| {
        lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).seed
    })
}

pub(super) extern "C" fn surface_plane_count(surface: Id) -> usize {
    SURFACES.value(surface).map_or(0, |lock| {
        lock.lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .planes
            .len()
    })
}

pub(super) extern "C" fn surface_plane_width(surface: Id, plane: usize) -> usize {
    SURFACES.value(surface).map_or(0, |lock| {
        lock.lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .planes
            .get(plane)
            .map_or(0, |entry| entry.width)
    })
}

pub(super) extern "C" fn surface_plane_height(surface: Id, plane: usize) -> usize {
    SURFACES.value(surface).map_or(0, |lock| {
        lock.lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .planes
            .get(plane)
            .map_or(0, |entry| entry.height)
    })
}

pub(super) extern "C" fn surface_plane_bytes_per_element(surface: Id, plane: usize) -> usize {
    SURFACES.value(surface).map_or(0, |lock| {
        lock.lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .planes
            .get(plane)
            .map_or(0, |entry| entry.bytes_per_element)
    })
}

pub(super) extern "C" fn surface_plane_bytes_per_row(surface: Id, plane: usize) -> usize {
    SURFACES.value(surface).map_or(0, |lock| {
        lock.lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .planes
            .get(plane)
            .map_or(0, |entry| entry.bytes_per_row)
    })
}

pub(super) extern "C" fn surface_plane_base_address(surface: Id, plane: usize) -> usize {
    SURFACES.value(surface).map_or(0, |lock| {
        let state = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        state
            .planes
            .get(plane)
            .map_or(0, |entry| state.base_address() as usize + entry.offset)
    })
}

pub(super) extern "C" fn surface_plane_element_width(surface: Id, plane: usize) -> usize {
    SURFACES.value(surface).map_or(0, |lock| {
        lock.lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .planes
            .get(plane)
            .map_or(0, |entry| entry.element_width)
    })
}

pub(super) extern "C" fn surface_plane_element_height(surface: Id, plane: usize) -> usize {
    SURFACES.value(surface).map_or(0, |lock| {
        lock.lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .planes
            .get(plane)
            .map_or(0, |entry| entry.element_height)
    })
}

extern "C" fn surface_plane_component_count(surface: Id, plane: usize) -> usize {
    match (surface_pixel_format(surface), plane) {
        (FORMAT_YUV420_VIDEO | FORMAT_YUV420_FULL, 0) => 1,
        (FORMAT_YUV420_VIDEO | FORMAT_YUV420_FULL, 1) => 2,
        (FORMAT_BGRA | FORMAT_RGBA, 0) => 4,
        _ => 0,
    }
}

extern "C" fn surface_plane_component_name(surface: Id, plane: usize, component: usize) -> i32 {
    match (surface_pixel_format(surface), plane, component) {
        (FORMAT_BGRA, 0, 0) => 4,
        (FORMAT_BGRA, 0, 1) => 3,
        (FORMAT_BGRA, 0, 2) => 2,
        (FORMAT_BGRA, 0, 3) => 1,
        (FORMAT_RGBA, 0, 0) => 2,
        (FORMAT_RGBA, 0, 1) => 3,
        (FORMAT_RGBA, 0, 2) => 4,
        (FORMAT_RGBA, 0, 3) => 1,
        (FORMAT_YUV420_VIDEO | FORMAT_YUV420_FULL, 0, 0) => 5,
        (FORMAT_YUV420_VIDEO | FORMAT_YUV420_FULL, 1, 0) => 6,
        (FORMAT_YUV420_VIDEO | FORMAT_YUV420_FULL, 1, 1) => 7,
        _ => 0,
    }
}

extern "C" fn surface_plane_component_type(_surface: Id, _plane: usize, _component: usize) -> i32 {
    1
}

extern "C" fn surface_plane_component_range(surface: Id, _plane: usize, _component: usize) -> i32 {
    if surface_pixel_format(surface) == FORMAT_YUV420_VIDEO {
        2
    } else {
        1
    }
}

extern "C" fn surface_plane_bit_depth(surface: Id, plane: usize) -> usize {
    surface_plane_bytes_per_element(surface, plane) * 8
}

extern "C" fn surface_plane_component_bit_depth(_surface: Id, _plane: usize, _component: usize) -> usize {
    8
}

extern "C" fn surface_plane_component_bit_offset(_surface: Id, _plane: usize, component: usize) -> usize {
    component * 8
}

extern "C" fn surface_subsampling(surface: Id) -> i32 {
    if matches!(surface_pixel_format(surface), FORMAT_YUV420_VIDEO | FORMAT_YUV420_FULL) {
        3
    } else {
        1
    }
}

pub(super) extern "C" fn surface_set_value(surface: Id, key: Id, value: Id) {
    let Some(lock) = SURFACES.value(surface) else {
        return;
    };
    let key_text = string::get(key);
    if key_text.is_empty() {
        return;
    }
    let old = {
        let mut state = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if value == 0 {
            state.values.remove(&key_text)
        } else {
            state.values.insert(key_text, counted::retain(value))
        }
    };
    if let Some(old_value) = old {
        counted::release(old_value);
    }
}

pub(super) extern "C" fn surface_copy_value(surface: Id, key: Id) -> Id {
    let Some(lock) = SURFACES.value(surface) else {
        return 0;
    };
    let key_text = string::get(key);
    let found = lock
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .values
        .get(&key_text)
        .copied()
        .unwrap_or(0);
    if found != 0 {
        counted::retain(found)
    } else {
        0
    }
}

pub(super) extern "C" fn surface_remove_value(surface: Id, key: Id) {
    surface_set_value(surface, key, 0);
}

pub(super) extern "C" fn surface_set_values(surface: Id, values: Id) {
    for (key, value) in collections::dictionary_pairs(values) {
        surface_set_value(surface, key, value);
    }
}

pub(super) extern "C" fn surface_copy_all_values(surface: Id) -> Id {
    let Some(lock) = SURFACES.value(surface) else {
        return 0;
    };
    let pairs: Vec<(Id, Id)> = lock
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .values
        .iter()
        .map(|(key, &value)| (string::make(key), value))
        .collect();
    let dictionary = collections::dictionary_from(&pairs);
    for (key, _) in pairs {
        counted::release(key);
    }
    dictionary
}

pub(super) extern "C" fn surface_remove_all_values(surface: Id) {
    let Some(lock) = SURFACES.value(surface) else {
        return;
    };
    let removed: Vec<Id> = lock
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .values
        .drain()
        .map(|(_, value)| value)
        .collect();
    for value in removed {
        counted::release(value);
    }
}

pub(super) extern "C" fn surface_increment_use(surface: Id) {
    if let Some(lock) = SURFACES.value(surface) {
        let mut state = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        state.use_count = state.use_count.saturating_add(1);
    }
}

pub(super) extern "C" fn surface_decrement_use(surface: Id) {
    if let Some(lock) = SURFACES.value(surface) {
        let mut state = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        state.use_count = state.use_count.saturating_sub(1).max(0);
    }
}

pub(super) extern "C" fn surface_use_count(surface: Id) -> i32 {
    SURFACES.value(surface).map_or(0, |lock| {
        lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).use_count
    })
}

pub(super) extern "C" fn surface_is_in_use(surface: Id) -> bool {
    surface_use_count(surface) > 0
}

pub(super) extern "C" fn surface_set_purgeable(surface: Id, new_state: u32, old_state: *mut u32) -> i32 {
    let Some(lock) = SURFACES.value(surface) else {
        return RETURN_BAD_ARGUMENT;
    };
    let mut state = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let previous = state.purgeable_state;
    if !old_state.is_null() {
        unsafe { *old_state = previous };
    }
    if new_state != PURGEABLE_KEEP_CURRENT {
        state.purgeable_state = new_state;
    }
    RETURN_SUCCESS
}

pub(super) extern "C" fn surface_allows_casting(surface: Id) -> bool {
    SURFACES.value(surface).is_some_and(|lock| {
        lock.lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .allows_casting
    })
}

extern "C" fn surface_property_maximum(property: Id) -> usize {
    match string::get(property).as_str() {
        "IOSurfaceWidth" | "IOSurfaceHeight" | "IOSurfacePlaneWidth" | "IOSurfacePlaneHeight" => MAX_DIMENSION,
        "IOSurfaceAllocSize" | "IOSurfacePlaneSize" => MAX_ALLOC_BYTES,
        _ => MAX_DIMENSION * 4,
    }
}

extern "C" fn surface_property_alignment(property: Id) -> usize {
    match string::get(property).as_str() {
        "IOSurfaceBytesPerRow" | "IOSurfacePlaneBytesPerRow" => ROW_ALIGNMENT,
        "IOSurfaceOffset" | "IOSurfacePlaneOffset" | "IOSurfacePlaneBase" => MEMORY_ALIGNMENT,
        _ => 1,
    }
}

extern "C" fn surface_align_property(property: Id, value: usize) -> usize {
    let alignment = surface_property_alignment(property).max(1);
    value.div_ceil(alignment) * alignment
}

extern "C" fn surface_create_port(surface: Id) -> u32 {
    surface_get_id(surface)
}

extern "C" fn surface_lookup_port(port: u32) -> Id {
    surface_lookup(port)
}

extern "C" fn surface_create_xpc(surface: Id) -> Id {
    let id = surface_get_id(surface);
    if id == 0 {
        0
    } else {
        collections::number_int(i64::from(id))
    }
}

extern "C" fn surface_lookup_xpc(object: Id) -> Id {
    if object == 0 || !collections::is_number(object) {
        return 0;
    }
    surface_lookup(collections::number_as_i64(object).max(0) as u32)
}
