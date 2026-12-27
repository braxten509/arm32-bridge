//! Tells the game what happened to its sounds: a buffer ended, a tap has new samples, or lent memory is free.
//!
//! The sound thread may not wait for game code, so a thread of its own calls the game's blocks, as
//! on an iPhone. Used by `super::{graph, player, engine_objects}`. Uses `super::{buffers, formats, times}`
//! and `crate::apple_system::mach` for block memory.
//!
//! Main parts, in order: `Handler` (a kept block), `Listening` (whether a tap is on), `News`, `tell`, and the thread that calls.

use std::cell::Cell;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use super::buffers::make_buffer;
use super::formats::{make_format, standard};
use super::times::{make_time, Moment};
use crate::apple::audio::sound::Presentation;
use crate::apple::shared::counted;
use crate::apple_objects::runtime::Id;
use crate::apple_system::mach::{block_copy, block_release, BlockHeader};

/// Buffers for taps that wait to be passed on, and how many may.
static WAITING: AtomicUsize = AtomicUsize::new(0);
const MOST_WAITING: usize = 64;

thread_local! {
    /// Whether this is the thread that calls the game's blocks.
    static TELLING: Cell<bool> = const { Cell::new(false) };
}

/// A copied block, let go of when dropped.
pub struct Handler {
    block: usize,
    /// The word a typed handler is given; `None` for one without arguments.
    word: Option<i64>,
}

impl Handler {
    /// Keeps `block`; `None` for nil.
    pub fn keep(block: usize, word: Option<i64>) -> Option<Handler> {
        let block = block_copy(block as *mut BlockHeader) as usize;
        (block != 0).then_some(Handler { block, word })
    }

    /// Another reference to the same block.
    pub fn again(&self) -> Option<Handler> {
        Handler::keep(self.block, self.word)
    }

    pub fn block(&self) -> usize {
        self.block
    }

    /// The code of the block, whose first argument is the block itself.
    pub fn code(&self) -> usize {
        unsafe { (*(self.block as *const BlockHeader)).invoke }
    }

    pub fn consumed(&self) -> bool {
        self.word == Some(0)
    }

    pub fn played_back(&self) -> bool {
        self.word == Some(2)
    }

    fn call(&self) {
        match self.word {
            Some(word) => {
                let code: extern "C" fn(usize, i64) = unsafe { std::mem::transmute(self.code()) };
                code(self.block, word);
            }
            None => {
                let code: extern "C" fn(usize) = unsafe { std::mem::transmute(self.code()) };
                code(self.block);
            }
        }
    }
}

impl Drop for Handler {
    fn drop(&mut self) {
        if self.block != 0 {
            block_release(self.block as *mut BlockHeader);
        }
    }
}

/// Whether a tap is still wanted and whether its callback has begun.
pub struct Listening {
    state: AtomicUsize,
}

const TAP_ON: usize = 1;
const TAP_CALLING: usize = 2;

impl Default for Listening {
    fn default() -> Self {
        Self {
            state: AtomicUsize::new(TAP_ON),
        }
    }
}

impl Listening {
    /// Stops new delivery, and gives any callback already in progress a chance to finish.
    pub fn end(&self) {
        let state = self.state.fetch_and(!TAP_ON, Ordering::AcqRel);
        if state & TAP_CALLING == 0 || TELLING.get() {
            return;
        }
        for _ in 0..200 {
            if self.state.load(Ordering::Acquire) & TAP_CALLING == 0 {
                return;
            }
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    fn begin(&self) -> bool {
        self.state
            .compare_exchange(TAP_ON, TAP_ON | TAP_CALLING, Ordering::AcqRel, Ordering::Relaxed)
            .is_ok()
    }

    fn finish(&self) {
        self.state.fetch_and(!TAP_CALLING, Ordering::Release);
    }
}

pub enum News {
    Ended(Handler),
    /// Memory a game lent to a buffer is free again; the block is given the game's buffer list.
    Freed(Handler, usize),
    Rendered(Handler, usize),
    Played(Handler, Presentation),
    Heard {
        tap: Handler,
        listening: Arc<Listening>,
        /// A held format object; 0 for Apple's favorite with `rate` and `channels`.
        format: Id,
        rate: f64,
        channels: usize,
        samples: Vec<f32>,
        moment: Moment,
    },
}

impl News {
    pub fn mark_rendered(&mut self, presentation: Option<Presentation>) {
        let Self::Rendered(handler, _) = self else { return };
        if let Some(presentation) = presentation.filter(|_| handler.played_back()) {
            // Move the copied block into the presentation queue without copying it again.
            let Self::Rendered(handler, _) =
                std::mem::replace(self, Self::Rendered(Handler { block: 0, word: None }, 0))
            else {
                return;
            };
            *self = Self::Played(handler, presentation);
        }
    }
}

/// Passes news on to the game, soon and in order, without waiting.
pub fn tell(news: Vec<News>) {
    static SENDER: OnceLock<Sender<News>> = OnceLock::new();
    if news.is_empty() {
        return;
    }
    let sender = SENDER.get_or_init(|| {
        let (sender, receiver) = channel::<News>();
        std::thread::Builder::new()
            .name("ios-sound-news".into())
            .spawn(move || {
                TELLING.set(true);
                deliver(receiver);
            })
            .expect("sound news thread");
        sender
    });
    for item in news {
        if let News::Heard { format, .. } = &item {
            if WAITING.load(Ordering::Relaxed) >= MOST_WAITING {
                // The game's block is too slow: it misses some sound instead of filling the memory.
                counted::release(*format);
                continue;
            }
            WAITING.fetch_add(1, Ordering::Relaxed);
        }
        let _ = sender.send(item);
    }
}

fn deliver(receiver: Receiver<News>) {
    let mut waiting = VecDeque::new();
    loop {
        let item = if waiting.is_empty() {
            receiver.recv().map_err(|_| RecvTimeoutError::Disconnected)
        } else {
            receiver.recv_timeout(Duration::from_millis(5))
        };
        match item {
            Ok(News::Played(handler, presentation)) => waiting.push_back((handler, presentation)),
            Ok(other) => pass_on(other),
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }
        let count = waiting.len();
        for _ in 0..count {
            if let Some((handler, presentation)) = waiting.pop_front() {
                if presentation.reached() {
                    pass_on(News::Ended(handler));
                } else {
                    waiting.push_back((handler, presentation));
                }
            }
        }
    }
}

fn pass_on(news: News) {
    let mark = counted::pool_mark();
    match news {
        News::Ended(handler) | News::Rendered(handler, _) | News::Played(handler, _) => handler.call(),
        News::Freed(handler, list) => {
            let code: extern "C" fn(usize, usize) = unsafe { std::mem::transmute(handler.code()) };
            code(handler.block(), list);
        }
        News::Heard {
            tap,
            listening,
            format,
            rate,
            channels,
            samples,
            moment,
        } => {
            WAITING.fetch_sub(1, Ordering::Relaxed);
            if listening.begin() {
                let code: extern "C" fn(usize, Id, Id) = unsafe { std::mem::transmute(tap.code()) };
                let shape = match format {
                    0 => make_format(standard(rate, channels as u32)),
                    known => known,
                };
                code(tap.block(), make_buffer(shape, channels, &samples), make_time(moment));
                listening.finish();
            }
            counted::release(format);
        }
    }
    counted::pool_drain(mark);
}
