//! PHASE on the sound thread: it takes no lock, frees nothing and calls no app code.
//!
//! Used by `super::control`, which publishes a `Plan` of what to play and changes each voice's
//! levels, and by `crate::apple::audio::sound::mix`. Uses `super::{reverb, streams}`.
//!
//! Main parts, in order: `Level`, `Voice`, `Room`, `Plan`, publishing and reclaiming, and `mix`.

use std::cell::UnsafeCell;
use std::f32::consts::TAU;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicIsize, AtomicPtr, AtomicU32, AtomicU64, Ordering};
use std::sync::Arc;

use super::reverb::Reverb;
use super::streams::{PullRing, PushQueue};

/// How many parts of the spectrum have their own level: low, middle and high.
pub(super) const BANDS: usize = 3;
/// Where the spectrum is split, in hertz.
const CROSSOVERS: [f32; 2] = [500.0, 4000.0];
/// The most frames mixed in one piece.
const BLOCK_FRAMES: usize = 4096;
/// Means that no position was asked for.
const NO_SEEK: u64 = u64::MAX;

/// A number one thread sets and the sound thread reads.
#[derive(Default)]
pub(super) struct Level(AtomicU32);

impl Level {
    pub(super) fn new(value: f32) -> Level {
        Level(AtomicU32::new(value.to_bits()))
    }

    pub(super) fn set(&self, value: f32) {
        self.0.store(value.to_bits(), Ordering::Relaxed);
    }

    pub(super) fn get(&self) -> f32 {
        f32::from_bits(self.0.load(Ordering::Relaxed))
    }
}

/// What the sound thread remembers of one voice between turns.
#[derive(Default)]
struct Memory {
    /// Whether the voice has had a turn.
    started: bool,
    low: [f32; 2],
    lower_high: [f32; 2],
    /// The levels the last turn ended with, so that a change is a ramp and not a click.
    left: f32,
    right: f32,
}

/// One sounding voice: its levels, how far it is, and whether it has ended.
pub(super) struct Voice {
    pub(super) left: Level,
    pub(super) right: Level,
    pub(super) bands: [Level; BANDS],
    /// How much of the voice goes to the reverb.
    pub(super) send: Level,
    pub(super) rate: Level,
    /// The place in the sound, in its own frames, as the bits of an `f64`.
    position: AtomicU64,
    seek: AtomicU64,
    finished: AtomicBool,
    memory: UnsafeCell<Memory>,
}

// SAFETY: only the sound thread touches `memory`, and `mix` never runs twice at once.
unsafe impl Sync for Voice {}

impl Voice {
    pub(super) fn new() -> Arc<Voice> {
        Arc::new(Voice {
            left: Level::new(0.0),
            right: Level::new(0.0),
            bands: std::array::from_fn(|_| Level::new(1.0)),
            send: Level::new(0.0),
            rate: Level::new(1.0),
            position: AtomicU64::new(0),
            seek: AtomicU64::new(NO_SEEK),
            finished: AtomicBool::new(false),
            memory: UnsafeCell::new(Memory::default()),
        })
    }

    /// Asks for another place in the sound, counted in its own frames.
    pub(super) fn seek(&self, frame: f64) {
        self.seek.store(frame.max(0.0).to_bits(), Ordering::Release);
        self.finished.store(false, Ordering::Release);
    }

    pub(super) fn finished(&self) -> bool {
        self.finished.load(Ordering::Acquire)
    }
}

/// Where a voice gets its sound from.
#[derive(Clone)]
pub(super) enum Feed {
    /// Stereo samples held whole.
    Sound {
        samples: Arc<Vec<f32>>,
        rate: f64,
        looping: bool,
    },
    Pushed(Arc<PushQueue>),
    Pulled(Arc<PullRing>),
}

struct Space {
    send: Vec<f32>,
    reverb: Reverb,
}

/// What one engine's voices share: its reverb and the count of frames it has played.
pub(super) struct Room {
    space: UnsafeCell<Space>,
    pub(super) frames: AtomicI64,
    pub(super) preset: AtomicIsize,
}

// SAFETY: only the sound thread touches `space`, and `mix` never runs twice at once.
unsafe impl Sync for Room {}
// SAFETY: the delay lines are plain memory that any thread may free.
unsafe impl Send for Room {}

impl Room {
    pub(super) fn new(output_rate: f32) -> Arc<Room> {
        Arc::new(Room {
            space: UnsafeCell::new(Space {
                send: vec![0.0; BLOCK_FRAMES * 2],
                reverb: Reverb::new(output_rate),
            }),
            frames: AtomicI64::new(0),
            preset: AtomicIsize::new(0),
        })
    }
}

/// A voice and the engine it sounds in.
pub(super) struct Played {
    pub(super) voice: Arc<Voice>,
    pub(super) feed: Feed,
    pub(super) room: usize,
}

/// Everything the sound thread plays until the next plan.
#[derive(Default)]
pub(super) struct Plan {
    pub(super) voices: Vec<Played>,
    pub(super) rooms: Vec<Arc<Room>>,
    /// The plan retired before this one, while both wait to be freed.
    older: usize,
}

static INBOX: AtomicPtr<Plan> = AtomicPtr::new(std::ptr::null_mut());
static CURRENT: AtomicPtr<Plan> = AtomicPtr::new(std::ptr::null_mut());
static RETIRED: AtomicPtr<Plan> = AtomicPtr::new(std::ptr::null_mut());
static MIXING: AtomicBool = AtomicBool::new(false);

/// Hands a new plan to the sound thread.
pub(super) fn publish(plan: Plan) {
    let unread = INBOX.swap(Box::into_raw(Box::new(plan)), Ordering::AcqRel);
    if !unread.is_null() {
        // SAFETY: the sound thread never saw it, so it is ours again.
        drop(unsafe { Box::from_raw(unread) });
    }
}

/// Frees the plans the sound thread is done with; never call this on the sound thread.
pub(super) fn reclaim() {
    let mut plan = RETIRED.swap(std::ptr::null_mut(), Ordering::AcqRel);
    while !plan.is_null() {
        // SAFETY: a retired plan is no longer read by anyone.
        let owned = unsafe { Box::from_raw(plan) };
        plan = owned.older as *mut Plan;
    }
}

fn retire(plan: *mut Plan) {
    let mut head = RETIRED.load(Ordering::Acquire);
    loop {
        // SAFETY: the sound thread owns `plan` until it is in the list.
        unsafe { (*plan).older = head as usize };
        match RETIRED.compare_exchange(head, plan, Ordering::AcqRel, Ordering::Acquire) {
            Ok(_) => return,
            Err(now) => head = now,
        }
    }
}

/// Mixes every playing PHASE sound into the stereo `output`.
pub fn mix(output: &mut [f32], frames: usize, rate: f64) {
    if frames == 0 || rate <= 0.0 || MIXING.swap(true, Ordering::Acquire) {
        return;
    }
    let incoming = INBOX.swap(std::ptr::null_mut(), Ordering::AcqRel);
    if !incoming.is_null() {
        let old = CURRENT.swap(incoming, Ordering::AcqRel);
        if !old.is_null() {
            retire(old);
        }
    }
    // SAFETY: only this function replaces the current plan, and it does not run twice at once.
    let plan = unsafe { CURRENT.load(Ordering::Acquire).as_ref() };
    let frames = frames.min(output.len() / 2);
    if let Some(plan) = plan {
        for piece in output[..frames * 2].chunks_mut(BLOCK_FRAMES * 2) {
            mix_piece(plan, piece, rate);
        }
    }
    MIXING.store(false, Ordering::Release);
    if plan.is_some_and(|plan| !plan.rooms.is_empty()) {
        super::control::wake_from_sound_thread();
    }
}

fn mix_piece(plan: &Plan, output: &mut [f32], rate: f64) {
    let length = output.len();
    for room in &plan.rooms {
        // SAFETY: this is the sound thread.
        unsafe { (&mut *room.space.get()).send[..length].fill(0.0) };
    }
    for played in &plan.voices {
        let Some(room) = plan.rooms.get(played.room) else {
            continue;
        };
        // SAFETY: this is the sound thread.
        let send = unsafe { &mut (&mut *room.space.get()).send[..length] };
        render(played, output, send, rate);
    }
    for room in &plan.rooms {
        // SAFETY: this is the sound thread.
        let space = unsafe { &mut *room.space.get() };
        space.reverb.use_preset(room.preset.load(Ordering::Relaxed));
        space.reverb.process(&space.send[..length], output);
        room.frames.fetch_add((length / 2) as i64, Ordering::Relaxed);
    }
}

fn render(played: &Played, output: &mut [f32], send: &mut [f32], rate: f64) {
    let voice = &*played.voice;
    let asked = voice.seek.swap(NO_SEEK, Ordering::AcqRel);
    if asked != NO_SEEK {
        voice.position.store(asked, Ordering::Release);
    }
    if voice.finished() {
        return;
    }
    let frames = output.len() / 2;
    // SAFETY: this is the sound thread.
    let memory = unsafe { &mut *voice.memory.get() };
    let (left, right) = (voice.left.get(), voice.right.get());
    // A sound's first turn starts at its levels; a ramp would soften its attack.
    if !memory.started {
        (memory.started, memory.left, memory.right) = (true, left, right);
    }
    let left_step = (left - memory.left) / frames as f32;
    let right_step = (right - memory.right) / frames as f32;
    let (start_left, start_right) = (memory.left, memory.right);
    let bands: [f32; BANDS] = std::array::from_fn(|band| voice.bands[band].get());
    let smoothing = CROSSOVERS.map(|hertz| 1.0 - (-TAU * hertz / rate as f32).exp());
    let wet = voice.send.get();
    let speed = f64::from(voice.rate.get()) / rate;

    let mut emit = |index: usize, sample: [f32; 2]| {
        let mut shaped = [0.0; 2];
        for side in 0..2 {
            let input = sample[side];
            memory.low[side] += smoothing[0] * (input - memory.low[side]);
            memory.lower_high[side] += smoothing[1] * (input - memory.lower_high[side]);
            let middle = memory.lower_high[side] - memory.low[side];
            let high = input - memory.lower_high[side];
            shaped[side] = memory.low[side] * bands[0] + middle * bands[1] + high * bands[2];
        }
        let gains = [
            start_left + left_step * (index + 1) as f32,
            start_right + right_step * (index + 1) as f32,
        ];
        for side in 0..2 {
            let value = shaped[side] * gains[side];
            output[index * 2 + side] += value;
            send[index * 2 + side] += value * wet;
        }
    };

    let mut position = f64::from_bits(voice.position.load(Ordering::Acquire));
    match &played.feed {
        Feed::Sound {
            samples,
            rate: own,
            looping,
        } => {
            let total = samples.len() / 2;
            for index in 0..frames {
                if total == 0 || (!looping && position >= total as f64) {
                    voice.finished.store(true, Ordering::Release);
                    break;
                }
                if position >= total as f64 {
                    position %= total as f64;
                }
                let first = (position as usize).min(total - 1);
                let second = match first + 1 < total {
                    true => first + 1,
                    false if *looping => 0,
                    false => first,
                };
                let part = (position - first as f64) as f32;
                let sample = std::array::from_fn(|side| {
                    samples[first * 2 + side] * (1.0 - part) + samples[second * 2 + side] * part
                });
                emit(index, sample);
                position += own * speed;
            }
            if !looping && total > 0 && position >= total as f64 {
                voice.finished.store(true, Ordering::Release);
            }
        }
        Feed::Pushed(queue) => queue.read(&mut position, speed, frames, &mut emit),
        Feed::Pulled(ring) => ring.read(&mut position, speed, frames, &mut emit),
    }
    voice.position.store(position.to_bits(), Ordering::Release);
    memory.left = left;
    memory.right = right;
}
