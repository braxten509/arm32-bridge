//! Sizing, building and copying acceleration structures, and the encoder that records them.
//!
//! Used by `super` (`raytracing`), which registers the classes. Uses what `super` imports.
//!
//! Main parts: the functions below, in the order the parent names them.

use super::*;

/// One triangle geometry's buffer references captured at encode time.
#[derive(Clone, Copy)]
struct TriangleGeometry {
    triangle_count: usize,
    vertex_buffer: Id,
    vertex_offset: usize,
    vertex_stride: usize,
    index_buffer: Id,
    index_offset: usize,
    index_type: usize,
}

/// Snapshot of an acceleration-structure descriptor captured when encoded.
#[derive(Clone)]
struct BuildSnapshot {
    geometries: Vec<TriangleGeometry>,
    fallback_primitives: usize,
}

impl BuildSnapshot {
    fn capture(descriptor: Id) -> (Self, Vec<Id>) {
        let mut geometries = Vec::new();
        let mut read_buffers = Vec::new();
        let mut fallback_primitives = 0usize;
        if descriptor != 0 {
            let list = property_get(descriptor, "geometryDescriptors").unwrap_or(0) as Id;
            if list != 0 {
                for geometry in collections::array_items(list) {
                    let triangle_count = property_get(geometry, "triangleCount").unwrap_or(0) as usize;
                    let vertex_buffer = property_get(geometry, "vertexBuffer").unwrap_or(0) as Id;
                    if triangle_count > 0 && vertex_buffer != 0 {
                        let index_buffer = property_get(geometry, "indexBuffer").unwrap_or(0) as Id;
                        read_buffers.push(vertex_buffer);
                        if index_buffer != 0 {
                            read_buffers.push(index_buffer);
                        }
                        geometries.push(TriangleGeometry {
                            triangle_count,
                            vertex_buffer,
                            vertex_offset: property_get(geometry, "vertexBufferOffset").unwrap_or(0) as usize,
                            vertex_stride: (property_get(geometry, "vertexStride").unwrap_or(12) as usize).max(12),
                            index_buffer,
                            index_offset: property_get(geometry, "indexBufferOffset").unwrap_or(0) as usize,
                            index_type: property_get(geometry, "indexType").unwrap_or(1) as usize,
                        });
                    } else {
                        fallback_primitives += triangle_count;
                        fallback_primitives += property_get(geometry, "boundingBoxCount").unwrap_or(0) as usize;
                        fallback_primitives += property_get(geometry, "segmentCount").unwrap_or(0) as usize;
                    }
                }
            } else {
                let instances = property_get(descriptor, "instanceCount").unwrap_or(0) as usize;
                fallback_primitives = if instances > 0 {
                    instances
                } else {
                    property_get(descriptor, "maxInstanceCount").unwrap_or(0) as usize
                };
            }
        }
        (
            Self {
                geometries,
                fallback_primitives,
            },
            read_buffers,
        )
    }

    fn execute(&self, structure: Id) {
        if structure == 0 {
            return;
        }
        let triangles = extract_snapshot_triangles(&self.geometries);
        let primitives = (triangles.len() + self.fallback_primitives).max(1);
        let byte_size = (HEADER_BYTES + primitives * NODE_BYTES).next_multiple_of(256);
        STRUCTURES
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get_or_insert_with(FxHashMap::default)
            .insert(structure, BuiltStructure { byte_size });
        property_set(structure, "size", byte_size as u64);
    }
}

/// Computes CPU acceleration structure size estimates for any Metal 3 or Metal 4 descriptor.
pub(crate) fn sizes_for_descriptor(descriptor: Id) -> AccelerationSizes {
    let primitives = count_primitives(descriptor).max(1);
    let structure_bytes = (HEADER_BYTES + primitives * NODE_BYTES).next_multiple_of(256);
    AccelerationSizes {
        acceleration_structure_size: structure_bytes,
        build_scratch_buffer_size: structure_bytes,
        refit_scratch_buffer_size: (structure_bytes / 2).max(256),
    }
}

/// Builds triangle geometry on CPU from a descriptor into `structure` right away.
fn build_structure_now(structure: Id, descriptor: Id) {
    let (snapshot, _) = BuildSnapshot::capture(descriptor);
    snapshot.execute(structure);
}

/// Records an acceleration-structure build into `command_buffer` so it reads live GPU buffers.
pub(crate) fn record_build_structure(command_buffer: Id, structure: Id, descriptor: Id) {
    if structure == 0 || command_buffer == 0 {
        return;
    }
    let (snapshot, reads) = BuildSnapshot::capture(descriptor);
    record_processor_step(command_buffer, &reads, &[], &[structure], move || {
        snapshot.execute(structure);
    });
}

/// Copies a built CPU acceleration structure from `source` to `destination`.
fn copy_structure_now(source: Id, destination: Id) {
    if source == 0 || destination == 0 {
        return;
    }
    let copied = STRUCTURES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|map| map.get(&source).cloned())
        .unwrap_or_else(|| BuiltStructure {
            byte_size: property_get(source, "size").unwrap_or(HEADER_BYTES as u64) as usize,
        });
    property_set(destination, "size", copied.byte_size as u64);
    STRUCTURES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_or_insert_with(FxHashMap::default)
        .insert(destination, copied);
}

/// Records an acceleration-structure copy into `command_buffer`.
pub(crate) fn record_copy_structure(command_buffer: Id, source: Id, destination: Id) {
    if source == 0 || destination == 0 || command_buffer == 0 {
        return;
    }
    record_processor_step(command_buffer, &[], &[], &[source, destination], move || {
        copy_structure_now(source, destination);
    });
}

/// Records writing the compacted byte size of `structure` into `target_buffer` at `offset`.
pub(crate) fn record_write_structure_size(
    command_buffer: Id,
    structure: Id,
    target_buffer: Id,
    offset: usize,
    is_u64: bool,
) {
    if structure == 0 || target_buffer == 0 || command_buffer == 0 {
        return;
    }
    record_processor_step(command_buffer, &[], &[target_buffer], &[structure], move || {
        let size = STRUCTURES
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .as_ref()
            .and_then(|map| map.get(&structure))
            .map(|entry| entry.byte_size)
            .unwrap_or_else(|| property_get(structure, "size").unwrap_or(HEADER_BYTES as u64) as usize);
        if is_u64 {
            write_buffer_bytes(target_buffer, offset, &(size as u64).to_le_bytes());
        } else {
            write_buffer_bytes(target_buffer, offset, &(size as u32).to_le_bytes());
        }
    });
}

pub(super) fn count_primitives(descriptor: Id) -> usize {
    if descriptor == 0 {
        return 0;
    }
    let geometries = property_get(descriptor, "geometryDescriptors").unwrap_or(0) as Id;
    if geometries != 0 {
        let mut total = 0usize;
        for geometry in collections::array_items(geometries) {
            total += property_get(geometry, "triangleCount").unwrap_or(0) as usize;
            total += property_get(geometry, "boundingBoxCount").unwrap_or(0) as usize;
            total += property_get(geometry, "segmentCount").unwrap_or(0) as usize;
        }
        return total;
    }
    let instances = property_get(descriptor, "instanceCount").unwrap_or(0) as usize;
    if instances > 0 {
        return instances;
    }
    property_get(descriptor, "maxInstanceCount").unwrap_or(0) as usize
}

fn extract_snapshot_triangles(geometries: &[TriangleGeometry]) -> Vec<[[f32; 3]; 3]> {
    let mut output = Vec::new();
    for geometry in geometries {
        let count = geometry.triangle_count.min(65536);
        let vertex_len = runtime::send(geometry.vertex_buffer, "length", &[]);
        if vertex_len <= geometry.vertex_offset {
            continue;
        }
        let mut vertex_bytes = vec![0u8; vertex_len - geometry.vertex_offset];
        read_buffer_bytes(geometry.vertex_buffer, geometry.vertex_offset, &mut vertex_bytes);
        let index_bytes = if geometry.index_buffer != 0 {
            let index_len = runtime::send(geometry.index_buffer, "length", &[]);
            if index_len > geometry.index_offset {
                let mut bytes = vec![0u8; index_len - geometry.index_offset];
                read_buffer_bytes(geometry.index_buffer, geometry.index_offset, &mut bytes);
                Some(bytes)
            } else {
                None
            }
        } else {
            None
        };
        let read_vertex = |index: usize| -> [f32; 3] {
            let start = index.saturating_mul(geometry.vertex_stride);
            if start.saturating_add(12) <= vertex_bytes.len() {
                [
                    f32::from_le_bytes(vertex_bytes[start..start + 4].try_into().unwrap()),
                    f32::from_le_bytes(vertex_bytes[start + 4..start + 8].try_into().unwrap()),
                    f32::from_le_bytes(vertex_bytes[start + 8..start + 12].try_into().unwrap()),
                ]
            } else {
                [0.0; 3]
            }
        };
        let read_index = |slot: usize| -> usize {
            let Some(bytes) = index_bytes.as_deref() else {
                return slot;
            };
            if geometry.index_type == 0 {
                let at = slot.saturating_mul(2);
                if at.saturating_add(2) <= bytes.len() {
                    usize::from(u16::from_le_bytes([bytes[at], bytes[at + 1]]))
                } else {
                    0
                }
            } else {
                let at = slot.saturating_mul(4);
                if at.saturating_add(4) <= bytes.len() {
                    u32::from_le_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]]) as usize
                } else {
                    0
                }
            }
        };
        for triangle in 0..count {
            let corner0 = read_vertex(read_index(triangle * 3));
            let corner1 = read_vertex(read_index(triangle * 3 + 1));
            let corner2 = read_vertex(read_index(triangle * 3 + 2));
            output.push([corner0, corner1, corner2]);
        }
    }
    output
}

// ----- Objective-C handlers -----

pub(super) extern "C" fn descriptor_factory(class: Class, _: Sel) -> Id {
    let instance = runtime::send(runtime::send(class, "alloc", &[]), "init", &[]);
    counted::autorelease(instance)
}

pub(super) extern "C" fn device_acceleration_sizes(_this: Id, _: Sel, descriptor: Id) -> AccelerationSizes {
    sizes_for_descriptor(descriptor)
}

pub(super) extern "C" fn device_new_acceleration_size(this: Id, _: Sel, size: usize) -> Id {
    let object = alloc_tracked("MTLAccelerationStructure");
    property_set_object(object, "device", this);
    property_set(object, "size", size.max(HEADER_BYTES) as u64);
    object
}

pub(super) extern "C" fn device_new_acceleration_descriptor(this: Id, _: Sel, descriptor: Id) -> Id {
    let sizes = sizes_for_descriptor(descriptor);
    let structure = device_new_acceleration_size(this, 0, sizes.acceleration_structure_size);
    build_structure_now(structure, descriptor);
    structure
}

pub(super) extern "C" fn command_buffer_accel_encoder(this: Id, _: Sel) -> Id {
    let encoder = alloc_tracked("MTLAccelerationStructureCommandEncoder");
    let device = runtime::send(this, "device", &[]);
    property_set_object(encoder, "device", device);
    property_set_object(encoder, "commandBuffer", this);
    counted::autorelease(encoder)
}

pub(super) extern "C" fn command_buffer_accel_encoder_desc(this: Id, _: Sel, _descriptor: Id) -> Id {
    command_buffer_accel_encoder(this, 0)
}

fn encoder_buffer(encoder: Id) -> Id {
    property_get(encoder, "commandBuffer").unwrap_or(0) as Id
}

pub(super) extern "C" fn encoder_build(this: Id, _: Sel, structure: Id, descriptor: Id, _scratch: Id, _offset: usize) {
    record_build_structure(encoder_buffer(this), structure, descriptor);
}

pub(super) extern "C" fn encoder_refit(
    this: Id,
    _: Sel,
    source: Id,
    descriptor: Id,
    destination: Id,
    _scratch: Id,
    _offset: usize,
) {
    let target = if destination != 0 { destination } else { source };
    record_build_structure(encoder_buffer(this), target, descriptor);
}

#[allow(clippy::too_many_arguments)]
pub(super) extern "C" fn encoder_refit_options(
    this: Id,
    _: Sel,
    source: Id,
    descriptor: Id,
    destination: Id,
    scratch: Id,
    offset: usize,
    _options: usize,
) {
    encoder_refit(this, 0, source, descriptor, destination, scratch, offset);
}

pub(super) extern "C" fn encoder_copy(this: Id, _: Sel, source: Id, destination: Id) {
    record_copy_structure(encoder_buffer(this), source, destination);
}

pub(super) extern "C" fn encoder_write_size(this: Id, _: Sel, structure: Id, buffer: Id, offset: usize) {
    record_write_structure_size(encoder_buffer(this), structure, buffer, offset, false);
}

pub(super) extern "C" fn encoder_write_size_typed(
    this: Id,
    _: Sel,
    structure: Id,
    buffer: Id,
    offset: usize,
    data_type: usize,
) {
    // MTLDataTypeULong = 77 or 64-bit types -> u64; default u32.
    record_write_structure_size(encoder_buffer(this), structure, buffer, offset, data_type == 77);
}

pub(super) extern "C" fn ignore_none(_: Id, _: Sel) {}
pub(super) extern "C" fn ignore_one(_: Id, _: Sel, _first: usize) {}
pub(super) extern "C" fn ignore_two(_: Id, _: Sel, _first: usize, _second: usize) {}
pub(super) extern "C" fn ignore_three(_: Id, _: Sel, _first: usize, _second: usize, _third: usize) {}
pub(super) extern "C" fn prop_device(this: Id, _: Sel) -> Id {
    property_get(this, "device").unwrap_or(0) as Id
}
pub(super) extern "C" fn prop_label(this: Id, _: Sel) -> Id {
    property_get(this, "label").unwrap_or(0) as Id
}
pub(super) extern "C" fn prop_set_label(this: Id, _: Sel, label: Id) {
    property_set_object(this, "label", label);
}
