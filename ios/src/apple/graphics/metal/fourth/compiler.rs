//! Metal 4 compiler, archive, and counter heap built on top of the device's Metal pipeline machinery.
//!
//! Used by `super::register`. Uses `super::super::{newer::counters, write_error}`, `shared`, `core_data`
//! and `apple_objects::runtime`.
//!
//! Main parts, in order: `register`, functions and pipelines, the async calls, and counter heaps.

use super::super::newer::counters;
use super::super::{alloc_tracked, define_metal_class, write_error, MetalRange};
use crate::apple::core_data::data;
use crate::apple::shared::object::methods;
use crate::apple::shared::{counted, done_blocks, properties};
use crate::apple_objects::runtime::{self, Id, Sel};

const ERROR_DOMAIN: &str = "MTLLibraryErrorDomain";
const ERROR_COMPILE: isize = 3;
/// `MTL4BlendStateEnabled` and `MTL4AlphaToCoverageStateEnabled`.
const ENABLED: usize = 1;
const ATTACHMENTS: usize = 8;
/// `MTL4CompilerTaskStatusFinished`.
const TASK_FINISHED: isize = 3;
const ENTRY_BYTES: usize = 8;

pub(super) fn register() {
    methods(
        runtime::class_named("MTLDevice"),
        &[
            ("newCompilerWithDescriptor:error:", new_compiler as usize),
            ("newArchiveWithURL:error:", new_archive as usize),
            ("newCounterHeapWithDescriptor:error:", new_heap as usize),
            ("sizeOfCounterHeapEntry:", entry_size as usize),
        ],
    );
    let compiler = define_metal_class("MTL4Compiler", "NSObject", &["MTL4Compiler"]);
    methods(
        compiler,
        &[
            ("device", device_of as usize),
            ("label", label_of as usize),
            ("pipelineDataSetSerializer", serializer as usize),
            ("newLibraryWithDescriptor:error:", new_library as usize),
            (
                "newLibraryWithDescriptor:completionHandler:",
                new_library_async as usize,
            ),
            ("newDynamicLibrary:error:", new_dynamic as usize),
            ("newDynamicLibrary:completionHandler:", new_dynamic_async as usize),
            ("newDynamicLibraryWithURL:error:", dynamic_from_url as usize),
            (
                "newDynamicLibraryWithURL:completionHandler:",
                dynamic_from_url_async as usize,
            ),
            (
                "newRenderPipelineStateWithDescriptor:compilerTaskOptions:error:",
                new_render as usize,
            ),
            (
                "newRenderPipelineStateWithDescriptor:dynamicLinkingDescriptor:compilerTaskOptions:error:",
                new_render_linked as usize,
            ),
            (
                "newRenderPipelineStateWithDescriptor:dynamicLinkingDescriptor:compilerTaskOptions:completionHandler:",
                new_render_linked_async as usize,
            ),
            (
                "newRenderPipelineStateBySpecializationWithDescriptor:pipeline:error:",
                new_render_specialized as usize,
            ),
            (
                "newRenderPipelineStateBySpecializationWithDescriptor:pipeline:completionHandler:",
                new_render_specialized_async as usize,
            ),
            (
                "newComputePipelineStateWithDescriptor:compilerTaskOptions:error:",
                new_compute as usize,
            ),
            (
                "newComputePipelineStateWithDescriptor:dynamicLinkingDescriptor:compilerTaskOptions:error:",
                new_compute_linked as usize,
            ),
            (
                "newComputePipelineStateWithDescriptor:dynamicLinkingDescriptor:compilerTaskOptions:completionHandler:",
                new_compute_linked_async as usize,
            ),
            (
                "newRenderPipelineStateWithDescriptor:compilerTaskOptions:completionHandler:",
                new_render_async as usize,
            ),
            (
                "newComputePipelineStateWithDescriptor:compilerTaskOptions:completionHandler:",
                new_compute_async as usize,
            ),
            (
                "newBinaryFunctionWithDescriptor:compilerTaskOptions:error:",
                new_binary_function as usize,
            ),
            (
                "newBinaryFunctionWithDescriptor:compilerTaskOptions:completionHandler:",
                new_binary_function_async as usize,
            ),
            (
                "newMachineLearningPipelineStateWithDescriptor:error:",
                new_ml_pipeline as usize,
            ),
            (
                "newMachineLearningPipelineStateWithDescriptor:completionHandler:",
                new_ml_pipeline_async as usize,
            ),
        ],
    );
    let archive = define_metal_class("MTL4Archive", "NSObject", &["MTL4Archive"]);
    methods(
        archive,
        &[
            ("label", label_of as usize),
            ("setLabel:", set_label as usize),
            ("newComputePipelineStateWithDescriptor:error:", archive_compute as usize),
            (
                "newComputePipelineStateWithDescriptor:dynamicLinkingDescriptor:error:",
                archive_compute_linked as usize,
            ),
            ("newRenderPipelineStateWithDescriptor:error:", archive_render as usize),
            (
                "newRenderPipelineStateWithDescriptor:dynamicLinkingDescriptor:error:",
                archive_render_linked as usize,
            ),
            (
                "newBinaryFunctionWithDescriptor:error:",
                archive_binary_function as usize,
            ),
        ],
    );
    let task = define_metal_class("MTL4CompilerTask", "NSObject", &["MTL4CompilerTask"]);
    methods(
        task,
        &[
            ("compiler", task_compiler as usize),
            ("status", task_status as usize),
            ("waitUntilCompleted", nothing as usize),
        ],
    );
    let heap = define_metal_class("MTL4CounterHeap", "NSObject", &["MTL4CounterHeap"]);
    methods(
        heap,
        &[
            ("count", heap_count as usize),
            ("type", heap_type as usize),
            ("label", label_of as usize),
            ("setLabel:", set_label as usize),
            ("resolveCounterRange:", resolve as usize),
            ("invalidateCounterRange:", invalidate as usize),
        ],
    );
}

extern "C" fn nothing(_: Id, _: Sel) {}

fn value(object: Id, key: &'static str) -> usize {
    properties::property_get(object, key).unwrap_or(0) as usize
}

extern "C" fn device_of(this: Id, _: Sel) -> Id {
    value(this, "device")
}

extern "C" fn label_of(this: Id, _: Sel) -> Id {
    value(this, "label")
}

extern "C" fn set_label(this: Id, _: Sel, label: Id) {
    properties::property_set_object(this, "label", label);
}

extern "C" fn serializer(this: Id, _: Sel) -> Id {
    value(this, "serializer")
}

extern "C" fn new_compiler(this: Id, _: Sel, descriptor: Id, _error: *mut Id) -> Id {
    let compiler = alloc_tracked("MTL4Compiler");
    properties::property_set_object(compiler, "device", this);
    properties::property_set_object(compiler, "label", value(descriptor, "label"));
    let kept = value(descriptor, "pipelineDataSetSerializer");
    properties::property_set_object(compiler, "serializer", kept);
    compiler
}

extern "C" fn new_archive(this: Id, _: Sel, _url: Id, _error: *mut Id) -> Id {
    let archive = alloc_tracked("MTL4Archive");
    properties::property_set_object(archive, "device", this);
    archive
}

// ----- Libraries and functions -----

/// Sends a message whose arguments are two objects and a place for an error.
fn send_for_error(receiver: Id, name: &str, first: usize, second: usize, out_error: *mut Id) -> Id {
    runtime::send(receiver, name, &[first, second, out_error as usize])
}

extern "C" fn new_library(this: Id, _: Sel, descriptor: Id, out_error: *mut Id) -> Id {
    let device = device_of(this, 0);
    let source = value(descriptor, "source");
    let options = value(descriptor, "options");
    send_for_error(
        device,
        "newLibraryWithSource:options:error:",
        source,
        options,
        out_error,
    )
}

extern "C" fn new_dynamic(this: Id, _: Sel, library: Id, out_error: *mut Id) -> Id {
    let device = device_of(this, 0);
    runtime::send(device, "newDynamicLibrary:error:", &[library, out_error as usize])
}

extern "C" fn dynamic_from_url(this: Id, _: Sel, url: Id, out_error: *mut Id) -> Id {
    let device = device_of(this, 0);
    runtime::send(device, "newDynamicLibraryWithURL:error:", &[url, out_error as usize])
}

/// The `MTLFunction` a Metal 4 function descriptor names, owned by the caller.
fn function_of(descriptor: Id, out_error: *mut Id) -> Id {
    if descriptor == 0 {
        return 0;
    }
    let inner = value(descriptor, "functionDescriptor");
    if inner != 0 {
        let library = value(inner, "library");
        let name = value(inner, "name");
        let constants = value(descriptor, "constantValues");
        return send_for_error(
            library,
            "newFunctionWithName:constantValues:error:",
            name,
            constants,
            out_error,
        );
    }
    let library = value(descriptor, "library");
    if library == 0 {
        0
    } else {
        runtime::send(library, "newFunctionWithName:", &[value(descriptor, "name")])
    }
}

extern "C" fn new_binary_function(this: Id, _: Sel, descriptor: Id, _options: Id, out_error: *mut Id) -> Id {
    let function = function_of(value(descriptor, "functionDescriptor"), out_error);
    if function == 0 {
        return 0;
    }
    let device = device_of(this, 0);
    let handle = alloc_tracked("MTLFunctionHandle");
    let name = runtime::send(function, "name", &[]);
    properties::property_set_object(handle, "name", name);
    properties::property_set_object(handle, "device", device);
    counted::release(function);
    handle
}

// ----- Pipelines -----

fn new_of(class: &str) -> Id {
    runtime::send(runtime::send(runtime::class_named(class), "alloc", &[]), "init", &[])
}

/// An `MTLRenderPipelineDescriptor` that says what the Metal 4 one does.
fn render_descriptor(descriptor: Id, out_error: *mut Id) -> Id {
    let made = new_of("MTLRenderPipelineDescriptor");
    for (from, to) in [
        ("vertexFunctionDescriptor", "setVertexFunction:"),
        ("fragmentFunctionDescriptor", "setFragmentFunction:"),
    ] {
        let function = function_of(value(descriptor, from), out_error);
        if function != 0 {
            runtime::send(made, to, &[function]);
            counted::release(function);
        }
    }
    let vertex_layout = value(descriptor, "vertexDescriptor");
    if vertex_layout != 0 {
        runtime::send(made, "setVertexDescriptor:", &[vertex_layout]);
    }
    let samples = properties::property_get(descriptor, "rasterSampleCount").unwrap_or(1) as usize;
    runtime::send(made, "setSampleCount:", &[samples]);
    let coverage = usize::from(value(descriptor, "alphaToCoverageState") == ENABLED);
    runtime::send(made, "setAlphaToCoverageEnabled:", &[coverage]);
    if properties::property_get(descriptor, "rasterizationEnabled") == Some(0) {
        runtime::send(made, "setRasterizationEnabled:", &[0]);
    }
    let from = value(descriptor, "colorAttachments");
    if from != 0 {
        let to = runtime::send(made, "colorAttachments", &[]);
        for place in 0..ATTACHMENTS {
            let source = super::super::descriptor_parts::array_slot_existing(from, place);
            if source != 0 {
                copy_attachment(source, runtime::send(to, "objectAtIndexedSubscript:", &[place]));
            }
        }
    }
    made
}

fn copy_attachment(source: Id, target: Id) {
    let read = |key: &'static str, usual: u64| properties::property_get(source, key).unwrap_or(usual) as usize;
    runtime::send(target, "setPixelFormat:", &[read("pixelFormat", 0)]);
    let blending = usize::from(read("blendingState", 0) == ENABLED);
    runtime::send(target, "setBlendingEnabled:", &[blending]);
    for (key, usual, call) in [
        ("sourceRGBBlendFactor", 1, "setSourceRGBBlendFactor:"),
        ("destinationRGBBlendFactor", 0, "setDestinationRGBBlendFactor:"),
        ("rgbBlendOperation", 0, "setRgbBlendOperation:"),
        ("sourceAlphaBlendFactor", 1, "setSourceAlphaBlendFactor:"),
        ("destinationAlphaBlendFactor", 0, "setDestinationAlphaBlendFactor:"),
        ("alphaBlendOperation", 0, "setAlphaBlendOperation:"),
        ("writeMask", 15, "setWriteMask:"),
    ] {
        runtime::send(target, call, &[read(key, usual)]);
    }
}

fn render_state(device: Id, descriptor: Id, out_error: *mut Id) -> Id {
    let mesh_class = runtime::class_named("MTL4MeshRenderPipelineDescriptor");
    if descriptor != 0 && mesh_class != 0 && runtime::is_kind_of(descriptor, mesh_class) {
        write_error(
            out_error,
            ERROR_DOMAIN,
            ERROR_COMPILE,
            "Mesh render pipelines are not supported on this device",
        );
        return 0;
    }
    let tile_class = runtime::class_named("MTL4TileRenderPipelineDescriptor");
    if descriptor != 0 && tile_class != 0 && runtime::is_kind_of(descriptor, tile_class) {
        let function = function_of(value(descriptor, "tileFunctionDescriptor"), out_error);
        if function == 0 {
            write_error(out_error, ERROR_DOMAIN, ERROR_COMPILE, "The tile function is missing");
            return 0;
        }
        let state = runtime::send(
            device,
            "newComputePipelineStateWithFunction:error:",
            &[function, out_error as usize],
        );
        counted::release(function);
        return state;
    }
    let made = render_descriptor(descriptor, out_error);
    let state = runtime::send(
        device,
        "newRenderPipelineStateWithDescriptor:error:",
        &[made, out_error as usize],
    );
    counted::release(made);
    state
}

fn compute_state(device: Id, descriptor: Id, out_error: *mut Id) -> Id {
    let function = function_of(value(descriptor, "computeFunctionDescriptor"), out_error);
    if function == 0 {
        write_error(
            out_error,
            ERROR_DOMAIN,
            ERROR_COMPILE,
            "The compute function is missing",
        );
        return 0;
    }
    let state = runtime::send(
        device,
        "newComputePipelineStateWithFunction:error:",
        &[function, out_error as usize],
    );
    counted::release(function);
    state
}

extern "C" fn new_render(this: Id, _: Sel, descriptor: Id, _options: Id, out_error: *mut Id) -> Id {
    render_state(device_of(this, 0), descriptor, out_error)
}

extern "C" fn new_render_linked(
    this: Id,
    _: Sel,
    descriptor: Id,
    _linking: Id,
    _options: Id,
    out_error: *mut Id,
) -> Id {
    render_state(device_of(this, 0), descriptor, out_error)
}

extern "C" fn new_compute(this: Id, _: Sel, descriptor: Id, _options: Id, out_error: *mut Id) -> Id {
    compute_state(device_of(this, 0), descriptor, out_error)
}

extern "C" fn new_compute_linked(
    this: Id,
    _: Sel,
    descriptor: Id,
    _linking: Id,
    _options: Id,
    out_error: *mut Id,
) -> Id {
    compute_state(device_of(this, 0), descriptor, out_error)
}

extern "C" fn archive_render(this: Id, _: Sel, descriptor: Id, out_error: *mut Id) -> Id {
    render_state(device_of(this, 0), descriptor, out_error)
}

extern "C" fn archive_compute(this: Id, _: Sel, descriptor: Id, out_error: *mut Id) -> Id {
    compute_state(device_of(this, 0), descriptor, out_error)
}

extern "C" fn archive_render_linked(this: Id, _: Sel, descriptor: Id, _linking: Id, out_error: *mut Id) -> Id {
    render_state(device_of(this, 0), descriptor, out_error)
}

extern "C" fn archive_compute_linked(this: Id, _: Sel, descriptor: Id, _linking: Id, out_error: *mut Id) -> Id {
    compute_state(device_of(this, 0), descriptor, out_error)
}

extern "C" fn archive_binary_function(this: Id, _: Sel, descriptor: Id, out_error: *mut Id) -> Id {
    new_binary_function(this, 0, descriptor, 0, out_error)
}

extern "C" fn new_render_specialized(this: Id, _: Sel, descriptor: Id, _pipeline: Id, out_error: *mut Id) -> Id {
    render_state(device_of(this, 0), descriptor, out_error)
}

extern "C" fn new_ml_pipeline(_this: Id, _: Sel, _descriptor: Id, out_error: *mut Id) -> Id {
    write_error(
        out_error,
        ERROR_DOMAIN,
        ERROR_COMPILE,
        "Machine learning pipelines are not supported on this device",
    );
    0
}

// ----- Async -----

/// Makes the thing, tells the block, and answers a task that is finished already.
fn task(compiler: Id, completion: usize, work: impl FnOnce(*mut Id) -> Id) -> Id {
    let mut error = 0;
    let made = work(&mut error);
    done_blocks::tell(completion, &[made, error]);
    if made != 0 {
        counted::release(made);
    }
    let task = alloc_tracked("MTL4CompilerTask");
    properties::property_set_object(task, "compiler", compiler);
    counted::autorelease(task)
}

extern "C" fn new_library_async(this: Id, selector: Sel, descriptor: Id, completion: usize) -> Id {
    task(this, completion, |error| new_library(this, selector, descriptor, error))
}

extern "C" fn new_dynamic_async(this: Id, _: Sel, library: Id, completion: usize) -> Id {
    task(this, completion, |error| new_dynamic(this, 0, library, error))
}

extern "C" fn dynamic_from_url_async(this: Id, _: Sel, url: Id, completion: usize) -> Id {
    task(this, completion, |error| dynamic_from_url(this, 0, url, error))
}

extern "C" fn new_render_async(this: Id, _: Sel, descriptor: Id, _options: Id, completion: usize) -> Id {
    task(this, completion, |error| {
        render_state(device_of(this, 0), descriptor, error)
    })
}

extern "C" fn new_render_linked_async(
    this: Id,
    _: Sel,
    descriptor: Id,
    _linking: Id,
    _options: Id,
    completion: usize,
) -> Id {
    task(this, completion, |error| {
        render_state(device_of(this, 0), descriptor, error)
    })
}

extern "C" fn new_render_specialized_async(this: Id, _: Sel, descriptor: Id, pipeline: Id, completion: usize) -> Id {
    task(this, completion, |error| {
        new_render_specialized(this, 0, descriptor, pipeline, error)
    })
}

extern "C" fn new_compute_async(this: Id, _: Sel, descriptor: Id, _options: Id, completion: usize) -> Id {
    task(this, completion, |error| {
        compute_state(device_of(this, 0), descriptor, error)
    })
}

extern "C" fn new_compute_linked_async(
    this: Id,
    _: Sel,
    descriptor: Id,
    _linking: Id,
    _options: Id,
    completion: usize,
) -> Id {
    task(this, completion, |error| {
        compute_state(device_of(this, 0), descriptor, error)
    })
}

extern "C" fn new_binary_function_async(this: Id, _: Sel, descriptor: Id, options: Id, completion: usize) -> Id {
    task(this, completion, |error| {
        new_binary_function(this, 0, descriptor, options, error)
    })
}

extern "C" fn new_ml_pipeline_async(this: Id, _: Sel, descriptor: Id, completion: usize) -> Id {
    task(this, completion, |error| new_ml_pipeline(this, 0, descriptor, error))
}

extern "C" fn task_compiler(this: Id, _: Sel) -> Id {
    value(this, "compiler")
}

extern "C" fn task_status(_: Id, _: Sel) -> isize {
    TASK_FINISHED
}

// ----- Counter heaps -----

extern "C" fn entry_size(_: Id, _: Sel, _kind: isize) -> usize {
    ENTRY_BYTES
}

extern "C" fn new_heap(_: Id, _: Sel, descriptor: Id, _error: *mut Id) -> Id {
    let heap = runtime::alloc_instance(runtime::class_named("MTL4CounterHeap"));
    let count = value(descriptor, "count");
    counters::keep_samples(heap, count);
    properties::property_set(heap, "count", count as u64);
    properties::property_set(heap, "type", value(descriptor, "type") as u64);
    heap
}

extern "C" fn heap_count(this: Id, _: Sel) -> usize {
    value(this, "count")
}

extern "C" fn heap_type(this: Id, _: Sel) -> usize {
    value(this, "type")
}

extern "C" fn resolve(this: Id, _: Sel, range: MetalRange) -> Id {
    counters::sample_bytes(this, range).map_or(0, |bytes| counted::autorelease(data::make(&bytes)))
}

extern "C" fn invalidate(this: Id, _: Sel, range: MetalRange) {
    (range.location..range.location.saturating_add(range.length))
        .for_each(|index| counters::write_sample(this, index, 0));
}
