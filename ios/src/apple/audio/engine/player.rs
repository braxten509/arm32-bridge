//! What a player node plays: a row of pieces, each a buffer in memory or a stretch of a file.
//!
//! Used by `super::graph`, which pulls frames, and by `super::player_objects`, which adds pieces.
//! Uses `super::{buffers, feed, rate_reader}`. Pure bookkeeping: no game code is called from here;
//! finished pieces leave their handler blocks in `done` for `super::news`.
//!
//! Main parts, in order: `Sound`, `Piece`, `Start`, `Player` with adding, stopping and rendering.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

use super::buffers::Samples;
use super::feed::Feed;
use super::news::Handler;
use super::rate_reader::Block;

/// `AVAudioPlayerNodeBufferOptions`.
pub const OPTION_LOOPS: usize = 1;
pub const OPTION_INTERRUPTS: usize = 2;
pub const OPTION_INTERRUPTS_AT_LOOP: usize = 4;

pub enum Sound {
    Memory(Arc<Samples>),
    /// A file read on its own, from a frame on.
    File {
        feed: Arc<Mutex<Feed>>,
        first: u64,
    },
}

pub struct Piece {
    pub sound: Sound,
    pub frames: usize,
    /// When to begin, in frames since `play`. `None`: right after the piece before.
    pub start: Option<i64>,
    pub loops: bool,
    pub handler: Option<Handler>,
    /// Frames already played in this pass, and whether the piece has begun.
    place: usize,
    begun: bool,
}

impl Piece {
    pub fn new(sound: Sound, frames: usize, start: Option<i64>, loops: bool, handler: Option<Handler>) -> Piece {
        Piece {
            sound,
            frames,
            start,
            loops,
            handler,
            place: 0,
            begun: false,
        }
    }
}

/// When a player that was told to play later may begin.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Start {
    /// A frame number of the node's own clock.
    Frame(i64),
    /// A moment of the device's clock, in its own ticks.
    Host(u64),
}

#[derive(Default)]
pub struct Player {
    pub playing: bool,
    pub waiting: Option<Start>,
    /// Frames since `play`; a pause holds it.
    pub clock: i64,
    /// The node's own frame number where `clock` was 0.
    pub zero: i64,
    /// Active pieces, with the currently sounding piece on top and any preempted timed pieces below.
    active: Vec<Piece>,
    /// Queued pieces that have not started yet.
    row: VecDeque<Piece>,
    /// Handlers of pieces that ended, waiting to be told.
    pub done: Vec<Handler>,
    pub rendered: Vec<(Handler, usize)>,
}

impl Player {
    pub fn add(&mut self, piece: Piece, options: usize) {
        if options & OPTION_INTERRUPTS != 0 {
            self.finish_all();
        }
        if options & OPTION_INTERRUPTS_AT_LOOP != 0 {
            self.active.iter_mut().for_each(|piece| piece.loops = false);
            self.row.iter_mut().for_each(|piece| piece.loops = false);
        }
        self.row.push_back(piece);
    }

    pub fn stop(&mut self) {
        self.playing = false;
        self.waiting = None;
        self.clock = 0;
        self.finish_all();
    }

    /// Ends every piece at once. Their handlers are told, as after playing to the end.
    pub fn finish_all(&mut self) {
        for piece in self.active.drain(..) {
            self.done.extend(piece.handler);
        }
        for piece in self.row.drain(..) {
            self.done.extend(piece.handler);
        }
    }

    /// Moves any queued pieces whose scheduled start has arrived onto the active stack.
    fn promote_due(&mut self) {
        while let Some(index) = self
            .row
            .iter()
            .position(|piece| piece.start.is_some_and(|start| start <= self.clock))
        {
            if let Some(piece) = self.row.remove(index) {
                self.active.push(piece);
            }
        }
        if self.active.is_empty() && self.row.front().is_some_and(|piece| piece.start.is_none()) {
            if let Some(piece) = self.row.pop_front() {
                self.active.push(piece);
            }
        }
    }

    /// The next `frames` frames; `now` is the node's own frame number of the first of them.
    ///
    /// `until_host` tells how many frames away a moment of the device's clock is.
    pub fn render(
        &mut self,
        frames: usize,
        channels: usize,
        now: i64,
        until_host: &dyn Fn(u64) -> i64,
    ) -> Option<Block> {
        if !self.playing {
            return None;
        }
        let mut made = 0;
        if let Some(start) = self.waiting {
            let away = match start {
                Start::Frame(frame) => frame - now,
                Start::Host(ticks) => until_host(ticks),
            };
            if away >= frames as i64 {
                return None;
            }
            self.waiting = None;
            made = away.max(0) as usize;
        }
        self.zero = now + made as i64 - self.clock;
        if self.active.is_empty() && self.row.is_empty() {
            self.clock += (frames - made) as i64;
            return None;
        }
        let mut out = Block::silent(channels, frames);
        while made < frames {
            self.promote_due();
            let next_interrupt = self
                .row
                .iter()
                .filter_map(|piece| piece.start.filter(|&start| start > self.clock))
                .min();
            let Some(piece) = self.active.last_mut() else {
                let Some(next_start) = next_interrupt else {
                    self.clock += (frames - made) as i64;
                    break;
                };
                let wait = ((next_start - self.clock).max(0) as usize).min(frames - made);
                made += wait;
                self.clock += wait as i64;
                continue;
            };
            if !piece.begun {
                let late = piece.start.map_or(0, |start| self.clock - start);
                piece.begun = true;
                // What should have sounded already is skipped.
                piece.place = (late.max(0) as usize).min(piece.frames);
            }
            let until_interrupt = next_interrupt
                .map(|start| (start - self.clock).max(0) as usize)
                .unwrap_or(usize::MAX);
            let count = (piece.frames - piece.place).min(frames - made).min(until_interrupt);
            let target = &mut out.samples[made * channels..(made + count) * channels];
            match &piece.sound {
                Sound::Memory(samples) => samples.read(piece.place, channels, target),
                Sound::File { feed, first } => {
                    let mut feed = feed.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
                    feed.read_at(first + piece.place as u64, channels, target);
                }
            }
            piece.place += count;
            made += count;
            self.clock += count as i64;
            let done_now = piece.place >= piece.frames;
            let loops_now = piece.loops && piece.frames > 0;
            if done_now && loops_now {
                piece.place = 0;
            }
            // Advance any preempted timed pieces underneath in lockstep with the player clock.
            let under_count = self.active.len().saturating_sub(1);
            for under in &mut self.active[..under_count] {
                if under.begun {
                    if under.loops && under.frames > 0 {
                        under.place = (under.place + count) % under.frames;
                    } else {
                        under.place = (under.place + count).min(under.frames);
                    }
                }
            }
            if done_now && !loops_now {
                if let Some(finished) = self.active.pop() {
                    if let Some(handler) = finished.handler {
                        self.rendered.push((handler, made));
                    }
                }
            }
            // Retire any preempted piece whose own end passed while occluded.
            let mut index = 0;
            while index < self.active.len() {
                let expired = self.active[index].begun
                    && self.active[index].place >= self.active[index].frames
                    && !(self.active[index].loops && self.active[index].frames > 0);
                if expired {
                    let finished = self.active.remove(index);
                    if let Some(handler) = finished.handler {
                        self.rendered.push((handler, made));
                    }
                } else {
                    index += 1;
                }
            }
        }
        Some(out)
    }
}
