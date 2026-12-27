//! The activation kernels and their descriptor.
//!
//! Used by `super` (`network_layers`), which registers the classes. Uses what `super` imports.
//!
//! Main parts: the functions below, in the order the parent names them.

use super::*;

pub(super) fn register_neurons() {
    let descriptor = kernel_class(
        "MPSNNNeuronDescriptor",
        "NSObject",
        &[
            ("neuronType", Whole(0)),
            ("a", Single(0.0)),
            ("b", Single(0.0)),
            ("c", Single(0.0)),
            ("data", Strong),
        ],
    );
    class_methods(
        descriptor,
        &[
            ("cnnNeuronDescriptorWithType:", describe_kind as usize),
            ("cnnNeuronDescriptorWithType:a:", describe_one as usize),
            ("cnnNeuronDescriptorWithType:a:b:", describe_two as usize),
            ("cnnNeuronDescriptorWithType:a:b:c:", describe_three as usize),
            ("cnnNeuronPReLUDescriptorWithData:noCopy:", describe_slopes as usize),
        ],
    );
    let neuron = kernel_class("MPSCNNNeuron", "MPSCNNKernel", &[]);
    methods(
        neuron,
        &[
            ("initWithDevice:neuronDescriptor:", init_from_descriptor as usize),
            ("neuronType", neuron_kind as usize),
            ("a", first_parameter as usize),
            ("b", second_parameter as usize),
            ("c", third_parameter as usize),
        ],
    );
    layer(neuron, activate);
    for (name, selector, function) in [
        ("MPSCNNNeuronLinear", "initWithDevice:a:b:", init_linear as usize),
        ("MPSCNNNeuronReLU", "initWithDevice:a:", init_rectified as usize),
        ("MPSCNNNeuronPReLU", "initWithDevice:a:count:", init_parametric as usize),
        ("MPSCNNNeuronSigmoid", "initWithDevice:", init_sigmoid as usize),
        (
            "MPSCNNNeuronHardSigmoid",
            "initWithDevice:a:b:",
            init_hard_sigmoid as usize,
        ),
        ("MPSCNNNeuronTanH", "initWithDevice:a:b:", init_hyperbolic as usize),
        ("MPSCNNNeuronAbsolute", "initWithDevice:", init_absolute as usize),
        ("MPSCNNNeuronSoftPlus", "initWithDevice:a:b:", init_soft_plus as usize),
        ("MPSCNNNeuronSoftSign", "initWithDevice:", init_soft_sign as usize),
        ("MPSCNNNeuronELU", "initWithDevice:a:", init_exponential_linear as usize),
        ("MPSCNNNeuronReLUN", "initWithDevice:a:b:", init_capped as usize),
        ("MPSCNNNeuronPower", "initWithDevice:a:b:c:", init_power as usize),
        (
            "MPSCNNNeuronExponential",
            "initWithDevice:a:b:c:",
            init_exponential as usize,
        ),
        (
            "MPSCNNNeuronLogarithm",
            "initWithDevice:a:b:c:",
            init_logarithm as usize,
        ),
    ] {
        methods(kernel_class(name, "MPSCNNNeuron", &[]), &[(selector, function)]);
    }
}

/// An `MPSNNNeuronDescriptor` of this type and these parameters.
pub(crate) fn describe_neuron(kind: usize, first_value: f32, second_value: f32, third_value: f32) -> Id {
    let object = runtime::alloc_instance(runtime::class_named("MPSNNNeuronDescriptor"));
    counted::track(object, |_| {});
    property_set(object, "neuronType", kind as u64);
    set_real(object, "a", first_value);
    set_real(object, "b", second_value);
    set_real(object, "c", third_value);
    counted::autorelease(object)
}

/// The parameters Apple's descriptors start with for a type.
pub(super) fn usual_parameters(kind: usize) -> [f32; 3] {
    match kind {
        neurons::LINEAR | neurons::HYPERBOLIC | neurons::SOFT_PLUS => [1.0, 1.0, 1.0],
        neurons::HARD_SIGMOID => [0.2, 0.5, 0.0],
        neurons::EXPONENTIAL_LINEAR => [1.0, 0.0, 0.0],
        neurons::CAPPED => [1.0, 1.0, 1.0],
        neurons::POWER => [1.0, 0.0, 1.0],
        neurons::EXPONENTIAL | neurons::LOGARITHM => [1.0, 0.0, -1.0],
        _ => [0.0; 3],
    }
}

pub(super) extern "C" fn describe_kind(_: Class, _: Sel, kind: usize) -> Id {
    let [first_value, second_value, third_value] = usual_parameters(kind);
    describe_neuron(kind, first_value, second_value, third_value)
}

pub(super) extern "C" fn describe_one(_: Class, _: Sel, kind: usize, first_value: f32) -> Id {
    let [_, second_value, third_value] = usual_parameters(kind);
    describe_neuron(kind, first_value, second_value, third_value)
}

pub(super) extern "C" fn describe_two(_: Class, _: Sel, kind: usize, first_value: f32, second_value: f32) -> Id {
    let [_, _, third_value] = usual_parameters(kind);
    describe_neuron(kind, first_value, second_value, third_value)
}

pub(super) extern "C" fn describe_three(
    _: Class,
    _: Sel,
    kind: usize,
    first_value: f32,
    second_value: f32,
    third_value: f32,
) -> Id {
    describe_neuron(kind, first_value, second_value, third_value)
}

pub(crate) extern "C" fn describe_slopes(_: Class, _: Sel, data: Id, _no_copy: u8) -> Id {
    let descriptor = describe_neuron(neurons::PARAMETRIC, 0.0, 0.0, 0.0);
    property_set_object(descriptor, "data", data);
    descriptor
}

/// Keeps an activation's type and parameters on `object`.
pub(crate) fn keep_neuron(object: Id, neuron: &Neuron) {
    property_set(object, "neuronType", neuron.kind as u64);
    set_real(object, "a", neuron.first_value);
    set_real(object, "b", neuron.second_value);
    set_real(object, "c", neuron.third_value);
    keep_numbers(object, "values", neuron.slopes.to_vec());
}

/// The activation a descriptor names.
pub(crate) fn neuron_of_descriptor(descriptor: Id) -> Neuron {
    let mut neuron = Neuron::new(
        whole(descriptor, "neuronType", neurons::NONE),
        real(descriptor, "a", 0.0),
        real(descriptor, "b", 0.0),
        real(descriptor, "c", 0.0),
    );
    let data = property_get(descriptor, "data").unwrap_or(0) as Id;
    if data != 0 {
        let bytes = crate::apple::core_data::data::bytes(data);
        neuron.slopes = Arc::new(
            bytes
                .chunks_exact(4)
                .map(|bytes| f32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
                .collect(),
        );
    }
    neuron
}

/// The activation kept on a kernel or node.
pub(crate) fn kept_neuron(object: Id) -> Neuron {
    let mut neuron = Neuron::new(
        whole(object, "neuronType", neurons::NONE),
        real(object, "a", 0.0),
        real(object, "b", 0.0),
        real(object, "c", 0.0),
    );
    neuron.slopes = numbers(object, "values");
    neuron
}

pub(super) fn set_up_neuron(this: Id, device: Id, neuron: &Neuron) -> Id {
    start(this, device);
    keep_neuron(this, neuron);
    this
}

pub(super) extern "C" fn init_from_descriptor(this: Id, _: Sel, device: Id, descriptor: Id) -> Id {
    set_up_neuron(this, device, &neuron_of_descriptor(descriptor))
}

pub(super) extern "C" fn neuron_kind(this: Id, _: Sel) -> i32 {
    whole(this, "neuronType", neurons::NONE) as i32
}

pub(super) extern "C" fn first_parameter(this: Id, _: Sel) -> f32 {
    real(this, "a", 0.0)
}

pub(super) extern "C" fn second_parameter(this: Id, _: Sel) -> f32 {
    real(this, "b", 0.0)
}

pub(super) extern "C" fn third_parameter(this: Id, _: Sel) -> f32 {
    real(this, "c", 0.0)
}

pub(super) fn init_neuron(
    this: Id,
    device: Id,
    kind: usize,
    first_value: f32,
    second_value: f32,
    third_value: f32,
) -> Id {
    set_up_neuron(this, device, &Neuron::new(kind, first_value, second_value, third_value))
}

pub(super) extern "C" fn init_linear(this: Id, _: Sel, device: Id, first_value: f32, second_value: f32) -> Id {
    init_neuron(this, device, neurons::LINEAR, first_value, second_value, 0.0)
}

pub(super) extern "C" fn init_rectified(this: Id, _: Sel, device: Id, first_value: f32) -> Id {
    init_neuron(this, device, neurons::RECTIFIED, first_value, 0.0, 0.0)
}

pub(super) extern "C" fn init_parametric(this: Id, _: Sel, device: Id, slopes: *const f32, count: usize) -> Id {
    let mut neuron = Neuron::new(neurons::PARAMETRIC, 0.0, 0.0, 0.0);
    neuron.slopes = Arc::new(super::super::kernel::floats_at(slopes, count));
    set_up_neuron(this, device, &neuron)
}

pub(super) extern "C" fn init_sigmoid(this: Id, _: Sel, device: Id) -> Id {
    init_neuron(this, device, neurons::SIGMOID, 0.0, 0.0, 0.0)
}

pub(super) extern "C" fn init_hard_sigmoid(this: Id, _: Sel, device: Id, first_value: f32, second_value: f32) -> Id {
    init_neuron(this, device, neurons::HARD_SIGMOID, first_value, second_value, 0.0)
}

pub(super) extern "C" fn init_hyperbolic(this: Id, _: Sel, device: Id, first_value: f32, second_value: f32) -> Id {
    init_neuron(this, device, neurons::HYPERBOLIC, first_value, second_value, 0.0)
}

pub(super) extern "C" fn init_absolute(this: Id, _: Sel, device: Id) -> Id {
    init_neuron(this, device, neurons::ABSOLUTE, 0.0, 0.0, 0.0)
}

pub(super) extern "C" fn init_soft_plus(this: Id, _: Sel, device: Id, first_value: f32, second_value: f32) -> Id {
    init_neuron(this, device, neurons::SOFT_PLUS, first_value, second_value, 0.0)
}

pub(super) extern "C" fn init_soft_sign(this: Id, _: Sel, device: Id) -> Id {
    init_neuron(this, device, neurons::SOFT_SIGN, 0.0, 0.0, 0.0)
}

pub(super) extern "C" fn init_exponential_linear(this: Id, _: Sel, device: Id, first_value: f32) -> Id {
    init_neuron(this, device, neurons::EXPONENTIAL_LINEAR, first_value, 0.0, 0.0)
}

pub(super) extern "C" fn init_capped(this: Id, _: Sel, device: Id, first_value: f32, second_value: f32) -> Id {
    init_neuron(this, device, neurons::CAPPED, first_value, second_value, 0.0)
}

pub(super) extern "C" fn init_power(
    this: Id,
    _: Sel,
    device: Id,
    first_value: f32,
    second_value: f32,
    third_value: f32,
) -> Id {
    init_neuron(this, device, neurons::POWER, first_value, second_value, third_value)
}

pub(super) extern "C" fn init_exponential(
    this: Id,
    _: Sel,
    device: Id,
    first_value: f32,
    second_value: f32,
    third_value: f32,
) -> Id {
    init_neuron(
        this,
        device,
        neurons::EXPONENTIAL,
        first_value,
        second_value,
        third_value,
    )
}

pub(super) extern "C" fn init_logarithm(
    this: Id,
    _: Sel,
    device: Id,
    first_value: f32,
    second_value: f32,
    third_value: f32,
) -> Id {
    init_neuron(this, device, neurons::LOGARITHM, first_value, second_value, third_value)
}

/// Applies `work` to each number of the source at its place.
pub(super) fn pointwise(work: impl Fn(f32, usize) -> f32 + Send + Sync + 'static) -> Operation {
    Arc::new(move |source, output, window| {
        output.fill(|image, x, y, pixel| {
            let (at_x, at_y) = window.corner(x, y);
            for (channel, value) in pixel.iter_mut().enumerate() {
                *value = work(source.sample(image, at_x, at_y, channel, window.edge), channel);
            }
        });
    })
}

pub(super) fn activate(kernel: Id) -> Operation {
    let neuron = kept_neuron(kernel);
    pointwise(move |value, channel| neuron.apply(value, channel))
}
