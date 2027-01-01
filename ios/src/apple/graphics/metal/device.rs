//! `MTLDevice` singleton, C entry points (`MTLCreateSystemDefaultDevice`, `MTLCopyAllDevices`), and factories.
//!
//! Used by `super::register` and `super::{layer_view, library_pipeline}` as the main entry point
//! for Metal games creating queues, shader libraries, buffers, textures, samplers, pipelines,
//! depth-stencil states, heaps, fences, and events.
//!
//! Uses `super::{buffers, commands, constants, libraries, pipeline_descriptors, pipelines,
//! samplers_sync, textures}` and `crate::apple::core_data::{collections, data, string}`.
//!
//! Also uses `crate::apple::shared::{counted, object}`, `crate::apple_objects::runtime`,
//! `crate::apple_system::{mach, phone_models}`, and `crate::loader::symbols`.
//!
//! Main parts, in order: device capability constants and singleton storage, public `register` and
//! `system_default_device`, C entry points, and `MTLDevice` Objective-C method handlers.

use std::path::Path;
use std::sync::OnceLock;

use super::argument_encoders::{layout_of, make_encoder};
use super::backend::chip_features;
use super::buffers::{
    make_buffer_with_bytes, make_buffer_with_bytes_no_copy, make_buffer_with_length, MAX_BUFFER_LENGTH_BYTES,
};
use super::commands::make_command_queue;
use super::constants::{
    pixel_format_info, BINARY_ARCHIVE_ERROR_COMPILATION_FAILURE, BINARY_ARCHIVE_ERROR_DOMAIN, LIBRARY_ERROR_DOMAIN,
    PIPELINE_OPTION_FAIL_ON_BINARY_ARCHIVE_MISS, PIPELINE_OPTION_REFLECTION_MASK,
};
use super::device_async::{
    device_new_compute_pipeline_descriptor_async, device_new_compute_pipeline_descriptor_simple_async,
    device_new_compute_pipeline_function_async, device_new_compute_pipeline_function_options_async,
    device_new_library_source_async, device_new_render_pipeline_async, device_new_render_pipeline_options_async,
};
use super::events::{event_of_handle, make_event, make_shared_event};
use super::indirect_commands::make_command_list;
use super::libraries::{
    compile_library_from_bytes, compile_library_from_source, compile_options_defines, function_translated,
};
use super::newer::linking;
use super::pipeline_descriptors::render_pipeline_spec;
use super::pipelines::{
    make_compute_pipeline_state, make_depth_stencil_state, make_linked_compute_pipeline_with_translation,
    make_render_pipeline_state,
};
use super::reflection::{make_compute_reflection, make_render_reflection};
use super::samplers_sync::{make_fence, make_heap, make_sampler};
use super::texture_descriptor::texture_descriptor_spec;
use super::textures::make_texture_from_descriptor;
use super::{define_metal_class, write_error, MetalSize, MetalSizeAndAlign};
use crate::apple::core_data::{collections, data, string};
use crate::apple::shared::object::methods;
use crate::apple::shared::{counted, properties};
use crate::apple_objects::runtime::{self, Id, Sel};
use crate::apple_system::phone_models;
use crate::loader::symbols::Registry;

const DEVICE_REGISTRY_ID: u64 = 1;
/// What even the phones with 1 GB are said to manage, as games here always were told.
const LEAST_WORKING_SET_BYTES: u64 = 1024 * 1024 * 1024;
const MAX_THREADGROUP_WIDTH: usize = 256;
const MAX_THREADGROUP_HEIGHT: usize = 256;
const MAX_THREADGROUP_DEPTH: usize = 64;
/// As on phones up to Apple's A12: every texture has to be named before a draw.
const ARGUMENT_BUFFERS_FIRST_TIER: usize = 0;
/// Over Vulkan a shader finds any texture by its place, as on the A13 and after.
const ARGUMENT_BUFFERS_SECOND_TIER: usize = 1;
const MOST_ARGUMENT_SAMPLERS: usize = 16;
const HEAP_ALIGNMENT_BYTES: usize = 256;
const LIBRARY_ERROR_COMPILE_FAILURE: isize = 3;
const LIBRARY_ERROR_FILE_NOT_FOUND: isize = 5;

static DEFAULT_DEVICE: OnceLock<Id> = OnceLock::new();

/// Registers `MTLCreateSystemDefaultDevice`, `MTLCopyAllDevices`, and the `MTLDevice` class.
pub(super) fn register(registry: &mut Registry) {
    registry.function("MTLCreateSystemDefaultDevice", create_system_default_device as usize);
    registry.function("MTLCopyAllDevices", copy_all_devices as usize);

    let device = define_metal_class("MTLDevice", "NSObject", &["MTLDevice"]);
    methods(
        device,
        &[
            ("name", device_name as usize),
            ("registryID", device_registry_id as usize),
            ("maxThreadsPerThreadgroup", device_max_threads as usize),
            ("recommendedMaxWorkingSetSize", device_recommended_working_set as usize),
            ("currentAllocatedSize", device_current_allocated_size as usize),
            ("maxBufferLength", device_max_buffer_length as usize),
            ("hasUnifiedMemory", device_yes as usize),
            ("isLowPower", device_no as usize),
            ("isHeadless", device_no as usize),
            ("isRemovable", device_no as usize),
            ("supportsFamily:", device_supports_family as usize),
            ("supportsFeatureSet:", device_supports_feature_set as usize),
            ("supportsTextureSampleCount:", device_supports_sample_count as usize),
            ("supports32BitFloatFiltering", device_yes as usize),
            ("supports32BitMSAA", device_yes as usize),
            ("newCommandQueue", device_new_command_queue as usize),
            (
                "newCommandQueueWithMaxCommandBufferCount:",
                device_new_command_queue_max as usize,
            ),
            ("newDefaultLibrary", device_new_default_library as usize),
            (
                "newDefaultLibraryWithBundle:error:",
                device_new_default_library_bundle as usize,
            ),
            ("newLibraryWithFile:error:", device_new_library_file as usize),
            ("newLibraryWithURL:error:", device_new_library_url as usize),
            ("newLibraryWithData:error:", device_new_library_data as usize),
            (
                "newLibraryWithSource:options:error:",
                device_new_library_source as usize,
            ),
            (
                "newLibraryWithSource:options:completionHandler:",
                device_new_library_source_async as usize,
            ),
            ("newBufferWithLength:options:", device_new_buffer_length as usize),
            ("newBufferWithBytes:length:options:", device_new_buffer_bytes as usize),
            (
                "newBufferWithBytesNoCopy:length:options:deallocator:",
                device_new_buffer_no_copy as usize,
            ),
            ("newTextureWithDescriptor:", device_new_texture as usize),
            ("newSamplerStateWithDescriptor:", device_new_sampler as usize),
            (
                "newRenderPipelineStateWithDescriptor:error:",
                device_new_render_pipeline as usize,
            ),
            (
                "newRenderPipelineStateWithDescriptor:completionHandler:",
                device_new_render_pipeline_async as usize,
            ),
            (
                "newRenderPipelineStateWithDescriptor:options:reflection:error:",
                device_new_render_pipeline_reflection as usize,
            ),
            (
                "newRenderPipelineStateWithDescriptor:options:completionHandler:",
                device_new_render_pipeline_options_async as usize,
            ),
            (
                "newComputePipelineStateWithFunction:error:",
                device_new_compute_pipeline_function as usize,
            ),
            (
                "newComputePipelineStateWithFunction:completionHandler:",
                device_new_compute_pipeline_function_async as usize,
            ),
            (
                "newComputePipelineStateWithFunction:options:reflection:error:",
                device_new_compute_pipeline_function_reflection as usize,
            ),
            (
                "newComputePipelineStateWithFunction:options:completionHandler:",
                device_new_compute_pipeline_function_options_async as usize,
            ),
            (
                "newComputePipelineStateWithDescriptor:error:",
                device_new_compute_pipeline_descriptor_simple as usize,
            ),
            (
                "newComputePipelineStateWithDescriptor:completionHandler:",
                device_new_compute_pipeline_descriptor_simple_async as usize,
            ),
            (
                "newComputePipelineStateWithDescriptor:options:reflection:error:",
                device_new_compute_pipeline_descriptor as usize,
            ),
            (
                "newComputePipelineStateWithDescriptor:options:completionHandler:",
                device_new_compute_pipeline_descriptor_async as usize,
            ),
            ("newDepthStencilStateWithDescriptor:", device_new_depth_stencil as usize),
            ("newFence", device_new_fence as usize),
            (
                "newIndirectCommandBufferWithDescriptor:maxCommandCount:options:",
                make_command_list as usize,
            ),
            ("argumentBuffersSupport", device_argument_support as usize),
            ("maxArgumentBufferSamplerCount", device_argument_samplers as usize),
            ("newArgumentEncoderWithArguments:", device_new_argument_encoder as usize),
            ("newEvent", device_new_event as usize),
            ("newSharedEvent", device_new_shared_event as usize),
            ("newSharedEventWithHandle:", device_event_of_handle as usize),
            ("newHeapWithDescriptor:", device_new_heap as usize),
            (
                "heapBufferSizeAndAlignWithLength:options:",
                device_heap_buffer_size_align as usize,
            ),
            (
                "heapTextureSizeAndAlignWithDescriptor:",
                device_heap_texture_size_align as usize,
            ),
        ],
    );
}

/// Returns the singleton `MTLDevice` instance without incrementing its retain count.
pub(crate) fn system_default_device() -> Id {
    *DEFAULT_DEVICE.get_or_init(|| {
        let device = runtime::alloc_instance(runtime::class_named("MTLDevice"));
        let way = if chip_features().is_some() {
            "Vulkan"
        } else {
            "OpenGL ES 3"
        };
        crate::log!("Metal: created default device {device:#x} ({way} backend)");
        device
    })
}

/// Implements `MTLCreateSystemDefaultDevice()`, returning a retained (`+1`) singleton `MTLDevice`.
extern "C" fn create_system_default_device() -> Id {
    counted::retain(system_default_device())
}

/// Implements `MTLCopyAllDevices()`, returning a retained (`+1`) `NSArray` with the default device.
extern "C" fn copy_all_devices() -> Id {
    collections::array_from(&[system_default_device()])
}

extern "C" fn device_name(_this: Id, _selector: Sel) -> Id {
    string::make(phone_models::this_phone().graphics)
}

extern "C" fn device_registry_id(_this: Id, _selector: Sel) -> u64 {
    DEVICE_REGISTRY_ID
}

extern "C" fn device_max_threads(_this: Id, _selector: Sel) -> MetalSize {
    MetalSize {
        width: MAX_THREADGROUP_WIDTH,
        height: MAX_THREADGROUP_HEIGHT,
        depth: MAX_THREADGROUP_DEPTH,
    }
}

extern "C" fn device_recommended_working_set(_this: Id, _selector: Sel) -> u64 {
    // Apple gives about two thirds of the memory.
    (phone_models::memory_bytes() / 3 * 2).max(LEAST_WORKING_SET_BYTES)
}

extern "C" fn device_current_allocated_size(_this: Id, _selector: Sel) -> usize {
    0
}

extern "C" fn device_max_buffer_length(_this: Id, _selector: Sel) -> usize {
    MAX_BUFFER_LENGTH_BYTES
}

extern "C" fn device_argument_support(_this: Id, _selector: Sel) -> usize {
    if chip_features().is_some() {
        ARGUMENT_BUFFERS_SECOND_TIER
    } else {
        ARGUMENT_BUFFERS_FIRST_TIER
    }
}

extern "C" fn device_argument_samplers(_this: Id, _selector: Sel) -> usize {
    MOST_ARGUMENT_SAMPLERS
}

extern "C" fn device_new_argument_encoder(this: Id, _selector: Sel, descriptors: Id) -> Id {
    make_encoder(this, layout_of(descriptors))
}

extern "C" fn device_yes(_this: Id, _selector: Sel) -> bool {
    true
}

extern "C" fn device_no(_this: Id, _selector: Sel) -> bool {
    false
}

extern "C" fn device_supports_family(_this: Id, _selector: Sel, family: isize) -> bool {
    // Apple1..Apple5 (1001..=1005) and Common1..Common3 (3001..=3003).
    matches!(family, 1001..=1005 | 3001..=3003)
}

extern "C" fn device_supports_feature_set(_this: Id, _selector: Sel, feature_set: usize) -> bool {
    // iOS GPUFamily1..4 v1..v5.
    feature_set <= 15
}

extern "C" fn device_supports_sample_count(_this: Id, _selector: Sel, sample_count: usize) -> bool {
    matches!(sample_count, 1 | 4)
}

extern "C" fn device_new_command_queue(this: Id, _selector: Sel) -> Id {
    make_command_queue(this)
}

extern "C" fn device_new_command_queue_max(this: Id, _selector: Sel, _max_count: usize) -> Id {
    make_command_queue(this)
}

fn load_library_from_bundle(device: Id, bundle: Id, out_error: *mut Id) -> Id {
    let target_bundle = if bundle != 0 {
        bundle
    } else {
        runtime::send(runtime::class_named("NSBundle"), "mainBundle", &[])
    };
    if target_bundle == 0 {
        write_error(
            out_error,
            LIBRARY_ERROR_DOMAIN,
            LIBRARY_ERROR_FILE_NOT_FOUND,
            "No bundle",
        );
        return 0;
    }
    let path_object = runtime::send(
        target_bundle,
        "pathForResource:ofType:",
        &[string::make("default"), string::make("metallib")],
    );
    if path_object == 0 {
        write_error(
            out_error,
            LIBRARY_ERROR_DOMAIN,
            LIBRARY_ERROR_FILE_NOT_FOUND,
            "default.metallib not found in bundle",
        );
        return 0;
    }
    load_library_from_path(device, &string::get(path_object), out_error)
}

fn load_library_from_path(device: Id, path: &str, out_error: *mut Id) -> Id {
    match std::fs::read(Path::new(path)) {
        Ok(bytes) => compile_library_from_bytes(device, &bytes, out_error),
        Err(error) => {
            write_error(
                out_error,
                LIBRARY_ERROR_DOMAIN,
                LIBRARY_ERROR_FILE_NOT_FOUND,
                &format!("Failed to read metallib {path}: {error}"),
            );
            0
        }
    }
}

extern "C" fn device_new_default_library(this: Id, _selector: Sel) -> Id {
    load_library_from_bundle(this, 0, std::ptr::null_mut())
}

extern "C" fn device_new_default_library_bundle(this: Id, _selector: Sel, bundle: Id, out_error: *mut Id) -> Id {
    load_library_from_bundle(this, bundle, out_error)
}

extern "C" fn device_new_library_file(this: Id, _selector: Sel, path: Id, out_error: *mut Id) -> Id {
    if path == 0 {
        write_error(
            out_error,
            LIBRARY_ERROR_DOMAIN,
            LIBRARY_ERROR_FILE_NOT_FOUND,
            "Nil path",
        );
        return 0;
    }
    load_library_from_path(this, &string::get(path), out_error)
}

extern "C" fn device_new_library_url(this: Id, _selector: Sel, url: Id, out_error: *mut Id) -> Id {
    if url == 0 {
        write_error(out_error, LIBRARY_ERROR_DOMAIN, LIBRARY_ERROR_FILE_NOT_FOUND, "Nil URL");
        return 0;
    }
    let path = runtime::send(url, "path", &[]);
    if path == 0 {
        write_error(
            out_error,
            LIBRARY_ERROR_DOMAIN,
            LIBRARY_ERROR_FILE_NOT_FOUND,
            "URL has no file path",
        );
        return 0;
    }
    load_library_from_path(this, &string::get(path), out_error)
}

extern "C" fn device_new_library_data(this: Id, _selector: Sel, raw_data: Id, out_error: *mut Id) -> Id {
    if raw_data == 0 {
        write_error(
            out_error,
            LIBRARY_ERROR_DOMAIN,
            LIBRARY_ERROR_COMPILE_FAILURE,
            "Nil library data",
        );
        return 0;
    }
    let bytes = if let Some((pointer, length)) = crate::apple_system::mach::dispatch_data_contents(raw_data) {
        if pointer == 0 || length == 0 {
            Vec::new()
        } else {
            unsafe { std::slice::from_raw_parts(pointer as *const u8, length) }.to_vec()
        }
    } else {
        data::bytes(raw_data)
    };
    compile_library_from_bytes(this, &bytes, out_error)
}

extern "C" fn device_new_library_source(this: Id, _selector: Sel, source: Id, options: Id, out_error: *mut Id) -> Id {
    if source == 0 {
        write_error(
            out_error,
            LIBRARY_ERROR_DOMAIN,
            LIBRARY_ERROR_COMPILE_FAILURE,
            "Nil shader source",
        );
        return 0;
    }
    let defines = compile_options_defines(options);
    let linked = linking::with_libraries(options, &string::get(source));
    let library = compile_library_from_source(this, &linked, &defines, out_error);
    let name = properties::property_get(options, "installName").unwrap_or(0) as Id;
    if library != 0 && name != 0 {
        properties::property_set_object(library, "installName", name);
    }
    library
}

extern "C" fn device_new_buffer_length(this: Id, _selector: Sel, length: usize, options: usize) -> Id {
    make_buffer_with_length(this, length, options)
}

extern "C" fn device_new_buffer_bytes(
    this: Id,
    _selector: Sel,
    pointer: *const u8,
    length: usize,
    options: usize,
) -> Id {
    make_buffer_with_bytes(this, pointer, length, options)
}

extern "C" fn device_new_buffer_no_copy(
    this: Id,
    _selector: Sel,
    pointer: *mut u8,
    length: usize,
    options: usize,
    deallocator: usize,
) -> Id {
    make_buffer_with_bytes_no_copy(this, pointer, length, options, deallocator)
}

extern "C" fn device_new_texture(this: Id, _selector: Sel, descriptor: Id) -> Id {
    make_texture_from_descriptor(this, descriptor)
}

extern "C" fn device_new_sampler(this: Id, _selector: Sel, descriptor: Id) -> Id {
    make_sampler(this, descriptor)
}

extern "C" fn device_new_render_pipeline(this: Id, _selector: Sel, descriptor: Id, out_error: *mut Id) -> Id {
    let spec = match render_pipeline_spec(descriptor) {
        Ok(spec) => spec,
        Err(message) => {
            write_error(out_error, LIBRARY_ERROR_DOMAIN, LIBRARY_ERROR_COMPILE_FAILURE, &message);
            return 0;
        }
    };
    make_render_pipeline_state(this, descriptor, spec, out_error)
}

extern "C" fn device_new_render_pipeline_reflection(
    this: Id,
    _selector: Sel,
    descriptor: Id,
    options: usize,
    out_reflection: *mut Id,
    out_error: *mut Id,
) -> Id {
    let spec = match render_pipeline_spec(descriptor) {
        Ok(spec) => spec,
        Err(message) => {
            write_error(out_error, LIBRARY_ERROR_DOMAIN, LIBRARY_ERROR_COMPILE_FAILURE, &message);
            write_reflection_output(out_reflection, 0);
            return 0;
        }
    };
    if options & PIPELINE_OPTION_FAIL_ON_BINARY_ARCHIVE_MISS != 0 {
        let fragment_name = spec.fragment_function.as_ref().map(|function| function.name.as_str());
        if !linking::render_in_binary_archives(descriptor, &spec.vertex_function.name, fragment_name) {
            write_error(
                out_error,
                BINARY_ARCHIVE_ERROR_DOMAIN,
                BINARY_ARCHIVE_ERROR_COMPILATION_FAILURE,
                "Render pipeline not found in binary archives",
            );
            write_reflection_output(out_reflection, 0);
            return 0;
        }
    }
    let want_reflection = options & PIPELINE_OPTION_REFLECTION_MASK != 0;
    let reflection_pair = want_reflection.then(|| (spec.vertex_function.clone(), spec.fragment_function.clone()));
    let pipeline = make_render_pipeline_state(this, descriptor, spec, out_error);
    let reflection_object = match (pipeline != 0, reflection_pair) {
        (true, Some((vertex, fragment))) => make_render_reflection(Some(&vertex), fragment.as_ref()),
        _ => 0,
    };
    write_reflection_output(out_reflection, reflection_object);
    pipeline
}

fn write_reflection_output(out_reflection: *mut Id, reflection_object: Id) {
    if !out_reflection.is_null() {
        unsafe { *out_reflection = reflection_object };
    }
}

extern "C" fn device_new_compute_pipeline_function(this: Id, _selector: Sel, function: Id, out_error: *mut Id) -> Id {
    make_compute_pipeline_state(this, function, out_error)
}

extern "C" fn device_new_compute_pipeline_function_reflection(
    this: Id,
    _selector: Sel,
    function: Id,
    options: usize,
    out_reflection: *mut Id,
    out_error: *mut Id,
) -> Id {
    if options & PIPELINE_OPTION_FAIL_ON_BINARY_ARCHIVE_MISS != 0 {
        write_error(
            out_error,
            BINARY_ARCHIVE_ERROR_DOMAIN,
            BINARY_ARCHIVE_ERROR_COMPILATION_FAILURE,
            "Compute pipeline not found in binary archives",
        );
        write_reflection_output(out_reflection, 0);
        return 0;
    }
    let pipeline = make_compute_pipeline_state(this, function, out_error);
    let reflection_object = if pipeline != 0 && options & PIPELINE_OPTION_REFLECTION_MASK != 0 {
        let compute = function_translated(function);
        make_compute_reflection(compute.as_ref())
    } else {
        0
    };
    write_reflection_output(out_reflection, reflection_object);
    pipeline
}

extern "C" fn device_new_compute_pipeline_descriptor_simple(
    this: Id,
    selector: Sel,
    descriptor: Id,
    out_error: *mut Id,
) -> Id {
    device_new_compute_pipeline_descriptor(this, selector, descriptor, 0, std::ptr::null_mut(), out_error)
}

extern "C" fn device_new_compute_pipeline_descriptor(
    this: Id,
    _selector: Sel,
    descriptor: Id,
    options: usize,
    out_reflection: *mut Id,
    out_error: *mut Id,
) -> Id {
    let function = if descriptor != 0 {
        runtime::send(descriptor, "computeFunction", &[])
    } else {
        0
    };
    if options & PIPELINE_OPTION_FAIL_ON_BINARY_ARCHIVE_MISS != 0 {
        let found = function_translated(function)
            .is_some_and(|translated| linking::compute_in_binary_archives(descriptor, &translated.name));
        if !found {
            write_error(
                out_error,
                BINARY_ARCHIVE_ERROR_DOMAIN,
                BINARY_ARCHIVE_ERROR_COMPILATION_FAILURE,
                "Compute pipeline not found in binary archives",
            );
            write_reflection_output(out_reflection, 0);
            return 0;
        }
    }
    let (pipeline, translated) = make_linked_compute_pipeline_with_translation(this, function, descriptor, out_error);
    let reflection_object = if pipeline != 0 && options & PIPELINE_OPTION_REFLECTION_MASK != 0 {
        make_compute_reflection(translated.as_ref())
    } else {
        0
    };
    write_reflection_output(out_reflection, reflection_object);
    pipeline
}

extern "C" fn device_new_depth_stencil(this: Id, _selector: Sel, descriptor: Id) -> Id {
    make_depth_stencil_state(this, descriptor)
}

extern "C" fn device_new_fence(this: Id, _selector: Sel) -> Id {
    make_fence(this)
}

extern "C" fn device_new_event(this: Id, _selector: Sel) -> Id {
    make_event(this)
}

extern "C" fn device_new_shared_event(this: Id, _selector: Sel) -> Id {
    make_shared_event(this)
}

extern "C" fn device_event_of_handle(_this: Id, _selector: Sel, handle: Id) -> Id {
    event_of_handle(handle)
}

extern "C" fn device_new_heap(this: Id, _selector: Sel, descriptor: Id) -> Id {
    make_heap(this, descriptor)
}

extern "C" fn device_heap_buffer_size_align(
    _this: Id,
    _selector: Sel,
    length: usize,
    _options: usize,
) -> MetalSizeAndAlign {
    let aligned = length.max(1).div_ceil(HEAP_ALIGNMENT_BYTES) * HEAP_ALIGNMENT_BYTES;
    MetalSizeAndAlign {
        size: aligned,
        align: HEAP_ALIGNMENT_BYTES,
    }
}

extern "C" fn device_heap_texture_size_align(_this: Id, _selector: Sel, descriptor: Id) -> MetalSizeAndAlign {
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
    let aligned = total.max(HEAP_ALIGNMENT_BYTES).div_ceil(HEAP_ALIGNMENT_BYTES) * HEAP_ALIGNMENT_BYTES;
    MetalSizeAndAlign {
        size: aligned,
        align: HEAP_ALIGNMENT_BYTES,
    }
}
