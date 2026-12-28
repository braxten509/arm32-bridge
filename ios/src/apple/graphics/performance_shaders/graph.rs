//! `MPSNNGraph`: runs the chain of kernels behind one or more result images.
//!
//! Used by `super::register`. Uses `super::{graph_nodes, images, network_kernels, network_layers,
//! network_weights, states}`.
//!
//! When it is made, the graph walks from each result back to the source images, makes one kernel for
//! each filter in the order they run, and keeps them. Encoding hands every kernel its input.
//!
//! Main parts, in order: `Plan`, registering, making the plan and its kernels, encoding (one set of
//! images or batches, and asynchronously), and the graph's properties.

use rustc_hash::FxHashMap;

use super::graph_nodes::{pad_node_settings, record_sources, Maker};
use super::images;
use super::kernel::{kernel_class, real, set_real, start, whole};
use super::network_arithmetic::{concatenate_images, encode_binary_to_new};
use super::network_kernels::{encode_to_new, set_padding_policy_of, set_window};
use super::network_operations::set_pad_settings;
use super::{network_layers, network_weights};
use crate::apple::core_data::collections;
use crate::apple::shared::counted;
use crate::apple::shared::described::Kind::{Flag, Strong, Whole};
use crate::apple::shared::object::{class_methods, methods, register_empty_protocol};
use crate::apple::shared::per_object::PerObject;
use crate::apple::shared::properties::{property_get, property_set};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

/// One filter of a graph.
#[derive(Clone)]
struct Step {
    kernel: Id,
    maker: Maker,
    /// The image nodes it reads and the one it makes.
    from: Vec<Id>,
    to: Id,
}

#[derive(Clone, Default)]
struct Plan {
    steps: Vec<Step>,
    sources: Vec<Id>,
    results: Vec<Id>,
    needed: Vec<bool>,
}

static PLANS: PerObject<Plan> = PerObject::new();

pub(super) fn register() {
    runtime::on_object_finished(forget);
    register_empty_protocol("MPSHandle");
    let graph = kernel_class(
        "MPSNNGraph",
        "MPSKernel",
        &[
            ("destinationImageAllocator", Strong),
            ("format", Whole(3)),
            ("outputStateIsTemporary", Flag(false)),
        ],
    );
    methods(
        graph,
        &[
            ("initWithDevice:resultImage:", init_with_result as usize),
            (
                "initWithDevice:resultImage:resultImageIsNeeded:",
                init_with_needed as usize,
            ),
            (
                "initWithDevice:resultImages:resultsAreNeeded:",
                init_with_results as usize,
            ),
            ("encodeToCommandBuffer:sourceImages:", encode as usize),
            (
                "encodeToCommandBuffer:sourceImages:sourceStates:intermediateImages:destinationStates:",
                encode_all as usize,
            ),
            (
                "encodeBatchToCommandBuffer:sourceImages:sourceStates:",
                encode_batch as usize,
            ),
            (
                "encodeBatchToCommandBuffer:sourceImages:sourceStates:intermediateImages:destinationStates:",
                encode_batch_all as usize,
            ),
            ("executeAsyncWithSourceImages:completionHandler:", execute as usize),
            ("sourceImageHandles", source_handles as usize),
            ("sourceStateHandles", no_handles as usize),
            ("intermediateImageHandles", intermediate_handles as usize),
            ("resultStateHandles", no_handles as usize),
            ("resultHandle", result_handle as usize),
            ("reloadFromDataSources", reload as usize),
        ],
    );
    class_methods(
        graph,
        &[
            ("graphWithDevice:resultImage:", graph_with_result as usize),
            (
                "graphWithDevice:resultImage:resultImageIsNeeded:",
                graph_with_needed as usize,
            ),
        ],
    );
}

fn record_of(image: Id) -> Id {
    property_get(image, "record").unwrap_or(0) as Id
}

/// Adds the filters that lead to `image`, those before first.
fn walk(image: Id, order: &mut Vec<Id>, sources: &mut Vec<Id>) {
    let record = record_of(image);
    if record == 0 {
        if !sources.contains(&image) {
            sources.push(image);
        }
        return;
    }
    if order.contains(&image) {
        return;
    }
    for source in record_sources(record) {
        if source != 0 {
            walk(source, order, sources);
        }
    }
    order.push(image);
}

fn new_of(class: &str) -> Id {
    let object = runtime::alloc_instance(runtime::class_named(class));
    counted::track(object, |_| {});
    object
}

/// The kernel a record describes; the caller owns it.
fn make_kernel(record: Id, device: Id) -> Id {
    let weights = property_get(record, "weights").unwrap_or(0) as Id;
    let neuron = property_get(record, "neuron").unwrap_or(0) as Id;
    let sizes: Vec<usize> = ["first", "second", "third", "fourth", "fifth", "sixth"]
        .iter()
        .map(|key| whole(record, key, 1))
        .collect();
    let with = |class: &str, selector: &str, arguments: &[usize]| {
        let kernel = new_of(class);
        runtime::send(kernel, selector, arguments);
        kernel
    };
    let kernel = match Maker::of_record(record) {
        Maker::Convolution => with("MPSCNNConvolution", "initWithDevice:weights:", &[device, weights]),
        Maker::FullyConnected => with("MPSCNNFullyConnected", "initWithDevice:weights:", &[device, weights]),
        Maker::Transposed => with(
            "MPSCNNConvolutionTranspose",
            "initWithDevice:weights:",
            &[device, weights],
        ),
        maker @ (Maker::Binary | Maker::BinaryConnected) => {
            let class = if maker == Maker::Binary {
                "MPSCNNBinaryConvolution"
            } else {
                "MPSCNNBinaryFullyConnected"
            };
            let kernel = new_of(class);
            let scale = real(record, "scale", 1.0);
            network_weights::init_binary(kernel, 0 as Sel, device, weights, scale, sizes[0], 0);
            kernel
        }
        maker @ (Maker::Max | Maker::Average | Maker::Length) => {
            let class = match maker {
                Maker::Max => "MPSCNNPoolingMax",
                Maker::Average => "MPSCNNPoolingAverage",
                _ => "MPSCNNPoolingL2Norm",
            };
            let kernel = new_of(class);
            start(kernel, device);
            set_window(kernel, sizes[0], sizes[1], sizes[2], sizes[3]);
            kernel
        }
        Maker::DilatedMax => {
            let kernel = new_of("MPSCNNDilatedPoolingMax");
            start(kernel, device);
            set_window(kernel, sizes[0], sizes[1], sizes[2], sizes[3]);
            property_set(kernel, "dilationRateX", sizes[4] as u64);
            property_set(kernel, "dilationRateY", sizes[5] as u64);
            kernel
        }
        Maker::Neuron => with("MPSCNNNeuron", "initWithDevice:neuronDescriptor:", &[device, neuron]),
        Maker::SoftMax => with("MPSCNNSoftMax", "initWithDevice:", &[device]),
        Maker::LogSoftMax => with("MPSCNNLogSoftMax", "initWithDevice:", &[device]),
        Maker::Spatial => with(
            "MPSCNNSpatialNormalization",
            "initWithDevice:kernelWidth:kernelHeight:",
            &[device, sizes[0], sizes[1]],
        ),
        Maker::CrossChannel => with(
            "MPSCNNCrossChannelNormalization",
            "initWithDevice:kernelSize:",
            &[device, sizes[0]],
        ),
        Maker::Contrast => with(
            "MPSCNNLocalContrastNormalization",
            "initWithDevice:kernelWidth:kernelHeight:",
            &[device, sizes[0], sizes[1]],
        ),
        Maker::Batch => normalization("MPSCNNBatchNormalization", device, weights),
        Maker::Instance => normalization("MPSCNNInstanceNormalization", device, weights),
        Maker::Group => normalization("MPSCNNGroupNormalization", device, weights),
        maker @ (Maker::Addition | Maker::Subtraction | Maker::Multiplication | Maker::Division) => {
            let class = match maker {
                Maker::Addition => "MPSCNNAdd",
                Maker::Subtraction => "MPSCNNSubtract",
                Maker::Multiplication => "MPSCNNMultiply",
                _ => "MPSCNNDivide",
            };
            let kernel = with(class, "initWithDevice:", &[device]);
            copy_arithmetic_settings(record, kernel);
            kernel
        }
        Maker::Concatenation => 0,
        Maker::Reshape => with("MPSNNReshape", "initWithDevice:", &[device]),
        Maker::Pad => {
            let kernel = with("MPSNNPad", "initWithDevice:", &[device]);
            let settings = pad_node_settings(record);
            set_pad_settings(
                kernel,
                settings.before,
                settings.after,
                settings.edge_mode,
                settings.fill,
            );
            kernel
        }
        Maker::BilinearScale => with("MPSImageBilinearScale", "initWithDevice:", &[device]),
        Maker::LanczosScale => with("MPSImageLanczosScale", "initWithDevice:", &[device]),
        Maker::UpsamplingNearest => with(
            "MPSCNNUpsamplingNearest",
            "initWithDevice:integerScaleFactorX:integerScaleFactorY:",
            &[device, sizes[0], sizes[1]],
        ),
        Maker::UpsamplingBilinear => with(
            "MPSCNNUpsamplingBilinear",
            "initWithDevice:integerScaleFactorX:integerScaleFactorY:alignCorners:",
            &[device, sizes[0], sizes[1], whole(record, "third", 0)],
        ),
    };
    if kernel != 0 {
        let padding = property_get(record, "padding").unwrap_or(0) as Id;
        if padding != 0 {
            set_padding_policy_of(kernel, padding);
        }
    }
    kernel
}

/// Gives an arithmetic kernel what its node was told.
fn copy_arithmetic_settings(record: Id, kernel: Id) {
    for (key, usual) in [
        ("primaryScale", 1.0),
        ("secondaryScale", 1.0),
        ("bias", 0.0),
        ("minimumValue", -f32::MAX),
        ("maximumValue", f32::MAX),
    ] {
        set_real(kernel, key, real(record, key, usual));
    }
    for key in [
        "primaryStrideInPixelsX",
        "primaryStrideInPixelsY",
        "secondaryStrideInPixelsX",
        "secondaryStrideInPixelsY",
        "primaryStrideInFeatureChannels",
        "secondaryStrideInFeatureChannels",
    ] {
        property_set(kernel, key, whole(record, key, 1) as u64);
    }
}

fn normalization(class: &str, device: Id, source: Id) -> Id {
    let kernel = new_of(class);
    network_layers::init_from_source(kernel, 0 as Sel, device, source);
    kernel
}

/// Lets go of what a finished graph kept.
fn forget(object: Id) {
    let Some(plan) = PLANS.forget(object) else {
        return;
    };
    for step in plan.steps {
        if step.kernel != 0 {
            counted::release(step.kernel);
        }
    }
    for image in plan.results {
        counted::release(image);
    }
}

/// Plans the graph for these result images; `false` when there are none.
fn set_up(this: Id, device: Id, results: &[Id], needed: &[bool]) -> bool {
    start(this, device);
    if results.is_empty() || results.contains(&0) {
        return false;
    }
    let mut order = Vec::new();
    let mut sources = Vec::new();
    for &result in results {
        walk(result, &mut order, &mut sources);
    }
    let steps = order
        .iter()
        .map(|&image| {
            let record = record_of(image);
            Step {
                kernel: make_kernel(record, device),
                maker: Maker::of_record(record),
                from: record_sources(record),
                to: image,
            }
        })
        .collect();
    // Keeping the results keeps every node the plan names.
    for &result in results {
        counted::retain(result);
    }
    PLANS.with(this, |plan| {
        *plan = Plan {
            steps,
            sources,
            results: results.to_vec(),
            needed: needed.to_vec(),
        };
    });
    true
}

fn finished(this: Id, made: bool) -> Id {
    if made {
        return this;
    }
    counted::release(this);
    0
}

extern "C" fn init_with_result(this: Id, _: Sel, device: Id, result: Id) -> Id {
    finished(this, set_up(this, device, &[result], &[true]))
}

extern "C" fn init_with_needed(this: Id, _: Sel, device: Id, result: Id, needed: u8) -> Id {
    finished(this, set_up(this, device, &[result], &[needed != 0]))
}

extern "C" fn init_with_results(this: Id, _: Sel, device: Id, results: Id, needed: *const u8) -> Id {
    let results = collections::array_items(results);
    let needed: Vec<bool> = (0..results.len())
        // SAFETY: the app passes one BOOL for each result, or NULL.
        .map(|index| needed.is_null() || unsafe { *needed.add(index) } != 0)
        .collect();
    finished(this, set_up(this, device, &results, &needed))
}

extern "C" fn graph_with_result(class: Class, selector: Sel, device: Id, result: Id) -> Id {
    let graph = runtime::alloc_instance(class);
    counted::track(graph, |_| {});
    counted::autorelease(init_with_result(graph, selector, device, result))
}

extern "C" fn graph_with_needed(class: Class, selector: Sel, device: Id, result: Id, needed: u8) -> Id {
    let graph = runtime::alloc_instance(class);
    counted::track(graph, |_| {});
    counted::autorelease(init_with_needed(graph, selector, device, result, needed))
}

/// Runs the plan on one set of source images; answers the first result.
fn run(this: Id, command_buffer: Id, sources: &[Id], intermediates: Id, batch: usize) -> Id {
    let plan = PLANS.read(this, Plan::clone).unwrap_or_default();
    if sources.len() < plan.sources.len() {
        return 0;
    }
    let mut images: FxHashMap<Id, Id> = plan.sources.iter().copied().zip(sources.iter().copied()).collect();
    let device = property_get(this, "device").unwrap_or(0) as Id;
    for step in &plan.steps {
        let inputs: Vec<Id> = step
            .from
            .iter()
            .filter_map(|source| images.get(source).copied())
            .collect();
        if inputs.is_empty() {
            continue;
        }
        let exported = property_get(step.to, "exportFromGraph").unwrap_or(0) != 0;
        let is_result = plan.results.contains(&step.to);
        let temporary = !(exported || is_result);
        let output = match step.maker {
            Maker::Concatenation => concatenate_images(device, command_buffer, &inputs, temporary),
            Maker::Addition | Maker::Subtraction | Maker::Multiplication | Maker::Division => {
                if inputs.len() < 2 {
                    continue;
                }
                encode_binary_to_new(step.kernel, command_buffer, inputs[0], inputs[1], temporary)
            }
            Maker::Reshape => {
                let record = record_of(step.to);
                let width = whole(record, "first", 1).max(1);
                let height = whole(record, "second", 1).max(1);
                let channels = whole(record, "third", 1).max(1);
                let batch_size = images::surface(inputs[0]).map_or(1, |surface| surface.images);
                let descriptor = runtime::send(
                    runtime::class_named("MPSImageDescriptor"),
                    "imageDescriptorWithChannelFormat:width:height:featureChannels:numberOfImages:usage:",
                    &[3, width, height, channels, batch_size, 3],
                );
                let target = images::image_from_descriptor(device, descriptor, temporary);
                runtime::send(
                    step.kernel,
                    "encodeToCommandBuffer:sourceImage:destinationImage:",
                    &[command_buffer, inputs[0], target],
                );
                target
            }
            Maker::BilinearScale | Maker::LanczosScale => {
                let record = record_of(step.to);
                let Some(surface) = images::surface(inputs[0]) else {
                    continue;
                };
                let width = whole(record, "first", surface.width).max(1);
                let height = whole(record, "second", surface.height).max(1);
                let descriptor = runtime::send(
                    runtime::class_named("MPSImageDescriptor"),
                    "imageDescriptorWithChannelFormat:width:height:featureChannels:numberOfImages:usage:",
                    &[3, width, height, surface.channels, surface.images, 3],
                );
                let target = images::image_from_descriptor(device, descriptor, temporary);
                runtime::send(
                    step.kernel,
                    "encodeToCommandBuffer:sourceImage:destinationImage:",
                    &[command_buffer, inputs[0], target],
                );
                target
            }
            _ => encode_to_new(step.kernel, command_buffer, inputs[0], temporary),
        };
        images.insert(step.to, output);
        if exported && !is_result && intermediates != 0 && batch == 0 {
            runtime::send(intermediates, "addObject:", &[output]);
        }
    }
    let first = plan.results.first().and_then(|result| images.get(result)).copied();
    if plan.needed.first() == Some(&false) {
        return 0;
    }
    first.unwrap_or(0)
}

extern "C" fn encode(this: Id, _: Sel, command_buffer: Id, sources: Id) -> Id {
    run(this, command_buffer, &collections::array_items(sources), 0, 0)
}

extern "C" fn encode_all(
    this: Id,
    _: Sel,
    command_buffer: Id,
    sources: Id,
    _states: Id,
    intermediates: Id,
    _destination_states: Id,
) -> Id {
    run(
        this,
        command_buffer,
        &collections::array_items(sources),
        intermediates,
        0,
    )
}

fn run_batches(this: Id, command_buffer: Id, sources: Id, intermediates: Id) -> Id {
    // One batch for each source node, all of the same length.
    let batches: Vec<Vec<Id>> = collections::array_items(sources)
        .into_iter()
        .map(collections::array_items)
        .collect();
    let count = batches.iter().map(Vec::len).min().unwrap_or(0);
    let results: Vec<Id> = (0..count)
        .map(|index| {
            let sources: Vec<Id> = batches.iter().map(|batch| batch[index]).collect();
            run(this, command_buffer, &sources, intermediates, index)
        })
        .filter(|&result| result != 0)
        .collect();
    counted::autorelease(collections::array_from(&results))
}

extern "C" fn encode_batch(this: Id, _: Sel, command_buffer: Id, sources: Id, _states: Id) -> Id {
    run_batches(this, command_buffer, sources, 0)
}

extern "C" fn encode_batch_all(
    this: Id,
    _: Sel,
    command_buffer: Id,
    sources: Id,
    _states: Id,
    intermediates: Id,
    _destination_states: Id,
) -> Id {
    run_batches(this, command_buffer, sources, intermediates)
}

/// Encodes on a queue of its own, waits there for the result, then calls the handler on the main run loop.
extern "C" fn execute(this: Id, _: Sel, sources: Id, handler: usize) -> Id {
    let device = property_get(this, "device").unwrap_or(0) as Id;
    let queue = runtime::send(device, "newCommandQueue", &[]);
    let command_buffer = runtime::send(queue, "commandBuffer", &[]);
    let result = run(this, command_buffer, &collections::array_items(sources), 0, 0);
    runtime::send(command_buffer, "commit", &[]);
    runtime::send(command_buffer, "waitUntilCompleted", &[]);
    runtime::send(queue, "release", &[]);
    counted::retain(result);
    crate::apple::core_data::run_loop::later::call_block_later_releasing(handler, [result, 0, 0], vec![result]);
    result
}

fn handles(images: &[Id]) -> Id {
    let null = runtime::send(runtime::class_named("NSNull"), "null", &[]);
    let found: Vec<Id> = images
        .iter()
        .map(|&image| match property_get(image, "handle") {
            Some(handle) if handle != 0 => handle as Id,
            _ => null,
        })
        .collect();
    counted::autorelease(collections::array_from(&found))
}

extern "C" fn source_handles(this: Id, _: Sel) -> Id {
    handles(&PLANS.read(this, |plan| plan.sources.clone()).unwrap_or_default())
}

extern "C" fn intermediate_handles(this: Id, _: Sel) -> Id {
    let plan = PLANS.read(this, Plan::clone).unwrap_or_default();
    let exported: Vec<Id> = plan
        .steps
        .iter()
        .map(|step| step.to)
        .filter(|&image| property_get(image, "exportFromGraph").unwrap_or(0) != 0)
        .filter(|image| !plan.results.contains(image))
        .collect();
    handles(&exported)
}

extern "C" fn no_handles(_: Id, _: Sel) -> Id {
    counted::autorelease(collections::array_from(&[]))
}

extern "C" fn result_handle(this: Id, _: Sel) -> Id {
    let first = PLANS.read(this, |plan| plan.results.first().copied()).flatten();
    first.map_or(0, |image| property_get(image, "handle").unwrap_or(0) as Id)
}

/// Makes the kernels again, so they read their data sources anew.
extern "C" fn reload(this: Id, _: Sel) {
    let device = property_get(this, "device").unwrap_or(0) as Id;
    let mut steps = PLANS.read(this, |plan| plan.steps.clone()).unwrap_or_default();
    for step in &mut steps {
        if step.kernel != 0 {
            counted::release(step.kernel);
        }
        step.kernel = make_kernel(record_of(step.to), device);
    }
    PLANS.with(this, |plan| plan.steps = steps);
}
