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
        for piece in self.row.drain(..) {
            self.done.extend(piece.handler);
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
        if self.row.is_empty() {
            self.clock += (frames - made) as i64;
            return None;
        }
        let mut out = Block::silent(channels, frames);
        while made < frames {
            let Some(piece) = self.row.front_mut() else {
                self.clock += (frames - made) as i64;
                break;
            };
            if !piece.begun {
                let late = piece.start.map_or(0, |start| self.clock - start);
                if late < 0 {
                    let wait = (late.unsigned_abs() as usize).min(frames - made);
                    made += wait;
                    self.clock += wait as i64;
                    continue;
                }
                piece.begun = true;
                // What should have sounded already is skipped.
                piece.place = (late as usize).min(piece.frames);
            }
            let count = (piece.frames - piece.place).min(frames - made);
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
            if piece.place >= piece.frames {
                if piece.loops && piece.frames > 0 {
                    piece.place = 0;
                } else if let Some(piece) = self.row.pop_front() {
                    if let Some(handler) = piece.handler {
                        self.rendered.push((handler, made));
                    }
                }
            }
        }
        Some(out)
    }
}
