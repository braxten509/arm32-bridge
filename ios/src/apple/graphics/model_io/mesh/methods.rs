//! The methods of a mesh and its vertex attributes.
//!
//! Used by `super` (`mesh`), which registers the classes. Uses what `super` imports.
//!
//! Main parts: the functions below, in the order the parent names them.

use super::*;

pub(super) extern "C" fn mesh_init_allocator(this: Id, _: Sel, allocator: Id) -> Id {
    if !counted::is_tracked(this) {
        counted::track(this, |_| {});
    }
    let chosen = if allocator != 0 {
        counted::retain(allocator)
    } else {
        alloc_model("MDLMeshBufferDataAllocator")
    };
    property_set_object(this, "allocator", chosen);
    counted::release(chosen);
    let descriptor = make_vertex_descriptor();
    property_set_object(this, "vertexDescriptor", descriptor);
    counted::release(descriptor);
    let empty_buffers = collections::array_from(&[]);
    let empty_submeshes = collections::array_from(&[]);
    property_set_object(this, "vertexBuffers", empty_buffers);
    property_set_object(this, "submeshes", empty_submeshes);
    counted::release(empty_buffers);
    counted::release(empty_submeshes);
    this
}

pub(super) extern "C" fn mesh_init_single_buffer(
    this: Id,
    _: Sel,
    vertex_buffer: Id,
    vertex_count: usize,
    descriptor: Id,
    submeshes: Id,
) -> Id {
    let buffers = if vertex_buffer != 0 {
        collections::array_from(&[vertex_buffer])
    } else {
        collections::array_from(&[])
    };
    let result = mesh_init_buffers(this, 0, buffers, vertex_count, descriptor, submeshes);
    counted::release(buffers);
    result
}

pub(super) extern "C" fn mesh_init_buffers(
    this: Id,
    _: Sel,
    vertex_buffers: Id,
    vertex_count: usize,
    descriptor: Id,
    submeshes: Id,
) -> Id {
    if !counted::is_tracked(this) {
        counted::track(this, |_| {});
    }
    let first_allocator = collections::array_items(vertex_buffers)
        .first()
        .map(|&buffer| runtime::send(buffer, "allocator", &[]))
        .unwrap_or(0);
    if first_allocator != 0 {
        property_set_object(this, "allocator", first_allocator);
    } else {
        let fallback = alloc_model("MDLMeshBufferDataAllocator");
        property_set_object(this, "allocator", fallback);
        counted::release(fallback);
    }
    let copy_buffers = runtime::send(vertex_buffers, "mutableCopy", &[]);
    property_set_object(this, "vertexBuffers", copy_buffers);
    counted::release(copy_buffers);
    property_set(this, "vertexCount", vertex_count as u64);
    let desc_copy = if descriptor != 0 {
        runtime::send(descriptor, "copy", &[])
    } else {
        make_vertex_descriptor()
    };
    property_set_object(this, "vertexDescriptor", desc_copy);
    counted::release(desc_copy);
    let sub_copy = if submeshes != 0 {
        runtime::send(submeshes, "mutableCopy", &[])
    } else {
        runtime::send(runtime::class_named("NSMutableArray"), "array", &[])
    };
    property_set_object(this, "submeshes", sub_copy);
    counted::release(sub_copy);
    this
}

pub(super) extern "C" fn mesh_vertex_buffers(this: Id, _: Sel) -> Id {
    property_get(this, "vertexBuffers").unwrap_or(0) as Id
}
pub(super) extern "C" fn mesh_set_vertex_buffers(this: Id, _: Sel, value: Id) {
    property_set_object(this, "vertexBuffers", value);
}
pub(super) extern "C" fn mesh_vertex_descriptor(this: Id, _: Sel) -> Id {
    property_get(this, "vertexDescriptor").unwrap_or(0) as Id
}
pub(super) extern "C" fn mesh_set_vertex_descriptor(this: Id, _: Sel, value: Id) {
    if value == 0 {
        return;
    }
    let copied = runtime::send(value, "copy", &[]);
    repack_mesh_to_descriptor(this, copied);
    counted::release(copied);
}
pub(super) extern "C" fn mesh_vertex_count(this: Id, _: Sel) -> usize {
    property_get(this, "vertexCount").unwrap_or(0) as usize
}
pub(super) extern "C" fn mesh_set_vertex_count(this: Id, _: Sel, count: usize) {
    property_set(this, "vertexCount", count as u64);
}
pub(crate) extern "C" fn mesh_submeshes(this: Id, _: Sel) -> Id {
    property_get(this, "submeshes").unwrap_or(0) as Id
}
pub(super) extern "C" fn mesh_set_submeshes(this: Id, _: Sel, value: Id) {
    property_set_object(this, "submeshes", value);
}
pub(super) extern "C" fn mesh_allocator(this: Id, _: Sel) -> Id {
    property_get(this, "allocator").unwrap_or(0) as Id
}

pub(super) extern "C" fn mesh_bounding_box(this: Id, _: Sel) -> BoundingBox {
    mesh_local_bounds(this)
        .map(|(minimum, maximum)| make_bounding_box(minimum, maximum))
        .unwrap_or_else(empty_bounding_box)
}

/// Repacks existing vertex attributes into new buffers matching `new_descriptor`.
pub(super) fn repack_mesh_to_descriptor(mesh: Id, new_descriptor: Id) {
    let vertex_count = mesh_vertex_count(mesh, 0);
    let old_descriptor = mesh_vertex_descriptor(mesh, 0);
    if vertex_count == 0 || old_descriptor == 0 {
        property_set_object(mesh, "vertexDescriptor", new_descriptor);
        return;
    }
    let new_attributes = collections::array_items(runtime::send(new_descriptor, "attributes", &[]));
    let new_layouts = collections::array_items(runtime::send(new_descriptor, "layouts", &[]));
    let mut highest_buffer = 0usize;
    let mut any_active = false;
    for &attribute in &new_attributes {
        if runtime::send(attribute, "format", &[]) != VERTEX_FORMAT_INVALID {
            highest_buffer = highest_buffer.max(runtime::send(attribute, "bufferIndex", &[]));
            any_active = true;
        }
    }
    if !any_active {
        property_set_object(mesh, "vertexDescriptor", new_descriptor);
        return;
    }
    let buffer_count = highest_buffer + 1;
    let mut raw_buffers: Vec<Vec<u8>> = (0..buffer_count)
        .map(|slot| {
            let stride = new_layouts
                .get(slot)
                .map(|&layout| runtime::send(layout, "stride", &[]))
                .unwrap_or(0);
            vec![0u8; stride * vertex_count]
        })
        .collect();
    for attribute in new_attributes {
        let format = runtime::send(attribute, "format", &[]);
        if format == VERTEX_FORMAT_INVALID {
            continue;
        }
        let name = string::get(runtime::send(attribute, "name", &[]));
        let offset = runtime::send(attribute, "offset", &[]);
        let buffer_index = runtime::send(attribute, "bufferIndex", &[]);
        let stride = new_layouts
            .get(buffer_index)
            .map(|&layout| runtime::send(layout, "stride", &[]))
            .unwrap_or(0);
        if stride == 0 {
            continue;
        }
        let values = read_mesh_attribute_vec4(mesh, &name);
        if values.is_empty() {
            continue;
        }
        for (vertex, &quad) in values.iter().take(vertex_count).enumerate() {
            let start = vertex * stride + offset;
            if start < raw_buffers[buffer_index].len() {
                pack_vertex_element(&mut raw_buffers[buffer_index][start..], format, quad);
            }
        }
    }
    let allocator = mesh_allocator(mesh, 0);
    let new_buffer_objects: Vec<Id> = raw_buffers
        .iter()
        .map(|bytes| allocate_mesh_buffer(allocator, bytes, BUFFER_TYPE_VERTEX))
        .collect();
    let buffer_array = collections::array_from(&new_buffer_objects);
    let mutable = runtime::send(buffer_array, "mutableCopy", &[]);
    property_set_object(mesh, "vertexBuffers", mutable);
    property_set_object(mesh, "vertexDescriptor", new_descriptor);
    counted::release(mutable);
    counted::release(buffer_array);
    for object in new_buffer_objects {
        counted::release(object);
    }
}

pub(super) extern "C" fn mesh_attribute_data(this: Id, _: Sel, name: Id) -> Id {
    let descriptor = mesh_vertex_descriptor(this, 0);
    let attribute = runtime::send(descriptor, "attributeNamed:", &[name]);
    if attribute == 0 {
        return 0;
    }
    let format = runtime::send(attribute, "format", &[]);
    let offset = runtime::send(attribute, "offset", &[]);
    let buffer_index = runtime::send(attribute, "bufferIndex", &[]);
    let buffers = collections::array_items(mesh_vertex_buffers(this, 0));
    let Some(&buffer) = buffers.get(buffer_index) else {
        return 0;
    };
    let layouts = collections::array_items(runtime::send(descriptor, "layouts", &[]));
    let stride = layouts
        .get(buffer_index)
        .map(|&layout| runtime::send(layout, "stride", &[]))
        .unwrap_or_else(|| vertex_format_bytes(format));
    let map = runtime::send(buffer, "map", &[]);
    let base_pointer = runtime::send(map, "bytes", &[]);
    let length = runtime::send(buffer, "length", &[]);
    let data_object = make_vertex_attribute_data(
        map,
        base_pointer + offset,
        stride,
        format,
        length.saturating_sub(offset),
    );
    counted::autorelease(data_object)
}

pub(super) extern "C" fn mesh_attribute_data_format(this: Id, _: Sel, name: Id, target_format: usize) -> Id {
    let descriptor = mesh_vertex_descriptor(this, 0);
    let attribute = runtime::send(descriptor, "attributeNamed:", &[name]);
    if attribute == 0 {
        return 0;
    }
    let current_format = runtime::send(attribute, "format", &[]);
    if current_format == target_format {
        return mesh_attribute_data(this, 0, name);
    }
    let values = read_mesh_attribute_vec4(this, &string::get(name));
    let stride = vertex_format_bytes(target_format).max(4);
    let mut converted = vec![0u8; values.len() * stride];
    for (vertex, &quad) in values.iter().enumerate() {
        pack_vertex_element(&mut converted[vertex * stride..], target_format, quad);
    }
    let buffer = allocate_mesh_buffer(mesh_allocator(this, 0), &converted, BUFFER_TYPE_VERTEX);
    let map = runtime::send(buffer, "map", &[]);
    let base_pointer = runtime::send(map, "bytes", &[]);
    let data_object = make_vertex_attribute_data(map, base_pointer, stride, target_format, converted.len());
    counted::release(buffer);
    counted::autorelease(data_object)
}

/// Appends or replaces an attribute stored in its own dedicated vertex buffer stream.
pub(super) fn write_dedicated_attribute(mesh: Id, name: &str, format: usize, values: &[[f32; 4]]) {
    let stride = vertex_format_bytes(format).max(4);
    let mut bytes = vec![0u8; values.len() * stride];
    for (vertex, &quad) in values.iter().enumerate() {
        pack_vertex_element(&mut bytes[vertex * stride..], format, quad);
    }
    let raw_data = data::make(&bytes);
    let name_object = string::make(name);
    mesh_add_attribute_data(
        mesh,
        0,
        name_object,
        format,
        BUFFER_TYPE_VERTEX,
        raw_data,
        stride as isize,
    );
    counted::release(name_object);
    counted::release(raw_data);
}

pub(super) extern "C" fn mesh_add_attribute(this: Id, _: Sel, name: Id, format: usize) {
    let count = mesh_vertex_count(this, 0);
    let stride = vertex_format_bytes(format).max(4);
    let raw_data = data::make(&vec![0u8; count * stride]);
    mesh_add_attribute_data(this, 0, name, format, BUFFER_TYPE_VERTEX, raw_data, stride as isize);
    counted::release(raw_data);
}

#[allow(clippy::too_many_arguments)]
pub(super) extern "C" fn mesh_add_attribute_data(
    this: Id,
    _: Sel,
    name: Id,
    format: usize,
    buffer_type: usize,
    raw_data: Id,
    stride: isize,
) {
    let bytes = if raw_data != 0 {
        data::bytes(raw_data)
    } else {
        Vec::new()
    };
    let buffer = allocate_mesh_buffer(mesh_allocator(this, 0), &bytes, buffer_type);
    let buffers = mesh_vertex_buffers(this, 0);
    let buffer_index = runtime::send(buffers, "count", &[]);
    runtime::send(buffers, "addObject:", &[buffer]);
    counted::release(buffer);

    let descriptor = mesh_vertex_descriptor(this, 0);
    let effective_stride = if stride > 0 {
        stride as usize
    } else {
        vertex_format_bytes(format)
    };
    let layouts = runtime::send(descriptor, "layouts", &[]);
    let layout = make_vertex_layout(effective_stride);
    if buffer_index < runtime::send(layouts, "count", &[]) {
        runtime::send(layouts, "replaceObjectAtIndex:withObject:", &[buffer_index, layout]);
    } else {
        runtime::send(layouts, "addObject:", &[layout]);
    }
    counted::release(layout);

    let attribute = make_vertex_attribute(&string::get(name), format, 0, buffer_index);
    runtime::send(descriptor, "addOrReplaceAttribute:", &[attribute]);
    counted::release(attribute);
}

#[allow(clippy::too_many_arguments)]
pub(super) extern "C" fn mesh_add_attribute_data_time(
    this: Id,
    _: Sel,
    name: Id,
    format: usize,
    buffer_type: usize,
    raw_data: Id,
    stride: isize,
    _time: f64,
) {
    mesh_add_attribute_data(this, 0, name, format, buffer_type, raw_data, stride);
}

pub(super) extern "C" fn mesh_replace_attribute(this: Id, _: Sel, name: Id, attribute_data: Id) {
    if attribute_data == 0 {
        return;
    }
    let format = runtime::send(attribute_data, "format", &[]);
    let stride = runtime::send(attribute_data, "stride", &[]);
    let start = runtime::send(attribute_data, "dataStart", &[]) as *const u8;
    let size = runtime::send(attribute_data, "bufferSize", &[]);
    if start.is_null() || size == 0 {
        return;
    }
    let bytes = unsafe { std::slice::from_raw_parts(start, size) };
    let raw = data::make(bytes);
    mesh_add_attribute_data(this, 0, name, format, BUFFER_TYPE_VERTEX, raw, stride as isize);
    counted::release(raw);
}

pub(super) extern "C" fn mesh_remove_attribute(this: Id, _: Sel, name: Id) {
    let descriptor = mesh_vertex_descriptor(this, 0);
    runtime::send(descriptor, "removeAttributeNamed:", &[name]);
}
