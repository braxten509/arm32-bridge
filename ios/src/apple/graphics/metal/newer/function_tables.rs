//! Function handles and the tables of functions a shader calls through, kept as buffers of numbers.
//!
//! Used by `super::register`. Uses `super::residency` (C arrays), `super::super::{buffers, pipelines}`,
//! `metal_shaders::function_number`, `shared`, `core_data` and `apple_objects::runtime`.
//!
//! Main parts, in order: `register`, handles, the pipeline states' makers, the tables' methods and
//! the encoders' methods.

use super::super::backend::vulkan;
use super::super::{alloc_tracked, argument_encoders, buffers, define_metal_class, MetalRange};
use super::residency::listed;
use crate::apple::graphics::metal_shaders::{function_number, TABLE_HEADER_BYTES};
use crate::apple::shared::object::methods;
use crate::apple::shared::{counted, properties};
use crate::apple_objects::runtime::{self, Id, Sel};

const ENTRY_BYTES: usize = 4;
/// `MTLResourceStorageModeShared`.
const SHARED_STORAGE: usize = 0;

pub(super) fn register() {
    let handle = define_metal_class("MTLFunctionHandle", "NSObject", &["MTLFunctionHandle"]);
    methods(
        handle,
        &[
            ("name", handle_name as usize),
            ("functionType", handle_type as usize),
            ("device", device_of as usize),
            ("gpuResourceID", resource_id as usize),
        ],
    );
    let visible = define_metal_class("MTLVisibleFunctionTable", "NSObject", &["MTLVisibleFunctionTable"]);
    methods(
        visible,
        &[
            ("setFunction:atIndex:", set_function as usize),
            ("setFunctions:withRange:", set_functions as usize),
            ("gpuResourceID", resource_id as usize),
            ("device", device_of as usize),
            ("label", label_of as usize),
            ("setLabel:", set_label as usize),
        ],
    );
    let intersection = define_metal_class(
        "MTLIntersectionFunctionTable",
        "MTLVisibleFunctionTable",
        &["MTLIntersectionFunctionTable"],
    );
    methods(
        intersection,
        &[
            ("setBuffer:offset:atIndex:", table_set_buffer as usize),
            ("setBuffers:offsets:withRange:", table_set_buffers as usize),
            ("setVisibleFunctionTable:atBufferIndex:", table_set_table as usize),
            ("setVisibleFunctionTables:withBufferRange:", table_set_tables as usize),
            (
                "setOpaqueTriangleIntersectionFunctionWithSignature:atIndex:",
                set_opaque as usize,
            ),
            (
                "setOpaqueTriangleIntersectionFunctionWithSignature:withRange:",
                set_opaque_range as usize,
            ),
            (
                "setOpaqueCurveIntersectionFunctionWithSignature:atIndex:",
                set_opaque as usize,
            ),
            (
                "setOpaqueCurveIntersectionFunctionWithSignature:withRange:",
                set_opaque_range as usize,
            ),
        ],
    );
    methods(
        runtime::class_named("MTLComputePipelineState"),
        &[
            ("functionHandleWithFunction:", handle_for as usize),
            ("functionHandleWithName:", handle_for_name as usize),
            ("newVisibleFunctionTableWithDescriptor:", new_visible_table as usize),
            (
                "newIntersectionFunctionTableWithDescriptor:",
                new_intersection_table as usize,
            ),
            (
                "newComputePipelineStateWithAdditionalBinaryFunctions:error:",
                with_more_functions as usize,
            ),
        ],
    );
    methods(
        runtime::class_named("MTLRenderPipelineState"),
        &[
            ("functionHandleWithFunction:stage:", handle_for_stage as usize),
            ("functionHandleWithName:stage:", handle_for_name_stage as usize),
            (
                "newVisibleFunctionTableWithDescriptor:stage:",
                new_visible_table_stage as usize,
            ),
            (
                "newIntersectionFunctionTableWithDescriptor:stage:",
                new_intersection_table_stage as usize,
            ),
            (
                "newRenderPipelineStateWithAdditionalBinaryFunctions:error:",
                with_more_functions as usize,
            ),
        ],
    );
    register_encoders();
}

fn register_encoders() {
    methods(
        runtime::class_named("MTLComputeCommandEncoder"),
        &[
            ("setVisibleFunctionTable:atBufferIndex:", compute_table as usize),
            ("setIntersectionFunctionTable:atBufferIndex:", compute_table as usize),
            ("setVisibleFunctionTables:withBufferRange:", compute_tables as usize),
            (
                "setIntersectionFunctionTables:withBufferRange:",
                compute_tables as usize,
            ),
        ],
    );
    methods(
        runtime::class_named("MTLRenderCommandEncoder"),
        &[
            ("setVertexVisibleFunctionTable:atBufferIndex:", vertex_table as usize),
            (
                "setVertexIntersectionFunctionTable:atBufferIndex:",
                vertex_table as usize,
            ),
            (
                "setFragmentVisibleFunctionTable:atBufferIndex:",
                fragment_table as usize,
            ),
            (
                "setFragmentIntersectionFunctionTable:atBufferIndex:",
                fragment_table as usize,
            ),
            (
                "setVertexVisibleFunctionTables:withBufferRange:",
                vertex_tables as usize,
            ),
            (
                "setFragmentVisibleFunctionTables:withBufferRange:",
                fragment_tables as usize,
            ),
        ],
    );
}

// ----- Handles -----

extern "C" fn handle_name(this: Id, _: Sel) -> Id {
    properties::property_get(this, "name").unwrap_or(0) as Id
}

extern "C" fn handle_type(this: Id, _: Sel) -> usize {
    properties::property_get(this, "functionType").unwrap_or(0) as usize
}

extern "C" fn device_of(this: Id, _: Sel) -> Id {
    properties::property_get(this, "device").unwrap_or(0) as Id
}

/// What an argument buffer holds for a table. Over Vulkan shaders follow it, so it is the address of
/// the first entry; over OpenGL ES no shader does, and the object stands for itself.
extern "C" fn resource_id(this: Id, _: Sel) -> u64 {
    if vulkan().is_none() {
        return this as u64;
    }
    argument_encoders::buffer_address(buffer_of(this), TABLE_HEADER_BYTES)
}

fn make_handle(device: Id, name: Id, function_type: usize) -> Id {
    if name == 0 {
        return 0;
    }
    let handle = alloc_tracked("MTLFunctionHandle");
    properties::property_set_object(handle, "name", name);
    properties::property_set_object(handle, "device", device);
    properties::property_set(handle, "functionType", function_type as u64);
    counted::autorelease(handle)
}

extern "C" fn handle_for(this: Id, _: Sel, function: Id) -> Id {
    if function == 0 {
        return 0;
    }
    let name = runtime::send(function, "name", &[]);
    let function_type = runtime::send(function, "functionType", &[]);
    make_handle(runtime::send(this, "device", &[]), name, function_type)
}

extern "C" fn handle_for_stage(this: Id, _: Sel, function: Id, _stage: usize) -> Id {
    handle_for(this, 0, function)
}

/// `MTLFunctionTypeVisible`.
const VISIBLE_TYPE: usize = 5;

extern "C" fn handle_for_name(this: Id, _: Sel, name: Id) -> Id {
    make_handle(runtime::send(this, "device", &[]), name, VISIBLE_TYPE)
}

extern "C" fn handle_for_name_stage(this: Id, _: Sel, name: Id, _stage: usize) -> Id {
    handle_for_name(this, 0, name)
}

/// Functions are found by number when they are called, so the same state serves.
extern "C" fn with_more_functions(this: Id, _: Sel, _functions: Id, _error: *mut Id) -> Id {
    counted::retain(this)
}

// ----- Tables -----

fn make_table(class: &str, device: Id, descriptor: Id) -> Id {
    let count = properties::property_get(descriptor, "functionCount").unwrap_or(0) as usize;
    let count = count.clamp(1, 1 << 16);
    let length = TABLE_HEADER_BYTES + (count * ENTRY_BYTES).next_multiple_of(16);
    let buffer = buffers::make_buffer_with_length(device, length, SHARED_STORAGE);
    write_count(buffer, count as u32);
    let table = alloc_tracked(class);
    properties::property_set_object(table, "buffer", buffer);
    counted::release(buffer);
    properties::property_set_object(table, "device", device);
    properties::property_set(table, "count", count as u64);
    table
}

extern "C" fn new_visible_table(this: Id, _: Sel, descriptor: Id) -> Id {
    let device = runtime::send(this, "device", &[]);
    make_table("MTLVisibleFunctionTable", device, descriptor)
}

extern "C" fn new_intersection_table(this: Id, _: Sel, descriptor: Id) -> Id {
    let device = runtime::send(this, "device", &[]);
    make_table("MTLIntersectionFunctionTable", device, descriptor)
}

extern "C" fn new_visible_table_stage(this: Id, _: Sel, descriptor: Id, _stage: usize) -> Id {
    new_visible_table(this, 0, descriptor)
}

extern "C" fn new_intersection_table_stage(this: Id, _: Sel, descriptor: Id, _stage: usize) -> Id {
    new_intersection_table(this, 0, descriptor)
}

fn buffer_of(table: Id) -> Id {
    properties::property_get(table, "buffer").unwrap_or(0) as Id
}

/// The number of entries, just before the first of them.
fn write_count(buffer: Id, count: u32) {
    let Some((address, length)) = buffers::buffer_memory(buffer) else {
        return;
    };
    if length >= TABLE_HEADER_BYTES {
        // SAFETY: the count lies inside the header of the table's own buffer.
        unsafe {
            (address as *mut u32)
                .add(TABLE_HEADER_BYTES / ENTRY_BYTES - 1)
                .write_unaligned(count)
        };
        buffers::sync_buffer_to_gpu(buffer);
    }
}

fn write_entry(table: Id, index: usize, number: u32) {
    let buffer = buffer_of(table);
    let Some((address, length)) = buffers::buffer_memory(buffer) else {
        return;
    };
    let count = properties::property_get(table, "count").unwrap_or(0) as usize;
    let at = TABLE_HEADER_BYTES + index * ENTRY_BYTES;
    if index < count && at + ENTRY_BYTES <= length {
        // SAFETY: the entry lies inside the table's own buffer.
        unsafe { ((address as *mut u8).add(at) as *mut u32).write_unaligned(number) };
        buffers::sync_buffer_to_gpu(buffer);
    }
}

fn number_of(function: Id) -> u32 {
    if function == 0 {
        return 0;
    }
    let name = runtime::send(function, "name", &[]);
    if name == 0 {
        0
    } else {
        function_number(&crate::apple::core_data::string::get(name))
    }
}

extern "C" fn set_function(this: Id, _: Sel, handle: Id, index: usize) {
    write_entry(this, index, number_of(handle));
}

extern "C" fn set_functions(this: Id, _: Sel, handles: *const Id, range: MetalRange) {
    for (place, handle) in listed(handles, range.length).into_iter().enumerate() {
        write_entry(this, range.location + place, number_of(handle));
    }
}

/// Without ray tracing, a triangle that needs no function has an empty place.
extern "C" fn set_opaque(this: Id, _: Sel, _signature: usize, index: usize) {
    write_entry(this, index, 0);
}

extern "C" fn set_opaque_range(this: Id, _: Sel, _signature: usize, range: MetalRange) {
    (range.location..range.location.saturating_add(range.length).min(1 << 16))
        .for_each(|index| write_entry(this, index, 0));
}

fn keep_in_slot(table: Id, object: Id, index: usize) {
    if index < 31 {
        // One name for each of the places a table has for buffers.
        static NAMES: std::sync::OnceLock<Vec<&'static str>> = std::sync::OnceLock::new();
        let names = NAMES.get_or_init(|| {
            (0..31)
                .map(|place| &*Box::leak(format!("slot {place}").into_boxed_str()))
                .collect()
        });
        properties::property_set_object(table, names[index], object);
    }
}

extern "C" fn table_set_buffer(this: Id, _: Sel, buffer: Id, _offset: usize, index: usize) {
    keep_in_slot(this, buffer, index);
}

extern "C" fn table_set_buffers(this: Id, _: Sel, list: *const Id, _offsets: *const usize, range: MetalRange) {
    for (place, buffer) in listed(list, range.length).into_iter().enumerate() {
        keep_in_slot(this, buffer, range.location + place);
    }
}

extern "C" fn table_set_table(this: Id, _: Sel, table: Id, index: usize) {
    keep_in_slot(this, table, index);
}

extern "C" fn table_set_tables(this: Id, _: Sel, list: *const Id, range: MetalRange) {
    for (place, table) in listed(list, range.length).into_iter().enumerate() {
        keep_in_slot(this, table, range.location + place);
    }
}

extern "C" fn label_of(this: Id, _: Sel) -> Id {
    properties::property_get(this, "label").unwrap_or(0) as Id
}

extern "C" fn set_label(this: Id, _: Sel, label: Id) {
    properties::property_set_object(this, "label", label);
}

// ----- Encoders -----

/// Binds a table's numbers as the buffer the shader reads them from, past the header.
fn bind(encoder: Id, selector: &str, table: Id, index: usize) {
    let buffer = buffer_of(table);
    runtime::send(encoder, selector, &[buffer, TABLE_HEADER_BYTES, index]);
}

fn bind_many(encoder: Id, selector: &str, list: *const Id, range: MetalRange) {
    for (place, table) in listed(list, range.length).into_iter().enumerate() {
        bind(encoder, selector, table, range.location + place);
    }
}

extern "C" fn compute_table(this: Id, _: Sel, table: Id, index: usize) {
    bind(this, "setBuffer:offset:atIndex:", table, index);
}

extern "C" fn vertex_table(this: Id, _: Sel, table: Id, index: usize) {
    bind(this, "setVertexBuffer:offset:atIndex:", table, index);
}

extern "C" fn fragment_table(this: Id, _: Sel, table: Id, index: usize) {
    bind(this, "setFragmentBuffer:offset:atIndex:", table, index);
}

extern "C" fn compute_tables(this: Id, _: Sel, list: *const Id, range: MetalRange) {
    bind_many(this, "setBuffer:offset:atIndex:", list, range);
}

extern "C" fn vertex_tables(this: Id, _: Sel, list: *const Id, range: MetalRange) {
    bind_many(this, "setVertexBuffer:offset:atIndex:", list, range);
}

extern "C" fn fragment_tables(this: Id, _: Sel, list: *const Id, range: MetalRange) {
    bind_many(this, "setFragmentBuffer:offset:atIndex:", list, range);
}
