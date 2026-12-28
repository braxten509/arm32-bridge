//! Audio graph (`AUGraph`) and `AudioComponent` state, lifecycle, and symbol registration.
//!
//! Used by `sound::register`, `sound::unit_controls`, and `sound::graph_render` to track graphs,
//! mixer/output units, per-bus input formats, and render-thread synchronization. Uses
//! `loader::symbols` and `sound::{four_cc, start}`.
//!
//! Main parts, in order: property/status constants and graph statics, `Kind`/`Input`/`Unit`/`Graph`
//! types, `register()`, shared graph helpers, and C ABI graph and component functions.

use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::{AtomicI32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use super::{four_cc, graph_extras, input_unit, start, unit_controls};
use crate::loader::symbols::{leak, Registry};

/// iOS's default maximum frames per render call.
pub(super) const DEFAULT_MAX_FRAMES: u32 = 1156;
pub(super) const MAX_CHANNELS: usize = 8;
pub(super) const OUTPUT_IS_SILENCE: u32 = 1 << 4;

pub(super) const STREAM_FORMAT: u32 = 8;
pub(super) const ELEMENT_COUNT: u32 = 11;
pub(super) const MAXIMUM_FRAMES_PER_SLICE: u32 = 14;
pub(super) const SET_RENDER_CALLBACK: u32 = 23;
pub(super) const INPUT_SCOPE: u32 = 1;
pub(super) const OUTPUT_SCOPE: u32 = 2;

pub(super) const PARAMETER_ERROR: i32 = -50;
pub(super) const NODE_NOT_FOUND: i32 = -10866;
pub(super) const FORMAT_NOT_SUPPORTED: i32 = -10868;
pub(super) const INVALID_PROPERTY: i32 = -10879;

pub(super) const FLAG_FLOAT: u32 = 0x1;
pub(super) const FLAG_BIG_ENDIAN: u32 = 0x2;
pub(super) const FLAG_SIGNED: u32 = 0x4;
pub(super) const FLAG_NON_INTERLEAVED: u32 = 0x20;

static GRAPH: Mutex<Option<Graph>> = Mutex::new(None);
static GENERATION: AtomicU64 = AtomicU64::new(1);

/// The sound thread's turn in one graph's callbacks. Its owner is the thread's number: positive while
/// it renders, negative when somebody also waits for it to stop, and 0 when free.
pub(super) struct RenderTurn(Option<Arc<AtomicI32>>);

impl Drop for RenderTurn {
    fn drop(&mut self) {
        let Some(owner) = &self.0 else { return };
        if owner.swap(0, Ordering::Release) < 0 {
            unsafe {
                libc::syscall(
                    libc::SYS_futex,
                    owner.as_ptr(),
                    libc::FUTEX_WAKE | libc::FUTEX_PRIVATE_FLAG,
                    i32::MAX,
                );
            }
        }
    }
}

pub(super) fn begin_render(graph: usize, unit: usize, bus: u32, input: &Input, manual: bool) -> Option<RenderTurn> {
    let mut guard = GRAPH.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let state = guard.as_mut()?;
    let unit = state.units.get(&unit)?;
    let current = unit.inputs.get(&bus)?;
    if (!manual && !state.running.get(&graph).copied().unwrap_or(false))
        || !current.enabled
        || current.callback != input.callback
        || current.generation != input.generation
    {
        return None;
    }
    let owner = state.rendering.get(&graph)?;
    let me = unsafe { libc::gettid() };
    match owner.compare_exchange(0, me, Ordering::Acquire, Ordering::Relaxed) {
        Ok(_) => Some(RenderTurn(Some(Arc::clone(owner)))),
        Err(owner) if manual && owner.abs() == me => Some(RenderTurn(None)),
        Err(_) => None,
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum Kind {
    Output,
    Mixer3D,
    MixerMulti,
    Other,
}

/// One input of a unit: a mixer bus, or the output unit's own input.
#[derive(Clone, Debug)]
pub(super) struct Input {
    pub(super) callback: usize,
    pub(super) data: usize,
    pub(super) rate: f64,
    pub(super) channels: u32,
    pub(super) bits: u32,
    pub(super) flags: u32,
    /// Bytes from one frame to the next (in one buffer).
    pub(super) stride: u32,
    pub(super) enabled: bool,
    /// Linear volume.
    pub(super) gain: f32,
    /// 3D mixer: direction in degrees (0 ahead, 90 right) and distance.
    pub(super) azimuth: f32,
    pub(super) distance: f32,
    /// Multichannel mixer: `-1.0` (left) to `1.0` (right).
    pub(super) pan: f32,
    /// Playback speed (3D mixer's playback rate).
    pub(super) speed: f32,
    /// Changes when the sound on this input is replaced so stale buffered samples drop.
    pub(super) generation: u64,
}

impl Default for Input {
    fn default() -> Self {
        Input {
            callback: 0,
            data: 0,
            rate: 44100.0,
            channels: 2,
            bits: 16,
            flags: 0xC,
            stride: 4,
            enabled: true,
            gain: 1.0,
            azimuth: 0.0,
            distance: 0.0,
            pan: 0.0,
            speed: 1.0,
            generation: 0,
        }
    }
}

impl Input {
    /// Left/right placement (`-1.0..=1.0`) and linear volume for `kind`.
    pub(super) fn placement(&self, kind: Kind) -> (f32, f32) {
        match kind {
            Kind::Mixer3D => {
                // Apple's default "inverse" distance curve, reference distance 1.
                let distance = if self.distance > 1.0 { 1.0 / self.distance } else { 1.0 };
                (self.azimuth.to_radians().sin().clamp(-1.0, 1.0), self.gain * distance)
            }
            Kind::MixerMulti => (self.pan, self.gain),
            _ => (0.0, self.gain),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) struct NodeConnection {
    pub(super) source_node: i32,
    pub(super) source_output: u32,
    pub(super) dest_node: i32,
    pub(super) dest_input: u32,
}

pub(super) struct Unit {
    pub(super) kind: Kind,
    pub(super) graph: usize,
    pub(super) description: [u32; 5],
    pub(super) inputs: BTreeMap<u32, Input>,
    pub(super) master: f32,
    /// Maximum frames requested in one render call (`kAudioUnitProperty_MaximumFramesPerSlice`).
    pub(super) max_frames: u32,
    pub(super) component_handle: usize,
    pub(super) property_listeners: Vec<(u32, usize, usize)>,
    pub(super) render_notifies: Vec<(usize, usize)>,
    /// The sides (scope and element) the game told to bring their own buffers.
    pub(super) not_allocating: Vec<(u32, u32)>,
}

#[derive(Default)]
pub(super) struct Graph {
    pub(super) units: HashMap<usize, Unit>,
    pub(super) nodes: HashMap<i32, usize>,
    pub(super) graph_nodes: HashMap<usize, Vec<i32>>,
    pub(super) connections: HashMap<usize, Vec<NodeConnection>>,
    pub(super) unit_connections: BTreeMap<(usize, u32), (usize, u32)>,
    pub(super) graph_notifies: HashMap<usize, Vec<(usize, usize)>>,
    pub(super) open: HashMap<usize, bool>,
    pub(super) initialized: HashMap<usize, bool>,
    /// Graphs keyed by handle and whether each is currently running.
    pub(super) running: HashMap<usize, bool>,
    rendering: HashMap<usize, Arc<AtomicI32>>,
}

/// Registers all `AUGraph*`, `AudioUnit*`, `AudioComponent*`, `AudioOutputUnit*`, and `CAShow` symbols.
pub(super) fn register(registry: &mut Registry) {
    registry.function("NewAUGraph", new_graph as usize);
    registry.function("AUGraphAddNode", graph_add_node as usize);
    registry.function("AUGraphNodeInfo", graph_node_info as usize);
    registry.function("AUGraphOpen", graph_open as usize);
    registry.function("AUGraphInitialize", graph_initialize as usize);
    registry.function("AUGraphUpdate", return_ok as usize);
    registry.function("AUGraphStart", graph_start as usize);
    registry.function("AUGraphStop", graph_stop as usize);
    registry.function("AUGraphIsRunning", graph_is_running as usize);
    registry.function("AUGraphUninitialize", graph_uninitialize as usize);
    registry.function("AUGraphClose", graph_close as usize);
    registry.function("DisposeAUGraph", graph_dispose as usize);
    registry.function("AUGraphConnectNodeInput", graph_connect as usize);
    registry.function("AUGraphSetNodeInputCallback", graph_set_node_input_callback as usize);
    registry.function("AudioUnitSetProperty", unit_controls::unit_set_property as usize);
    registry.function("AudioUnitGetProperty", unit_controls::unit_get_property as usize);
    registry.function("AudioUnitSetParameter", unit_controls::unit_set_parameter as usize);
    registry.function("AudioUnitGetParameter", unit_controls::unit_get_parameter as usize);
    registry.function("AudioUnitInitialize", unit_initialize as usize);
    registry.function("AudioUnitUninitialize", unit_uninitialize as usize);
    registry.function("AudioUnitRender", unit_controls::unit_render as usize);
    registry.function("AudioComponentFindNext", component_find_next as usize);
    registry.function("AudioComponentGetDescription", component_get_description as usize);
    registry.function("AudioComponentInstanceNew", component_instance_new as usize);
    registry.function("AudioComponentInstanceDispose", component_instance_dispose as usize);
    registry.function("AudioOutputUnitStart", unit_start as usize);
    registry.function("AudioOutputUnitStop", unit_stop as usize);
    registry.function("CAShow", return_ok as usize);
    graph_extras::register(registry);
}

pub(super) fn with_graph<Output>(work: impl FnOnce(&mut Graph) -> Output) -> Output {
    let mut guard = GRAPH.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    work(guard.get_or_insert_with(Graph::default))
}

/// Looks at the graphs, if there are any. Nobody holds them longer than a look, so the sound thread
/// waits rather than leaving a gap.
pub(super) fn try_graph<Output>(work: impl FnOnce(&Graph) -> Output) -> Option<Output> {
    let guard = GRAPH.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    guard.as_ref().map(work)
}

pub(super) fn with_input<Output>(unit: usize, element: u32, work: impl FnOnce(&mut Input) -> Output) -> Option<Output> {
    with_graph(|graph| {
        graph
            .units
            .get_mut(&unit)
            .map(|unit_entry| work(unit_entry.inputs.entry(element).or_default()))
    })
}

pub(super) fn next_generation() -> u64 {
    GENERATION.fetch_add(1, Ordering::Relaxed)
}

pub(super) extern "C" fn new_graph(graph: *mut usize) -> i32 {
    if graph.is_null() {
        return PARAMETER_ERROR;
    }
    let handle = leak([0usize; 8]);
    with_graph(|state| {
        state.running.insert(handle, false);
        state.rendering.entry(handle).or_default();
        state.open.insert(handle, false);
        state.initialized.insert(handle, false);
        state.graph_nodes.insert(handle, Vec::new());
    });
    unsafe { *graph = handle };
    0
}

pub(super) extern "C" fn graph_add_node(graph: usize, description: *const u32, node: *mut i32) -> i32 {
    if node.is_null() || description.is_null() {
        return PARAMETER_ERROR;
    }
    let mut words = [0u32; 5];
    words.copy_from_slice(unsafe { std::slice::from_raw_parts(description, 5) });
    let (_, id) = add_unit(Some(graph), words, 0);
    unsafe { *node = id };
    0
}

pub(super) extern "C" fn graph_node_info(_graph: usize, node: i32, description: *mut u32, unit: *mut usize) -> i32 {
    let Some((found, words)) = with_graph(|state| {
        state
            .nodes
            .get(&node)
            .map(|&unit_id| (unit_id, state.units[&unit_id].description))
    }) else {
        return NODE_NOT_FOUND;
    };
    if !description.is_null() {
        unsafe { std::ptr::copy_nonoverlapping(words.as_ptr(), description, 5) };
    }
    if !unit.is_null() {
        unsafe { *unit = found };
    }
    0
}

pub(super) extern "C" fn graph_set_node_input_callback(
    _graph: usize,
    node: i32,
    bus: u32,
    callback: *const usize,
) -> i32 {
    let (function, data) = if callback.is_null() {
        (0, 0)
    } else {
        unsafe { (*callback, *callback.add(1)) }
    };
    let Some(unit) = with_graph(|state| state.nodes.get(&node).copied()) else {
        return NODE_NOT_FOUND;
    };
    with_input(unit, bus, |input| {
        input.callback = function;
        input.data = data;
        input.generation = next_generation();
    });
    0
}

pub(super) extern "C" fn graph_start(graph: usize) -> i32 {
    with_graph(|state| {
        state.rendering.entry(graph).or_default();
        state.running.insert(graph, true);
    });
    crate::log!("audio: graph started");
    start();
    input_unit::started(graph);
    0
}

/// `DisposeAUGraph`: removes the graph's units and waits so no callback runs afterward.
pub(super) extern "C" fn graph_dispose(graph: usize) -> i32 {
    input_unit::gone(graph);
    let owner = with_graph(|state| {
        state.running.remove(&graph);
        state.open.remove(&graph);
        state.initialized.remove(&graph);
        state.graph_nodes.remove(&graph);
        state.connections.remove(&graph);
        state.graph_notifies.remove(&graph);
        let gone: Vec<usize> = state
            .units
            .iter()
            .filter(|(_, unit_entry)| unit_entry.graph == graph)
            .map(|(&unit_id, _)| unit_id)
            .collect();
        for unit in &gone {
            state.units.remove(unit);
        }
        state.nodes.retain(|_, unit| !gone.contains(unit));
        state
            .unit_connections
            .retain(|(destination, _), (source, _)| !gone.contains(destination) && !gone.contains(source));
        state.rendering.remove(&graph)
    });
    wait_for_render(owner);
    0
}

fn wait_for_render(owner: Option<Arc<AtomicI32>>) {
    let Some(owner) = owner else { return };
    let me = unsafe { libc::gettid() };
    loop {
        let rendering = owner.load(Ordering::Acquire);
        if rendering == 0 || rendering.abs() == me {
            return;
        }
        let waiting = -rendering.abs();
        if owner
            .compare_exchange(rendering, waiting, Ordering::Relaxed, Ordering::Relaxed)
            .is_ok()
        {
            unsafe {
                libc::syscall(
                    libc::SYS_futex,
                    owner.as_ptr(),
                    libc::FUTEX_WAIT | libc::FUTEX_PRIVATE_FLAG,
                    waiting,
                    std::ptr::null::<libc::timespec>(),
                );
            }
        }
    }
}

fn kind_of(description: &[u32; 5]) -> Kind {
    match (&four_cc(description[0])[..], &four_cc(description[1])[..]) {
        ("auou", _) => Kind::Output,
        ("aumx", "3dem") => Kind::Mixer3D,
        ("aumx", "mcmx") => Kind::MixerMulti,
        _ => Kind::Other,
    }
}

/// Creates a unit in `graph` (`None` creates a standalone unit) and returns `(unit, node_id)`.
fn add_unit(graph: Option<usize>, description: [u32; 5], component_handle: usize) -> (usize, i32) {
    static NEXT: AtomicI32 = AtomicI32::new(1);
    let kind = kind_of(&description);
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    let unit = leak([0usize; 4]);
    let owner_graph = graph.unwrap_or(unit);
    with_graph(|state| {
        state.units.insert(
            unit,
            Unit {
                kind,
                graph: owner_graph,
                description,
                inputs: BTreeMap::new(),
                master: 1.0,
                max_frames: DEFAULT_MAX_FRAMES,
                component_handle,
                property_listeners: Vec::new(),
                render_notifies: Vec::new(),
                not_allocating: Vec::new(),
            },
        );
        state.nodes.insert(id, unit);
        if let Some(graph_handle) = graph {
            state.graph_nodes.entry(graph_handle).or_default().push(id);
        } else {
            state.running.insert(unit, false);
            state.rendering.entry(unit).or_default();
        }
    });
    if kind == Kind::Other {
        crate::log!(
            "audio: a {}/{} unit isn't supported; it stays silent",
            four_cc(description[0]),
            four_cc(description[1])
        );
    }
    (unit, id)
}

/// Built-in runnable AudioComponents in Apple's order, with Apple's exact names and versions.
pub(super) const BUILTIN_COMPONENTS: &[(&[u8; 4], &[u8; 4], u32, &str)] = &[
    (b"adec", b".mp3", 0x0001_0101, "MPEG Layer 3 Decoder"),
    (b"adec", b"aac ", 0x0001_0701, "MPEG-4 AAC Decoder"),
    (b"adec", b"alac", 0x0001_0101, "Apple Lossless Decoder"),
    (b"adec", b"flac", 0x0001_0000, "FLAC Decoder"),
    (b"adec", b"ima4", 0x0001_0101, "Apple IMA4 Decoder"),
    (b"adec", b"opus", 0x0001_0100, "Opus Decoder"),
    (b"aenc", b"aac ", 0x0001_0701, "MPEG-4 AAC Encoder"),
    (b"aenc", b"alac", 0x0001_0101, "Apple Lossless Encoder"),
    (b"aufc", b"conv", 0x0001_0000, "Apple: AUConverter"),
    (b"aufc", b"nutp", 0x0001_0000, "Apple: AUNewTimePitch"),
    (b"aufc", b"vari", 0x0001_0000, "Apple: AUVarispeed"),
    (b"aufx", b"dely", 0x0001_0000, "Apple: AUDelay"),
    (b"aufx", b"dist", 0x0001_0000, "Apple: AUDistortion"),
    (b"aufx", b"nbeq", 0x0001_0000, "Apple: AUNBandEQ"),
    (b"aufx", b"rvb2", 0x0001_0000, "Apple: AUReverb2"),
    (b"aumu", b"msyn", 0x0001_0000, "Apple: AUMIDISynth"),
    (b"aumu", b"samp", 0x0001_0000, "Apple: AUSampler"),
    (b"aumx", b"3dem", 0x0001_0608, "Apple: AUSpatialMixer"),
    (b"aumx", b"mcmx", 0x0001_0000, "Apple: AUMultiChannelMixer"),
    (b"auou", b"genr", 0x0001_0000, "Apple: Generic Output"),
    (b"auou", b"rioc", 0x0001_0000, "Apple: AURemoteIO"),
    (b"auou", b"vpio", 0x0001_0100, "Apple: AUVoiceIO"),
];

/// Returns the supported AudioComponent descriptors in Apple's order.
pub(super) fn components() -> &'static [usize] {
    static MADE: OnceLock<Vec<usize>> = OnceLock::new();
    MADE.get_or_init(|| {
        let appl = u32::from_be_bytes(*b"appl");
        BUILTIN_COMPONENTS
            .iter()
            .map(|&(kind, sub, _, _)| leak([u32::from_be_bytes(*kind), u32::from_be_bytes(*sub), appl, 0u32, 0u32]))
            .collect()
    })
}

/// `AudioComponentFindNext(after, description)`: zero fields match any component field.
extern "C" fn component_find_next(after: usize, description: *const u32) -> usize {
    if description.is_null() {
        return 0;
    }
    let want = unsafe { std::slice::from_raw_parts(description, 3) };
    let mut list = components().to_vec();
    list.extend(graph_extras::custom_component_handles());
    let from = if after == 0 {
        0
    } else {
        list.iter()
            .position(|&component| component == after)
            .map_or(list.len(), |i| i + 1)
    };
    for &component in &list[from..] {
        let words = unsafe { &*(component as *const [u32; 5]) };
        if (0..3).all(|i| want[i] == 0 || want[i] == words[i]) {
            return component;
        }
    }
    crate::log!(
        "AudioComponentFindNext: no {}/{} unit here",
        four_cc(want[0]),
        four_cc(want[1])
    );
    0
}

extern "C" fn component_get_description(component: usize, description: *mut u32) -> i32 {
    if component == 0 || description.is_null() {
        return PARAMETER_ERROR;
    }
    if let Some(words) = graph_extras::custom_component_description(component) {
        unsafe { std::ptr::copy_nonoverlapping(words.as_ptr(), description, 5) };
        return 0;
    }
    if !components().contains(&component) {
        return PARAMETER_ERROR;
    }
    unsafe { std::ptr::copy_nonoverlapping(component as *const u32, description, 5) };
    0
}

/// `AudioComponentInstanceNew(component, *unit)`.
extern "C" fn component_instance_new(component: usize, unit: *mut usize) -> i32 {
    if unit.is_null() {
        return PARAMETER_ERROR;
    }
    let words = if let Some(custom) = graph_extras::custom_component_description(component) {
        custom
    } else if components().contains(&component) {
        unsafe { *(component as *const [u32; 5]) }
    } else {
        return PARAMETER_ERROR;
    };
    unsafe { *unit = add_unit(None, words, component).0 };
    0
}

/// `AudioComponentInstanceDispose(unit)`: no callback runs after this returns.
extern "C" fn component_instance_dispose(unit: usize) -> i32 {
    let graph = with_graph(|state| state.units.get(&unit).map(|unit_entry| unit_entry.graph));
    match graph {
        Some(graph) if graph == unit => graph_dispose(graph),
        Some(_) => 0,
        None => PARAMETER_ERROR,
    }
}

extern "C" fn graph_stop(graph: usize) -> i32 {
    input_unit::stopped(graph);
    let owner = with_graph(|state| {
        state.running.insert(graph, false);
        state.rendering.get(&graph).cloned()
    });
    wait_for_render(owner);
    0
}

extern "C" fn graph_is_running(graph: usize, running: *mut u8) -> i32 {
    if !running.is_null() {
        unsafe { *running = with_graph(|state| state.running.get(&graph).copied().unwrap_or(false)) as u8 };
    }
    0
}

/// `AudioOutputUnitStart` on a unit used without a graph.
extern "C" fn unit_start(unit: usize) -> i32 {
    let graph = with_graph(|state| state.units.get(&unit).map(|unit_entry| unit_entry.graph)).unwrap_or(0);
    graph_start(graph)
}

/// `AudioOutputUnitStop` on a unit used without a graph.
extern "C" fn unit_stop(unit: usize) -> i32 {
    let graph = with_graph(|state| state.units.get(&unit).map(|unit_entry| unit_entry.graph)).unwrap_or(0);
    graph_stop(graph)
}

extern "C" fn graph_open(graph: usize) -> i32 {
    with_graph(|state| state.open.insert(graph, true));
    0
}

extern "C" fn graph_close(graph: usize) -> i32 {
    input_unit::stopped(graph);
    with_graph(|state| {
        state.open.insert(graph, false);
        state.initialized.insert(graph, false);
        state.running.insert(graph, false);
    });
    0
}

extern "C" fn graph_initialize(graph: usize) -> i32 {
    with_graph(|state| {
        state.open.insert(graph, true);
        state.initialized.insert(graph, true);
    });
    0
}

extern "C" fn graph_uninitialize(graph: usize) -> i32 {
    input_unit::stopped(graph);
    with_graph(|state| {
        state.initialized.insert(graph, false);
        state.running.insert(graph, false);
    });
    0
}

extern "C" fn unit_initialize(unit: usize) -> i32 {
    with_graph(|state| state.initialized.insert(unit, true));
    0
}

extern "C" fn unit_uninitialize(unit: usize) -> i32 {
    with_graph(|state| state.initialized.insert(unit, false));
    0
}

extern "C" fn return_ok(_handle: usize) -> i32 {
    0
}

extern "C" fn graph_connect(
    graph: usize,
    source_node: i32,
    source_output: u32,
    dest_node: i32,
    dest_input: u32,
) -> i32 {
    let (source, destination) = with_graph(|state| {
        (
            state.nodes.get(&source_node).copied(),
            state.nodes.get(&dest_node).copied(),
        )
    });
    if let (Some(source), Some(destination)) = (source, destination) {
        if input_unit::connect(source, source_output, destination, dest_input) {
            return 0;
        }
    }
    with_graph(|state| {
        if [source_node, dest_node].iter().any(|node| {
            state
                .nodes
                .get(node)
                .and_then(|unit| state.units.get(unit))
                .is_none_or(|unit| unit.graph != graph)
        }) {
            return NODE_NOT_FOUND;
        }
        let connections = state.connections.entry(graph).or_default();
        connections.retain(|item| !(item.dest_node == dest_node && item.dest_input == dest_input));
        connections.push(NodeConnection {
            source_node,
            source_output,
            dest_node,
            dest_input,
        });
        0
    })
}
