//! The AudioToolbox side of engine nodes: audio unit objects, unit handles and their parameters.
//!
//! Used by `super::register` and `crate::apple::audio::sound` (parameters set on a node's handle).
//! Uses `super::{effects, graph}` and the AudioToolbox component calls by name.
//!
//! Main parts, in order: what a node is as a unit, its parameters, `register`, the handles, the
//! `AUAudioUnit` object, its parameter tree, and the engine's music sequence.

use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard};

use super::effects::EffectKind;
use super::graph::{with_node, Kind, Node};
use crate::apple::audio::audio_units::{
    build_global_tree, build_node_tree, standalone_name_parts, standalone_tail_time, standalone_tree_entries,
    NodeParameter,
};
use crate::apple::core_data::string;
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_held};
use crate::apple::shared::type_ids;
use crate::apple_objects::runtime::{self, Id, Sel};
use crate::loader::symbols;

/// `AudioComponentDescription`.
#[repr(C)]
#[derive(Clone, Copy)]
struct Description {
    kind: u32,
    subtype: u32,
    maker: u32,
    flags: u32,
    mask: u32,
}

const fn code(text: &[u8; 4]) -> u32 {
    u32::from_be_bytes(*text)
}

/// One of a unit's parameters, under Apple's number for it.
#[derive(Clone, Copy)]
struct Parameter {
    address: u32,
    identifier: &'static str,
    name: &'static str,
    least: f32,
    most: f32,
    unit: u32,
    /// The node's setting it stands for.
    setting: &'static str,
}

const UNIT_GENERIC: u32 = 0;
const UNIT_PERCENT: u32 = 3;
const UNIT_SECONDS: u32 = 4;
const UNIT_RATE: u32 = 7;
const UNIT_HERTZ: u32 = 8;
const UNIT_CENTS: u32 = 9;
const UNIT_DECIBELS: u32 = 13;
const UNIT_LINEAR_GAIN: u32 = 14;

const fn parameter(
    address: u32,
    setting: &'static str,
    name: &'static str,
    least: f32,
    most: f32,
    unit: u32,
) -> Parameter {
    Parameter {
        address,
        identifier: setting,
        name,
        least,
        most,
        unit,
        setting,
    }
}

const REVERB: &[Parameter] = &[parameter(0, "wetDryMix", "Dry Wet Mix", 0.0, 100.0, UNIT_PERCENT)];
const DELAY: &[Parameter] = &[
    parameter(0, "wetDryMix", "Wet Dry Mix", 0.0, 100.0, UNIT_PERCENT),
    parameter(1, "delayTime", "Delay Time", 0.0, 2.0, UNIT_SECONDS),
    parameter(2, "feedback", "Feedback", -100.0, 100.0, UNIT_PERCENT),
    parameter(3, "lowPassCutoff", "Lopass Cutoff", 10.0, 22050.0, UNIT_HERTZ),
];
const DISTORTION: &[Parameter] = &[
    parameter(14, "preGain", "Soft Clip Gain", -80.0, 20.0, UNIT_DECIBELS),
    parameter(15, "wetDryMix", "Final Mix", 0.0, 100.0, UNIT_PERCENT),
];
const VARISPEED: &[Parameter] = &[parameter(0, "rate", "Playback Rate", 0.25, 4.0, UNIT_RATE)];
const TIME_PITCH: &[Parameter] = &[
    parameter(0, "rate", "Rate", 1.0 / 32.0, 32.0, UNIT_RATE),
    parameter(1, "pitch", "Pitch", -2400.0, 2400.0, UNIT_CENTS),
    parameter(4, "overlap", "Overlap", 3.0, 32.0, UNIT_GENERIC),
];
const EQUALIZER: &[Parameter] = &[parameter(0, "globalGain", "Global Gain", -96.0, 24.0, UNIT_DECIBELS)];
const MIXER: &[Parameter] = &[parameter(0, "outputVolume", "Volume", 0.0, 1.0, UNIT_LINEAR_GAIN)];

/// The equalizer's per-band parameters start at these numbers, plus the band's place.
const BAND_BYPASS: u32 = 1000;
/// `kAudioUnitParameterFlag_DisplayLogarithmic`.
const DISPLAY_LOGARITHMIC: u32 = 1 << 22;
const BAND_KIND: u32 = 2000;
const BAND_FREQUENCY: u32 = 3000;
const BAND_GAIN: u32 = 4000;
const BAND_WIDTH: u32 = 5000;

/// The kind of unit a node is, as AudioToolbox describes it, and its plain parameters.
fn unit_of(node: &Node) -> ([u8; 4], [u8; 4], &'static [Parameter]) {
    match &node.kind {
        Kind::Effect(effect) => match effect.kind() {
            EffectKind::Equalizer => (*b"aufx", *b"nbeq", EQUALIZER),
            EffectKind::Reverb => (*b"aufx", *b"rvb2", REVERB),
            EffectKind::Delay => (*b"aufx", *b"dely", DELAY),
            EffectKind::Distortion => (*b"aufx", *b"dist", DISTORTION),
            EffectKind::Speed => (*b"aufc", *b"vari", VARISPEED),
            EffectKind::SpeedAndPitch => (*b"aufc", *b"nutp", TIME_PITCH),
        },
        Kind::Mixer | Kind::Room(_) => (*b"aumx", *b"mcmx", MIXER),
        Kind::Output => (*b"auou", *b"rioc", &[]),
        Kind::Player(_) => (*b"augn", *b"splr", &[]),
        Kind::Own { .. } | Kind::Instrument(_) | Kind::Microphone { .. } | Kind::Quiet => (*b"augn", *b"genr", &[]),
    }
}

fn parameters_of(node: Id) -> &'static [Parameter] {
    with_node(node, |node| unit_of(node).2).unwrap_or(&[])
}

/// The number of an equalizer band's setting, when `address` names one.
fn band_parameter(address: u32) -> Option<(u32, usize)> {
    let base = address / 1000 * 1000;
    (BAND_BYPASS..=BAND_WIDTH)
        .contains(&base)
        .then(|| (base, (address - base) as usize))
}

fn read(node: Id, address: u32) -> Option<f32> {
    with_node(node, |node| {
        if let (Some((base, place)), Kind::Effect(effect)) = (band_parameter(address), &node.kind) {
            let band = effect.bands.get(place)?;
            return Some(match base {
                BAND_BYPASS => f32::from(u8::from(band.bypass)),
                BAND_KIND => band.kind as f32,
                BAND_FREQUENCY => band.frequency,
                BAND_GAIN => band.gain,
                _ => band.width,
            });
        }
        let parameter = unit_of(node).2.iter().find(|parameter| parameter.address == address)?;
        Some(node.numbers.get(parameter.setting) as f32)
    })
    .flatten()
}

fn write(node: Id, address: u32, value: f32) -> bool {
    if !value.is_finite() {
        return false;
    }
    with_node(node, |node| {
        if let (Some((base, place)), Kind::Effect(effect)) = (band_parameter(address), &mut node.kind) {
            let Some(band) = effect.bands.get_mut(place) else {
                return false;
            };
            match base {
                BAND_BYPASS => band.bypass = value != 0.0,
                BAND_KIND => band.kind = value as i64,
                BAND_FREQUENCY => band.frequency = value,
                BAND_GAIN => band.gain = value,
                _ => band.width = value,
            }
            return true;
        }
        let Some(parameter) = unit_of(node).2.iter().find(|parameter| parameter.address == address) else {
            return false;
        };
        let value = value.clamp(parameter.least, parameter.most);
        node.numbers.set(parameter.setting, f64::from(value))
    })
    .unwrap_or(false)
}

static HANDLES: Mutex<Option<HashMap<usize, Id>>> = Mutex::new(None);

fn handles() -> MutexGuard<'static, Option<HashMap<usize, Id>>> {
    HANDLES.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// The node whose handle `unit` is, while that node lives.
fn node_of(unit: usize) -> Option<Id> {
    let node = handles().as_ref()?.get(&unit).copied()?;
    (property_get(node, "audioUnit") == Some(unit as u64)).then_some(node)
}

/// Sets a parameter through a node's handle; `false` when `unit` is no such handle.
pub(crate) fn set_handle_parameter(unit: usize, address: u32, value: f32) -> bool {
    let Some(node) = node_of(unit) else {
        return false;
    };
    write(node, address, value);
    true
}

/// A parameter's range and display flags through a node's handle.
pub(crate) fn handle_parameter_range(unit: usize, address: u32) -> Option<(f32, f32, u32)> {
    let node = node_of(unit)?;
    let parameter = parameters_of(node)
        .iter()
        .find(|parameter| parameter.address == address)?;
    let hertz = matches!(parameter.identifier, "lowPassCutoff" | "frequency");
    let flags = if hertz { DISPLAY_LOGARITHMIC } else { 0 };
    Some((parameter.least, parameter.most, flags))
}

/// Reads a parameter directly from an `AVAudioNode` by address.
pub(crate) fn read_node_parameter(node: Id, address: u32) -> Option<f32> {
    read(node, address)
}

/// Writes a parameter directly to an `AVAudioNode` by address.
pub(crate) fn write_node_parameter(node: Id, address: u32, value: f32) -> bool {
    write(node, address, value)
}

/// Reads a parameter through a node's handle; `None` when `unit` is no such handle.
pub(crate) fn handle_parameter(unit: usize, address: u32) -> Option<f32> {
    Some(read(node_of(unit)?, address).unwrap_or(0.0))
}

pub(super) fn register() {
    let node = runtime::class_named("AVAudioNode");
    methods(node, &[("auAudioUnit", unit_object as usize)]);
    methods(
        runtime::class_named("AVAudioUnit"),
        &[
            ("audioUnit", node_handle as usize),
            ("audioComponentDescription", node_description as usize),
        ],
    );
    methods(
        runtime::class_named("AVAudioIONode"),
        &[("audioUnit", io_handle as usize)],
    );
    methods(
        runtime::class_named("AVAudioEngine"),
        &[
            ("musicSequence", music_sequence as usize),
            ("setMusicSequence:", set_music_sequence as usize),
        ],
    );
    register_unit_object();
}

/// An effect node's handle, made once; parameters set on it change the node.
extern "C" fn node_handle(this: Id, _: Sel) -> usize {
    if let Some(handle) = property_get(this, "audioUnit") {
        return handle as usize;
    }
    let handle = Box::into_raw(Box::new(this)) as usize;
    handles().get_or_insert_with(HashMap::new).insert(handle, this);
    property_set(this, "audioUnit", handle as u64);
    handle
}

/// The engine's ends stand on a remote input and output unit of their own.
extern "C" fn io_handle(this: Id, _: Sel) -> usize {
    if let Some(handle) = property_get(this, "audioUnit") {
        return handle as usize;
    }
    let (Some((find, _)), Some((make, _))) = (
        symbols::lookup("AudioComponentFindNext"),
        symbols::lookup("AudioComponentInstanceNew"),
    ) else {
        return 0;
    };
    let find: extern "C" fn(usize, *const Description) -> usize = unsafe { std::mem::transmute(find) };
    let make: extern "C" fn(usize, *mut usize) -> i32 = unsafe { std::mem::transmute(make) };
    let wanted = Description {
        kind: code(b"auou"),
        subtype: code(b"rioc"),
        maker: code(b"appl"),
        flags: 0,
        mask: 0,
    };
    let mut handle = 0;
    if make(find(0, &wanted), &mut handle) == 0 {
        property_set(this, "audioUnit", handle as u64);
    }
    handle
}

fn description_of(node: Id) -> Description {
    let (kind, subtype) = with_node(node, |node| {
        let (kind, subtype, _) = unit_of(node);
        (code(&kind), code(&subtype))
    })
    .unwrap_or_default();
    Description {
        kind,
        subtype,
        maker: code(b"appl"),
        flags: 0,
        mask: 0,
    }
}

extern "C" fn node_description(this: Id, _: Sel) -> Description {
    description_of(this)
}

/// A new object of `class` that stands for something of `node`.
fn standing_for(class: &str, node: Id) -> Id {
    let object = runtime::alloc_instance(runtime::class_named(class));
    property_set(object, "node", node as u64);
    object
}

fn node_behind(object: Id) -> Id {
    property_get(object, "node").unwrap_or(0) as Id
}

extern "C" fn unit_object(this: Id, _: Sel) -> Id {
    if let Some(unit) = property_get(this, "unitObject") {
        return unit as Id;
    }
    let unit = standing_for("AUAudioUnit", this);
    property_set_held(this, "unitObject", unit);
    unit
}

fn register_unit_object() {
    let unit = define_class("AUAudioUnit", "NSObject", 8);
    methods(
        unit,
        &[
            ("componentDescription", component_description as usize),
            ("componentName", component_name as usize),
            ("audioUnitName", audio_unit_name as usize),
            ("audioUnitShortName", audio_unit_short_name as usize),
            ("manufacturerName", maker_name as usize),
            ("componentVersion", version as usize),
            ("maximumFramesToRender", maximum_frames as usize),
            ("setMaximumFramesToRender:", set_maximum_frames as usize),
            ("latency", no_seconds as usize),
            ("tailTime", tail_time as usize),
            ("shouldBypassEffect", bypassed as usize),
            ("setShouldBypassEffect:", set_bypassed as usize),
            ("allocateRenderResourcesAndReturnError:", allocate as usize),
            ("deallocateRenderResources", deallocate as usize),
            ("renderResourcesAllocated", allocated as usize),
            ("reset", reset as usize),
            ("parameterTree", tree as usize),
        ],
    );
    type_ids::bind_counted_class(unit);
}

/// Type, subtype and maker of an engine node's unit object; none for any other unit.
pub(crate) fn unit_object_kind(unit: Id) -> Option<[u32; 3]> {
    property_get(unit, "node")?;
    let description = description_of(node_behind(unit));
    Some([description.kind, description.subtype, description.maker])
}

extern "C" fn component_description(this: Id, _: Sel) -> Description {
    description_of(node_behind(this))
}

extern "C" fn component_name(this: Id, _: Sel) -> Id {
    if let Some((_, full, _)) = standalone_name_parts(this) {
        return string::make(&full);
    }
    let node = node_behind(this);
    let name = {
        let state = runtime::lock();
        state.class_name(state.class_of(node))
    };
    string::make(name.trim_start_matches("AVAudioUnit").trim_start_matches("AVAudio"))
}

extern "C" fn audio_unit_name(this: Id, _: Sel) -> Id {
    if let Some((name, _, _)) = standalone_name_parts(this) {
        return string::make(&name);
    }
    component_name(this, 0)
}

extern "C" fn audio_unit_short_name(this: Id, _: Sel) -> Id {
    if node_behind(this) == 0 {
        return 0;
    }
    component_name(this, 0)
}

extern "C" fn maker_name(this: Id, _: Sel) -> Id {
    if let Some((_, _, maker)) = standalone_name_parts(this) {
        return string::make(&maker);
    }
    string::make("Apple")
}

extern "C" fn version(_: Id, _: Sel) -> u32 {
    1
}

/// `AUAudioUnit`'s default largest render, in frames.
const USUAL_MAXIMUM: u32 = 1156;

extern "C" fn maximum_frames(this: Id, _: Sel) -> u32 {
    property_get(this, "maximumFrames").map_or(USUAL_MAXIMUM, |frames| frames as u32)
}

extern "C" fn set_maximum_frames(this: Id, _: Sel, frames: u32) {
    property_set(this, "maximumFrames", u64::from(frames));
}

extern "C" fn no_seconds(_: Id, _: Sel) -> f64 {
    0.0
}

extern "C" fn tail_time(this: Id, _: Sel) -> f64 {
    standalone_tail_time(this).unwrap_or(0.0)
}

extern "C" fn bypassed(this: Id, _: Sel) -> bool {
    with_node(node_behind(this), |node| node.numbers.get("bypass") != 0.0).unwrap_or(false)
}

extern "C" fn set_bypassed(this: Id, _: Sel, bypass: u8) {
    with_node(node_behind(this), |node| {
        node.numbers.set("bypass", f64::from(u8::from(bypass != 0)))
    });
}

extern "C" fn allocate(this: Id, _: Sel, _error: *mut Id) -> bool {
    property_set(this, "allocated", 1);
    true
}

extern "C" fn deallocate(this: Id, _: Sel) {
    property_set(this, "allocated", 0);
}

extern "C" fn allocated(this: Id, _: Sel) -> bool {
    property_get(this, "allocated") == Some(1)
}

/// Forgets the sound an effect still has ringing.
extern "C" fn reset(this: Id, _: Sel) {
    runtime::send(node_behind(this), "reset", &[]);
}

extern "C" fn tree(this: Id, _: Sel) -> Id {
    if let Some(tree) = property_get(this, "tree") {
        return tree as Id;
    }
    let node = node_behind(this);
    let tree = if node == 0 {
        let entries = standalone_tree_entries(this).unwrap_or_default();
        build_global_tree(&entries)
    } else {
        let entries: Vec<NodeParameter> = parameters_of(node)
            .iter()
            .map(|parameter| NodeParameter {
                address: u64::from(parameter.address),
                identifier: parameter.identifier,
                name: parameter.name,
                minimum: parameter.least,
                maximum: parameter.most,
                unit: parameter.unit,
                value: read(node, parameter.address).unwrap_or(parameter.least),
            })
            .collect();
        build_node_tree(node, &entries)
    };
    property_set_held(this, "tree", tree);
    tree
}

/// The engine only keeps the sequence for the game; `MusicPlayer` is what plays one.
extern "C" fn music_sequence(this: Id, _: Sel) -> usize {
    property_get(this, "musicSequence").unwrap_or(0) as usize
}

extern "C" fn set_music_sequence(this: Id, _: Sel, sequence: usize) {
    property_set(this, "musicSequence", sequence as u64);
}
