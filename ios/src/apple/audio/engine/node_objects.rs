//! `AVAudioNode` and the nodes without a clock of their own: mixers, 3D rooms, sources and the ends.
//!
//! Used by `super::register` and by `super::{engine_objects, player_objects, effect_objects}`, which
//! make nodes with `make_node`. Uses `super::{formats, graph, news, rooms, times, trouble}`.
//!
//! Main parts, in order: named settings shared by all nodes, making nodes, registration, what every
//! node can do, taps, mixing settings, mixers, 3D rooms, and a game's own sources.

use super::effects::Numbers;
use super::formats::{format_of, make_format, make_format_with_layout, standard};
use super::graph::{with_graph, with_node, Kind, Node, Room};
use super::news::Handler;
use super::running;
use super::taps::Tap;
use super::times::{make_time, Moment};
use super::trouble::refuse;
use crate::apple::shared::counted;
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple::shared::type_ids;
use crate::apple_objects::runtime::{self, lock, Class, Id, Sel};
use crate::apple_system::mach::now_nanos;

/// Settings of every source of sound that the next mixer applies, with Apple's first values.
pub const MIXING: &[(&str, f64)] = &[
    ("volume", 1.0),
    ("pan", 0.0),
    ("rate", 1.0),
    ("renderingAlgorithm", 0.0),
    ("sourceMode", 0.0),
    ("pointSourceInHeadMode", 0.0),
    ("reverbBlend", 0.0),
    ("obstruction", 0.0),
    ("occlusion", 0.0),
];

// ----- Settings by name -----

/// `setWetDryMix:` and `wetDryMix` both name the setting `wetDryMix`.
fn setting_name(selector: Sel) -> String {
    let name = lock().sel_name(selector);
    match name.strip_prefix("set").and_then(|rest| rest.strip_suffix(':')) {
        Some(rest) => {
            let (first, others) = rest.split_at(1);
            first.to_ascii_lowercase() + others
        }
        None => name,
    }
}

/// The node an object stands for: itself, or the node a mixing destination belongs to.
fn node_behind(this: Id) -> Id {
    property_get(this, "source").map_or(this, |source| source as Id)
}

fn number(this: Id, selector: Sel) -> f64 {
    let name = setting_name(selector);
    with_node(node_behind(this), |node| node.numbers.get(&name)).unwrap_or(0.0)
}

fn set_number(this: Id, selector: Sel, value: f64) {
    let name = setting_name(selector);
    if value.is_finite() {
        with_node(node_behind(this), |node| node.numbers.set(&name, value));
    }
}

pub extern "C" fn single(this: Id, selector: Sel) -> f32 {
    number(this, selector) as f32
}

pub extern "C" fn set_single(this: Id, selector: Sel, value: f32) {
    set_number(this, selector, value as f64);
}

pub extern "C" fn double(this: Id, selector: Sel) -> f64 {
    number(this, selector)
}

pub extern "C" fn set_double(this: Id, selector: Sel, value: f64) {
    set_number(this, selector, value);
}

pub extern "C" fn whole(this: Id, selector: Sel) -> isize {
    number(this, selector) as isize
}

pub extern "C" fn set_whole(this: Id, selector: Sel, value: isize) {
    set_number(this, selector, value as f64);
}

pub extern "C" fn flag(this: Id, selector: Sel) -> bool {
    number(this, selector) != 0.0
}

pub extern "C" fn set_flag(this: Id, selector: Sel, value: u8) {
    set_number(this, selector, (value != 0) as u8 as f64);
}

/// Gives `class` the methods of `AVAudioMixing`.
pub fn add_mixing(class: Class) {
    for name in ["volume", "pan", "rate", "reverbBlend", "obstruction", "occlusion"] {
        add_single(class, name);
    }
    methods(
        class,
        &[
            ("renderingAlgorithm", whole as usize),
            ("setRenderingAlgorithm:", set_whole as usize),
            ("sourceMode", whole as usize),
            ("setSourceMode:", set_whole as usize),
            ("pointSourceInHeadMode", whole as usize),
            ("setPointSourceInHeadMode:", set_whole as usize),
            ("position", position as usize),
            ("setPosition:", set_position as usize),
            ("destinationForMixer:bus:", destination as usize),
        ],
    );
}

/// Gives `class` a getter and a setter for a 32-bit `float` setting.
pub fn add_single(class: Class, name: &str) {
    let setter = format!("set{}{}:", name[..1].to_ascii_uppercase(), &name[1..]);
    methods(class, &[(name, single as usize), (&setter, set_single as usize)]);
}

// ----- Making nodes -----

/// Turns a fresh object into a node, which leaves the graph when its last reference goes.
pub fn make_node(this: Id, kind: Kind, numbers: &[(&'static str, f64)]) -> Id {
    let node = Node::new(this, kind, Numbers::new(numbers));
    let old = with_graph(|graph| graph.nodes.insert(this, node));
    drop(old);
    if !counted::is_tracked(this) {
        counted::track(this, |gone| {
            if with_node(gone, |node| matches!(node.kind, Kind::Own { .. })).unwrap_or(false) {
                running::wait_for_sources(&[gone]);
            }
            let node = with_graph(|graph| {
                graph.part_all(gone);
                graph.nodes.remove(&gone)
            });
            // Its blocks may hold the last references to game objects: let go outside the lock.
            drop(node);
            crate::apple::audio::sequencer::sampler::forget(gone);
        });
    }
    this
}

pub(super) fn register() {
    let node = define_class("AVAudioNode", "NSObject", 8);
    methods(
        node,
        &[
            ("engine", engine as usize),
            ("reset", reset as usize),
            ("numberOfInputs", number_of_inputs as usize),
            ("numberOfOutputs", number_of_outputs as usize),
            ("inputFormatForBus:", input_format as usize),
            ("outputFormatForBus:", output_format as usize),
            ("nameForInputBus:", no_name as usize),
            ("nameForOutputBus:", no_name as usize),
            ("lastRenderTime", last_render_time as usize),
            ("latency", no_seconds as usize),
            ("outputPresentationLatency", no_seconds as usize),
            ("installTapOnBus:bufferSize:format:block:", install_tap as usize),
            ("removeTapOnBus:", remove_tap as usize),
        ],
    );
    type_ids::bind_counted_class(node);
    let mixer = define_class("AVAudioMixerNode", "AVAudioNode", 8);
    methods(
        mixer,
        &[
            ("init", mixer_init as usize),
            ("nextAvailableInputBus", next_input as usize),
        ],
    );
    add_single(mixer, "outputVolume");
    add_mixing(mixer);
    type_ids::bind_counted_class(mixer);
    for name in ["AVAudioOutputNode", "AVAudioInputNode"] {
        define_class_if_needed("AVAudioIONode");
        let end = define_class(name, "AVAudioIONode", 8);
        methods(
            end,
            &[
                ("presentationLatency", no_seconds as usize),
                ("isVoiceProcessingEnabled", runtime_no as usize),
                ("setVoiceProcessingEnabled:error:", runtime_no as usize),
            ],
        );
        type_ids::bind_counted_class(end);
    }
    add_mixing(runtime::class_named("AVAudioInputNode"));
    // Apple's recorded answer: the input node has the one bus the microphone is on.
    methods(
        runtime::class_named("AVAudioInputNode"),
        &[("numberOfInputs", one_input as usize)],
    );
    let source = define_class("AVAudioSourceNode", "AVAudioNode", 8);
    methods(
        source,
        &[
            ("initWithRenderBlock:", source_init as usize),
            ("initWithFormat:renderBlock:", source_init_with_format as usize),
        ],
    );
    add_mixing(source);
    type_ids::bind_counted_class(source);
    let sink = define_class("AVAudioSinkNode", "AVAudioNode", 8);
    methods(sink, &[("initWithReceiverBlock:", sink_init as usize)]);
    type_ids::bind_counted_class(sink);
    let destination = define_class("AVAudioMixingDestination", "NSObject", 8);
    add_mixing(destination);
    methods(destination, &[("connectionPoint", destination_point as usize)]);
    let point = define_class("AVAudioConnectionPoint", "NSObject", 8);
    methods(
        point,
        &[
            ("initWithNode:bus:", point_init as usize),
            ("node", point_node as usize),
            ("bus", point_bus as usize),
        ],
    );
    super::room_objects::register();
}

fn define_class_if_needed(name: &str) {
    if !lock().by_name.contains_key(name) {
        define_class(name, "AVAudioNode", 8);
    }
}

extern "C" fn runtime_no(_: Id, _: Sel) -> bool {
    false
}

// ----- Every node -----

fn engine_of(node: Id) -> Id {
    with_node(node, |node| node.engine).unwrap_or(0)
}

extern "C" fn engine(this: Id, _: Sel) -> Id {
    engine_of(this)
}

extern "C" fn reset(this: Id, _: Sel) {
    let news = with_node(this, super::player_objects::silence).unwrap_or_default();
    super::news::tell(news);
}

extern "C" fn number_of_inputs(this: Id, _: Sel) -> usize {
    /// Apple's mixers start with eight inputs and always have a free one.
    const FEWEST: usize = 8;
    with_node(this, |node| match &node.kind {
        Kind::Mixer | Kind::Room(_) => node.inputs.keys().max().map_or(0, |last| last + 2).max(FEWEST),
        Kind::Effect(_) | Kind::Output => 1,
        _ => 0,
    })
    .unwrap_or(0)
}

extern "C" fn one_input(_: Id, _: Sel) -> usize {
    1
}

extern "C" fn number_of_outputs(this: Id, _: Sel) -> usize {
    with_node(this, |node| !matches!(node.kind, Kind::Output) as usize).unwrap_or(0)
}

extern "C" fn input_format(this: Id, _: Sel, bus: usize) -> Id {
    let (rate, channels, is_mixer) = with_graph(|graph| {
        let node = graph.nodes.get(&this);
        let is_mixer = node.is_some_and(|node| matches!(node.kind, Kind::Mixer));
        let link = node.and_then(|node| node.inputs.get(&bus));
        let (rate, channels) = graph.shape(link.map_or(this, |link| link.from));
        (rate, channels, is_mixer)
    });
    if is_mixer {
        make_format_with_layout(standard(rate, channels as u32))
    } else {
        make_format(standard(rate, channels as u32))
    }
}

extern "C" fn output_format(this: Id, _: Sel, _bus: usize) -> Id {
    let (rate, channels, is_mixer) = with_graph(|graph| {
        let is_mixer = graph
            .nodes
            .get(&this)
            .is_some_and(|node| matches!(node.kind, Kind::Mixer));
        let (rate, channels) = graph.shape(this);
        (rate, channels, is_mixer)
    });
    if is_mixer {
        make_format_with_layout(standard(rate, channels as u32))
    } else {
        make_format(standard(rate, channels as u32))
    }
}

extern "C" fn no_name(_: Id, _: Sel, _bus: usize) -> Id {
    0
}

extern "C" fn no_seconds(_: Id, _: Sel) -> f64 {
    0.0
}

/// The frame number a node has reached, once its engine runs.
pub fn reached(node: Id) -> Option<Moment> {
    with_graph(|graph| {
        let engine = graph.engines.get(&graph.nodes.get(&node)?.engine)?;
        if !engine.running {
            return None;
        }
        let (rate, _) = graph.shape(node);
        let (out_rate, _) = graph.output_shape(graph.nodes.get(&node)?.engine);
        Some(Moment {
            frame: Some((engine.frame as f64 * rate / out_rate).round() as i64),
            rate,
            host: Some(now_nanos()),
        })
    })
}

extern "C" fn last_render_time(this: Id, _: Sel) -> Id {
    reached(this).map_or(0, make_time)
}

// ----- Taps -----

extern "C" fn install_tap(this: Id, selector: Sel, bus: usize, frames: u32, format: Id, block: usize) {
    if with_node(this, |node| node.tap.is_some()).unwrap_or(false) {
        return refuse("nullptr == Tap()");
    }
    let Some(block) = Handler::keep(block, None) else {
        return refuse("tapBlock != nil");
    };
    let own = output_format(this, selector, bus);
    // Samples are given as the node makes them; only how they lie in memory follows the wish.
    let same_shape = format_of(format)
        .zip(format_of(own))
        .is_some_and(|(asked, made)| asked.rate == made.rate && asked.channels == made.channels);
    let shape = with_graph(|graph| graph.shape(this));
    let tap = Tap::new(block, frames as usize, if same_shape { format } else { own }, shape);
    let left = with_node(this, |node| node.tap.replace(tap));
    drop(left);
}

extern "C" fn remove_tap(this: Id, _: Sel, _bus: usize) {
    if let Some(tap) = with_node(this, |node| node.tap.take()).flatten() {
        tap.listening.end();
    }
}

// ----- Mixing -----

/// Apple's `AVAudio3DPoint`: a place in the room that sounds are heard in, or three angles.
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct RoomPoint {
    pub x: f32,
    pub y: f32,
    pub z: f32,
}

impl From<[f32; 3]> for RoomPoint {
    fn from([x, y, z]: [f32; 3]) -> RoomPoint {
        RoomPoint { x, y, z }
    }
}

impl From<RoomPoint> for [f32; 3] {
    fn from(point: RoomPoint) -> [f32; 3] {
        [point.x, point.y, point.z].map(|part| if part.is_finite() { part } else { 0.0 })
    }
}

extern "C" fn position(this: Id, _: Sel) -> RoomPoint {
    with_node(node_behind(this), |node| node.place.into()).unwrap_or_default()
}

extern "C" fn set_position(this: Id, _: Sel, place: RoomPoint) {
    with_node(node_behind(this), |node| node.place = place.into());
}

/// The settings of the one connection to `mixer`. Every node here has one set for all of them.
extern "C" fn destination(this: Id, _: Sel, mixer: Id, bus: usize) -> Id {
    if !with_node(this, |node| node.outputs.contains(&(mixer, bus))).unwrap_or(false) {
        return 0;
    }
    let made = runtime::alloc_instance(runtime::class_named("AVAudioMixingDestination"));
    property_set(made, "source", this as u64);
    property_set_object(made, "point", make_point(mixer, bus));
    made
}

extern "C" fn destination_point(this: Id, _: Sel) -> Id {
    property_get(this, "point").unwrap_or(0) as Id
}

/// Makes an `AVAudioConnectionPoint`.
pub fn make_point(node: Id, bus: usize) -> Id {
    point_init(
        runtime::alloc_instance(runtime::class_named("AVAudioConnectionPoint")),
        0,
        node,
        bus,
    )
}

extern "C" fn point_init(this: Id, _: Sel, node: Id, bus: usize) -> Id {
    property_set(this, "node", node as u64);
    property_set(this, "bus", bus as u64);
    this
}

pub extern "C" fn point_node(this: Id, _: Sel) -> Id {
    property_get(this, "node").unwrap_or(0) as Id
}

pub extern "C" fn point_bus(this: Id, _: Sel) -> usize {
    property_get(this, "bus").unwrap_or(0) as usize
}

// ----- Mixers, sources and sinks -----

/// `MIXING` with the volume of the mix itself.
pub fn mixer_numbers() -> Vec<(&'static str, f64)> {
    let mut numbers = MIXING.to_vec();
    numbers.push(("outputVolume", 1.0));
    numbers
}

extern "C" fn mixer_init(this: Id, _: Sel) -> Id {
    make_node(this, Kind::Mixer, &mixer_numbers())
}

extern "C" fn next_input(this: Id, _: Sel) -> usize {
    with_node(this, |node| node.free_input()).unwrap_or(0)
}

pub(super) extern "C" fn room_init(this: Id, _: Sel) -> Id {
    make_node(this, Kind::Room(Box::<Room>::default()), &mixer_numbers())
}

extern "C" fn source_init(this: Id, selector: Sel, block: usize) -> Id {
    source_init_with_format(this, selector, 0, block)
}

extern "C" fn source_init_with_format(this: Id, _: Sel, format: Id, block: usize) -> Id {
    let Some(block) = Handler::keep(block, None) else {
        return 0;
    };
    let kind = Kind::Own {
        block,
        ready: Vec::new(),
    };
    make_node(this, kind, MIXING);
    if let Some(format) = format_of(format) {
        with_node(this, |node| {
            (node.rate, node.channels) = (format.rate, format.channels as usize);
        });
    }
    this
}

/// Nothing records here, so a sink is never called.
extern "C" fn sink_init(this: Id, _: Sel, _block: usize) -> Id {
    make_node(this, Kind::Quiet, &[])
}
