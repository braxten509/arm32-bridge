//! The nodes of every sound engine, how they are joined, and making sound by pulling it through.
//!
//! Used by `super::{engine_objects, node_objects, player_objects, effect_objects}`, which change it,
//! and by `super::running`, which asks for sound. Uses `super::{effects, formats, news, player,
//! rate_reader, rooms, taps}`. No game code runs while the graph is locked.
//!
//! Main parts, in order: `Node` and its kinds, `Engine`, `Graph` with its lock, joining and parting
//! nodes, the shapes of sound between them, and pulling: players, mixers, rooms and taps.

use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex, MutexGuard};

use super::effects::{from_decibels, usable_speed, Effect, Numbers, Reverb};
use super::formats::is_usable_rate;
use super::news::{Handler, News};
use super::player::Player;
use super::rate_reader::{Block, RateReader};
use super::rooms::{ears, Falloff, Listener, Vector};
use super::taps::Tap;
use super::times::{Moment, TICKS_PER_SECOND};
use crate::apple::audio::resample;
use crate::apple::audio::sequencer::synth::{Settings, Unit};
use crate::apple_objects::runtime::Id;

/// A change of loudness is spread over this many frames, so that it does not click.
const FADE_FRAMES: usize = 384;
/// Sound kept for a receiver that does not take it, in seconds.
const KEPT_SECONDS: f64 = 1.0;
/// How much duller a blocked sound is: 20 decibels of blocking take away about two and a half.
const BLOCKED_SHARE: f32 = 0.124;
/// Longer chains of nodes than this are rings.
const LONGEST_CHAIN: usize = 64;
/// Left and right.
const EARS: usize = 2;

pub enum Kind {
    Player(Box<Player>),
    Mixer,
    Room(Box<Room>),
    Effect(Box<Effect>),
    /// Samples a game's own block made, waiting to be pulled.
    Own {
        block: Handler,
        ready: Vec<f32>,
    },
    /// A sampler, which makes the sound of the notes it is sent.
    Instrument(Arc<Unit>),
    /// What the microphone gave and was not pulled yet. A little is gathered before it is given out, so
    /// that the two clocks don't make a gap in every block.
    Microphone {
        ready: Vec<f32>,
        primed: bool,
    },
    /// The microphone where there is none, or a node that only takes sound.
    Quiet,
    Output,
}

#[derive(Default)]
pub struct Room {
    pub listener: Listener,
    pub falloff: Falloff,
    /// The echoing room around the listener, when turned on.
    pub echoing: bool,
    pub echo_level: f32,
    pub echo_kind: i64,
    reverb: Option<(i64, f64, Box<Reverb>)>,
}

/// How loud a connection is in each ear, now and before.
#[derive(Clone, Copy)]
struct Loudness {
    left: f32,
    right: f32,
}

pub struct Link {
    pub from: Id,
    reader: RateReader,
    loudness: Option<Loudness>,
}

pub struct Node {
    pub id: Id,
    pub engine: Id,
    pub kind: Kind,
    pub numbers: Numbers,
    pub place: Vector,
    /// The shape of what it gives; 0 follows the engine.
    pub rate: f64,
    pub channels: usize,
    pub inputs: BTreeMap<usize, Link>,
    pub outputs: Vec<(Id, usize)>,
    /// Sound another receiver of the same node has already pulled.
    shared: HashMap<(Id, usize), Vec<f32>>,
    pub tap: Option<Tap>,
    volume: Option<f32>,
}

impl Node {
    /// Forgets sound on its way through the node, as after a stop.
    pub fn forget_sound(&mut self) {
        self.shared.clear();
        self.inputs.values_mut().for_each(|link| link.reader.clear());
        match &mut self.kind {
            Kind::Effect(effect) => effect.reset(),
            Kind::Room(room) => room.reverb = None,
            Kind::Own { ready, .. } => ready.clear(),
            Kind::Microphone { ready, primed } => {
                ready.clear();
                *primed = false;
            }
            Kind::Instrument(unit) => unit.silence(),
            _ => {}
        }
    }

    pub fn new(id: Id, kind: Kind, numbers: Numbers) -> Node {
        Node {
            id,
            engine: 0,
            kind,
            numbers,
            place: [0.0; 3],
            rate: 0.0,
            channels: 0,
            inputs: BTreeMap::new(),
            outputs: Vec::new(),
            shared: HashMap::new(),
            tap: None,
            volume: None,
        }
    }

    pub fn player(&mut self) -> Option<&mut Player> {
        match &mut self.kind {
            Kind::Player(player) => Some(player),
            _ => None,
        }
    }

    /// Whether sounds from many nodes come together here.
    pub fn is_mixing(&self) -> bool {
        matches!(self.kind, Kind::Mixer | Kind::Room(_))
    }

    /// The lowest input without a connection.
    pub fn free_input(&self) -> usize {
        (0..).find(|bus| !self.inputs.contains_key(bus)).unwrap_or(0)
    }
}

/// Rendering on demand into the game's buffers instead of the loudspeaker.
#[derive(Clone, Copy)]
pub struct Manual {
    pub rate: f64,
    pub channels: usize,
    pub most_frames: u32,
    pub realtime: bool,
}

#[derive(Default)]
pub struct Engine {
    pub running: bool,
    pub output: Id,
    pub input: Id,
    pub mixer: Id,
    pub nodes: Vec<Id>,
    pub manual: Option<Manual>,
    /// Frames made so far, at the output's rate.
    pub frame: i64,
}

impl Engine {
    /// Takes a node off the engine, also as one of the engine's own.
    pub fn forget(&mut self, node: Id) {
        self.nodes.retain(|&known| known != node);
        for own in [&mut self.output, &mut self.input, &mut self.mixer] {
            if *own == node {
                *own = 0;
            }
        }
    }
}

/// Frames a game's own block must make before the graph can be pulled.
pub struct Want {
    pub node: Id,
    pub block: Handler,
    pub frames: usize,
    pub rate: f64,
    pub channels: usize,
    pub frame: i64,
}

/// One turn of making sound.
#[derive(Clone, Copy, Default)]
struct Turn {
    frame: i64,
    rate: f64,
    host: u64,
}

#[derive(Default)]
pub struct Graph {
    pub nodes: HashMap<Id, Node>,
    pub engines: HashMap<Id, Engine>,
    /// The loudspeaker's rate.
    pub device_rate: f64,
    turn: Turn,
    news: Vec<News>,
}

static GRAPH: Mutex<Option<Graph>> = Mutex::new(None);

/// Works on the graph while it is locked. Game code must not be called from `work`.
pub fn with_graph<T>(work: impl FnOnce(&mut Graph) -> T) -> T {
    let mut graph: MutexGuard<'static, Option<Graph>> = GRAPH.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    work(graph.get_or_insert_with(|| Graph {
        device_rate: super::super::sound::output_rate() as f64,
        ..Graph::default()
    }))
}

/// Works on one node; `None` when it is not a node of ours.
pub fn with_node<T>(node: Id, work: impl FnOnce(&mut Node) -> T) -> Option<T> {
    with_graph(|graph| graph.nodes.get_mut(&node).map(work))
}

impl Graph {
    /// The rate and channels an engine's sound leaves with.
    pub fn output_shape(&self, engine: Id) -> (f64, usize) {
        match self.engines.get(&engine).and_then(|engine| engine.manual) {
            Some(manual) => (manual.rate, manual.channels),
            None => (self.device_rate, EARS),
        }
    }

    /// The rate and channels a node gives.
    pub fn shape(&self, node: Id) -> (f64, usize) {
        const DEFAULT_MIXER_RATE: f64 = 44100.0;
        let Some(found) = self.nodes.get(&node) else {
            return (self.device_rate, EARS);
        };
        let (rate, channels) = self.output_shape(found.engine);
        let running = self.engines.get(&found.engine).is_some_and(|engine| engine.running);
        match (is_usable_rate(found.rate), &found.kind) {
            (_, Kind::Output) => (rate, channels),
            (true, _) => (found.rate, found.channels.clamp(1, EARS)),
            (false, Kind::Mixer) if !running => (DEFAULT_MIXER_RATE, EARS),
            (false, _) => (rate, EARS),
        }
    }

    // ----- Joining and parting -----

    pub fn join(&mut self, from: Id, to: Id, bus: usize) {
        self.part_input(to, bus);
        if let Some(node) = self.nodes.get_mut(&from) {
            node.outputs.push((to, bus));
        }
        if let Some(node) = self.nodes.get_mut(&to) {
            let link = Link {
                from,
                reader: RateReader::default(),
                loudness: None,
            };
            node.inputs.insert(bus, link);
        }
    }

    pub fn part_input(&mut self, to: Id, bus: usize) {
        let link = self.nodes.get_mut(&to).and_then(|node| node.inputs.remove(&bus));
        if let Some(node) = link.and_then(|link| self.nodes.get_mut(&link.from)) {
            node.outputs.retain(|&output| output != (to, bus));
            node.shared.remove(&(to, bus));
        }
    }

    pub fn part_outputs(&mut self, from: Id) {
        let outputs = self.nodes.get(&from).map(|node| node.outputs.clone());
        for (to, bus) in outputs.unwrap_or_default() {
            self.part_input(to, bus);
        }
    }

    pub fn part_all(&mut self, node: Id) {
        self.part_outputs(node);
        let buses: Vec<usize> = self
            .nodes
            .get(&node)
            .map(|node| node.inputs.keys().copied().collect())
            .unwrap_or_default();
        for bus in buses {
            self.part_input(node, bus);
        }
    }

    // ----- Making sound -----

    /// The game's own sources an engine needs, and how many more frames each must have ready to
    /// make `frames` frames.
    pub fn wants(&self, engine: Id, frames: usize) -> Vec<Want> {
        let Some(found) = self.engines.get(&engine) else {
            return Vec::new();
        };
        let (out_rate, _) = self.output_shape(engine);
        let want = |&id: &Id| {
            let node = self.nodes.get(&id)?;
            let Kind::Own { block, ready } = &node.kind else {
                return None;
            };
            let (rate, channels) = self.shape(id);
            let (speed, more) = self.appetite(id);
            let mut needed = (frames as f64 * rate / out_rate * speed).ceil() as usize + more;
            if rate != out_rate {
                // Changing the rate looks a little ahead.
                needed += resample::reach(rate / out_rate) * 2 + 2;
            }
            let missing = needed.saturating_sub(ready.len() / channels);
            (missing > 0 && (!node.outputs.is_empty() || node.tap.is_some())).then_some(())?;
            Some(Want {
                node: id,
                block: block.again()?,
                frames: missing,
                rate,
                channels,
                frame: (found.frame as f64 * rate / out_rate).round() as i64,
            })
        };
        found.nodes.iter().filter_map(want).collect()
    }

    /// How many times faster than it sounds a node's sound is taken, and how many frames more at once.
    fn appetite(&self, node: Id) -> (f64, usize) {
        let (mut speed, mut more) = (1.0, 0);
        let mut from = node;
        for _ in 0..LONGEST_CHAIN {
            let Some(&(to, _)) = self.nodes.get(&from).and_then(|node| node.outputs.first()) else {
                break;
            };
            match self.nodes.get(&to).map(|node| (&node.kind, &node.numbers)) {
                Some((Kind::Effect(effect), numbers)) => {
                    let (faster, at_once) = effect.appetite(numbers);
                    speed *= faster;
                    more += at_once;
                }
                Some((Kind::Room(_), _)) => {
                    let faster = self
                        .nodes
                        .get(&node)
                        .map_or(1.0, |node| usable_speed(node.numbers.get("rate")));
                    if faster != 1.0 {
                        speed *= faster;
                        more += resample::reach(faster) * 2 + 2;
                    }
                    break;
                }
                _ => break,
            }
            from = to;
        }
        (speed, more)
    }

    /// Whether an engine is to make sound now, for the game's buffer or for the loudspeaker.
    pub fn is_making(&self, engine: Id, manual: bool) -> bool {
        let found = self.engines.get(&engine);
        found.is_some_and(|engine| engine.running && engine.manual.is_some() == manual)
    }

    /// Whether a game's source still belongs to an engine that runs.
    pub fn is_source_on(&self, engine: Id, node: Id) -> bool {
        let found = self.engines.get(&engine);
        found.is_some_and(|engine| engine.running && engine.nodes.contains(&node)) && self.nodes.contains_key(&node)
    }

    /// Makes an engine's next `frames` frames. The news is for `news::tell`, once unlocked.
    pub fn make(&mut self, engine: Id, frames: usize, host: u64) -> (Option<Block>, Vec<News>) {
        let (rate, _) = self.output_shape(engine);
        let Some(found) = self.engines.get_mut(&engine) else {
            return (None, Vec::new());
        };
        self.turn = Turn {
            frame: found.frame,
            rate,
            host,
        };
        found.frame += frames as i64;
        let (output, nodes) = (found.output, found.nodes.clone());
        let block = match output {
            0 => None,
            _ => self.pull(output, (0, 0), frames),
        };
        // A tap hears its node even when the node leads nowhere, like the microphone.
        for node in nodes {
            let alone =
                |node: &Node| node.tap.is_some() && node.outputs.is_empty() && !matches!(node.kind, Kind::Output);
            if self.nodes.get(&node).is_some_and(alone) {
                let count = (frames as f64 * self.shape(node).0 / rate).round() as usize;
                self.pull(node, (0, 0), count);
            }
        }
        (block, std::mem::take(&mut self.news))
    }

    /// Pulls `frames` frames out of a node for the receiver `to`. `None` is silence.
    fn pull(&mut self, id: Id, to: (Id, usize), frames: usize) -> Option<Block> {
        let (rate, channels) = self.shape(id);
        // Out of the table while it works, so that it can pull from the others. A ring of nodes
        // finds itself missing and hears silence.
        let mut node = self.nodes.remove(&id)?;
        let block = if node.outputs.len() > 1 {
            self.pull_shared(&mut node, to, frames, rate, channels)
        } else {
            self.render(&mut node, frames, rate, channels)
        };
        self.nodes.insert(id, node);
        block
    }

    /// Several nodes listen to one: each gets every frame, whoever asks first makes it.
    fn pull_shared(
        &mut self,
        node: &mut Node,
        to: (Id, usize),
        frames: usize,
        rate: f64,
        channels: usize,
    ) -> Option<Block> {
        let wanted = frames * channels;
        let have = node.shared.get(&to).map_or(0, Vec::len);
        if have < wanted {
            let missing = (wanted - have) / channels;
            let made = self
                .render(node, missing, rate, channels)
                .unwrap_or_else(|| Block::silent(channels, missing));
            for output in &node.outputs {
                let kept = node.shared.entry(*output).or_default();
                kept.extend_from_slice(&made.samples);
                // One that takes nothing, such as a mixer that leads nowhere, may not pile it up.
                let most = wanted.max((KEPT_SECONDS * rate) as usize * channels);
                kept.drain(..kept.len().saturating_sub(most));
            }
        }
        let kept = node.shared.get_mut(&to)?;
        let samples = kept.drain(..wanted.min(kept.len())).collect();
        Some(Block { channels, samples })
    }

    fn render(&mut self, node: &mut Node, frames: usize, rate: f64, channels: usize) -> Option<Block> {
        let Turn {
            frame,
            rate: out_rate,
            host,
        } = self.turn;
        let now = (frame as f64 * rate / out_rate).round() as i64;
        let block = match &mut node.kind {
            Kind::Player(player) => {
                let until = |ticks: u64| ((ticks as f64 - host as f64) / TICKS_PER_SECOND * rate).round() as i64;
                let block = player.render(frames, channels, now, &until);
                self.news.extend(player.done.drain(..).map(News::Ended));
                self.news.extend(player.rendered.drain(..).map(|(handler, offset)| {
                    let offset = (offset as f64 * out_rate / rate).round() as usize;
                    if handler.consumed() {
                        News::Ended(handler)
                    } else {
                        News::Rendered(handler, offset)
                    }
                }));
                block
            }
            Kind::Own { ready, .. } => {
                let count = (frames * channels).min(ready.len());
                let mut samples: Vec<f32> = ready.drain(..count).collect();
                samples.resize(frames * channels, 0.0);
                (count > 0).then_some(Block { channels, samples })
            }
            Kind::Instrument(unit) => Some(instrument_block(unit, &node.numbers, frames, rate, channels)),
            Kind::Microphone { ready, primed } => {
                let count = frames * channels;
                *primed = ready.len() >= if *primed { count } else { count * 2 };
                (*primed && count > 0).then(|| Block {
                    channels,
                    samples: ready.drain(..count).collect(),
                })
            }
            Kind::Quiet => None,
            Kind::Effect(_) => self.render_effect(node, frames, rate, channels),
            Kind::Mixer | Kind::Room(_) => self.render_mix(node, frames, rate, channels),
            Kind::Output => {
                let (&bus, link) = node.inputs.iter_mut().next()?;
                self.pull_link(link, (node.id, bus), frames, rate, channels, 1.0)
            }
        };
        if let Some(tap) = node.tap.as_mut() {
            let now = Moment {
                frame: Some(now),
                rate,
                host: Some(host),
            };
            tap.hear(&block, frames, (rate, channels), now, &mut self.news);
        }
        block
    }

    /// Pulls what a connection brings, at the receiver's rate times `speed`.
    fn pull_link(
        &mut self,
        link: &mut Link,
        to: (Id, usize),
        frames: usize,
        rate: f64,
        channels: usize,
        speed: f64,
    ) -> Option<Block> {
        let from = link.from;
        let (from_rate, _) = self.shape(from);
        link.reader
            .read(frames, from_rate / rate * speed, channels, &mut |count| {
                self.pull(from, to, count)
            })
    }

    fn render_effect(&mut self, node: &mut Node, frames: usize, rate: f64, channels: usize) -> Option<Block> {
        let Kind::Effect(effect) = &mut node.kind else {
            return None;
        };
        let mut link = node.inputs.iter_mut().next();
        let id = node.id;
        effect.render(&node.numbers, frames, rate, channels, &mut |count| {
            let (&bus, link) = link.as_mut()?;
            self.pull_link(link, (id, bus), count, rate, channels, 1.0)
        })
    }

    /// The settings that a source of sound asks the next mixer to apply, through any effects.
    fn mixing(&self, mut from: Id) -> Option<(&Numbers, Vector)> {
        for _ in 0..LONGEST_CHAIN {
            let node = self.nodes.get(&from)?;
            if !matches!(node.kind, Kind::Effect(_)) {
                return Some((&node.numbers, node.place));
            }
            from = node.inputs.values().next()?.from;
        }
        None
    }

    fn render_mix(&mut self, node: &mut Node, frames: usize, rate: f64, channels: usize) -> Option<Block> {
        let mut sum: Option<Block> = None;
        let mut echo_input: Option<Block> = None;
        for (&bus, link) in node.inputs.iter_mut() {
            let from = link.from;
            let (_, from_channels) = self.shape(from);
            let (mut speed, mut echo_share) = (1.0, 0.0);
            let wanted = match self.mixing(from) {
                None => Loudness { left: 1.0, right: 1.0 },
                Some((numbers, place)) => {
                    let volume = numbers.get("volume") as f32;
                    let (left, right) = match &node.kind {
                        Kind::Room(room) => {
                            speed = usable_speed(numbers.get("rate"));
                            echo_share = numbers.get("reverbBlend") as f32;
                            let way = numbers.get("renderingAlgorithm") as i64;
                            match from_channels {
                                // Only a single channel has one place to come from.
                                1 => ears(place, &room.listener, &room.falloff, way),
                                _ => (1.0, 1.0),
                            }
                        }
                        _ => pan(numbers.get("pan") as f32, from_channels),
                    };
                    let blocked =
                        from_decibels(BLOCKED_SHARE * (numbers.get("obstruction") + numbers.get("occlusion")) as f32);
                    Loudness {
                        left: left * volume * blocked,
                        right: right * volume * blocked,
                    }
                }
            };
            let block = self.pull_link(link, (node.id, bus), frames, rate, from_channels, speed);
            let before = link.loudness.replace(wanted).unwrap_or(wanted);
            let Some(block) = block else { continue };
            if echo_share > 0.0 {
                add(&mut echo_input, &block, EARS, frames, before, wanted, echo_share);
            }
            add(&mut sum, &block, EARS, frames, before, wanted, 1.0);
        }
        if let Kind::Room(room) = &mut node.kind {
            if room.echoing {
                let echo = room.echo(echo_input, frames, rate);
                if let Some(echo) = echo {
                    let full = Loudness { left: 1.0, right: 1.0 };
                    add(
                        &mut sum,
                        &echo,
                        EARS,
                        frames,
                        full,
                        full,
                        from_decibels(room.echo_level),
                    );
                }
            }
        }
        let volume = node.numbers.get("outputVolume") as f32;
        let before = node.volume.replace(volume).unwrap_or(volume);
        let mut sum = sum?;
        for (index, frame) in sum.samples.chunks_exact_mut(EARS).enumerate() {
            let gain = faded(before, volume, index);
            frame.iter_mut().for_each(|sample| *sample *= gain);
        }
        Some(sum.with_channels(channels))
    }
}

impl Room {
    fn echo(&mut self, input: Option<Block>, frames: usize, rate: f64) -> Option<Block> {
        if self
            .reverb
            .as_ref()
            .is_none_or(|(kind, at, _)| *kind != self.echo_kind || *at != rate)
        {
            self.reverb = Some((self.echo_kind, rate, Box::new(Reverb::new(rate, self.echo_kind))));
        }
        let (_, _, reverb) = self.reverb.as_mut()?;
        if input.is_none() && !reverb.is_ringing() {
            return None;
        }
        Some(reverb.render(&input.unwrap_or_else(|| Block::silent(EARS, frames))))
    }
}

/// A single channel is shared out with equal power; of two, the far one is turned down.
fn pan(pan: f32, channels: usize) -> (f32, f32) {
    let pan = pan.clamp(-1.0, 1.0);
    if channels == 1 {
        let (right, left) = ((pan + 1.0) * std::f32::consts::FRAC_PI_4).sin_cos();
        return (left, right);
    }
    ((1.0 - pan).min(1.0), (1.0 + pan).min(1.0))
}

fn faded(before: f32, after: f32, frame: usize) -> f32 {
    match frame < FADE_FRAMES && before != after {
        true => before + (after - before) * frame as f32 / FADE_FRAMES as f32,
        false => after,
    }
}

/// Adds a block to a stereo sum, which is made on the first sound.
fn add(
    sum: &mut Option<Block>,
    block: &Block,
    channels: usize,
    frames: usize,
    before: Loudness,
    after: Loudness,
    share: f32,
) {
    let sum = sum.get_or_insert_with(|| Block::silent(channels, frames));
    for (index, frame) in sum.samples.chunks_exact_mut(channels).enumerate() {
        let (left, right) = block.frame(index);
        frame[0] += left * faded(before.left, after.left, index) * share;
        frame[1] += right * faded(before.right, after.right, index) * share;
    }
}

/// A sampler's next frames in the shape the graph asks for.
fn instrument_block(unit: &Unit, numbers: &Numbers, frames: usize, rate: f64, channels: usize) -> Block {
    let settings = Settings {
        gain_decibels: (numbers.get("masterGain") + numbers.get("overallGain")) as f32,
        pan: (numbers.get("stereoPan") / 100.0) as f32,
        tuning_cents: numbers.get("globalTuning") as f32,
    };
    let mut stereo = vec![0.0; frames * EARS];
    unit.render(&mut stereo, rate, settings);
    let samples = match channels {
        EARS => stereo,
        1 => stereo
            .chunks_exact(EARS)
            .map(|pair| (pair[0] + pair[1]) / 2.0)
            .collect(),
        _ => stereo
            .chunks_exact(EARS)
            .flat_map(|pair| (0..channels).map(|channel| pair.get(channel).copied().unwrap_or(0.0)))
            .collect(),
    };
    Block { channels, samples }
}
