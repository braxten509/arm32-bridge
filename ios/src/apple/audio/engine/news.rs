//! Tells the game what happened to its sounds: a buffer ended, or a tap has new samples.
//!
//! The sound thread may not wait for game code, so a thread of its own calls the game's blocks, as
//! on an iPhone. Used by `super::{graph, player, engine_objects}`. Uses `super::{buffers, formats, times}`
//! and `crate::apple_system::mach` for block memory.
//!
//! Main parts, in order: `Handler` (a kept block), `Listening` (whether a tap is on), `News`, `tell`, and the thread that calls.

use std::cell::Cell;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{channel, Sender};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use super::buffers::make_buffer;
use super::formats::{make_format, standard};
use super::times::{make_time, Moment};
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
        block_release(self.block as *mut BlockHeader);
    }
}

/// Whether a tap is still wanted, and the lock held while its block is called.
pub struct Listening {
    on: AtomicBool,
    calling: Mutex<()>,
}

impl Default for Listening {
    fn default() -> Listening {
        Listening {
            on: AtomicBool::new(true),
            calling: Mutex::new(()),
        }
    }
}

impl Listening {
    /// Ends a tap. Once this returns, its block is not called any more, unless the block itself is
    /// what waits for this thread.
    pub fn end(&self) {
        /// How long a call that is under way is waited for, and how often it is looked at.
        const LOOKS: usize = 200;
        const BETWEEN_LOOKS: Duration = Duration::from_millis(1);
        self.on.store(false, Ordering::SeqCst);
        if TELLING.get() {
            return;
        }
        for _ in 0..LOOKS {
            if self.calling.try_lock().is_ok() {
                return;
            }
            std::thread::sleep(BETWEEN_LOOKS);
        }
    }
}

pub enum News {
    Ended(Handler),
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

/// Passes news on to the game, soon and in order, without waiting.
pub fn tell(news: Vec<News>) {
    static SENDER: OnceLock<Mutex<Sender<News>>> = OnceLock::new();
    if news.is_empty() {
        return;
    }
    let sender = SENDER.get_or_init(|| {
        let (sender, receiver) = channel::<News>();
        std::thread::Builder::new()
            .name("ios-sound-news".into())
            .spawn(move || {
                TELLING.set(true);
                receiver.iter().for_each(pass_on);
            })
            .expect("sound news thread");
        Mutex::new(sender)
    });
    let sender = sender.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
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

fn pass_on(news: News) {
    let mark = counted::pool_mark();
    match news {
        News::Ended(handler) => handler.call(),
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
            let _calling = listening
                .calling
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if listening.on.load(Ordering::SeqCst) {
                let code: extern "C" fn(usize, Id, Id) = unsafe { std::mem::transmute(tap.code()) };
                let shape = match format {
                    0 => make_format(standard(rate, channels as u32)),
                    known => known,
                };
                code(tap.block(), make_buffer(shape, channels, &samples), make_time(moment));
            }
            counted::release(format);
        }
    }
    counted::pool_drain(mark);
}
