//! The normalization kernels.
//!
//! Used by `super` (`network_layers`), which registers the classes. Uses what `super` imports.
//!
//! Main parts: the functions below, in the order the parent names them.

use super::*;

pub(super) fn register_normalizations() {
    let spatial = kernel_class(
        "MPSCNNSpatialNormalization",
        "MPSCNNKernel",
        &[("alpha", Single(1.0)), ("beta", Single(5.0)), ("delta", Single(1.0))],
    );
    methods(
        spatial,
        &[("initWithDevice:kernelWidth:kernelHeight:", init_spatial as usize)],
    );
    layer(spatial, normalize_spatially);
    let across = kernel_class(
        "MPSCNNCrossChannelNormalization",
        "MPSCNNKernel",
        &[
            ("alpha", Single(1.0)),
            ("beta", Single(5.0)),
            ("delta", Single(1.0)),
            ("kernelSize", Whole(5)),
        ],
    );
    methods(across, &[("initWithDevice:kernelSize:", init_across as usize)]);
    layer(across, normalize_across);
    let contrast = kernel_class(
        "MPSCNNLocalContrastNormalization",
        "MPSCNNKernel",
        &[
            ("alpha", Single(0.0)),
            ("beta", Single(0.5)),
            ("delta", Single(1.0 / 1024.0)),
            ("p0", Single(1.0)),
            ("pm", Single(0.0)),
            ("ps", Single(1.0)),
        ],
    );
    methods(
        contrast,
        &[("initWithDevice:kernelWidth:kernelHeight:", init_contrast as usize)],
    );
    layer(contrast, normalize_contrast);
    for name in [
        "MPSCNNBatchNormalizationDataSource",
        "MPSCNNInstanceNormalizationDataSource",
        "MPSCNNGroupNormalizationDataSource",
    ] {
        register_empty_protocol(name);
    }
    for (name, operation) in [
        ("MPSCNNBatchNormalization", normalize_batch as fn(Id) -> Operation),
        ("MPSCNNInstanceNormalization", normalize_instance),
        ("MPSCNNGroupNormalization", normalize_group),
    ] {
        let class = kernel_class(
            name,
            "MPSCNNKernel",
            &[("dataSource", Strong), ("epsilon", Single(EPSILON))],
        );
        methods(
            class,
            &[
                ("initWithDevice:dataSource:", init_from_source as usize),
                (
                    "initWithDevice:dataSource:fusedNeuronDescriptor:",
                    init_from_source_fused as usize,
                ),
                ("reloadDataWithDataSource:", reload as usize),
                ("reloadGammaAndBetaFromDataSource", reload_kept as usize),
                ("reloadMeanAndVarianceFromDataSource", reload_kept as usize),
                ("reloadGammaAndBetaWithDataSource:", reload as usize),
            ],
        );
        layer(class, operation);
    }
}

pub(super) extern "C" fn init_spatial(this: Id, _: Sel, device: Id, width: usize, height: usize) -> Id {
    start(this, device);
    set_window(this, width, height, 1, 1);
    set_real(this, "alpha", 1.0);
    set_real(this, "beta", 5.0);
    set_real(this, "delta", 1.0);
    this
}

pub(super) extern "C" fn init_across(this: Id, _: Sel, device: Id, size: usize) -> Id {
    start(this, device);
    property_set(this, "kernelSize", size.max(1) as u64);
    set_real(this, "alpha", 1.0);
    set_real(this, "beta", 5.0);
    set_real(this, "delta", 1.0);
    this
}

pub(super) extern "C" fn init_contrast(this: Id, _: Sel, device: Id, width: usize, height: usize) -> Id {
    start(this, device);
    set_window(this, width, height, 1, 1);
    set_real(this, "alpha", 0.0);
    set_real(this, "beta", 0.5);
    set_real(this, "delta", 1.0 / 1024.0);
    set_real(this, "p0", 1.0);
    set_real(this, "pm", 0.0);
    set_real(this, "ps", 1.0);
    this
}

/// The numbers of one channel in the window around a source place.
pub(super) fn window_values(
    source: &Picture,
    image: usize,
    channel: usize,
    window: &Window,
    x: usize,
    y: usize,
) -> impl Iterator<Item = f32> + Clone {
    let (left, top) = window.corner(x, y);
    let width = window.width;
    let source_values: Vec<f32> = (0..window.width * window.height)
        .map(|index| {
            let at_x = left + (index % width) as isize;
            let at_y = top + (index / width) as isize;
            source.sample(image, at_x, at_y, channel, window.edge)
        })
        .collect();
    source_values.into_iter()
}

/// The place in the source that a destination pixel stands for.
pub(super) fn middle(window: &Window, x: usize, y: usize) -> (isize, isize) {
    (
        window.offset[0] + (x * window.stride[0]) as isize,
        window.offset[1] + (y * window.stride[1]) as isize,
    )
}

/// `x / (delta + alpha · mean of squares around)^beta`.
pub(super) fn normalize_spatially(kernel: Id) -> Operation {
    let [alpha, beta, delta] = [
        real(kernel, "alpha", 1.0),
        real(kernel, "beta", 5.0),
        real(kernel, "delta", 1.0),
    ];
    Arc::new(move |source, output, window| {
        output.fill(|image, x, y, pixel| {
            let (at_x, at_y) = middle(window, x, y);
            let count = (window.width * window.height) as f32;
            for (channel, value) in pixel.iter_mut().enumerate() {
                let squares: f32 = window_values(source, image, channel, window, x, y)
                    .map(|found| found * found)
                    .sum();
                let found = source.sample(image, at_x, at_y, channel, window.edge);
                *value = found / (delta + alpha * squares / count).powf(beta);
            }
        });
    })
}

/// The same with the squares taken over neighboring channels.
pub(super) fn normalize_across(kernel: Id) -> Operation {
    let [alpha, beta, delta] = [
        real(kernel, "alpha", 1.0),
        real(kernel, "beta", 5.0),
        real(kernel, "delta", 1.0),
    ];
    let size = whole(kernel, "kernelSize", 5).max(1);
    Arc::new(move |source, output, window| {
        output.fill(|image, x, y, pixel| {
            let (at_x, at_y) = middle(window, x, y);
            for (channel, value) in pixel.iter_mut().enumerate() {
                let first = channel.saturating_sub(size / 2);
                let past = (channel + size.div_ceil(2)).min(source.channels);
                let squares: f32 = (first..past)
                    .map(|near| source.sample(image, at_x, at_y, near, window.edge).powi(2))
                    .sum();
                let found = source.sample(image, at_x, at_y, channel, window.edge);
                *value = found / (delta + alpha * squares / size as f32).powf(beta);
            }
        });
    })
}

/// `pm + ps · (p0 · x − mean) / (delta + alpha · variance)^beta`, over the window around each pixel.
pub(super) fn normalize_contrast(kernel: Id) -> Operation {
    let [alpha, beta, delta, base, mean_offset, scale] = [
        real(kernel, "alpha", 0.0),
        real(kernel, "beta", 0.5),
        real(kernel, "delta", 1.0 / 1024.0),
        real(kernel, "p0", 1.0),
        real(kernel, "pm", 0.0),
        real(kernel, "ps", 1.0),
    ];
    Arc::new(move |source, output, window| {
        output.fill(|image, x, y, pixel| {
            let (at_x, at_y) = middle(window, x, y);
            let count = (window.width * window.height) as f32;
            for (channel, value) in pixel.iter_mut().enumerate() {
                let near = window_values(source, image, channel, window, x, y);
                let mean: f32 = near.clone().sum::<f32>() / count;
                let variance: f32 = near.map(|found| (found - mean).powi(2)).sum::<f32>() / count;
                let found = source.sample(image, at_x, at_y, channel, window.edge);
                let divisor = (delta + alpha * variance).powf(beta);
                *value = mean_offset + scale * (base * found - mean) / divisor;
            }
        });
    })
}

/// The floats a data source answers with for `message`, if it has them.
pub(super) fn from_source(source: Id, message: &str, count: usize) -> Vec<f32> {
    if !runtime::responds(source, message) {
        return Vec::new();
    }
    let pointer = runtime::send(source, message, &[]) as *const f32;
    super::super::kernel::floats_at(pointer, count)
}

/// Loads mean, variance, gamma and beta from the data source, and its epsilon.
pub(super) fn load(this: Id, source: Id) {
    if source == 0 {
        return;
    }
    if runtime::responds(source, "load") {
        runtime::send(source, "load", &[]);
    }
    let channels = if runtime::responds(source, "numberOfFeatureChannels") {
        runtime::send(source, "numberOfFeatureChannels", &[])
    } else {
        0
    };
    for (key, message) in [
        ("mean", "mean"),
        ("variance", "variance"),
        ("gamma", "gamma"),
        ("bias", "beta"),
    ] {
        keep_numbers(this, key, from_source(source, message, channels));
    }
    if runtime::responds(source, "epsilon") {
        let implementation = runtime::imp_for(runtime::lock().class_of(source), runtime::sel("epsilon"));
        if let Some(implementation) = implementation {
            // SAFETY: `epsilon` takes the object and the selector and answers a float.
            let call: extern "C" fn(Id, Sel) -> f32 = unsafe { std::mem::transmute(implementation) };
            set_real(this, "epsilon", call(source, runtime::sel("epsilon")));
        }
    }
    if runtime::responds(source, "numberOfGroups") {
        property_set(this, "groups", runtime::send(source, "numberOfGroups", &[]) as u64);
    }
    if runtime::responds(source, "purge") {
        runtime::send(source, "purge", &[]);
    }
}

pub(crate) extern "C" fn init_from_source(this: Id, _: Sel, device: Id, source: Id) -> Id {
    start(this, device);
    set_real(this, "epsilon", EPSILON);
    property_set_object(this, "dataSource", source);
    load(this, source);
    this
}

pub(super) extern "C" fn init_from_source_fused(this: Id, selector: Sel, device: Id, source: Id, neuron: Id) -> Id {
    init_from_source(this, selector, device, source);
    if neuron != 0 {
        keep_neuron(this, &neuron_of_descriptor(neuron));
    }
    this
}

pub(super) extern "C" fn reload(this: Id, _: Sel, source: Id) {
    property_set_object(this, "dataSource", source);
    load(this, source);
}

pub(super) extern "C" fn reload_kept(this: Id, _: Sel) {
    load(this, property_get(this, "dataSource").unwrap_or(0) as Id);
}

/// What the normalizations by data source share.
#[derive(Clone)]
pub(super) struct Scales {
    pub(super) gamma: Arc<Vec<f32>>,
    pub(super) beta: Arc<Vec<f32>>,
    pub(super) epsilon: f32,
    pub(super) neuron: Neuron,
}

impl Scales {
    pub(super) fn of(kernel: Id) -> Scales {
        Scales {
            gamma: numbers(kernel, "gamma"),
            beta: numbers(kernel, "bias"),
            epsilon: real(kernel, "epsilon", EPSILON),
            neuron: kept_neuron(kernel),
        }
    }

    pub(super) fn finish(&self, value: f32, mean: f32, variance: f32, channel: usize) -> f32 {
        let gamma = self.gamma.get(channel).copied().unwrap_or(1.0);
        let beta = self.beta.get(channel).copied().unwrap_or(0.0);
        let scaled = (value - mean) / (variance + self.epsilon).sqrt();
        self.neuron.apply(gamma * scaled + beta, channel)
    }
}

/// By the mean and variance the data source holds.
pub(super) fn normalize_batch(kernel: Id) -> Operation {
    let scales = Scales::of(kernel);
    let mean = numbers(kernel, "mean");
    let variance = numbers(kernel, "variance");
    pointwise(move |value, channel| {
        let mean = mean.get(channel).copied().unwrap_or(0.0);
        let variance = variance.get(channel).copied().unwrap_or(1.0);
        scales.finish(value, mean, variance, channel)
    })
}

pub(super) fn mean_and_variance(values: impl Iterator<Item = f32> + Clone) -> (f32, f32) {
    let count = values.clone().count().max(1) as f32;
    let mean = values.clone().sum::<f32>() / count;
    let variance = values.map(|value| (value - mean).powi(2)).sum::<f32>() / count;
    (mean, variance)
}

/// By each image's own mean and variance of each group of channels.
pub(super) fn normalize_by_groups(scales: Scales, groups: usize) -> Operation {
    Arc::new(move |source, output, _| {
        let channels = source.channels.max(1);
        // `groups` of 0 means a group for every channel.
        let groups = if groups == 0 { channels } else { groups.min(channels) };
        let width = channels.div_ceil(groups);
        for image in 0..output.images {
            let pixels = source.width * source.height;
            let first = image.min(source.images - 1) * pixels * channels;
            let numbers = &source.values[first..first + pixels * channels];
            for group in 0..groups {
                let range = group * width..((group + 1) * width).min(channels);
                let members = numbers
                    .iter()
                    .enumerate()
                    .filter(|(index, _)| range.contains(&(index % channels)))
                    .map(|(_, &value)| value);
                let (mean, variance) = mean_and_variance(members);
                for channel in range {
                    for y in 0..output.height.min(source.height) {
                        for x in 0..output.width.min(source.width) {
                            let value = source.get(image.min(source.images - 1), x, y, channel);
                            let done = scales.finish(value, mean, variance, channel);
                            if channel < output.channels {
                                output.set(image, x, y, channel, done);
                            }
                        }
                    }
                }
            }
        }
    })
}

pub(super) fn normalize_instance(kernel: Id) -> Operation {
    normalize_by_groups(Scales::of(kernel), 0)
}

pub(super) fn normalize_group(kernel: Id) -> Operation {
    normalize_by_groups(Scales::of(kernel), whole(kernel, "groups", 1).max(1))
}
