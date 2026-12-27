//! `MPSImageHistogram`, its equalization and specification, which turn counted colors into new ones.
//!
//! Used by `super::register`. Uses `super::{kernel, picture, states, texels}`.
//!
//! A histogram buffer holds, channel after channel, one 32-bit count for each entry. An equalization or
//! specification kernel reads such buffers when told to make its transform, and then applies it like any
//! other unary image kernel.
//!
//! Main parts, in order: `MPSImageHistogramInfo`, the classes, counting, and the two transforms.

#![allow(improper_ctypes_definitions)]

use std::sync::{Arc, Mutex, PoisonError};

use super::kernel::{also_carry, kernel_class, set_maker, start, whole, Filter, Maker};
use super::picture::{Picture, Surface};
use super::states;
use super::texels::Layout;
use crate::apple::graphics::metal::{self, MetalRegion};
use crate::apple::shared::object::methods;
use crate::apple::shared::per_object::PerObject;
use crate::apple::shared::properties::property_set;
use crate::apple_objects::runtime::{self, Id, Sel};

const COUNT_BYTES: usize = 4;
const COLOR_CHANNELS: usize = 3;

/// `MPSImageHistogramInfo`.
#[repr(C)]
#[derive(Clone, Copy)]
pub(super) struct Info {
    entries: usize,
    for_alpha: u8,
    padding: [u8; 7],
    least: [f32; 4],
    most: [f32; 4],
}

impl Default for Info {
    fn default() -> Self {
        Info {
            entries: 256,
            for_alpha: 0,
            padding: [0; 7],
            least: [0.0; 4],
            most: [1.0; 4],
        }
    }
}

impl Info {
    fn bin(&self, channel: usize, value: f32) -> usize {
        let span = self.most[channel] - self.least[channel];
        let along = if span > 0.0 {
            (value - self.least[channel]) / span
        } else {
            0.0
        };
        ((along * self.entries as f32).floor().max(0.0) as usize).min(self.entries.saturating_sub(1))
    }

    /// The value an entry stands for.
    fn value(&self, channel: usize, entry: usize) -> f32 {
        let along = entry as f32 / self.entries.saturating_sub(1).max(1) as f32;
        self.least[channel] + along * (self.most[channel] - self.least[channel])
    }
}

/// The new value of each entry, for each channel; empty until the transform has been made.
type Transform = Arc<Mutex<Vec<Vec<f32>>>>;

#[derive(Default, Clone)]
struct State {
    info: Info,
    clip: Option<MetalRegion>,
    transform: Transform,
}

static STATES: PerObject<State> = PerObject::new();

fn state(kernel: Id) -> State {
    STATES.read(kernel, Clone::clone).unwrap_or_default()
}

pub(super) fn register() {
    for name in ["MPSImageHistogram", "MPSImageNormalizedHistogram"] {
        let class = kernel_class(name, "MPSKernel", &[]);
        methods(
            class,
            &[
                ("initWithDevice:histogramInfo:", init as usize),
                ("histogramSizeForSourceFormat:", size_for as usize),
                (
                    "encodeToCommandBuffer:sourceTexture:histogram:histogramOffset:",
                    if name == "MPSImageHistogram" {
                        count_colors as usize
                    } else {
                        count_normalized as usize
                    },
                ),
                ("histogramInfo", info_of as usize),
                ("clipRectSource", clip as usize),
                ("setClipRectSource:", set_clip as usize),
                ("zeroHistogram", zero as usize),
                ("setZeroHistogram:", set_zero as usize),
                ("minPixelThresholdValue", least_counted as usize),
                ("setMinPixelThresholdValue:", set_least_counted as usize),
            ],
        );
    }
    for (name, maker) in [
        ("MPSImageHistogramEqualization", apply as Maker),
        ("MPSImageHistogramSpecification", apply as Maker),
    ] {
        let class = kernel_class(name, "MPSUnaryImageKernel", &[]);
        methods(
            class,
            &[
                ("initWithDevice:histogramInfo:", init as usize),
                ("histogramInfo", info_of as usize),
            ],
        );
        set_maker(class, maker);
    }
    methods(
        runtime::class_named("MPSImageHistogramEqualization"),
        &[(
            "encodeTransformToCommandBuffer:sourceTexture:histogram:histogramOffset:",
            equalize as usize,
        )],
    );
    methods(
        runtime::class_named("MPSImageHistogramSpecification"),
        &[(
            "encodeTransformToCommandBuffer:sourceTexture:sourceHistogram:sourceHistogramOffset:desiredHistogram:desiredHistogramOffset:",
            specify as usize,
        )],
    );
    also_carry(|from, to| STATES.carry(from, to));
    runtime::on_object_finished(|object| {
        STATES.forget(object);
    });
}

extern "C" fn init(this: Id, _: Sel, device: Id, info: *const Info) -> Id {
    start(this, device);
    if !info.is_null() {
        // SAFETY: the game's description of its histogram.
        let info = unsafe { *info };
        STATES.with(this, |state| state.info = info);
    }
    property_set(this, "zeroHistogram", 1);
    this
}

extern "C" fn info_of(this: Id, _: Sel) -> Info {
    state(this).info
}

extern "C" fn clip(this: Id, _: Sel) -> MetalRegion {
    state(this).clip.unwrap_or_default()
}

extern "C" fn set_clip(this: Id, _: Sel, region: MetalRegion) {
    STATES.with(this, |state| state.clip = Some(region));
}

extern "C" fn zero(this: Id, _: Sel) -> bool {
    whole(this, "zeroHistogram", 1) != 0
}

extern "C" fn set_zero(this: Id, _: Sel, zero: u8) {
    property_set(this, "zeroHistogram", u64::from(zero != 0));
}

/// Kept as four floats' bits in two words.
extern "C" fn set_least_counted(this: Id, _: Sel, value: std::arch::aarch64::float32x4_t) {
    let numbers = crate::apple::graphics::model_io::from_float4(value);
    super::kernel::keep_numbers(this, "values", numbers.to_vec());
}

extern "C" fn least_counted(this: Id, _: Sel) -> std::arch::aarch64::float32x4_t {
    let kept = super::kernel::numbers(this, "values");
    let mut values = [f32::NEG_INFINITY; 4];
    for (value, &found) in values.iter_mut().zip(kept.iter()) {
        *value = found;
    }
    crate::apple::graphics::model_io::to_float4(values)
}

fn channels_of(format: usize, for_alpha: bool) -> usize {
    let present = match Layout::of(format) {
        Some(Layout::Plain(_, count)) => count,
        Some(Layout::Alpha) => 1,
        _ => 4,
    };
    if for_alpha {
        present
    } else {
        present.min(COLOR_CHANNELS)
    }
}

extern "C" fn size_for(this: Id, _: Sel, format: usize) -> usize {
    let info = state(this).info;
    info.entries * channels_of(format, info.for_alpha != 0) * COUNT_BYTES
}

fn counts_of(picture: &Picture, info: &Info, clip: Option<MetalRegion>, channels: usize, least: &[f32]) -> Vec<u32> {
    let mut counts = vec![0u32; info.entries * channels];
    let (left, top, width, height) = match clip {
        Some(region) => (region.origin.x, region.origin.y, region.size.width, region.size.height),
        None => (0, 0, picture.width, picture.height),
    };
    for y in top..top.saturating_add(height).min(picture.height) {
        for x in left..left.saturating_add(width).min(picture.width) {
            for channel in 0..channels.min(picture.channels) {
                let value = picture.get(0, x, y, channel);
                if value >= least.get(channel).copied().unwrap_or(f32::NEG_INFINITY) {
                    counts[channel * info.entries + info.bin(channel, value)] += 1;
                }
            }
        }
    }
    counts
}

fn count(this: Id, command_buffer: Id, source: Id, histogram: Id, offset: usize, normalized: bool) {
    let state = state(this);
    let zero = whole(this, "zeroHistogram", 1) != 0;
    let least = super::kernel::numbers(this, "values");
    states::record(command_buffer, &[], &[histogram], &[source], move || {
        let Some(surface) = Surface::of_texture(source) else {
            return;
        };
        let picture = surface.read();
        let mut info = state.info;
        if normalized {
            // Counted over the range the image itself spans.
            for channel in 0..4 {
                let values = picture.values.iter().skip(channel).step_by(picture.channels.max(1));
                info.least[channel] = values.clone().copied().fold(f32::INFINITY, f32::min);
                info.most[channel] = values.copied().fold(f32::NEG_INFINITY, f32::max);
            }
        }
        let channels = channels_of(surface.format, info.for_alpha != 0);
        let mut counts = counts_of(&picture, &info, state.clip, channels, &least);
        if !zero {
            let mut bytes = vec![0u8; counts.len() * COUNT_BYTES];
            metal::read_buffer_bytes(histogram, offset, &mut bytes);
            for (count, old) in counts.iter_mut().zip(bytes.chunks_exact(COUNT_BYTES)) {
                *count += u32::from_le_bytes([old[0], old[1], old[2], old[3]]);
            }
        }
        let bytes: Vec<u8> = counts.iter().flat_map(|count| count.to_le_bytes()).collect();
        metal::write_buffer_bytes(histogram, offset, &bytes);
    });
}

extern "C" fn count_colors(this: Id, _: Sel, command_buffer: Id, source: Id, histogram: Id, offset: usize) {
    count(this, command_buffer, source, histogram, offset, false);
}

extern "C" fn count_normalized(this: Id, _: Sel, command_buffer: Id, source: Id, histogram: Id, offset: usize) {
    count(this, command_buffer, source, histogram, offset, true);
}

/// Each channel's running share of all counted pixels, entry by entry.
fn shares(buffer: Id, offset: usize, entries: usize, channel: usize) -> Vec<f64> {
    let mut bytes = vec![0u8; entries * COUNT_BYTES];
    metal::read_buffer_bytes(buffer, offset + channel * entries * COUNT_BYTES, &mut bytes);
    let mut running = 0.0;
    let mut sums: Vec<f64> = bytes
        .chunks_exact(COUNT_BYTES)
        .map(|count| {
            running += f64::from(u32::from_le_bytes([count[0], count[1], count[2], count[3]]));
            running
        })
        .collect();
    if running > 0.0 {
        sums.iter_mut().for_each(|sum| *sum /= running);
    }
    sums
}

extern "C" fn equalize(this: Id, _: Sel, command_buffer: Id, source: Id, histogram: Id, offset: usize) {
    let state = state(this);
    states::record(command_buffer, &[histogram], &[], &[source], move || {
        let format = Surface::of_texture(source).map_or(70, |surface| surface.format);
        let info = state.info;
        let table: Vec<Vec<f32>> = (0..channels_of(format, info.for_alpha != 0))
            .map(|channel| {
                let span = info.most[channel] - info.least[channel];
                shares(histogram, offset, info.entries, channel)
                    .into_iter()
                    .map(|share| info.least[channel] + share as f32 * span)
                    .collect()
            })
            .collect();
        *state.transform.lock().unwrap_or_else(PoisonError::into_inner) = table;
    });
}

#[allow(clippy::too_many_arguments)]
extern "C" fn specify(
    this: Id,
    _: Sel,
    command_buffer: Id,
    source: Id,
    found: Id,
    found_offset: usize,
    wanted: Id,
    wanted_offset: usize,
) {
    let state = state(this);
    states::record(command_buffer, &[found, wanted], &[], &[source], move || {
        let format = Surface::of_texture(source).map_or(70, |surface| surface.format);
        let info = state.info;
        let table: Vec<Vec<f32>> = (0..channels_of(format, info.for_alpha != 0))
            .map(|channel| {
                let target = shares(wanted, wanted_offset, info.entries, channel);
                shares(found, found_offset, info.entries, channel)
                    .into_iter()
                    .map(|share| {
                        // The first wanted entry that covers as large a share.
                        let entry = target.partition_point(|&other| other < share - 1e-9);
                        info.value(channel, entry.min(info.entries.saturating_sub(1)))
                    })
                    .collect()
            })
            .collect();
        *state.transform.lock().unwrap_or_else(PoisonError::into_inner) = table;
    });
}

/// Gives each channel the value its transform has for it; channels without one stay.
fn apply(kernel: Id) -> Filter {
    let state = state(kernel);
    Box::new(move |sources, output, frame| {
        let table = state.transform.lock().unwrap_or_else(PoisonError::into_inner).clone();
        let (source, offset, edge) = (&sources[0], frame.offset[0], frame.edge[0]);
        output.fill(|image, x, y, pixel| {
            for (channel, value) in pixel.iter_mut().enumerate() {
                let at_x = x as isize + offset[0];
                let at_y = y as isize + offset[1];
                let found = source.sample(image, at_x, at_y, channel, edge);
                *value = table
                    .get(channel)
                    .and_then(|entries| entries.get(state.info.bin(channel, found)))
                    .copied()
                    .unwrap_or(found);
            }
        });
    })
}
