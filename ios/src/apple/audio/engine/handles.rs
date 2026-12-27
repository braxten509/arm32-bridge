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
use crate::apple::core_data::{collections, string};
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
    /// The node's setting it stands for.
    setting: &'static str,
}

const fn parameter(address: u32, setting: &'static str, name: &'static str, least: f32, most: f32) -> Parameter {
    Parameter {
        address,
        identifier: setting,
        name,
        least,
        most,
        setting,
    }
}

const REVERB: &[Parameter] = &[parameter(0, "wetDryMix", "Dry Wet Mix", 0.0, 100.0)];
const DELAY: &[Parameter] = &[
    parameter(0, "wetDryMix", "Wet Dry Mix", 0.0, 100.0),
    parameter(1, "delayTime", "Delay Time", 0.0, 2.0),
    parameter(2, "feedback", "Feedback", -100.0, 100.0),
    parameter(3, "lowPassCutoff", "Lopass Cutoff", 10.0, 22050.0),
];
const DISTORTION: &[Parameter] = &[
    parameter(14, "preGain", "Soft Clip Gain", -80.0, 20.0),
    parameter(15, "wetDryMix", "Final Mix", 0.0, 100.0),
];
const VARISPEED: &[Parameter] = &[parameter(0, "rate", "Playback Rate", 0.25, 4.0)];
const TIME_PITCH: &[Parameter] = &[
    parameter(0, "rate", "Rate", 1.0 / 32.0, 32.0),
    parameter(1, "pitch", "Pitch", -2400.0, 2400.0),
    parameter(4, "overlap", "Overlap", 3.0, 32.0),
];
const EQUALIZER: &[Parameter] = &[parameter(0, "globalGain", "Global Gain", -96.0, 24.0)];
const MIXER: &[Parameter] = &[parameter(0, "outputVolume", "Volume", 0.0, 1.0)];

/// The equalizer's per-band parameters start at these numbers, plus the band's place.
const BAND_BYPASS: u32 = 1000;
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
        Kind::Own { .. } | Kind::Quiet => (*b"augn", *b"genr", &[]),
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
            ("audioUnitName", component_name as usize),
            ("audioUnitShortName", component_name as usize),
            ("manufacturerName", maker_name as usize),
            ("componentVersion", version as usize),
            ("maximumFramesToRender", maximum_frames as usize),
            ("setMaximumFramesToRender:", set_maximum_frames as usize),
            ("latency", no_seconds as usize),
            ("tailTime", no_seconds as usize),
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
    let tree = define_class("AUParameterTree", "NSObject", 8);
    methods(
        tree,
        &[
            ("allParameters", all_parameters as usize),
            ("children", all_parameters as usize),
            ("parameterWithAddress:", with_address as usize),
        ],
    );
    type_ids::bind_counted_class(tree);
    let parameter = define_class("AUParameter", "NSObject", 8);
    methods(
        parameter,
        &[
            ("address", address as usize),
            ("identifier", identifier as usize),
            ("keyPath", identifier as usize),
            ("displayName", display_name as usize),
            ("value", value as usize),
            ("setValue:", set_value as usize),
            ("setValue:originator:", set_value_from as usize),
            ("minValue", least as usize),
            ("maxValue", most as usize),
        ],
    );
    type_ids::bind_counted_class(parameter);
}

extern "C" fn component_description(this: Id, _: Sel) -> Description {
    description_of(node_behind(this))
}

extern "C" fn component_name(this: Id, _: Sel) -> Id {
    let node = node_behind(this);
    let name = {
        let state = runtime::lock();
        state.class_name(state.class_of(node))
    };
    string::make(name.trim_start_matches("AVAudioUnit").trim_start_matches("AVAudio"))
}

extern "C" fn maker_name(_: Id, _: Sel) -> Id {
    string::make("Apple")
}

extern "C" fn version(_: Id, _: Sel) -> u32 {
    1
}

/// `AUAudioUnit`'s default largest render, in frames.
const USUAL_MAXIMUM: u32 = 4096;

extern "C" fn maximum_frames(this: Id, _: Sel) -> u32 {
    property_get(this, "maximumFrames").map_or(USUAL_MAXIMUM, |frames| frames as u32)
}

extern "C" fn set_maximum_frames(this: Id, _: Sel, frames: u32) {
    property_set(this, "maximumFrames", u64::from(frames));
}

extern "C" fn no_seconds(_: Id, _: Sel) -> f64 {
    0.0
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
    let tree = standing_for("AUParameterTree", node);
    let made: Vec<Id> = parameters_of(node)
        .iter()
        .map(|parameter| {
            let object = standing_for("AUParameter", node);
            property_set(object, "address", u64::from(parameter.address));
            object
        })
        .collect();
    let list = collections::array_from(&made);
    for object in made {
        crate::apple::shared::counted::release(object);
    }
    property_set_held(tree, "parameters", list);
    crate::apple::shared::counted::release(list);
    property_set_held(this, "tree", tree);
    tree
}

extern "C" fn all_parameters(this: Id, _: Sel) -> Id {
    property_get(this, "parameters").unwrap_or(0) as Id
}

extern "C" fn with_address(this: Id, selector: Sel, wanted: u64) -> Id {
    let list = all_parameters(this, selector);
    let found = collections::array_items(list)
        .into_iter()
        .find(|&object| property_get(object, "address") == Some(wanted));
    found.unwrap_or(0)
}

fn own_parameter(object: Id) -> Option<&'static Parameter> {
    let address = property_get(object, "address")?;
    parameters_of(node_behind(object))
        .iter()
        .find(|parameter| u64::from(parameter.address) == address)
}

extern "C" fn address(this: Id, _: Sel) -> u64 {
    property_get(this, "address").unwrap_or(0)
}

extern "C" fn identifier(this: Id, _: Sel) -> Id {
    string::make(own_parameter(this).map_or("", |parameter| parameter.identifier))
}

extern "C" fn display_name(this: Id, _: Sel) -> Id {
    string::make(own_parameter(this).map_or("", |parameter| parameter.name))
}

extern "C" fn value(this: Id, selector: Sel) -> f32 {
    read(node_behind(this), address(this, selector) as u32).unwrap_or(0.0)
}

extern "C" fn set_value(this: Id, selector: Sel, value: f32) {
    write(node_behind(this), address(this, selector) as u32, value);
}

extern "C" fn set_value_from(this: Id, selector: Sel, value: f32, _originator: usize) {
    set_value(this, selector, value);
}

extern "C" fn least(this: Id, _: Sel) -> f32 {
    own_parameter(this).map_or(0.0, |parameter| parameter.least)
}

extern "C" fn most(this: Id, _: Sel) -> f32 {
    own_parameter(this).map_or(0.0, |parameter| parameter.most)
}

/// The engine only keeps the sequence for the game; `MusicPlayer` is what plays one.
extern "C" fn music_sequence(this: Id, _: Sel) -> usize {
    property_get(this, "musicSequence").unwrap_or(0) as usize
}

extern "C" fn set_music_sequence(this: Id, _: Sel, sequence: usize) {
    property_set(this, "musicSequence", sequence as u64);
}
