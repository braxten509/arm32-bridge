//! `AVAudioPlayerNode`: plays buffers and files one after the other, at chosen times, or in a loop.
//!
//! Used by `super::register`; `silence` also by `super::{engine_objects, node_objects}`. Uses
//! `super::{buffers, files, graph, news, node_objects, player, times, trouble}`.
//!
//! Main parts, in order: registration, adding buffers and files, playing and stopping, and turning
//! the node's time into the player's and back.

use super::buffers::samples_of;
use super::files::{channels_of, feed_of};
use super::graph::{with_graph, with_node, Kind, Node};
use super::news::{tell, Handler, News};
use super::node_objects::{add_mixing, make_node, reached, MIXING};
use super::player::{Piece, Player, Sound, Start};
use super::times::{make_time, moment_of, Moment, TICKS_PER_SECOND};
use super::trouble::refuse;
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::type_ids;
use crate::apple_objects::runtime::{Id, Sel};
use crate::apple_system::mach::now_nanos;

const SAME_CHANNELS: &str = "_outputFormat.channelCount == buffer.format.channelCount";

pub(super) fn register() {
    let class = define_class("AVAudioPlayerNode", "AVAudioNode", 8);
    methods(
        class,
        &[
            ("init", init as usize),
            ("scheduleBuffer:completionHandler:", add_buffer as usize),
            (
                "scheduleBuffer:completionCallbackType:completionHandler:",
                add_buffer_typed as usize,
            ),
            (
                "scheduleBuffer:atTime:options:completionHandler:",
                add_buffer_at as usize,
            ),
            (
                "scheduleBuffer:atTime:options:completionCallbackType:completionHandler:",
                add_buffer_at_typed as usize,
            ),
            ("scheduleFile:atTime:completionHandler:", add_file as usize),
            (
                "scheduleFile:atTime:completionCallbackType:completionHandler:",
                add_file_typed as usize,
            ),
            (
                "scheduleSegment:startingFrame:frameCount:atTime:completionHandler:",
                add_segment as usize,
            ),
            (
                "scheduleSegment:startingFrame:frameCount:atTime:completionCallbackType:completionHandler:",
                add_segment_typed as usize,
            ),
            ("prepareWithFrameCount:", prepare as usize),
            ("play", play as usize),
            ("playAtTime:", play_at as usize),
            ("pause", pause as usize),
            ("stop", stop as usize),
            ("isPlaying", is_playing as usize),
            ("playerTimeForNodeTime:", player_time as usize),
            ("nodeTimeForPlayerTime:", node_time as usize),
        ],
    );
    add_mixing(class);
    type_ids::bind_counted_class(class);
}

extern "C" fn init(this: Id, _: Sel) -> Id {
    make_node(this, Kind::Player(Box::<Player>::default()), MIXING)
}

/// Works on the player, then tells the game which of its sounds ended by that.
fn with_player<T>(this: Id, work: impl FnOnce(&mut Player) -> T) -> Option<T> {
    let (result, news) = with_node(this, |node| {
        let player = node.player()?;
        let result = work(player);
        Some((result, ended(player)))
    })??;
    tell(news);
    Some(result)
}

fn ended(player: &mut Player) -> Vec<News> {
    player.done.drain(..).map(News::Ended).collect()
}

/// Ends all sounds of a node, whether waiting to play or still ringing. Gives the news of it.
pub fn silence(node: &mut Node) -> Vec<News> {
    node.forget_sound();
    match &mut node.kind {
        Kind::Player(player) => {
            player.finish_all();
            player.clock = 0;
            ended(player)
        }
        _ => Vec::new(),
    }
}

// ----- Adding sounds -----

/// Turns the game's wish for a time into frames since `play`.
fn start_frame(this: Id, time: Id) -> Option<i64> {
    let moment = moment_of(time)?;
    let (rate, _) = with_graph(|graph| graph.shape(this));
    if let Some(frame) = moment.frame {
        return Some(match moment.rate > 0.0 && moment.rate != rate {
            true => (frame as f64 * rate / moment.rate).round() as i64,
            false => frame,
        });
    }
    let away = (moment.host? as f64 - now_nanos() as f64) / TICKS_PER_SECOND * rate;
    let clock = with_player(this, |player| player.clock)?;
    Some(clock + away.round() as i64)
}

fn add(this: Id, piece: Piece, options: usize) {
    with_player(this, |player| player.add(piece, options));
}

extern "C" fn add_buffer(this: Id, selector: Sel, buffer: Id, handler: usize) {
    add_buffer_at(this, selector, buffer, 0, 0, handler);
}

extern "C" fn add_buffer_typed(this: Id, selector: Sel, buffer: Id, word: i64, handler: usize) {
    add_buffer_at_typed(this, selector, buffer, 0, 0, word, handler);
}

extern "C" fn add_buffer_at(this: Id, _: Sel, buffer: Id, time: Id, options: usize, handler: usize) {
    schedule_buffer(this, buffer, time, options, Handler::keep(handler, None));
}

extern "C" fn add_buffer_at_typed(this: Id, _: Sel, buffer: Id, time: Id, options: usize, word: i64, handler: usize) {
    schedule_buffer(this, buffer, time, options, Handler::keep(handler, Some(word)));
}

fn schedule_buffer(this: Id, buffer: Id, time: Id, options: usize, handler: Option<Handler>) {
    let Some(samples) = samples_of(buffer) else {
        return refuse(SAME_CHANNELS);
    };
    let (attached, channels) = with_graph(|graph| {
        let attached = graph.nodes.get(&this).is_some_and(|node| node.engine != 0);
        (attached, graph.shape(this).1)
    });
    if attached && channels != samples.format.channels as usize {
        return refuse(SAME_CHANNELS);
    }
    let start = start_frame(this, time);
    let frames = samples.length();
    let loops = options & super::player::OPTION_LOOPS != 0;
    add(
        this,
        Piece::new(Sound::Memory(samples), frames, start, loops, handler),
        options,
    );
}

extern "C" fn add_file(this: Id, _: Sel, file: Id, time: Id, handler: usize) {
    schedule_file(this, file, None, time, Handler::keep(handler, None));
}

extern "C" fn add_file_typed(this: Id, _: Sel, file: Id, time: Id, word: i64, handler: usize) {
    schedule_file(this, file, None, time, Handler::keep(handler, Some(word)));
}

extern "C" fn add_segment(this: Id, _: Sel, file: Id, first: i64, frames: u32, time: Id, handler: usize) {
    schedule_file(this, file, Some((first, frames)), time, Handler::keep(handler, None));
}

extern "C" fn add_segment_typed(
    this: Id,
    _: Sel,
    file: Id,
    first: i64,
    frames: u32,
    time: Id,
    word: i64,
    handler: usize,
) {
    schedule_file(
        this,
        file,
        Some((first, frames)),
        time,
        Handler::keep(handler, Some(word)),
    );
}

fn schedule_file(this: Id, file: Id, part: Option<(i64, u32)>, time: Id, handler: Option<Handler>) {
    if channels_of(file).is_none() {
        return refuse("file != nil");
    }
    if part.is_some_and(|(_, frames)| frames == 0) {
        return refuse("numberFrames > 0");
    }
    let Some((feed, length)) = feed_of(file) else {
        crate::log!("AVAudioPlayerNode: a file could not be opened again to play it");
        tell(handler.map(News::Ended).into_iter().collect());
        return;
    };
    // Without a part it plays all of it, wherever the game has read to.
    let (first, frames) = part.unwrap_or((0, u32::MAX));
    let first = first.max(0) as u64;
    let frames = length.saturating_sub(first).min(frames as u64) as usize;
    let start = start_frame(this, time);
    add(
        this,
        Piece::new(Sound::File { feed, first }, frames, start, false, handler),
        0,
    );
}

extern "C" fn prepare(_: Id, _: Sel, _frames: u32) {}

// ----- Playing -----

extern "C" fn play(this: Id, selector: Sel) {
    play_at(this, selector, 0);
}

extern "C" fn play_at(this: Id, _: Sel, time: Id) {
    let engine = with_node(this, |node| node.engine).unwrap_or(0);
    if engine == 0 {
        return refuse("_engine != nil");
    }
    let (running, rate) = with_graph(|graph| {
        let running = graph.engines.get(&engine).is_some_and(|engine| engine.running);
        (running, graph.shape(this).0)
    });
    if !running {
        crate::log!("AVAudioPlayerNode: told to play while its engine stands still");
        return;
    }
    let waiting = moment_of(time).and_then(|moment| match (moment.frame, moment.host) {
        (Some(frame), _) if moment.rate > 0.0 => Some(Start::Frame((frame as f64 * rate / moment.rate).round() as i64)),
        (Some(frame), _) => Some(Start::Frame(frame)),
        (None, host) => host.map(Start::Host),
    });
    let now = reached(this).and_then(|moment| moment.frame).unwrap_or(0);
    with_player(this, |player| {
        if !player.playing {
            // Going on after a pause: the count goes on from here.
            player.zero = now - player.clock;
        }
        player.playing = true;
        player.waiting = waiting;
    });
}

extern "C" fn pause(this: Id, _: Sel) {
    with_player(this, |player| player.playing = false);
}

extern "C" fn stop(this: Id, _: Sel) {
    with_player(this, Player::stop);
}

extern "C" fn is_playing(this: Id, _: Sel) -> bool {
    with_player(this, |player| player.playing).unwrap_or(false)
}

// ----- Time -----

/// The node's frame number at which the player's own count began, while it plays.
fn zero_of(this: Id) -> Option<i64> {
    let now = reached(this)?.frame?;
    with_player(this, |player| {
        let counting = player.playing && player.waiting.is_none();
        // Before the first frame is made, the count begins now.
        counting.then_some(if player.clock == 0 { now } else { player.zero })
    })?
}

/// `time` counted from another start, `by` frames of `this` away.
fn moved(this: Id, time: Id, by: Option<i64>) -> Id {
    let (Some(moment), Some(by)) = (moment_of(time), by) else {
        return 0;
    };
    let Some(frame) = moment.frame else { return 0 };
    let (rate, _) = with_graph(|graph| graph.shape(this));
    let by = match moment.rate > 0.0 && moment.rate != rate {
        true => (by as f64 * moment.rate / rate).round() as i64,
        false => by,
    };
    make_time(Moment {
        frame: Some(frame + by),
        ..moment
    })
}

extern "C" fn player_time(this: Id, _: Sel, time: Id) -> Id {
    moved(this, time, zero_of(this).map(|zero| -zero))
}

extern "C" fn node_time(this: Id, _: Sel, time: Id) -> Id {
    moved(this, time, zero_of(this))
}
