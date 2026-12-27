//! Sound an app gives PHASE while it plays: pushed buffers, and a block that is pulled.
//!
//! Both pass sound to the sound thread without a lock. Used by `super::{render, sound_nodes,
//! control}`. Uses `crate::apple::shared::done_blocks` for completion handlers.
//!
//! Main parts, in order: `PushQueue` with its producer and consumer halves, then `PullRing`.

use std::cell::UnsafeCell;
use std::sync::atomic::{AtomicBool, AtomicPtr, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

use crate::apple::shared::done_blocks::DoneBlock;

/// The frames a pull stream holds ready.
const RING_FRAMES: usize = 8192;

struct Chunk {
    /// Stereo samples.
    samples: Vec<f32>,
    rate: f64,
    looping: bool,
    /// Whether it may cut in when the chunk before it comes round to its start.
    at_loop: bool,
    serial: u64,
    /// Set by the sound thread once it has played the chunk.
    done: AtomicBool,
    next: AtomicPtr<Chunk>,
    /// Only the producer's side touches this, while it holds the producer lock.
    completion: UnsafeCell<Option<DoneBlock>>,
}

impl Chunk {
    fn boxed(samples: Vec<f32>, rate: f64, serial: u64, completion: Option<DoneBlock>) -> Box<Chunk> {
        Box::new(Chunk {
            samples,
            rate,
            looping: false,
            at_loop: false,
            serial,
            done: AtomicBool::new(false),
            next: AtomicPtr::new(std::ptr::null_mut()),
            completion: UnsafeCell::new(completion),
        })
    }
}

/// How a pushed buffer is to be played.
#[derive(Clone, Copy, Default)]
pub(super) struct Manner {
    pub(super) looping: bool,
    pub(super) interrupts: bool,
    pub(super) interrupts_at_loop: bool,
}

struct Producer {
    first: *mut Chunk,
    last: *mut Chunk,
    serial: u64,
}

// SAFETY: the chunks are reached only through the lock that holds the producer.
unsafe impl Send for Producer {}

/// Buffers waiting to be played, added by app threads and taken by the sound thread.
pub(super) struct PushQueue {
    producer: Mutex<Producer>,
    /// The chunk the sound thread is at; only it moves this, and only forward.
    head: AtomicPtr<Chunk>,
    /// Chunks with a smaller serial were interrupted.
    skip_to: AtomicU64,
}

// SAFETY: chunks are shared as described on each field of `Chunk`.
unsafe impl Sync for PushQueue {}
// SAFETY: as above.
unsafe impl Send for PushQueue {}

impl PushQueue {
    pub(super) fn new() -> Arc<PushQueue> {
        let start = Chunk::boxed(Vec::new(), 1.0, 0, None);
        start.done.store(true, Ordering::Release);
        let start = Box::into_raw(start);
        Arc::new(PushQueue {
            producer: Mutex::new(Producer {
                first: start,
                last: start,
                serial: 0,
            }),
            head: AtomicPtr::new(start),
            skip_to: AtomicU64::new(0),
        })
    }

    fn producer(&self) -> MutexGuard<'_, Producer> {
        self.producer.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    pub(super) fn push(&self, samples: Vec<f32>, rate: f64, manner: Manner, completion: Option<DoneBlock>) {
        let mut producer = self.producer();
        producer.serial += 1;
        let mut chunk = Chunk::boxed(samples, rate, producer.serial, completion);
        chunk.looping = manner.looping;
        chunk.at_loop = manner.interrupts_at_loop;
        let chunk = Box::into_raw(chunk);
        // SAFETY: the last chunk is never freed, as the sound thread cannot be past it.
        unsafe { (*producer.last).next.store(chunk, Ordering::Release) };
        producer.last = chunk;
        if manner.interrupts {
            self.skip_to.store(producer.serial, Ordering::Release);
        }
    }

    /// Takes the handlers of the chunks that were played, or of all, and frees what is behind.
    pub(super) fn collect(&self, all: bool) -> Vec<DoneBlock> {
        let mut producer = self.producer();
        let head = self.head.load(Ordering::Acquire);
        let mut ended = Vec::new();
        let mut chunk = producer.first;
        let mut behind = true;
        while !chunk.is_null() {
            // SAFETY: chunks from `first` on live until this function frees them.
            let held = unsafe { &*chunk };
            if all || held.done.load(Ordering::Acquire) {
                // SAFETY: the producer lock is held.
                ended.extend(unsafe { (*held.completion.get()).take() });
            }
            let next = held.next.load(Ordering::Acquire);
            behind &= chunk != head;
            if behind {
                producer.first = next;
                // SAFETY: the sound thread is past this chunk and cannot go back.
                drop(unsafe { Box::from_raw(chunk) });
            }
            chunk = next;
        }
        ended
    }

    /// Plays `frames` frames on the sound thread.
    pub(super) fn read(&self, position: &mut f64, speed: f64, frames: usize, emit: &mut impl FnMut(usize, [f32; 2])) {
        let mut index = 0;
        while index < frames {
            let at = self.head.load(Ordering::Acquire);
            // SAFETY: the chunk the sound thread is at is never freed.
            let chunk = unsafe { &*at };
            let next = chunk.next.load(Ordering::Acquire);
            // SAFETY: a chunk that is linked in is complete.
            let next_cuts_in = unsafe { next.as_ref() }.is_some_and(|next| next.at_loop);
            let total = chunk.samples.len() / 2;
            let skipped = chunk.serial < self.skip_to.load(Ordering::Acquire);
            let ended = *position >= total as f64;
            let over = skipped || chunk.done.load(Ordering::Acquire) || total == 0;
            if over || (ended && (!chunk.looping || next_cuts_in)) {
                chunk.done.store(true, Ordering::Release);
                if next.is_null() {
                    return;
                }
                self.head.store(next, Ordering::Release);
                *position = 0.0;
                continue;
            }
            if ended {
                *position %= total as f64;
            }
            let first = (*position as usize).min(total - 1);
            let second = match first + 1 < total {
                true => first + 1,
                false if chunk.looping => 0,
                false => first,
            };
            let part = (*position - first as f64) as f32;
            emit(
                index,
                std::array::from_fn(|side| {
                    chunk.samples[first * 2 + side] * (1.0 - part) + chunk.samples[second * 2 + side] * part
                }),
            );
            *position += chunk.rate * speed;
            index += 1;
        }
        // A buffer that ended exactly with this turn is reported now, not at the next.
        // SAFETY: the chunk the sound thread is at is never freed.
        let chunk = unsafe { &*self.head.load(Ordering::Acquire) };
        if !chunk.looping && *position >= (chunk.samples.len() / 2) as f64 {
            chunk.done.store(true, Ordering::Release);
        }
    }
}

impl Drop for PushQueue {
    fn drop(&mut self) {
        let mut chunk = self.producer().first;
        while !chunk.is_null() {
            // SAFETY: nobody else holds the queue any more.
            let owned = unsafe { Box::from_raw(chunk) };
            chunk = owned.next.load(Ordering::Acquire);
        }
    }
}

/// Sound pulled from the app ahead of time: one thread writes and the sound thread reads.
pub(super) struct PullRing {
    samples: UnsafeCell<Vec<f32>>,
    written: AtomicUsize,
    consumed: AtomicUsize,
    pub(super) rate: f64,
}

// SAFETY: the writer and the reader never touch the same frames, which the two counts keep apart.
unsafe impl Sync for PullRing {}
// SAFETY: plain numbers.
unsafe impl Send for PullRing {}

impl PullRing {
    pub(super) fn new(rate: f64) -> Arc<PullRing> {
        Arc::new(PullRing {
            samples: UnsafeCell::new(vec![0.0; RING_FRAMES * 2]),
            written: AtomicUsize::new(0),
            consumed: AtomicUsize::new(0),
            rate,
        })
    }

    /// The frames written and not yet played.
    pub(super) fn waiting(&self) -> usize {
        self.written.load(Ordering::Acquire) - self.consumed.load(Ordering::Acquire)
    }

    /// The place in the stream of the next frame to be written.
    pub(super) fn frames_written(&self) -> usize {
        self.written.load(Ordering::Acquire)
    }

    /// Adds stereo frames, as many as fit.
    pub(super) fn write(&self, stereo: &[f32]) {
        let start = self.written.load(Ordering::Acquire);
        let count = (stereo.len() / 2).min(RING_FRAMES - self.waiting());
        for frame in 0..count {
            let place = (start + frame) % RING_FRAMES * 2;
            // SAFETY: the reader stays behind `written`, and only one thread writes.
            unsafe {
                let samples = (*self.samples.get()).as_mut_ptr();
                samples.add(place).write(stereo[frame * 2]);
                samples.add(place + 1).write(stereo[frame * 2 + 1]);
            }
        }
        self.written.store(start + count, Ordering::Release);
    }

    /// Plays `frames` frames on the sound thread; `position` counts from the start of the stream.
    pub(super) fn read(&self, position: &mut f64, speed: f64, frames: usize, emit: &mut impl FnMut(usize, [f32; 2])) {
        let written = self.written.load(Ordering::Acquire);
        for index in 0..frames {
            let first = *position as usize;
            if first >= written {
                break;
            }
            let second = (first + 1).min(written - 1);
            let part = (*position - first as f64) as f32;
            let sample = std::array::from_fn(|side| {
                // SAFETY: both frames are written and not yet given back to the writer.
                unsafe {
                    let samples = (*self.samples.get()).as_ptr();
                    let here = *samples.add(first % RING_FRAMES * 2 + side);
                    let there = *samples.add(second % RING_FRAMES * 2 + side);
                    here * (1.0 - part) + there * part
                }
            });
            emit(index, sample);
            *position += self.rate * speed;
        }
        self.consumed
            .store((*position as usize).min(written), Ordering::Release);
    }
}
