//! PHASE sound event node definitions and push/pull stream nodes.
//!
//! Used by `super::{event_tree, register, sound_events}` to construct sampler, container,
//! blend, switch, random, and push/pull stream node trees and queue PCM buffers for stream playback.
//!
//! Uses `super::{assets, branches, streams}`, `super::meta_and_groups::ensure_identifier`, `crate::apple::audio::engine::buffers`,
//! `crate::apple::core_data::{collections, string}`, `crate::apple::shared::{counted, done_blocks,
//! handler_blocks, object, properties}`, and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: the push queue table, `register`, and sound event node and stream node
//! Objective-C methods.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use super::assets::to_stereo;
use super::branches::{track_branches, with_branches, Range};
use super::meta_and_groups::ensure_identifier;
use super::streams::{Manner, PushQueue};
use crate::apple::audio::engine::buffers::samples_of;
use crate::apple::core_data::{collections, string};
use crate::apple::shared::counted;
use crate::apple::shared::done_blocks::{self, DoneBlock};
use crate::apple::shared::handler_blocks;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{define_property, property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

const OBJECT_INSTANCE_SIZE: usize = 8;

/// `PHASEPushStreamBufferOptions`.
const PUSH_LOOPS: usize = 1 << 1;
const PUSH_INTERRUPTS: usize = 1 << 2;
const PUSH_INTERRUPTS_AT_LOOP: usize = 1 << 3;

static PUSH_QUEUES: Mutex<Option<HashMap<Id, Arc<PushQueue>>>> = Mutex::new(None);

/// Registers PHASE sound event node definition and push/pull stream node classes.
pub(super) fn register() {
    register_sound_event_nodes();
    register_stream_nodes();
}

/// Connects a `PHASEPushStreamNode` to the queue its event plays from.
pub(super) fn keep_push_queue(node: Id, queue: Arc<PushQueue>) {
    PUSH_QUEUES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_or_insert_with(HashMap::new)
        .insert(node, queue);
}

pub(super) fn forget_push_queue(node: Id) -> Option<Arc<PushQueue>> {
    PUSH_QUEUES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_mut()?
        .remove(&node)
}

fn register_sound_event_nodes() {
    let node_def = define_class("PHASESoundEventNodeDefinition", "PHASEDefinition", OBJECT_INSTANCE_SIZE);
    methods(node_def, &[("children", node_children as usize)]);

    let generator = define_class(
        "PHASEGeneratorNodeDefinition",
        "PHASESoundEventNodeDefinition",
        OBJECT_INSTANCE_SIZE,
    );
    methods(
        generator,
        &[
            ("setCalibrationMode:level:", generator_set_calibration as usize),
            ("calibrationMode", generator_calibration_mode as usize),
            ("level", generator_level as usize),
            ("rate", generator_rate as usize),
            ("setRate:", generator_set_rate as usize),
            ("group", generator_group as usize),
            ("setGroup:", generator_set_group as usize),
            ("gainMetaParameterDefinition", generator_gain_meta as usize),
            ("setGainMetaParameterDefinition:", generator_set_gain_meta as usize),
            ("rateMetaParameterDefinition", generator_rate_meta as usize),
            ("setRateMetaParameterDefinition:", generator_set_rate_meta as usize),
            ("mixerDefinition", generator_mixer_def as usize),
        ],
    );

    let sampler = define_class(
        "PHASESamplerNodeDefinition",
        "PHASEGeneratorNodeDefinition",
        OBJECT_INSTANCE_SIZE,
    );
    methods(
        sampler,
        &[
            ("initWithSoundAssetIdentifier:mixerDefinition:", sampler_init as usize),
            (
                "initWithSoundAssetIdentifier:mixerDefinition:identifier:",
                sampler_init_id as usize,
            ),
            ("assetIdentifier", sampler_asset_id as usize),
            ("cullOption", sampler_cull_option as usize),
            ("setCullOption:", sampler_set_cull_option as usize),
            ("playbackMode", sampler_playback_mode as usize),
            ("setPlaybackMode:", sampler_set_playback_mode as usize),
        ],
    );

    let container = define_class(
        "PHASEContainerNodeDefinition",
        "PHASESoundEventNodeDefinition",
        OBJECT_INSTANCE_SIZE,
    );
    class_methods(container, &[("new", container_new as usize)]);
    methods(
        container,
        &[
            ("init", container_init as usize),
            ("initWithIdentifier:", container_init_id as usize),
            ("addSubtree:", node_add_subtree as usize),
        ],
    );

    let blend = define_class(
        "PHASEBlendNodeDefinition",
        "PHASESoundEventNodeDefinition",
        OBJECT_INSTANCE_SIZE,
    );
    methods(
        blend,
        &[
            (
                "initWithBlendMetaParameterDefinition:",
                blend_init_meta as usize,
            ),
            (
                "initWithBlendMetaParameterDefinition:identifier:",
                blend_init_meta_id as usize,
            ),
            (
                "initDistanceBlendWithSpatialMixerDefinition:",
                blend_init_distance as usize,
            ),
            (
                "initDistanceBlendWithSpatialMixerDefinition:identifier:",
                blend_init_distance_id as usize,
            ),
            ("blendParameterDefinition", blend_param_def as usize),
            ("spatialMixerDefinitionForDistance", blend_spatial_mixer as usize),
            (
                "addRangeForInputValuesBelow:fullGainAtValue:fadeCurveType:subtree:",
                blend_add_below as usize,
            ),
            (
                "addRangeForInputValuesBetween:highValue:fullGainAtLowValue:fullGainAtHighValue:lowFadeCurveType:highFadeCurveType:subtree:",
                blend_add_between as usize,
            ),
            (
                "addRangeForInputValuesAbove:fullGainAtValue:fadeCurveType:subtree:",
                blend_add_above as usize,
            ),
            ("addRangeWithEnvelope:subtree:", blend_add_envelope as usize),
        ],
    );

    let switch_node = define_class(
        "PHASESwitchNodeDefinition",
        "PHASESoundEventNodeDefinition",
        OBJECT_INSTANCE_SIZE,
    );
    methods(
        switch_node,
        &[
            ("initWithSwitchMetaParameterDefinition:", switch_init_meta as usize),
            (
                "initWithSwitchMetaParameterDefinition:identifier:",
                switch_init_meta_id as usize,
            ),
            ("switchMetaParameterDefinition", switch_param_def as usize),
            ("addSubtree:switchValue:", switch_add_subtree as usize),
        ],
    );

    let random_node = define_class(
        "PHASERandomNodeDefinition",
        "PHASESoundEventNodeDefinition",
        OBJECT_INSTANCE_SIZE,
    );
    methods(
        random_node,
        &[
            ("init", container_init as usize),
            ("initWithIdentifier:", container_init_id as usize),
            ("addSubtree:weight:", random_add_subtree as usize),
            ("uniqueSelectionQueueLength", random_queue_length as usize),
            ("setUniqueSelectionQueueLength:", random_set_queue_length as usize),
        ],
    );
}

fn register_stream_nodes() {
    let stream = define_class("PHASEStreamNode", "NSObject", OBJECT_INSTANCE_SIZE);
    methods(
        stream,
        &[
            ("gainMetaParameter", stream_gain_meta as usize),
            ("rateMetaParameter", stream_rate_meta as usize),
            ("mixer", stream_mixer as usize),
            ("format", stream_format as usize),
        ],
    );

    let push_def = define_class(
        "PHASEPushStreamNodeDefinition",
        "PHASEGeneratorNodeDefinition",
        OBJECT_INSTANCE_SIZE,
    );
    methods(
        push_def,
        &[
            ("initWithMixerDefinition:format:", stream_def_init as usize),
            (
                "initWithMixerDefinition:format:identifier:",
                stream_def_init_id as usize,
            ),
            ("format", stream_format as usize),
            ("normalize", stream_normalize as usize),
            ("setNormalize:", stream_set_normalize as usize),
        ],
    );

    let push_node = define_class("PHASEPushStreamNode", "PHASEStreamNode", OBJECT_INSTANCE_SIZE);
    methods(
        push_node,
        &[
            ("scheduleBuffer:", push_schedule_buffer as usize),
            (
                "scheduleBuffer:completionCallbackType:completionHandler:",
                push_schedule_buffer_completion as usize,
            ),
            ("scheduleBuffer:atTime:options:", push_schedule_buffer_time as usize),
            (
                "scheduleBuffer:atTime:options:completionCallbackType:completionHandler:",
                push_schedule_buffer_full as usize,
            ),
        ],
    );

    let pull_def = define_class(
        "PHASEPullStreamNodeDefinition",
        "PHASEGeneratorNodeDefinition",
        OBJECT_INSTANCE_SIZE,
    );
    methods(
        pull_def,
        &[
            ("initWithMixerDefinition:format:", stream_def_init as usize),
            (
                "initWithMixerDefinition:format:identifier:",
                stream_def_init_id as usize,
            ),
            ("format", stream_format as usize),
            ("normalize", stream_normalize as usize),
            ("setNormalize:", stream_set_normalize as usize),
        ],
    );

    let pull_node = define_class("PHASEPullStreamNode", "PHASEStreamNode", OBJECT_INSTANCE_SIZE);
    methods(
        pull_node,
        &[
            ("renderBlock", pull_render_block as usize),
            ("setRenderBlock:", pull_set_render_block as usize),
        ],
    );
}

extern "C" fn generator_rate(this: Id, _: Sel) -> f64 {
    property_get(this, "rate").map(f64::from_bits).unwrap_or(1.0)
}

extern "C" fn generator_set_rate(this: Id, _: Sel, value: f64) {
    property_set(this, "rate", value.clamp(0.25, 4.0).to_bits());
}
define_property!(generator_group, generator_set_group, "group", id, 0);
define_property!(
    generator_gain_meta,
    generator_set_gain_meta,
    "gainMetaParameterDefinition",
    id,
    0
);
define_property!(
    generator_rate_meta,
    generator_set_rate_meta,
    "rateMetaParameterDefinition",
    id,
    0
);
define_property!(sampler_cull_option, sampler_set_cull_option, "cullOption", isize, 0);
define_property!(
    sampler_playback_mode,
    sampler_set_playback_mode,
    "playbackMode",
    isize,
    0
);
define_property!(
    random_queue_length,
    random_set_queue_length,
    "uniqueSelectionQueueLength",
    isize,
    0
);
define_property!(stream_normalize, stream_set_normalize, "normalize", bool, false);

fn append_child(parent: Id, child: Id) {
    if child == 0 {
        return;
    }
    let mut items = collections::array_items(property_get(parent, "children").unwrap_or(0) as Id);
    items.push(child);
    let stored = collections::array_from(&items);
    property_set_object(parent, "children", stored);
    counted::release(stored);
}

extern "C" fn node_children(this: Id, _: Sel) -> Id {
    let stored = property_get(this, "children").unwrap_or(0) as Id;
    if stored != 0 {
        stored
    } else {
        collections::array_autoreleased(&[])
    }
}

extern "C" fn node_add_subtree(this: Id, _: Sel, subtree: Id) {
    append_child(this, subtree);
}

extern "C" fn generator_set_calibration(this: Id, _: Sel, mode: isize, level: f64) {
    property_set(this, "calibrationMode", mode as u64);
    property_set(this, "level", level.to_bits());
}

extern "C" fn generator_calibration_mode(this: Id, _: Sel) -> isize {
    property_get(this, "calibrationMode").unwrap_or(0) as isize
}

extern "C" fn generator_level(this: Id, _: Sel) -> f64 {
    property_get(this, "level").map(f64::from_bits).unwrap_or(1.0)
}

extern "C" fn generator_mixer_def(this: Id, _: Sel) -> Id {
    property_get(this, "mixerDefinition").unwrap_or(0) as Id
}

extern "C" fn sampler_init(this: Id, selector: Sel, asset_id: Id, mixer_def: Id) -> Id {
    sampler_init_id(this, selector, asset_id, mixer_def, 0)
}

extern "C" fn sampler_init_id(this: Id, _: Sel, asset_id: Id, mixer_def: Id, identifier: Id) -> Id {
    ensure_identifier(this, identifier);
    property_set_object(this, "assetIdentifier", asset_id);
    property_set_object(this, "mixerDefinition", mixer_def);
    property_set(this, "level", 1.0f64.to_bits());
    property_set(this, "rate", 1.0f64.to_bits());
    this
}

extern "C" fn sampler_asset_id(this: Id, _: Sel) -> Id {
    property_get(this, "assetIdentifier").unwrap_or(0) as Id
}

extern "C" fn container_new(class: Class, _: Sel) -> Id {
    let allocated = runtime::alloc_instance(class);
    container_init(allocated, 0)
}

extern "C" fn container_init(this: Id, selector: Sel) -> Id {
    container_init_id(this, selector, 0)
}

extern "C" fn container_init_id(this: Id, _: Sel, identifier: Id) -> Id {
    ensure_identifier(this, identifier);
    this
}

extern "C" fn blend_init_meta(this: Id, selector: Sel, param_def: Id) -> Id {
    blend_init_meta_id(this, selector, param_def, 0)
}

extern "C" fn blend_init_meta_id(this: Id, _: Sel, param_def: Id, identifier: Id) -> Id {
    ensure_identifier(this, identifier);
    property_set_object(this, "blendParameterDefinition", param_def);
    this
}

extern "C" fn blend_init_distance(this: Id, selector: Sel, spatial_mixer: Id) -> Id {
    blend_init_distance_id(this, selector, spatial_mixer, 0)
}

extern "C" fn blend_init_distance_id(this: Id, _: Sel, spatial_mixer: Id, identifier: Id) -> Id {
    ensure_identifier(this, identifier);
    property_set_object(this, "spatialMixerDefinitionForDistance", spatial_mixer);
    this
}

extern "C" fn blend_param_def(this: Id, _: Sel) -> Id {
    property_get(this, "blendParameterDefinition").unwrap_or(0) as Id
}

extern "C" fn blend_spatial_mixer(this: Id, _: Sel) -> Id {
    property_get(this, "spatialMixerDefinitionForDistance").unwrap_or(0) as Id
}

fn add_range(node: Id, range: Range, subtree: Id) {
    track_branches(node);
    append_child(node, subtree);
    with_branches(node, |branches| branches.ranged.push((range, subtree)));
}

extern "C" fn blend_add_below(this: Id, _: Sel, bound: f64, full: f64, curve: isize, subtree: Id) {
    add_range(this, Range::Below { bound, full, curve }, subtree);
}

#[allow(clippy::too_many_arguments)]
extern "C" fn blend_add_between(
    this: Id,
    _: Sel,
    low: f64,
    high: f64,
    full_low: f64,
    full_high: f64,
    low_curve: isize,
    high_curve: isize,
    subtree: Id,
) {
    let range = Range::Between {
        low,
        high,
        full_low,
        full_high,
        low_curve,
        high_curve,
    };
    add_range(this, range, subtree);
}

extern "C" fn blend_add_above(this: Id, _: Sel, bound: f64, full: f64, curve: isize, subtree: Id) {
    add_range(this, Range::Above { bound, full, curve }, subtree);
}

extern "C" fn blend_add_envelope(this: Id, _: Sel, envelope: Id, subtree: Id) {
    // The range reads the envelope later, so the node holds on to it.
    let mut envelopes = collections::array_items(property_get(this, "envelopes").unwrap_or(0) as Id);
    envelopes.push(envelope);
    let stored = collections::array_from(&envelopes);
    property_set_object(this, "envelopes", stored);
    counted::release(stored);
    add_range(this, Range::Envelope(envelope), subtree);
}

extern "C" fn switch_init_meta(this: Id, selector: Sel, param_def: Id) -> Id {
    switch_init_meta_id(this, selector, param_def, 0)
}

extern "C" fn switch_init_meta_id(this: Id, _: Sel, param_def: Id, identifier: Id) -> Id {
    ensure_identifier(this, identifier);
    property_set_object(this, "switchMetaParameterDefinition", param_def);
    this
}

extern "C" fn switch_param_def(this: Id, _: Sel) -> Id {
    property_get(this, "switchMetaParameterDefinition").unwrap_or(0) as Id
}

extern "C" fn switch_add_subtree(this: Id, _: Sel, subtree: Id, switch_value: Id) {
    track_branches(this);
    append_child(this, subtree);
    let label = string::get(switch_value);
    with_branches(this, |branches| branches.switched.push((label, subtree)));
}

extern "C" fn random_add_subtree(this: Id, _: Sel, subtree: Id, weight: f64) {
    track_branches(this);
    append_child(this, subtree);
    with_branches(this, |branches| branches.weighted.push((weight.max(0.0), subtree)));
}

extern "C" fn stream_def_init(this: Id, selector: Sel, mixer_def: Id, format: Id) -> Id {
    stream_def_init_id(this, selector, mixer_def, format, 0)
}

extern "C" fn stream_def_init_id(this: Id, _: Sel, mixer_def: Id, format: Id, identifier: Id) -> Id {
    ensure_identifier(this, identifier);
    property_set_object(this, "mixerDefinition", mixer_def);
    property_set_object(this, "format", format);
    property_set(this, "level", 1.0f64.to_bits());
    property_set(this, "rate", 1.0f64.to_bits());
    this
}

extern "C" fn stream_gain_meta(this: Id, _: Sel) -> Id {
    property_get(this, "gainMetaParameter").unwrap_or(0) as Id
}

extern "C" fn stream_rate_meta(this: Id, _: Sel) -> Id {
    property_get(this, "rateMetaParameter").unwrap_or(0) as Id
}

extern "C" fn stream_mixer(this: Id, _: Sel) -> Id {
    property_get(this, "mixer").unwrap_or(0) as Id
}

extern "C" fn stream_format(this: Id, _: Sel) -> Id {
    property_get(this, "format").unwrap_or(0) as Id
}

extern "C" fn push_schedule_buffer(this: Id, selector: Sel, buffer: Id) {
    push_schedule_buffer_full(this, selector, buffer, 0, 0, 0, 0);
}

extern "C" fn push_schedule_buffer_completion(
    this: Id,
    selector: Sel,
    buffer: Id,
    callback_type: isize,
    handler: usize,
) {
    push_schedule_buffer_full(this, selector, buffer, 0, 0, callback_type, handler);
}

extern "C" fn push_schedule_buffer_time(this: Id, selector: Sel, buffer: Id, time: Id, options: usize) {
    push_schedule_buffer_full(this, selector, buffer, time, options, 0, 0);
}

extern "C" fn push_schedule_buffer_full(
    this: Id,
    _: Sel,
    buffer: Id,
    _time: Id,
    options: usize,
    _callback_type: isize,
    handler: usize,
) {
    // Copied now, since the caller's block is on its stack. Its argument is "played back", zero.
    let completion = DoneBlock::new(handler, &[]);
    let queue = PUSH_QUEUES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|table| table.get(&this).cloned());
    let (Some(queue), Some(pcm)) = (queue, samples_of(buffer)) else {
        // An ended event or an unreadable buffer: there is nothing to wait for.
        if let Some(done) = completion {
            done_blocks::run(0, move || done.give(&[0]));
        }
        return;
    };
    let channels = pcm.format.channels.max(1) as usize;
    let mut interleaved = vec![0.0f32; pcm.length() * channels];
    pcm.read(0, channels, &mut interleaved);
    let manner = Manner {
        looping: options & PUSH_LOOPS != 0,
        interrupts: options & PUSH_INTERRUPTS != 0,
        interrupts_at_loop: options & PUSH_INTERRUPTS_AT_LOOP != 0,
    };
    queue.push(
        to_stereo(&interleaved, channels),
        pcm.format.rate.max(1.0),
        manner,
        completion,
    );
}

extern "C" fn pull_render_block(this: Id, _: Sel) -> usize {
    handler_blocks::get(this, "renderBlock")
}

extern "C" fn pull_set_render_block(this: Id, _: Sel, block: usize) {
    handler_blocks::set(this, "renderBlock", block);
}
