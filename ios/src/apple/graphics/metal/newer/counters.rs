//! Metal's counters: the one set this device has (timestamps), sample buffers and the calls that sample.
//!
//! Used by `super::register` and `super::super::commands` (render passes). Uses `super::encoders`,
//! `commands`, the encoders, `shared`, `core_data` and `apple_objects::runtime`.
//!
//! Main parts, in order: `register`, the sample buffer table, taking samples, the device's methods,
//! the sample buffer's methods, and the encoders' methods.

use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard, PoisonError};

use super::super::{
    alloc_tracked, blit_encoder, commands, compute_encoder, define_metal_class, render_encoder, write_error, MetalRange,
};
use super::{nanoseconds_now, settings::DONT_SAMPLE};
use crate::apple::core_data::{collections, data, string};
use crate::apple::shared::object::methods;
use crate::apple::shared::{counted, properties};
use crate::apple_objects::runtime::{self, Id, Sel};

const ERROR_DOMAIN: &str = "MTLCounterSampleBufferErrorDomain";
/// `MTLCounterSampleBufferErrorInvalid`.
const ERROR_INVALID: isize = 1;
/// The most samples one buffer holds.
const MOST_SAMPLES: usize = 32 * 1024;
const SAMPLE_BYTES: usize = 8;
/// `MTLCounterDontSample` as a sample buffer's `resolveCounterRange:` leaves an unset place.
const NEVER_SAMPLED: u64 = u64::MAX;

static SAMPLES: Mutex<Option<HashMap<Id, Vec<u64>>>> = Mutex::new(None);

fn samples() -> MutexGuard<'static, Option<HashMap<Id, Vec<u64>>>> {
    SAMPLES.lock().unwrap_or_else(PoisonError::into_inner)
}

pub(super) fn register() {
    define_metal_class("MTLCounter", "NSObject", &["MTLCounter"]);
    define_metal_class("MTLCounterSet", "NSObject", &["MTLCounterSet"]);
    methods(runtime::class_named("MTLCounter"), &[("name", name_of as usize)]);
    methods(
        runtime::class_named("MTLCounterSet"),
        &[("name", name_of as usize), ("counters", counters_of as usize)],
    );
    let buffer = define_metal_class("MTLCounterSampleBuffer", "NSObject", &["MTLCounterSampleBuffer"]);
    methods(
        buffer,
        &[
            ("device", buffer_device as usize),
            ("label", name_of as usize),
            ("sampleCount", sample_count as usize),
            ("resolveCounterRange:", resolve as usize),
        ],
    );
    methods(
        runtime::class_named("MTLDevice"),
        &[
            ("counterSets", counter_sets as usize),
            ("supportsCounterSampling:", supports_sampling as usize),
            ("newCounterSampleBufferWithDescriptor:error:", new_buffer as usize),
            ("sampleTimestamps:gpuTimestamp:", sample_timestamps as usize),
        ],
    );
    for (class, function) in [
        ("MTLRenderCommandEncoder", render_sample as usize),
        ("MTLComputeCommandEncoder", compute_sample as usize),
        ("MTLBlitCommandEncoder", blit_sample as usize),
    ] {
        methods(
            runtime::class_named(class),
            &[("sampleCountersInBuffer:atSampleIndex:withBarrier:", function)],
        );
    }
    methods(
        runtime::class_named("MTLBlitCommandEncoder"),
        &[(
            "resolveCounters:inRange:destinationBuffer:destinationOffset:",
            blit_resolve as usize,
        )],
    );
}

/// Writes the time into a sample once the buffer's commands have run; `at_end` takes the time they ended.
pub(in crate::apple::graphics::metal) fn sample_later(
    command_buffer: Id,
    sample_buffer: Id,
    index: isize,
    at_end: bool,
) {
    let Ok(index) = usize::try_from(index) else { return };
    if sample_buffer == 0 || command_buffer == 0 || index as isize == DONT_SAMPLE {
        return;
    }
    counted::retain(sample_buffer);
    commands::add_after_run(
        command_buffer,
        Box::new(move |started, ended| {
            write_sample(sample_buffer, index, if at_end { ended } else { started });
            counted::release(sample_buffer);
        }),
    );
}

pub(in crate::apple::graphics::metal) fn write_sample(sample_buffer: Id, index: usize, value: u64) {
    if let Some(place) = samples()
        .as_mut()
        .and_then(|all| all.get_mut(&sample_buffer))
        .and_then(|list| list.get_mut(index))
    {
        *place = value;
    }
}

/// Samples named by a pass descriptor's attachments, with each attachment's index keys.
pub(super) fn note_pass_samples(command_buffer: Id, descriptor: Id, keys: &[(&'static str, bool)]) {
    if descriptor == 0 {
        return;
    }
    let list = properties::property_get(descriptor, "sampleBufferAttachments").unwrap_or(0) as Id;
    if list == 0 {
        return;
    }
    for place in 0..4 {
        let attachment = super::super::descriptor_parts::array_slot_existing(list, place);
        if attachment == 0 {
            continue;
        }
        let sample_buffer = properties::property_get(attachment, "sampleBuffer").unwrap_or(0) as Id;
        for &(key, at_end) in keys {
            let index = properties::property_get(attachment, key).map_or(DONT_SAMPLE, |value| value as isize);
            sample_later(command_buffer, sample_buffer, index, at_end);
        }
    }
}

/// The samples a render pass descriptor asks for.
pub(in crate::apple::graphics::metal) fn note_render_samples(command_buffer: Id, descriptor: Id) {
    note_pass_samples(
        command_buffer,
        descriptor,
        &[
            ("startOfVertexSampleIndex", false),
            ("endOfVertexSampleIndex", true),
            ("startOfFragmentSampleIndex", false),
            ("endOfFragmentSampleIndex", true),
        ],
    );
}

// ----- The device -----

extern "C" fn name_of(this: Id, _: Sel) -> Id {
    properties::property_get(this, "name").unwrap_or(0) as Id
}

extern "C" fn counters_of(this: Id, _: Sel) -> Id {
    properties::property_get(this, "counters").unwrap_or(0) as Id
}

fn named(class: &str, name: &str) -> Id {
    let object = alloc_tracked(class);
    let text = string::make(name);
    properties::property_set_object(object, "name", text);
    counted::release(text);
    object
}

extern "C" fn counter_sets(_: Id, _: Sel) -> Id {
    let set = named("MTLCounterSet", "timestamp");
    let counter = named("MTLCounter", "timestamp");
    let counters = collections::array_from(&[counter]);
    properties::property_set_object(set, "counters", counters);
    counted::release(counters);
    counted::release(counter);
    let list = collections::array_autoreleased(&[set]);
    counted::release(set);
    list
}

/// Every sampling point (stage, draw, dispatch, tile and blit) can be asked for.
extern "C" fn supports_sampling(_: Id, _: Sel, point: usize) -> bool {
    point <= 4
}

/// Gives a new object `count` places for samples, forgotten when it ends.
pub(in crate::apple::graphics::metal) fn keep_samples(object: Id, count: usize) {
    samples()
        .get_or_insert_with(HashMap::new)
        .insert(object, vec![NEVER_SAMPLED; count.min(MOST_SAMPLES)]);
    counted::track(object, |dead| {
        if let Some(all) = samples().as_mut() {
            all.remove(&dead);
        }
    });
}

extern "C" fn new_buffer(this: Id, _: Sel, descriptor: Id, out_error: *mut Id) -> Id {
    let count = properties::property_get(descriptor, "sampleCount").unwrap_or(0) as usize;
    if count == 0 || count > MOST_SAMPLES {
        write_error(
            out_error,
            ERROR_DOMAIN,
            ERROR_INVALID,
            "The sample count is out of range",
        );
        return 0;
    }
    let object = runtime::alloc_instance(runtime::class_named("MTLCounterSampleBuffer"));
    keep_samples(object, count);
    properties::property_set_object(object, "device", this);
    let label = properties::property_get(descriptor, "label").unwrap_or(0) as Id;
    properties::property_set_object(object, "name", label);
    object
}

/// The processor's and the chip's clocks are the same one here.
extern "C" fn sample_timestamps(_: Id, _: Sel, processor: *mut u64, chip: *mut u64) {
    let now = nanoseconds_now();
    for place in [processor, chip] {
        if !place.is_null() {
            // SAFETY: the game gives two places for the two clocks.
            unsafe { *place = now };
        }
    }
}

// ----- The sample buffer -----

extern "C" fn buffer_device(this: Id, _: Sel) -> Id {
    properties::property_get(this, "device").unwrap_or(0) as Id
}

extern "C" fn sample_count(this: Id, _: Sel) -> usize {
    samples().as_ref().and_then(|all| all.get(&this)).map_or(0, Vec::len)
}

/// The samples of a range, as bytes of `MTLCounterResultTimestamp`.
pub(in crate::apple::graphics::metal) fn sample_bytes(sample_buffer: Id, range: MetalRange) -> Option<Vec<u8>> {
    let all = samples();
    let list = all.as_ref()?.get(&sample_buffer)?;
    let end = range.location.checked_add(range.length)?;
    let slice = list.get(range.location..end)?;
    Some(slice.iter().flat_map(|value| value.to_le_bytes()).collect())
}

extern "C" fn resolve(this: Id, _: Sel, range: MetalRange) -> Id {
    sample_bytes(this, range).map_or(0, |bytes| counted::autorelease(data::make(&bytes)))
}

// ----- Encoders -----

extern "C" fn render_sample(this: Id, _: Sel, sample_buffer: Id, index: usize, _barrier: u8) {
    let command_buffer = render_encoder::command_buffer_of(this);
    sample_later(command_buffer, sample_buffer, index as isize, false);
}

extern "C" fn compute_sample(this: Id, _: Sel, sample_buffer: Id, index: usize, _barrier: u8) {
    let command_buffer = compute_encoder::command_buffer_of(this);
    sample_later(command_buffer, sample_buffer, index as isize, false);
}

extern "C" fn blit_sample(this: Id, _: Sel, sample_buffer: Id, index: usize, _barrier: u8) {
    let command_buffer = blit_encoder::command_buffer_of(this);
    sample_later(command_buffer, sample_buffer, index as isize, false);
}

/// Copies samples into a buffer once the earlier commands have run.
extern "C" fn blit_resolve(this: Id, _: Sel, sample_buffer: Id, range: MetalRange, destination: Id, offset: usize) {
    let command_buffer = blit_encoder::command_buffer_of(this);
    if sample_buffer == 0 || destination == 0 || command_buffer == 0 {
        return;
    }
    counted::retain(sample_buffer);
    counted::retain(destination);
    commands::add_after_run(
        command_buffer,
        Box::new(move |_, _| {
            if let (Some(bytes), Some((address, length))) = (
                sample_bytes(sample_buffer, range),
                super::super::buffers::buffer_memory(destination),
            ) {
                let room = length.saturating_sub(offset).min(range.length * SAMPLE_BYTES);
                // SAFETY: `room` bytes from `offset` lie inside the buffer.
                unsafe {
                    std::ptr::copy_nonoverlapping(bytes.as_ptr(), (address as *mut u8).add(offset), room);
                }
                super::super::buffers::sync_buffer_to_gpu(destination);
            }
            counted::release(sample_buffer);
            counted::release(destination);
        }),
    );
}
