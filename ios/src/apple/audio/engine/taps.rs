//! Taps: a game listening in on the sound a node gives.
//!
//! Used by `super::graph`, which lets a tap hear, and by `super::node_objects`, which puts it there.
//! Uses `super::{news, rate_reader, times}` and `crate::apple::shared::counted`.
//!
//! Main parts, in order: the lengths of a tap's buffers, and `Tap` with `hear`.

use std::sync::Arc;

use super::news::{Handler, Listening, News};
use super::rate_reader::Block;
use super::times::Moment;
use crate::apple::shared::counted;
use crate::apple_objects::runtime::Id;

/// Apple gives a tap a tenth of a second at least, and four tenths at most.
const TAP_SECONDS: f64 = 0.1;
const LONGEST_TAP_SECONDS: f64 = 0.4;

pub struct Tap {
    pub block: Handler,
    pub frames: usize,
    /// The format object its buffers have; a reference is held. It fits sound of `shape`.
    pub format: Id,
    shape: (f64, usize),
    /// Turned off when the tap is taken away, also for sound already on its way.
    pub listening: Arc<Listening>,
    collected: Vec<f32>,
    first: i64,
}

impl Tap {
    pub fn new(block: Handler, frames: usize, format: Id, shape: (f64, usize)) -> Tap {
        Tap {
            block,
            frames,
            format: counted::retain(format),
            shape,
            listening: Arc::default(),
            collected: Vec::new(),
            first: 0,
        }
    }
}

impl Tap {
    /// Takes in what a node gave and passes on whole buffers of it.
    pub fn hear(
        &mut self,
        block: &Option<Block>,
        frames: usize,
        shape: (f64, usize),
        now: Moment,
        news: &mut Vec<News>,
    ) {
        let (rate, channels) = shape;
        if self.shape != shape {
            // The node was connected anew: a buffer never mixes two kinds of sound.
            self.collected.clear();
            self.shape = shape;
            counted::release(std::mem::replace(&mut self.format, 0));
        }
        if self.collected.is_empty() {
            self.first = now.frame.unwrap_or(0);
        }
        match block {
            Some(block) => self.collected.extend_from_slice(&block.samples),
            None => self.collected.resize(self.collected.len() + frames * channels, 0.0),
        }
        let [least, most] = [TAP_SECONDS, LONGEST_TAP_SECONDS].map(|seconds| ((seconds * rate) as usize).max(1));
        let count = self.frames.clamp(least, most) * channels;
        while self.collected.len() >= count {
            let Some(again) = self.block.again() else { break };
            news.push(News::Heard {
                tap: again,
                listening: self.listening.clone(),
                format: counted::retain(self.format),
                rate,
                channels,
                samples: self.collected.drain(..count).collect(),
                moment: Moment {
                    frame: Some(self.first),
                    ..now
                },
            });
            self.first += (count / channels) as i64;
        }
    }
}

impl Drop for Tap {
    fn drop(&mut self) {
        counted::release(self.format);
    }
}
