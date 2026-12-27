//! The sound of one sampler unit: its voices, and the timed actions that start and stop them.
//!
//! App threads and the sequencer only put actions into the unit's inbox; the sound thread takes
//! them when it can without waiting, and renders up to each one's frame. Used by
//! `super::{sampler, playback}` and the engine's graph. Uses `super::bank` for loaded instruments.
//!
//! Main parts, in order: the frame clock, `Action`, `Unit` and its inbox, the voices, rendering.

use std::f64::consts::TAU;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, TryLockError};

use super::bank::{Bank, Zone};

const MOST_VOICES: usize = 64;
/// How far ahead of the clock a unit's pieces may run.
const MOST_AHEAD: u64 = 8192;
/// Room for actions waiting for their frame; more than this many are dropped.
const MOST_WAITING: usize = 4096;
const CHANNELS: usize = 16;
const CONCERT_PITCH_NOTE: f64 = 69.0;
const CONCERT_PITCH_HERTZ: f64 = 440.0;
const ATTACK_SECONDS: f64 = 0.008;
const RELEASE_SECONDS: f64 = 0.14;
const VOICE_HEADROOM: f32 = 0.18;
const CENTER_PITCH_BEND: f64 = 8192.0;
const PITCH_BEND_SEMITONES: f64 = 2.0;

/// Output frames played since the program started: the time that actions are given in.
static CLOCK: AtomicU64 = AtomicU64::new(0);
static OUTPUT_RATE: AtomicU32 = AtomicU32::new(48_000);

pub(super) fn clock() -> u64 {
    CLOCK.load(Ordering::Acquire)
}

pub(super) fn output_rate() -> f64 {
    f64::from(OUTPUT_RATE.load(Ordering::Relaxed))
}

/// Called once a turn of the sound thread, after every sampler has rendered it.
pub(super) fn advance_clock(frames: usize, rate: f64) {
    OUTPUT_RATE.store(rate as u32, Ordering::Relaxed);
    CLOCK.fetch_add(frames as u64, Ordering::AcqRel);
}

#[derive(Clone)]
pub(super) enum Action {
    NoteOn {
        channel: u8,
        note: u8,
        velocity: u8,
    },
    NoteOff {
        channel: u8,
        note: u8,
    },
    Control {
        channel: u8,
        controller: u8,
        value: u8,
    },
    Bend {
        channel: u8,
        value: u16,
    },
    /// Release everything that sounds.
    Silence,
    /// Forget the sender's waiting actions and release the notes it started.
    Cancel,
    Load(Arc<Bank>),
}

#[derive(Clone)]
struct Timed {
    /// The frame of the clock to act at; 0 acts at once.
    at: u64,
    /// Who sent it: a sequencer, or 0 for the app's own calls.
    sender: usize,
    action: Action,
}

#[derive(Clone, Copy)]
struct Channel {
    volume: f32,
    expression: f32,
    pan: f32,
    bend: f64,
    sustain: bool,
}

const PLAIN_CHANNEL: Channel = Channel {
    volume: 1.0,
    expression: 1.0,
    pan: 0.0,
    bend: 0.0,
    sustain: false,
};

struct Voice {
    sender: usize,
    channel: u8,
    note: u8,
    velocity: f32,
    phase: f64,
    position: f64,
    /// The instrument zone it plays; without one it plays the built-in tone.
    zone: Option<Arc<Zone>>,
    envelope: f32,
    releasing: bool,
    sustained: bool,
}

struct Playing {
    /// The clock's frame that the next render starts at.
    next: u64,
    voices: Vec<Voice>,
    channels: [Channel; CHANNELS],
    waiting: Vec<Timed>,
    bank: Option<Arc<Bank>>,
}

/// The settings of a unit that apply to all its voices.
#[derive(Clone, Copy, Default)]
pub struct Settings {
    pub gain_decibels: f32,
    pub pan: f32,
    pub tuning_cents: f32,
}

/// One sampler unit.
pub struct Unit {
    inbox: Mutex<Vec<Timed>>,
    /// Only the sound thread locks this.
    playing: Mutex<Playing>,
    /// Banks the sound thread gave up, for another thread to free.
    retired: Mutex<Vec<Arc<Bank>>>,
    /// Set when an engine's graph renders the unit, so that nothing else does.
    pub(super) in_graph: AtomicBool,
}

impl Unit {
    pub(super) fn new() -> Arc<Unit> {
        Arc::new(Unit {
            inbox: Mutex::new(Vec::with_capacity(MOST_WAITING)),
            playing: Mutex::new(Playing {
                next: 0,
                voices: Vec::with_capacity(MOST_VOICES),
                channels: [PLAIN_CHANNEL; CHANNELS],
                waiting: Vec::with_capacity(MOST_WAITING),
                bank: None,
            }),
            retired: Mutex::new(Vec::with_capacity(8)),
            in_graph: AtomicBool::new(false),
        })
    }

    /// Queues an action for the clock's frame `at`; 0 means at once.
    /// Releases every note that sounds, for an engine that lets the unit go.
    pub(crate) fn silence(&self) {
        self.send(0, 0, Action::Silence);
    }

    pub(super) fn send(&self, sender: usize, at: u64, action: Action) {
        let mut inbox = self.inbox.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if inbox.len() < MOST_WAITING {
            inbox.push(Timed { at, sender, action });
        }
        drop(inbox);
        let mut retired = self.retired.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        retired.retain(|bank| Arc::strong_count(bank) > 1);
    }

    /// Takes what has arrived, never waiting for the lock.
    fn receive(&self, playing: &mut Playing) {
        let mut inbox = match self.inbox.try_lock() {
            Ok(inbox) => inbox,
            Err(TryLockError::Poisoned(poisoned)) => poisoned.into_inner(),
            Err(TryLockError::WouldBlock) => return,
        };
        for timed in inbox.drain(..) {
            if matches!(timed.action, Action::Cancel) {
                playing.waiting.retain(|waiting| waiting.sender != timed.sender);
            }
            if playing.waiting.len() < MOST_WAITING {
                // Kept in order of time; equal times stay in the order they were sent.
                let place = playing.waiting.partition_point(|waiting| waiting.at <= timed.at);
                playing.waiting.insert(place, timed);
            }
        }
    }

    /// Adds `output.len() / 2` stereo frames at `rate`, on the sound thread.
    pub fn render(&self, output: &mut [f32], rate: f64, settings: Settings) {
        let Ok(mut playing) = self.playing.try_lock() else {
            return;
        };
        let playing = &mut *playing;
        self.receive(playing);
        let frames = output.len() / 2;
        // An engine may take one turn's sound in pieces, so a piece follows the one before,
        // unless that would drift away from the clock.
        let step = output_rate() / rate.max(1.0);
        let start = match playing.next {
            next if next >= clock() && next < clock() + MOST_AHEAD => next,
            _ => clock(),
        };
        playing.next = start + (frames as f64 * step) as u64;
        let mut done = 0;
        let mut acted = 0;
        while done < frames {
            let now = start + (done as f64 * step) as u64;
            while acted < playing.waiting.len() && playing.waiting[acted].at <= now {
                let (sender, action) = (playing.waiting[acted].sender, playing.waiting[acted].action.clone());
                self.act(playing, sender, action);
                acted += 1;
            }
            // Render up to the next action's frame.
            let until = playing.waiting.get(acted).map_or(frames, |next| {
                (((next.at - start) as f64 / step).ceil() as usize).clamp(done + 1, frames)
            });
            playing.sound(&mut output[done * 2..until * 2], rate, settings);
            done = until;
        }
        playing.waiting.drain(..acted);
    }

    fn act(&self, playing: &mut Playing, sender: usize, action: Action) {
        match action {
            Action::NoteOn {
                channel,
                note,
                velocity: 0,
            } => playing.note_off(channel, note),
            Action::NoteOn {
                channel,
                note,
                velocity,
            } => playing.note_on(sender, channel, note, velocity),
            Action::NoteOff { channel, note } => playing.note_off(channel, note),
            Action::Control {
                channel,
                controller,
                value,
            } => playing.control(channel, controller, value),
            Action::Bend { channel, value } => {
                let normalized = (f64::from(value) - CENTER_PITCH_BEND) / CENTER_PITCH_BEND;
                playing.channels[usize::from(channel & 0x0F)].bend = normalized * PITCH_BEND_SEMITONES;
            }
            Action::Silence => playing.release(|_| true),
            Action::Cancel => playing.release(|voice| voice.sender == sender),
            Action::Load(bank) => {
                let old = playing.bank.replace(bank);
                if let (Some(old), Ok(mut retired)) = (old, self.retired.try_lock()) {
                    retired.push(old);
                }
            }
        }
    }
}

impl Playing {
    fn release(&mut self, which: impl Fn(&Voice) -> bool) {
        for voice in self.voices.iter_mut().filter(|voice| which(voice)) {
            voice.sustained = false;
            voice.releasing = true;
        }
    }

    /// Makes room for one more voice by ending the oldest releasing one, or the oldest.
    fn make_room(&mut self) {
        if self.voices.len() >= MOST_VOICES {
            let index = self.voices.iter().position(|voice| voice.releasing).unwrap_or(0);
            self.voices.remove(index);
        }
    }

    fn note_on(&mut self, sender: usize, channel: u8, note: u8, velocity: u8) {
        let channel = channel & 0x0F;
        let bank = self.bank.clone();
        for zone in bank.iter().flat_map(|bank| bank.zones(note, velocity)) {
            self.make_room();
            self.voices.push(Voice {
                sender,
                channel,
                note,
                velocity: f32::from(velocity) / 127.0,
                phase: 0.0,
                position: 0.0,
                zone: Some(Arc::clone(zone)),
                envelope: 0.0,
                releasing: false,
                sustained: false,
            });
        }
        // Without a loaded instrument the built-in tone plays.
        if bank.is_none() {
            self.make_room();
            self.voices.push(Voice {
                sender,
                channel,
                note,
                velocity: f32::from(velocity) / 127.0,
                phase: 0.0,
                position: 0.0,
                zone: None,
                envelope: 0.0,
                releasing: false,
                sustained: false,
            });
        }
    }

    fn note_off(&mut self, channel: u8, note: u8) {
        let channel = channel & 0x0F;
        let sustain = self.channels[usize::from(channel)].sustain;
        for voice in &mut self.voices {
            if voice.channel == channel && voice.note == note && !voice.releasing {
                if sustain {
                    voice.sustained = true;
                } else {
                    voice.releasing = true;
                }
            }
        }
    }

    fn control(&mut self, channel: u8, controller: u8, value: u8) {
        let channel = channel & 0x0F;
        let settings = &mut self.channels[usize::from(channel)];
        match controller {
            7 => settings.volume = f32::from(value) / 127.0,
            10 => settings.pan = (f32::from(value) - 64.0) / 64.0,
            11 => settings.expression = f32::from(value) / 127.0,
            64 => {
                settings.sustain = value >= 64;
                if value < 64 {
                    self.release(|voice| voice.channel == channel && voice.sustained);
                }
            }
            120 | 123 => self.release(|voice| voice.channel == channel),
            _ => {}
        }
    }

    fn sound(&mut self, output: &mut [f32], rate: f64, settings: Settings) {
        let master = 10.0f32.powf(settings.gain_decibels / 20.0);
        let tuning = f64::from(settings.tuning_cents) / 100.0;
        for voice in &mut self.voices {
            let channel = &self.channels[usize::from(voice.channel)];
            let semitones = f64::from(voice.note) + channel.bend + tuning;
            let zone = voice.zone.as_deref();
            let pan = channel.pan + settings.pan + zone.map_or(0.0, |zone| zone.pan);
            let angle = (pan.clamp(-1.0, 1.0) + 1.0) * std::f32::consts::FRAC_PI_4;
            let level = voice.velocity * channel.volume * channel.expression * master;
            let level = level * zone.map_or(VOICE_HEADROOM, |zone| zone.gain);
            let gains = [angle.cos() * level, angle.sin() * level];
            let attack = zone.map_or(ATTACK_SECONDS, |zone| zone.attack.max(0.001));
            let release = zone.map_or(RELEASE_SECONDS, |zone| zone.release.max(0.005));
            let attack = (1.0 / (attack * rate).max(1.0)) as f32;
            let release = (1.0 / (release * rate).max(1.0)) as f32;
            let increment = TAU * CONCERT_PITCH_HERTZ * 2f64.powf((semitones - CONCERT_PITCH_NOTE) / 12.0) / rate;
            let ratio = zone.map_or(0.0, |zone| zone.ratio(semitones, rate));

            for frame in output.chunks_exact_mut(2) {
                if voice.releasing {
                    voice.envelope = (voice.envelope - release).max(0.0);
                    if voice.envelope <= 0.0 {
                        break;
                    }
                } else {
                    voice.envelope = (voice.envelope + attack).min(1.0);
                }
                let sample = match zone {
                    Some(zone) => match zone.sample(&mut voice.position, ratio, voice.releasing) {
                        Some(sample) => sample,
                        None => {
                            voice.releasing = true;
                            voice.envelope = 0.0;
                            break;
                        }
                    },
                    None => {
                        let wave =
                            voice.phase.sin() + (voice.phase * 2.0).sin() * 0.35 + (voice.phase * 3.0).sin() * 0.12;
                        voice.phase = (voice.phase + increment) % TAU;
                        [(wave * 0.68) as f32; 2]
                    }
                };
                frame[0] += sample[0] * voice.envelope * gains[0];
                frame[1] += sample[1] * voice.envelope * gains[1];
            }
        }
        self.voices.retain(|voice| !(voice.releasing && voice.envelope <= 0.0));
    }
}
