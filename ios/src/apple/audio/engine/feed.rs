//! Reads a sound file from any frame on, decoding only what is needed next.
//!
//! Used by `super::files` (`AVAudioFile`) and `super::player` (files that play). Uses
//! `crate::apple::audio::sound::music_decode`, which reads every kind of sound file.
//!
//! Main parts, in order: `Feed`, opening, reading at a place, and moving to it.

use crate::apple::audio::sound::music_decode::{decode_packet, open, seek_opened, Opened, Source};

/// Everything is decoded to left and right.
const DECODED_CHANNELS: usize = 2;
/// A place this many frames ahead is reached by decoding on, which is exact.
const NEAR_FRAMES: u64 = 8192;

pub struct Feed {
    source: Source,
    opened: Opened,
    pub rate: f64,
    /// Decoded frames not read yet, from `used` on, and the file's frame number of the first.
    ready: Vec<f32>,
    used: usize,
    place: u64,
    ended: bool,
}

impl Feed {
    pub fn open(path: &str) -> Result<Feed, String> {
        let source = Source::File(path.to_string());
        let (opened, rate) = open(&source)?;
        Ok(Feed {
            source,
            opened,
            rate,
            ready: Vec::new(),
            used: 0,
            place: 0,
            ended: false,
        })
    }

    /// Fills `out` from the file's frame `first` on; frames past the end stay as they are.
    ///
    /// Gives the number of frames read.
    pub fn read_at(&mut self, first: u64, channels: usize, out: &mut [f32]) -> usize {
        self.go_to(first);
        let mut done = 0;
        let frames = out.len() / channels;
        while done < frames {
            let left = self.ready.len() / DECODED_CHANNELS - self.used;
            if left == 0 {
                if !self.decode() {
                    break;
                }
                continue;
            }
            let count = left.min(frames - done);
            for frame in 0..count {
                let from = (self.used + frame) * DECODED_CHANNELS;
                let to = (done + frame) * channels;
                for channel in 0..channels {
                    out[to + channel] = self.ready[from + channel.min(DECODED_CHANNELS - 1)];
                }
            }
            self.used += count;
            self.place += count as u64;
            done += count;
        }
        done
    }

    /// Every frame there is, counted by decoding to the end.
    pub fn count_frames(&mut self) -> u64 {
        while self.decode() {
            self.place += (self.ready.len() / DECODED_CHANNELS) as u64;
            self.used = self.ready.len() / DECODED_CHANNELS;
        }
        self.place
    }

    fn decode(&mut self) -> bool {
        if self.ended {
            return false;
        }
        match decode_packet(&mut self.opened) {
            Some(samples) => {
                self.ready = samples;
                self.used = 0;
                true
            }
            None => {
                self.ended = true;
                false
            }
        }
    }

    /// Moves the file to `wanted` or a little before it, and gives the frame reached.
    fn seek(&mut self, wanted: u64) -> Option<u64> {
        // A rough jump may land a little late; one that aims earlier lands before.
        for early in [0.0, 1.0] {
            let seconds = wanted as f64 / self.rate - early;
            if seconds <= 0.0 {
                break;
            }
            let reached = seek_opened(&mut self.opened, &self.source, seconds, self.rate)?;
            let place = (reached * self.rate).round() as u64;
            if place <= wanted {
                return Some(place);
            }
        }
        // Opening again is the surest way back to the very start.
        self.opened = open(&self.source).ok()?.0;
        Some(0)
    }

    fn go_to(&mut self, wanted: u64) {
        if wanted == self.place {
            return;
        }
        if wanted < self.place || wanted > self.place + NEAR_FRAMES {
            let Some(place) = self.seek(wanted) else {
                self.ended = true;
                return;
            };
            self.ready.clear();
            self.used = 0;
            self.ended = false;
            self.place = place;
        }
        while self.place < wanted {
            let left = (self.ready.len() / DECODED_CHANNELS - self.used) as u64;
            if left == 0 && !self.decode() {
                // Past the end: later reads find nothing.
                self.place = wanted;
                return;
            }
            let left = (self.ready.len() / DECODED_CHANNELS - self.used) as u64;
            let skipped = left.min(wanted - self.place);
            self.used += skipped as usize;
            self.place += skipped;
        }
    }
}
