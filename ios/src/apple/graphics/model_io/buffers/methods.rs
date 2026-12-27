//! The methods of buffers, allocators, layouts, attributes and descriptors.
//!
//! Used by `super` (`buffers`), which registers the classes. Uses what `super` imports.
//!
//! Main parts: the functions below, in the order the parent names them.

use super::*;

pub(super) extern "C" fn map_init(this: Id, _: Sel, bytes: usize, deallocator: usize) -> Id {
    let copied = if deallocator != 0 {
        block_copy(deallocator as *mut BlockHeader) as usize
    } else {
        0
    };
    MAPS.set(
        this,
        MapState {
            pointer: bytes,
            owner: 0,
            deallocator: copied,
        },
    );
    this
}

pub(super) extern "C" fn map_bytes(this: Id, _: Sel) -> usize {
    MAPS.read(this, |state| state.pointer).unwrap_or(0)
}

pub(super) extern "C" fn zone_capacity(this: Id, _: Sel) -> usize {
    property_get(this, "capacity").unwrap_or(0) as usize
}

pub(super) extern "C" fn zone_allocator(this: Id, _: Sel) -> Id {
    property_get(this, "allocator").unwrap_or(0) as Id
}

pub(super) extern "C" fn buffer_init_length(this: Id, _: Sel, buffer_type: usize, length: usize) -> Id {
    BUFFER_DATA.set(
        this,
        BufferDataState {
            bytes: vec![0u8; length].into_boxed_slice(),
            buffer_type,
            allocator: 0,
            zone: 0,
        },
    );
    this
}

pub(super) extern "C" fn buffer_init_data(this: Id, _: Sel, buffer_type: usize, raw_data: Id) -> Id {
    let bytes = if raw_data != 0 {
        data::bytes(raw_data)
    } else {
        Vec::new()
    };
    BUFFER_DATA.set(
        this,
        BufferDataState {
            bytes: bytes.into_boxed_slice(),
            buffer_type,
            allocator: 0,
            zone: 0,
        },
    );
    this
}

pub(super) extern "C" fn buffer_data(this: Id, _: Sel) -> Id {
    let bytes = BUFFER_DATA.read(this, |state| state.bytes.to_vec()).unwrap_or_default();
    counted::autorelease(data::make(&bytes))
}

pub(super) extern "C" fn buffer_length(this: Id, _: Sel) -> usize {
    BUFFER_DATA.read(this, |state| state.bytes.len()).unwrap_or(0)
}

pub(super) extern "C" fn buffer_allocator(this: Id, _: Sel) -> Id {
    BUFFER_DATA.read(this, |state| state.allocator).unwrap_or(0)
}

pub(super) extern "C" fn buffer_zone(this: Id, _: Sel) -> Id {
    BUFFER_DATA.read(this, |state| state.zone).unwrap_or(0)
}

pub(super) extern "C" fn buffer_type(this: Id, _: Sel) -> usize {
    BUFFER_DATA
        .read(this, |state| state.buffer_type)
        .unwrap_or(BUFFER_TYPE_VERTEX)
}

pub(super) extern "C" fn buffer_fill_data(this: Id, _: Sel, raw_data: Id, offset: usize) {
    if raw_data == 0 {
        return;
    }
    let incoming = data::bytes(raw_data);
    BUFFER_DATA.with(this, |state| {
        if offset < state.bytes.len() {
            let count = incoming.len().min(state.bytes.len() - offset);
            state.bytes[offset..offset + count].copy_from_slice(&incoming[..count]);
        }
    });
}

pub(super) extern "C" fn buffer_map(this: Id, _: Sel) -> Id {
    let pointer = BUFFER_DATA
        .read(this, |state| state.bytes.as_ptr() as usize)
        .unwrap_or(0);
    counted::autorelease(make_mesh_buffer_map_owned(pointer, this, 0))
}

pub(super) extern "C" fn buffer_copy(this: Id, _: Sel, _zone: usize) -> Id {
    let (bytes, buffer_type, allocator, zone) = BUFFER_DATA
        .read(this, |state| {
            (state.bytes.to_vec(), state.buffer_type, state.allocator, state.zone)
        })
        .unwrap_or_default();
    create_buffer_data(&bytes, buffer_type, allocator, zone)
}

pub(super) extern "C" fn allocator_new_zone(this: Id, _: Sel, capacity: usize) -> Id {
    let zone = alloc_model("MDLMeshBufferZoneDefault");
    property_set(zone, "capacity", capacity as u64);
    property_set_object(zone, "allocator", this);
    zone
}

pub(super) extern "C" fn allocator_new_zone_for_buffers(this: Id, _: Sel, sizes: Id, _types: Id) -> Id {
    let capacity: usize = collections::array_items(sizes)
        .into_iter()
        .map(|entry| collections::number_as_i64(entry).max(0) as usize)
        .sum();
    allocator_new_zone(this, 0, capacity)
}

pub(super) extern "C" fn allocator_new_buffer(this: Id, _: Sel, length: usize, buffer_type: usize) -> Id {
    create_buffer_data(&vec![0u8; length], buffer_type, this, 0)
}

pub(super) extern "C" fn allocator_new_buffer_with_data(this: Id, _: Sel, raw_data: Id, buffer_type: usize) -> Id {
    let bytes = if raw_data != 0 {
        data::bytes(raw_data)
    } else {
        Vec::new()
    };
    create_buffer_data(&bytes, buffer_type, this, 0)
}

pub(super) extern "C" fn allocator_new_buffer_from_zone(
    this: Id,
    _: Sel,
    zone: Id,
    length: usize,
    buffer_type: usize,
) -> Id {
    create_buffer_data(&vec![0u8; length], buffer_type, this, zone)
}

pub(super) extern "C" fn allocator_new_buffer_from_zone_data(
    this: Id,
    _: Sel,
    zone: Id,
    raw_data: Id,
    buffer_type: usize,
) -> Id {
    let bytes = if raw_data != 0 {
        data::bytes(raw_data)
    } else {
        Vec::new()
    };
    create_buffer_data(&bytes, buffer_type, this, zone)
}

pub(super) extern "C" fn layout_init_stride(this: Id, _: Sel, stride: usize) -> Id {
    property_set(this, "stride", stride as u64);
    this
}

pub(super) extern "C" fn layout_stride(this: Id, _: Sel) -> usize {
    property_get(this, "stride").unwrap_or(0) as usize
}

pub(super) extern "C" fn layout_set_stride(this: Id, _: Sel, stride: usize) {
    property_set(this, "stride", stride as u64);
}

pub(super) extern "C" fn layout_copy(this: Id, _: Sel, _zone: usize) -> Id {
    make_vertex_layout(layout_stride(this, 0))
}

pub(super) extern "C" fn attribute_init(
    this: Id,
    _: Sel,
    name: Id,
    format: usize,
    offset: usize,
    buffer_index: usize,
) -> Id {
    attribute_set_name(this, 0, name);
    property_set(this, "format", format as u64);
    property_set(this, "offset", offset as u64);
    property_set(this, "bufferIndex", buffer_index as u64);
    this
}

pub(super) extern "C" fn attribute_format(this: Id, _: Sel) -> usize {
    property_get(this, "format").unwrap_or(0) as usize
}

pub(super) extern "C" fn attribute_set_format(this: Id, _: Sel, format: usize) {
    property_set(this, "format", format as u64);
}

pub(super) extern "C" fn attribute_offset(this: Id, _: Sel) -> usize {
    property_get(this, "offset").unwrap_or(0) as usize
}

pub(super) extern "C" fn attribute_set_offset(this: Id, _: Sel, offset: usize) {
    property_set(this, "offset", offset as u64);
}

pub(super) extern "C" fn attribute_buffer_index(this: Id, _: Sel) -> usize {
    property_get(this, "bufferIndex").unwrap_or(0) as usize
}

pub(super) extern "C" fn attribute_set_buffer_index(this: Id, _: Sel, index: usize) {
    property_set(this, "bufferIndex", index as u64);
}

pub(super) extern "C" fn attribute_time(this: Id, _: Sel) -> f64 {
    ATTRIBUTES.read(this, |state| state.time).unwrap_or(0.0)
}

pub(super) extern "C" fn attribute_set_time(this: Id, _: Sel, time: f64) {
    ATTRIBUTES.with(this, |state| state.time = time);
}

pub(super) extern "C" fn attribute_init_value(this: Id, _: Sel) -> float32x4_t {
    to_float4(
        ATTRIBUTES
            .read(this, |state| state.initialization_value)
            .unwrap_or([0.0, 0.0, 0.0, 1.0]),
    )
}

pub(super) extern "C" fn attribute_set_init_value(this: Id, _: Sel, value: float32x4_t) {
    ATTRIBUTES.with(this, |state| state.initialization_value = from_float4(value));
}

pub(super) extern "C" fn attribute_copy(this: Id, _: Sel, _zone: usize) -> Id {
    let name_text = string::get(attribute_name(this, 0));
    let copied = make_vertex_attribute(
        &name_text,
        attribute_format(this, 0),
        attribute_offset(this, 0),
        attribute_buffer_index(this, 0),
    );
    if let Some((value, time)) = ATTRIBUTES.read(this, |state| (state.initialization_value, state.time)) {
        ATTRIBUTES.set(
            copied,
            AttributeState {
                initialization_value: value,
                time,
            },
        );
    }
    copied
}

pub(super) extern "C" fn descriptor_init(this: Id, _: Sel) -> Id {
    if !counted::is_tracked(this) {
        counted::track(this, |_| {});
    }
    reset_descriptor(this);
    this
}

pub(super) extern "C" fn descriptor_init_with(this: Id, _: Sel, source: Id) -> Id {
    descriptor_init(this, 0);
    if source != 0 {
        let attributes = runtime::send(runtime::class_named("NSMutableArray"), "array", &[]);
        for item in collections::array_items(descriptor_attributes(source, 0)) {
            let cloned = runtime::send(item, "copy", &[]);
            runtime::send(attributes, "addObject:", &[cloned]);
            counted::release(cloned);
        }
        let layouts = runtime::send(runtime::class_named("NSMutableArray"), "array", &[]);
        for item in collections::array_items(descriptor_layouts(source, 0)) {
            let cloned = runtime::send(item, "copy", &[]);
            runtime::send(layouts, "addObject:", &[cloned]);
            counted::release(cloned);
        }
        property_set_object(this, "attributes", attributes);
        property_set_object(this, "layouts", layouts);
    }
    this
}

pub(super) extern "C" fn descriptor_attributes(this: Id, _: Sel) -> Id {
    let existing = property_get(this, "attributes").unwrap_or(0) as Id;
    if existing != 0 {
        return existing;
    }
    reset_descriptor(this);
    property_get(this, "attributes").unwrap_or(0) as Id
}

pub(super) extern "C" fn descriptor_set_attributes(this: Id, _: Sel, value: Id) {
    let mutable = runtime::send(value, "mutableCopy", &[]);
    property_set_object(this, "attributes", mutable);
    counted::release(mutable);
}

pub(super) extern "C" fn descriptor_layouts(this: Id, _: Sel) -> Id {
    let existing = property_get(this, "layouts").unwrap_or(0) as Id;
    if existing != 0 {
        return existing;
    }
    reset_descriptor(this);
    property_get(this, "layouts").unwrap_or(0) as Id
}

pub(super) extern "C" fn descriptor_set_layouts(this: Id, _: Sel, value: Id) {
    let mutable = runtime::send(value, "mutableCopy", &[]);
    property_set_object(this, "layouts", mutable);
    counted::release(mutable);
}

pub(super) extern "C" fn descriptor_attribute_named(this: Id, _: Sel, name: Id) -> Id {
    let wanted = string::get(name);
    for item in collections::array_items(descriptor_attributes(this, 0)) {
        if attribute_format(item, 0) != VERTEX_FORMAT_INVALID && string::get(attribute_name(item, 0)) == wanted {
            return item;
        }
    }
    0
}

pub(super) extern "C" fn descriptor_add_or_replace(this: Id, _: Sel, attribute: Id) {
    if attribute == 0 {
        return;
    }
    let attributes = descriptor_attributes(this, 0);
    let wanted = string::get(attribute_name(attribute, 0));
    let items = collections::array_items(attributes);
    for (slot, &item) in items.iter().enumerate() {
        if attribute_format(item, 0) != VERTEX_FORMAT_INVALID && string::get(attribute_name(item, 0)) == wanted {
            runtime::send(attributes, "replaceObjectAtIndex:withObject:", &[slot, attribute]);
            return;
        }
    }
    for (slot, &item) in items.iter().enumerate() {
        if attribute_format(item, 0) == VERTEX_FORMAT_INVALID {
            runtime::send(attributes, "replaceObjectAtIndex:withObject:", &[slot, attribute]);
            return;
        }
    }
    runtime::send(attributes, "addObject:", &[attribute]);
}

pub(super) extern "C" fn descriptor_remove_named(this: Id, _: Sel, name: Id) {
    let wanted = string::get(name);
    let attributes = descriptor_attributes(this, 0);
    for (slot, item) in collections::array_items(attributes).into_iter().enumerate() {
        if string::get(attribute_name(item, 0)) == wanted {
            let empty = make_vertex_attribute("", VERTEX_FORMAT_INVALID, 0, 0);
            runtime::send(attributes, "replaceObjectAtIndex:withObject:", &[slot, empty]);
            counted::release(empty);
        }
    }
}

pub(super) extern "C" fn descriptor_reset(this: Id, _: Sel) {
    reset_descriptor(this);
}

pub(super) extern "C" fn descriptor_set_packed_offsets(this: Id, _: Sel) {
    let mut offsets = [0usize; MAX_VERTEX_SLOTS];
    for item in collections::array_items(descriptor_attributes(this, 0)) {
        let format = attribute_format(item, 0);
        if format == VERTEX_FORMAT_INVALID {
            continue;
        }
        let buffer_index = attribute_buffer_index(item, 0);
        if buffer_index < MAX_VERTEX_SLOTS {
            attribute_set_offset(item, 0, offsets[buffer_index]);
            offsets[buffer_index] += vertex_format_bytes(format);
        }
    }
}

pub(super) extern "C" fn descriptor_set_packed_strides(this: Id, _: Sel) {
    let mut strides = [0usize; MAX_VERTEX_SLOTS];
    for item in collections::array_items(descriptor_attributes(this, 0)) {
        let format = attribute_format(item, 0);
        if format == VERTEX_FORMAT_INVALID {
            continue;
        }
        let buffer_index = attribute_buffer_index(item, 0);
        if buffer_index < MAX_VERTEX_SLOTS {
            let end = attribute_offset(item, 0) + vertex_format_bytes(format);
            strides[buffer_index] = strides[buffer_index].max(end);
        }
    }
    let layouts = collections::array_items(descriptor_layouts(this, 0));
    for (slot, &stride) in strides.iter().enumerate() {
        if let Some(&layout) = layouts.get(slot) {
            layout_set_stride(layout, 0, stride);
        }
    }
}

pub(super) extern "C" fn descriptor_copy(this: Id, _: Sel, _zone: usize) -> Id {
    let cloned = alloc_model("MDLVertexDescriptor");
    descriptor_init_with(cloned, 0, this)
}

pub(super) extern "C" fn attribute_data_map(this: Id, _: Sel) -> Id {
    ATTRIBUTE_DATA.read(this, |state| state.map).unwrap_or(0)
}

pub(super) extern "C" fn attribute_data_set_map(this: Id, _: Sel, map: Id) {
    property_set_object(this, "map", map);
    ATTRIBUTE_DATA.with(this, |state| state.map = map);
}

pub(super) extern "C" fn attribute_data_start(this: Id, _: Sel) -> usize {
    ATTRIBUTE_DATA.read(this, |state| state.data_start).unwrap_or(0)
}

pub(super) extern "C" fn attribute_data_set_start(this: Id, _: Sel, start: usize) {
    ATTRIBUTE_DATA.with(this, |state| state.data_start = start);
}

pub(super) extern "C" fn attribute_data_stride(this: Id, _: Sel) -> usize {
    ATTRIBUTE_DATA.read(this, |state| state.stride).unwrap_or(0)
}

pub(super) extern "C" fn attribute_data_set_stride(this: Id, _: Sel, stride: usize) {
    ATTRIBUTE_DATA.with(this, |state| state.stride = stride);
}

pub(super) extern "C" fn attribute_data_format(this: Id, _: Sel) -> usize {
    ATTRIBUTE_DATA.read(this, |state| state.format).unwrap_or(0)
}

pub(super) extern "C" fn attribute_data_set_format(this: Id, _: Sel, format: usize) {
    ATTRIBUTE_DATA.with(this, |state| state.format = format);
}

pub(super) extern "C" fn attribute_data_buffer_size(this: Id, _: Sel) -> usize {
    ATTRIBUTE_DATA.read(this, |state| state.buffer_size).unwrap_or(0)
}

pub(super) extern "C" fn attribute_data_set_buffer_size(this: Id, _: Sel, size: usize) {
    ATTRIBUTE_DATA.with(this, |state| state.buffer_size = size);
}
