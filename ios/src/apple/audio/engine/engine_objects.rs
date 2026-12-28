//! `AVAudioEngine`: holds nodes, joins them, starts and stops, and renders on demand.
//!
//! Used by `super::register`. Uses `super::{buffers, formats, graph, node_objects, player_objects,
//! running, trouble}` and `crate::apple::audio::sound::start` for the loudspeaker.
//!
//! Main parts, in order: registration, the engine's own three nodes, attaching, connecting, asking
//! about connections, starting and stopping, and manual rendering.

use super::buffers::{samples_of, Samples};
use super::formats::{format_of, is_sound, is_usable_rate, make_format, standard};
use super::graph::{with_graph, with_node, Engine, Kind, Manual};
use super::input;
use super::news;
use super::node_objects::{make_node, make_point, mixer_numbers, point_bus, point_node, MIXING};
use super::player_objects::silence;
use super::running::{make, wait_for_sources};
use super::trouble::{refuse, report};
use crate::apple::audio::microphone;
use crate::apple::audio::sound;
use crate::apple::core_data::collections;
use crate::apple::shared::counted;
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple::shared::type_ids;
use crate::apple_objects::runtime::{self, Id, Sel};
use crate::apple_system::mach::BlockHeader;
use crate::loader::symbols::{leak, lookup};
use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;

/// `AVAudioEngineManualRenderingError`.
const ERROR_INITIALIZED: i32 = -80802;
const ERROR_NOT_RUNNING: i32 = -80801;
const ERROR_INVALID_MODE: i32 = -80800;
/// `AVAudioEngineManualRenderingStatus`.
const STATUS_ERROR: isize = -1;
const STATUS_SUCCESS: isize = 0;

const BLOCK_IS_GLOBAL: i32 = 1 << 28;

/// The block `manualRenderingBlock` hands out: its engine follows the usual block head.
///
/// It is never freed, so a game that calls it after its engine is gone gets an error.
#[repr(C)]
struct RenderingBlock {
    header: BlockHeader,
    engine: AtomicUsize,
}

/// The block made for each engine that has been asked for one.
static RENDERING_BLOCKS: Mutex<Option<HashMap<Id, usize>>> = Mutex::new(None);

const BOTH_ATTACHED: &str = "[_nodes containsObject: node1] && [_nodes containsObject: node2]";

pub(super) fn register() {
    let class = define_class("AVAudioEngine", "NSObject", 8);
    methods(
        class,
        &[
            ("init", init as usize),
            ("mainMixerNode", main_mixer as usize),
            ("outputNode", output_node as usize),
            ("inputNode", input_node as usize),
            ("attachNode:", attach as usize),
            ("detachNode:", detach as usize),
            ("attachedNodes", attached as usize),
            ("connect:to:format:", connect as usize),
            ("connect:to:fromBus:toBus:format:", connect_buses as usize),
            ("connect:toConnectionPoints:fromBus:format:", connect_points as usize),
            ("disconnectNodeInput:", disconnect_input as usize),
            ("disconnectNodeInput:bus:", disconnect_input_bus as usize),
            ("disconnectNodeOutput:", disconnect_output as usize),
            ("disconnectNodeOutput:bus:", disconnect_output as usize),
            ("inputConnectionPointForNode:inputBus:", input_point as usize),
            ("outputConnectionPointsForNode:outputBus:", output_points as usize),
            ("prepare", prepare as usize),
            ("startAndReturnError:", start as usize),
            ("pause", pause as usize),
            ("stop", stop as usize),
            ("reset", reset as usize),
            ("isRunning", is_running as usize),
            ("isAutoShutdownEnabled", auto_shutdown as usize),
            ("setAutoShutdownEnabled:", set_auto_shutdown as usize),
            (
                "enableManualRenderingMode:format:maximumFrameCount:error:",
                enable_manual as usize,
            ),
            ("disableManualRenderingMode", disable_manual as usize),
            ("renderOffline:toBuffer:error:", render_offline as usize),
            ("manualRenderingBlock", manual_block as usize),
            ("isInManualRenderingMode", is_manual as usize),
            ("manualRenderingMode", manual_mode as usize),
            ("manualRenderingFormat", manual_format as usize),
            ("manualRenderingMaximumFrameCount", manual_most as usize),
            ("manualRenderingSampleTime", manual_frame as usize),
        ],
    );
    type_ids::bind_counted_class(class);
}

extern "C" fn init(this: Id, _: Sel) -> Id {
    with_graph(|graph| graph.engines.insert(this, Engine::default()));
    if !counted::is_tracked(this) {
        counted::track(this, |gone| {
            stop(gone, 0);
            forget_block(gone);
            let engine = with_graph(|graph| graph.engines.remove(&gone));
            for node in engine.map(|engine| engine.nodes).unwrap_or_default() {
                leave(node);
            }
        });
    }
    this
}

/// Reads or changes an engine; other objects give the plain answer.
fn with_engine<T: Default>(this: Id, work: impl FnOnce(&mut Engine) -> T) -> T {
    with_graph(|graph| graph.engines.get_mut(&this).map(work)).unwrap_or_default()
}

// ----- The engine's own nodes -----

/// Makes one of the engine's own nodes and attaches it.
fn own_node(this: Id, class: &str, kind: Kind, numbers: &[(&'static str, f64)]) -> Id {
    let node = make_node(runtime::alloc_instance(runtime::class_named(class)), kind, numbers);
    attach(this, 0, node);
    // The engine's list now holds it.
    counted::release(node);
    node
}

extern "C" fn output_node(this: Id, _: Sel) -> Id {
    let known = with_engine(this, |engine| engine.output);
    if known != 0 {
        return known;
    }
    let node = own_node(this, "AVAudioOutputNode", Kind::Output, &[]);
    with_engine(this, |engine| engine.output = node);
    node
}

extern "C" fn main_mixer(this: Id, selector: Sel) -> Id {
    let known = with_engine(this, |engine| engine.mixer);
    if known != 0 {
        return known;
    }
    let output = output_node(this, selector);
    let node = own_node(this, "AVAudioMixerNode", Kind::Mixer, &mixer_numbers());
    with_graph(|graph| {
        if let Some(engine) = graph.engines.get_mut(&this) {
            engine.mixer = node;
        }
        // A game may have led its own node to the output already.
        if graph.nodes.get(&output).is_some_and(|output| output.inputs.is_empty()) {
            graph.join(node, output, 0);
        }
    });
    node
}

extern "C" fn input_node(this: Id, _: Sel) -> Id {
    let known = with_engine(this, |engine| engine.input);
    if known != 0 {
        return known;
    }
    let present = microphone::present();
    let kind = if present {
        Kind::Microphone {
            ready: Vec::new(),
            primed: false,
        }
    } else {
        crate::log!("AVAudioEngine: the microphone is asked for; it hears silence here");
        Kind::Quiet
    };
    let node = own_node(this, "AVAudioInputNode", kind, MIXING);
    with_graph(|graph| {
        let (mut rate, _) = graph.output_shape(this);
        if present {
            rate = microphone::RATE;
        }
        if let Some(node) = graph.nodes.get_mut(&node) {
            (node.rate, node.channels) = (rate, 1);
        }
        if let Some(engine) = graph.engines.get_mut(&this) {
            engine.input = node;
        }
    });
    input::listen(this);
    node
}

// ----- Attaching -----

extern "C" fn attach(this: Id, _: Sel, node: Id) {
    let before = with_graph(|graph| {
        if !graph.engines.contains_key(&this) {
            return None;
        }
        let known = graph.nodes.get_mut(&node)?;
        Some(std::mem::replace(&mut known.engine, this))
    });
    match before {
        None => return refuse("node != nil"),
        Some(before) if before == this => return,
        Some(0) => {}
        // A node belongs to one engine: it leaves the other first. The reference moves with it.
        Some(before) => {
            with_graph(|graph| {
                graph.part_all(node);
                if let Some(engine) = graph.engines.get_mut(&before) {
                    engine.forget(node);
                }
            });
            with_engine(this, |engine| engine.nodes.push(node));
            return;
        }
    }
    counted::retain(node);
    with_engine(this, |engine| engine.nodes.push(node));
}

/// Ends a node's part in its engine and gives up the engine's hold on it.
fn leave(node: Id) {
    let news = with_graph(|graph| {
        graph.part_all(node);
        let Some(node) = graph.nodes.get_mut(&node) else {
            return Vec::new();
        };
        node.engine = 0;
        silence(node)
    });
    news::tell(news);
    counted::release(node);
}

extern "C" fn detach(this: Id, _: Sel, node: Id) {
    let was_here = with_engine(this, |engine| {
        let before = engine.nodes.len();
        engine.forget(node);
        engine.nodes.len() < before
    });
    if !was_here {
        return refuse("[_nodes containsObject: node]");
    }
    wait_for_sources(&[node]);
    leave(node);
}

extern "C" fn attached(this: Id, _: Sel) -> Id {
    let nodes = with_engine(this, |engine| engine.nodes.clone());
    runtime::send(
        runtime::class_named("NSSet"),
        "setWithArray:",
        &[collections::array_autoreleased(&nodes)],
    )
}

// ----- Connecting -----

/// Leads `from` to every one of `targets`; without a bus it takes a mixer's first free one.
fn lead(this: Id, from: Id, targets: &[(Id, Option<usize>)], format: Id) {
    let format = format_of(format);
    let here = with_graph(|graph| {
        let Some(engine) = graph.engines.get(&this) else {
            return false;
        };
        let mut ends = targets.iter().map(|(to, _)| to).chain([&from]);
        if !ends.all(|end| engine.nodes.contains(end)) {
            return false;
        }
        graph.part_outputs(from);
        if let (Some(node), Some(format)) = (graph.nodes.get_mut(&from), format) {
            (node.rate, node.channels) = (format.rate, format.channels as usize);
        }
        for &(to, bus) in targets {
            let bus = bus.unwrap_or_else(|| {
                let node = graph.nodes.get(&to).filter(|node| node.is_mixing());
                node.map_or(0, |node| node.free_input())
            });
            graph.join(from, to, bus);
        }
        true
    });
    if !here {
        refuse(BOTH_ATTACHED);
    }
}

extern "C" fn connect(this: Id, _: Sel, from: Id, to: Id, format: Id) {
    lead(this, from, &[(to, None)], format);
}

extern "C" fn connect_buses(this: Id, _: Sel, from: Id, to: Id, _from_bus: usize, to_bus: usize, format: Id) {
    lead(this, from, &[(to, Some(to_bus))], format);
}

extern "C" fn connect_points(this: Id, _: Sel, from: Id, points: Id, _bus: usize, format: Id) {
    let targets: Vec<(Id, Option<usize>)> = collections::array_items(points)
        .into_iter()
        .map(|point| (point_node(point, 0), Some(point_bus(point, 0))))
        .collect();
    lead(this, from, &targets, format);
}

extern "C" fn disconnect_input(_: Id, _: Sel, node: Id) {
    with_graph(|graph| {
        let buses: Vec<usize> = graph
            .nodes
            .get(&node)
            .map(|node| node.inputs.keys().copied().collect())
            .unwrap_or_default();
        buses.into_iter().for_each(|bus| graph.part_input(node, bus));
    });
}

extern "C" fn disconnect_input_bus(_: Id, _: Sel, node: Id, bus: usize) {
    with_graph(|graph| graph.part_input(node, bus));
}

extern "C" fn disconnect_output(_: Id, _: Sel, node: Id) {
    with_graph(|graph| graph.part_outputs(node));
}

extern "C" fn input_point(_: Id, _: Sel, node: Id, bus: usize) -> Id {
    let from = with_node(node, |node| node.inputs.get(&bus).map(|link| link.from)).flatten();
    from.map_or(0, |from| make_point(from, 0))
}

extern "C" fn output_points(_: Id, _: Sel, node: Id, _bus: usize) -> Id {
    let outputs = with_node(node, |node| node.outputs.clone()).unwrap_or_default();
    let points: Vec<Id> = outputs.into_iter().map(|(to, bus)| make_point(to, bus)).collect();
    collections::array_from(&points)
}

// ----- Starting and stopping -----

extern "C" fn prepare(_: Id, _: Sel) {}

extern "C" fn start(this: Id, _: Sel, _error: *mut Id) -> bool {
    let (has_end, manual) = with_engine(this, |engine| {
        (engine.output != 0 || engine.input != 0, engine.manual.is_some())
    });
    if !has_end {
        refuse("inputNode != nullptr || outputNode != nullptr");
        return false;
    }
    if !manual {
        sound::start();
    }
    with_engine(this, |engine| engine.running = true);
    input::listen(this);
    true
}

extern "C" fn pause(this: Id, _: Sel) {
    input::deafen(this);
    let nodes = with_engine(this, |engine| {
        engine.running = false;
        engine.nodes.clone()
    });
    wait_for_sources(&nodes);
}

extern "C" fn stop(this: Id, selector: Sel) {
    pause(this, selector);
    reset(this, selector);
}

extern "C" fn reset(this: Id, _: Sel) {
    let news = with_graph(|graph| {
        let nodes = graph.engines.get(&this).map(|engine| engine.nodes.clone());
        let mut news = Vec::new();
        for node in nodes.unwrap_or_default() {
            if let Some(node) = graph.nodes.get_mut(&node) {
                news.extend(silence(node));
            }
        }
        news
    });
    news::tell(news);
}

extern "C" fn is_running(this: Id, _: Sel) -> bool {
    with_engine(this, |engine| engine.running)
}

extern "C" fn auto_shutdown(this: Id, _: Sel) -> bool {
    property_get(this, "autoShutdown").unwrap_or(0) != 0
}

extern "C" fn set_auto_shutdown(this: Id, _: Sel, wanted: u8) {
    property_set(this, "autoShutdown", (wanted != 0) as u64);
}

// ----- Manual rendering -----

extern "C" fn enable_manual(this: Id, _: Sel, mode: isize, format: Id, most_frames: u32, error: *mut Id) -> bool {
    let Some(shape) = format_of(format).filter(|format| is_usable_rate(format.rate) && is_sound(format)) else {
        return report(error, ERROR_INVALID_MODE, "manual rendering needs a format");
    };
    if with_engine(this, |engine| engine.running) {
        return report(
            error,
            ERROR_INITIALIZED,
            "manual rendering can't begin while the engine runs",
        );
    }
    property_set_object(this, "manualFormat", format);
    with_engine(this, |engine| {
        engine.frame = 0;
        engine.manual = Some(Manual {
            rate: shape.rate,
            channels: (shape.channels as usize).min(2),
            most_frames,
            realtime: mode != 0,
        });
    });
    true
}

extern "C" fn disable_manual(this: Id, selector: Sel) {
    stop(this, selector);
    with_engine(this, |engine| engine.manual = None);
}

extern "C" fn render_offline(this: Id, _: Sel, frames: u32, buffer: Id, error: *mut Id) -> isize {
    let (running, manual) = with_engine(this, |engine| (engine.running, engine.manual));
    let (Some(manual), Some(samples)) = (manual, samples_of(buffer)) else {
        report(error, ERROR_INVALID_MODE, "the engine is not in manual rendering mode");
        return STATUS_ERROR;
    };
    if !running {
        report(error, ERROR_NOT_RUNNING, "the engine is not running");
        return STATUS_ERROR;
    }
    let frames = frames.min(manual.most_frames).min(samples.capacity as u32) as usize;
    render_into(this, &samples, frames);
    STATUS_SUCCESS
}

/// Renders the engine's next `frames` frames into `samples`.
fn render_into(engine: Id, samples: &Samples, frames: usize) {
    let (channels, made) = match make(engine, frames, true) {
        Some(block) => (block.channels, block.samples),
        None => (1, vec![0.0; frames]),
    };
    samples.write(0, channels, &made);
    samples.set_length(frames);
}

extern "C" fn manual_block(this: Id, _: Sel) -> usize {
    if with_engine(this, |engine| engine.manual.is_none()) {
        return 0;
    }
    let mut blocks = RENDERING_BLOCKS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    *blocks.get_or_insert_with(HashMap::new).entry(this).or_insert_with(|| {
        let descriptor = leak([0usize, size_of::<RenderingBlock>(), 0, 0]) as *const [usize; 4];
        leak(RenderingBlock {
            header: BlockHeader {
                isa: lookup("__NSConcreteGlobalBlock").map_or(0, |(address, _)| address),
                flags: BLOCK_IS_GLOBAL,
                reserved: 0,
                invoke: render_block as usize,
                descriptor,
            },
            engine: AtomicUsize::new(this),
        }) as usize
    })
}

fn forget_block(engine: Id) {
    let mut blocks = RENDERING_BLOCKS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(block) = blocks.as_mut().and_then(|blocks| blocks.remove(&engine)) {
        unsafe { (*(block as *const RenderingBlock)).engine.store(0, Ordering::Release) };
    }
}

/// `AVAudioEngineManualRenderingBlock`: renders into the caller's C buffer list.
extern "C" fn render_block(block: *const RenderingBlock, frames: u32, list: *mut u8, error: *mut i32) -> isize {
    let fail = |code: i32| {
        if !error.is_null() {
            unsafe { *error = code };
        }
        STATUS_ERROR
    };
    let engine = unsafe { (*block).engine.load(Ordering::Acquire) };
    let (running, manual) = with_engine(engine, |engine| (engine.running, engine.manual));
    let Some(manual) = manual else {
        return fail(ERROR_INVALID_MODE);
    };
    if !running {
        return fail(ERROR_NOT_RUNNING);
    }
    let format = format_of(manual_format(engine, 0));
    let Some(samples) = format.and_then(|format| unsafe { Samples::wrap(format, list, 0) }) else {
        return fail(ERROR_INVALID_MODE);
    };
    let frames = frames.min(manual.most_frames).min(samples.capacity as u32) as usize;
    render_into(engine, &samples, frames);
    // The caller's list says how much was filled.
    let entries = list.cast::<u64>();
    let bytes = (frames * samples.format.bytes_per_frame as usize) as u32;
    let count = unsafe { entries.cast::<u32>().read() } as usize;
    for buffer in 0..count.min(samples.format.channels as usize) {
        unsafe { entries.add(1 + buffer * 2).cast::<u32>().add(1).write(bytes) };
    }
    if !error.is_null() {
        unsafe { *error = 0 };
    }
    STATUS_SUCCESS
}

extern "C" fn is_manual(this: Id, _: Sel) -> bool {
    with_engine(this, |engine| engine.manual.is_some())
}

extern "C" fn manual_mode(this: Id, _: Sel) -> isize {
    with_engine(this, |engine| {
        engine.manual.is_some_and(|manual| manual.realtime) as isize
    })
}

extern "C" fn manual_format(this: Id, _: Sel) -> Id {
    match with_engine(this, |engine| engine.manual.is_some()) {
        true => property_get(this, "manualFormat").unwrap_or(0) as Id,
        false => {
            let (rate, channels) = with_graph(|graph| graph.output_shape(this));
            make_format(standard(rate, channels as u32))
        }
    }
}

extern "C" fn manual_most(this: Id, _: Sel) -> u32 {
    with_engine(this, |engine| engine.manual.map_or(0, |manual| manual.most_frames))
}

extern "C" fn manual_frame(this: Id, _: Sel) -> i64 {
    with_engine(this, |engine| engine.frame)
}
