//! What the methods of the reflection types and function logs answer.
//!
//! Used by `super` (`reflection`), which registers the classes. Uses what `super` imports.
//!
//! Main parts: the functions below, in the order the parent names them.

use super::*;

pub(super) extern "C" fn prop_name(this: Id, _: Sel) -> Id {
    property_get(this, "name").unwrap_or(0) as Id
}
pub(super) extern "C" fn prop_data_type(this: Id, _: Sel) -> usize {
    property_get(this, "dataType").unwrap_or(0) as usize
}
pub(super) extern "C" fn prop_access(this: Id, _: Sel) -> usize {
    property_get(this, "access").unwrap_or(0) as usize
}
pub(super) extern "C" fn prop_alignment(this: Id, _: Sel) -> usize {
    property_get(this, "alignment").unwrap_or(16) as usize
}
pub(super) extern "C" fn prop_data_size(this: Id, _: Sel) -> usize {
    property_get(this, "dataSize").unwrap_or(0) as usize
}
pub(super) extern "C" fn prop_texture_data_type(this: Id, _: Sel) -> usize {
    property_get(this, "textureDataType").unwrap_or(DATA_TYPE_FLOAT as u64) as usize
}
pub(super) extern "C" fn prop_texture_type(this: Id, _: Sel) -> usize {
    property_get(this, "textureType").unwrap_or(2) as usize
}
pub(super) extern "C" fn prop_is_depth(this: Id, _: Sel) -> bool {
    property_get(this, "isDepthTexture").unwrap_or(0) != 0
}
pub(super) extern "C" fn prop_plane_type(this: Id, _: Sel) -> usize {
    property_get(this, "planeType").unwrap_or(0) as usize
}
pub(super) extern "C" fn prop_block_factors(this: Id, _: Sel) -> Id {
    property_get(this, "blockFactors").unwrap_or(0) as Id
}
pub(super) extern "C" fn prop_tensor_data_type(this: Id, _: Sel) -> isize {
    property_get(this, "tensorDataType").unwrap_or(0) as isize
}
pub(super) extern "C" fn prop_index_type(this: Id, _: Sel) -> usize {
    property_get(this, "indexType").unwrap_or(0) as usize
}
pub(super) extern "C" fn prop_dimensions(this: Id, _: Sel) -> Id {
    property_get(this, "dimensions").unwrap_or(0) as Id
}
pub(super) extern "C" fn prop_auxiliary_planes(this: Id, _: Sel) -> Id {
    let existing = property_get(this, "auxiliaryPlanes").unwrap_or(0) as Id;
    if existing != 0 {
        existing
    } else {
        collections::array_autoreleased(&[])
    }
}
pub(super) extern "C" fn prop_binding_type(this: Id, _: Sel) -> usize {
    property_get(this, "type").unwrap_or(0) as usize
}
pub(super) extern "C" fn prop_is_argument(_this: Id, _: Sel) -> bool {
    true
}
pub(super) extern "C" fn member_texture_ref(this: Id, _: Sel) -> Id {
    property_get(this, "textureReferenceType").unwrap_or(0) as Id
}
pub(super) extern "C" fn member_pointer_type(this: Id, _: Sel) -> Id {
    property_get(this, "pointerType").unwrap_or(0) as Id
}
pub(super) extern "C" fn member_tensor_ref(this: Id, _: Sel) -> Id {
    property_get(this, "tensorReferenceType").unwrap_or(0) as Id
}

pub(super) fn array_property_or_empty(this: Id, key: &'static str) -> Id {
    let existing = property_get(this, key).unwrap_or(0) as Id;
    if existing != 0 {
        existing
    } else {
        collections::array_autoreleased(&[])
    }
}

pub(super) extern "C" fn reflection_bindings(this: Id, _: Sel) -> Id {
    array_property_or_empty(this, "bindings")
}
pub(super) extern "C" fn reflection_object_bindings(this: Id, _: Sel) -> Id {
    array_property_or_empty(this, "objectBindings")
}
pub(super) extern "C" fn reflection_mesh_bindings(this: Id, _: Sel) -> Id {
    array_property_or_empty(this, "meshBindings")
}
pub(super) extern "C" fn reflection_user_annotation(this: Id, _: Sel) -> Id {
    property_get(this, "userAnnotation").unwrap_or(0) as Id
}

// ----- Function logs and queue descriptor -----

pub(super) extern "C" fn prop_url(this: Id, _: Sel) -> Id {
    property_get(this, "URL").unwrap_or(0) as Id
}
pub(super) extern "C" fn prop_line(this: Id, _: Sel) -> usize {
    property_get(this, "line").unwrap_or(0) as usize
}
pub(super) extern "C" fn prop_column(this: Id, _: Sel) -> usize {
    property_get(this, "column").unwrap_or(0) as usize
}
pub(super) extern "C" fn prop_encoder_label(this: Id, _: Sel) -> Id {
    property_get(this, "encoderLabel").unwrap_or(0) as Id
}
pub(super) extern "C" fn prop_function(this: Id, _: Sel) -> Id {
    property_get(this, "function").unwrap_or(0) as Id
}
pub(super) extern "C" fn prop_debug_location(this: Id, _: Sel) -> Id {
    property_get(this, "debugLocation").unwrap_or(0) as Id
}

pub(super) extern "C" fn log_container_fast_enum(
    this: Id,
    _: Sel,
    state: usize,
    objects: usize,
    count: usize,
) -> usize {
    let entries = array_property_or_empty(this, "entries");
    runtime::send(
        entries,
        "countByEnumeratingWithState:objects:count:",
        &[state, objects, count],
    )
}

pub(super) extern "C" fn queue_desc_copy(this: Id, _: Sel, _zone: usize) -> Id {
    let cloned = alloc_tracked("MTLCommandQueueDescriptor");
    prop_set_max_cb_count(cloned, 0, prop_max_cb_count(this, 0));
    prop_set_log_state(cloned, 0, prop_log_state(this, 0));
    cloned
}

pub(super) extern "C" fn device_new_command_queue_desc(this: Id, _: Sel, descriptor: Id) -> Id {
    let max_count = if descriptor != 0 {
        prop_max_cb_count(descriptor, 0)
    } else {
        64
    };
    runtime::send(this, "newCommandQueueWithMaxCommandBufferCount:", &[max_count])
}
