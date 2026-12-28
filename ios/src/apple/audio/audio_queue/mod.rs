//! AudioToolbox `AudioQueue` playback, offline decoding, and shared queue state.
//!
//! Used by `fw::register`, `sound` (for mixing and CAF/AIFF packet decoding), and
//! `media::video_assets` (for PCM/codec helpers). Uses `audio_file`, `sound`, `fw::runloop`,
//! `apple_objects::runtime`, and `loader::symbols`.
//!
//! Recording queues are in `input`.
//!
//! Main parts, in order: submodules and re-exports, status/wait constants, queue state and
//! callback-turn locking, `register()`, and shared internal decoding/flushing helpers.

mod decode;
mod extras;
mod input;
mod offline;
mod playback;
mod properties;

#[cfg(feature = "own_tests")]
mod audio_queue_tests;

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread::ThreadId;
use std::time::{Duration, Instant};

use super::audio_file::{four, Asbd};
use super::sound::{self, Stream};
use crate::apple_objects::runtime::Id;
use crate::loader::symbols::Registry;

pub use decode::{config_from_cookie, decode_ima4, pcm_supported, read_pcm, remap, write_pcm, Decoder};
pub use playback::mix;

pub(super) const PARAMETER: i32 = -50;
pub(super) const OUT_OF_MEMORY: i32 = -108;
pub(super) const INVALID_BUFFER: i32 = -66687;
pub(super) const BUFFER_EMPTY: i32 = -66686;
pub(super) const DISPOSAL_PENDING: i32 = -66685;
pub(super) const INVALID_PROPERTY: i32 = -66684;
pub(super) const INVALID_PROPERTY_SIZE: i32 = -66683;
pub(super) const INVALID_PARAMETER: i32 = -66682;
pub(super) const CANNOT_START: i32 = -66681;
pub(super) const INVALID_RUN_STATE: i32 = -66678;
pub(super) const ENQUEUE_DURING_RESET: i32 = -66632;
pub(super) const INVALID_OFFLINE_MODE: i32 = -66626;
pub(super) const UNSUPPORTED_FORMAT: i32 = four(b"fmt?") as i32;
pub(super) const IS_RUNNING: u32 = four(b"aqrn");
pub(super) const MAX_CHANNELS: u32 = 64;
pub(super) const MAX_SAMPLE_RATE: f64 = 1e7;

/// Maximum time Stop, Reset, and Dispose wait for an in-flight callback on another thread.
const CALLBACK_WAIT: Duration = Duration::from_secs(2);

#[cfg(feature = "own_tests")]
thread_local! {
    /// How long this thread's Stop, Reset and Dispose wait: in tests only a hung run ends the
    /// wait, unless the test asks for another limit.
    pub(super) static CALLBACK_WAIT_HERE: std::cell::Cell<Duration> =
        const { std::cell::Cell::new(crate::apple::shared::test_gate::HANG_LIMIT) };
}

pub(super) static QUEUES: Mutex<Option<HashMap<usize, Arc<Queue>>>> = Mutex::new(None);

pub(super) type OutputCallback = extern "C" fn(usize, usize, usize);
pub(super) type InputCallback = extern "C" fn(usize, usize, usize, *const u8, u32, *const u8);
pub(super) type PropertyListener = extern "C" fn(usize, usize, u32);

/// A buffer the game enqueued, copied out of guest memory.
pub(super) struct Pending {
    pub(super) buffer: usize,
    pub(super) data: Vec<u8>,
    /// `(offset, size, frames)` per packet.
    pub(super) packets: Vec<(usize, usize, u32)>,
    pub(super) trim_start: u32,
    pub(super) trim_end: u32,
}

#[derive(Default)]
pub(super) struct State {
    pub(super) format: Asbd,
    pub(super) cookie: Vec<u8>,
    pub(super) layout: Vec<u8>,
    pub(super) callback: usize,
    pub(super) user: usize,
    pub(super) is_input: bool,
    /// A recording queue's buffers and what the microphone filled them with.
    pub(super) input: input::Capture,
    pub(super) copied_block: usize,
    pub(super) run_loop: Id,
    pub(super) pending: VecDeque<Pending>,
    pub(super) decoder: Option<Decoder>,
    pub(super) running: bool,
    /// Asked to stop once everything enqueued has played.
    pub(super) stopping: bool,
    pub(super) disposing: bool,
    /// The worker owns an undecoded buffer from the current epoch.
    pub(super) decoding: bool,
    /// Offline mode: the PCM format `AudioQueueOfflineRender` produces.
    pub(super) offline: Option<Asbd>,
    /// Offline: decoded sound (render format's channels) not yet handed out.
    pub(super) decoded: Vec<f32>,
    pub(super) decoded_rate: f64,
    pub(super) position: f64,
    /// Playing: stereo sound ready for the output, at `stream_rate`.
    pub(super) stream: Stream,
    pub(super) stream_rate: f64,
    /// Source frames played since the queue started.
    pub(super) played: f64,
    pub(super) volume: f32,
    pub(super) pan: f32,
    pub(super) listeners: Vec<(u32, usize, usize)>,
    /// `IsRunning` changed: listeners still to be told.
    pub(super) tell_running: bool,
    pub(super) buffers: Vec<usize>,
    /// Enqueued buffers not yet handed back, tagged with their enqueue epoch.
    ///
    /// Covers buffers waiting, decoding, or posted to a run loop. Whoever removes an entry owns
    /// delivering its callback, ensuring each buffer returns once.
    pub(super) outstanding: Vec<(usize, u64)>,
    /// Changes on every stop or reset; work begun before one is dropped.
    pub(super) epoch: u64,
    pub(super) quit: bool,
    /// Stop or Reset is handing flushed buffers back: enqueueing is refused.
    pub(super) resetting: u32,
    /// Properties stored as set (metering, time-pitch, codec policy, and decode buffer size).
    pub(super) settings: HashMap<u32, Vec<u8>>,
}

/// Which thread is running one of the queue's callbacks, and how deeply.
#[derive(Default)]
struct Busy {
    owner: Option<ThreadId>,
    depth: u32,
}

pub(super) struct Queue {
    pub(super) state: Mutex<State>,
    pub(super) wake: Condvar,
    /// Whether the playing worker thread was started.
    pub(super) worker: Mutex<bool>,
    busy: Mutex<Busy>,
    idle: Condvar,
}

/// Holds a queue's callback turn; one thread at a time, re-entrant.
pub(super) struct Turn<'a>(&'a Queue);

impl Drop for Turn<'_> {
    fn drop(&mut self) {
        let mut busy = self.0.busy.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        busy.depth -= 1;
        if busy.depth == 0 {
            busy.owner = None;
            self.0.idle.notify_all();
        }
    }
}

impl Queue {
    pub(super) fn new(state: State) -> Queue {
        Queue {
            state: Mutex::new(state),
            wake: Condvar::new(),
            worker: Mutex::new(false),
            busy: Mutex::default(),
            idle: Condvar::new(),
        }
    }

    pub(super) fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Takes the callback turn, waiting while another thread owns it up to `limit`.
    pub(super) fn take_turn(&self, limit: Option<Duration>) -> Option<Turn<'_>> {
        let me = std::thread::current().id();
        let deadline = limit.map(|duration| Instant::now() + duration);
        let mut busy = self.busy.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        while busy.depth > 0 && busy.owner != Some(me) {
            #[cfg(feature = "own_tests")]
            crate::apple::shared::test_gate::about_to_block();
            busy = match deadline {
                None => self.idle.wait(busy).unwrap_or_else(|poisoned| poisoned.into_inner()),
                Some(deadline) => {
                    let left = deadline.saturating_duration_since(Instant::now());
                    if left.is_zero() {
                        return None;
                    }
                    self.idle
                        .wait_timeout(busy, left)
                        .unwrap_or_else(|poisoned| poisoned.into_inner())
                        .0
                }
            };
        }
        busy.owner = Some(me);
        busy.depth += 1;
        Some(Turn(self))
    }

    pub(super) fn turn(&self) -> Turn<'_> {
        self.take_turn(None).expect("an unlimited wait ends with the turn")
    }
}

/// Returns how long Stop, Reset, and Dispose wait for a callback on another thread.
pub(super) fn callback_wait() -> Duration {
    #[cfg(feature = "own_tests")]
    if crate::own_tests::running() {
        return CALLBACK_WAIT_HERE.get();
    }
    CALLBACK_WAIT
}

/// Registers all `AudioQueue*` C functions in the symbol table.
pub fn register(registry: &mut Registry) {
    registry.function("AudioQueueNewOutput", playback::new_output as usize);
    registry.function("AudioQueueAllocateBuffer", playback::allocate_buffer as usize);
    registry.function(
        "AudioQueueAllocateBufferWithPacketDescriptions",
        playback::allocate_buffer_with_descriptions as usize,
    );
    registry.function("AudioQueueFreeBuffer", playback::free_buffer as usize);
    registry.function("AudioQueueEnqueueBuffer", playback::enqueue_buffer as usize);
    registry.function(
        "AudioQueueEnqueueBufferWithParameters",
        playback::enqueue_buffer_with_parameters as usize,
    );
    registry.function("AudioQueueStart", playback::start as usize);
    registry.function("AudioQueueStop", playback::stop as usize);
    registry.function("AudioQueuePause", playback::pause as usize);
    registry.function("AudioQueueFlush", playback::flush as usize);
    registry.function("AudioQueueReset", playback::reset as usize);
    registry.function("AudioQueuePrime", playback::prime as usize);
    registry.function("AudioQueueDispose", playback::dispose as usize);
    registry.function("AudioQueueSetProperty", properties::set_property as usize);
    registry.function("AudioQueueGetProperty", properties::get_property as usize);
    registry.function("AudioQueueGetPropertySize", properties::get_property_size as usize);
    registry.function("AudioQueueAddPropertyListener", properties::add_listener as usize);
    registry.function("AudioQueueRemovePropertyListener", properties::remove_listener as usize);
    registry.function("AudioQueueSetParameter", properties::set_parameter as usize);
    registry.function("AudioQueueGetParameter", properties::get_parameter as usize);
    registry.function("AudioQueueGetCurrentTime", properties::get_current_time as usize);
    registry.function(
        "AudioQueueSetOfflineRenderFormat",
        offline::set_offline_render_format as usize,
    );
    registry.function("AudioQueueOfflineRender", offline::offline_render as usize);
    extras::register(registry);
}

pub(super) fn queue(handle: usize) -> Option<Arc<Queue>> {
    QUEUES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()?
        .get(&handle)
        .cloned()
}

/// Runs a game callback in the queue's turn unless the queue was disposed.
///
/// When `owed` is provided, the callback runs only if that `(buffer, epoch)` entry is still
/// pending return; removing it here ensures the buffer is handed back at most once.
pub(super) fn deliver(queue_ref: &Queue, owed: Option<(usize, u64)>, call: impl FnOnce()) {
    let _turn = queue_ref.turn();
    let mut state = queue_ref.lock();
    let mut live = !state.quit;
    if let Some(owed) = owed {
        match state.outstanding.iter().position(|&entry| entry == owed) {
            Some(at) if live => {
                state.outstanding.remove(at);
                live = state.buffers.contains(&owed.0);
            }
            _ => live = false,
        }
    }
    drop(state);
    if live {
        call();
    }
}

/// Decodes one enqueued buffer into floats with the format's channel count.
pub(super) fn decode_pending(decoder: &mut Decoder, pending: &Pending, out: &mut Vec<f32>, channels: usize) {
    let start = out.len();
    for &(offset, size, frames) in &pending.packets {
        if let Some(packet) = pending.data.get(offset..offset + size) {
            decoder.decode(packet, frames, out);
        }
    }
    // Trimming (AudioQueueEnqueueBufferWithParameters) counts frames.
    let frames = (out.len() - start) / channels;
    let cut_end = (pending.trim_end as usize).min(frames);
    out.truncate(out.len() - cut_end * channels);
    let cut_start = (pending.trim_start as usize).min(frames - cut_end);
    out.drain(start..start + cut_start * channels);
}

pub(super) fn ensure_decoder(state: &mut State) -> bool {
    if state.decoder.is_none() {
        match Decoder::new(&state.format, &state.cookie) {
            Ok(decoder) => state.decoder = Some(decoder),
            Err(error) => {
                crate::log!(
                    "AudioQueue: can't decode {} ({error})",
                    sound::four_cc(state.format.format)
                );
                return false;
            }
        }
    }
    true
}

/// Drops enqueued and decoded data and returns every buffer not yet handed back.
pub(super) fn clear(state: &mut State) -> Vec<usize> {
    input::clear(state);
    state.pending.clear();
    state.decoding = false;
    let flushed = state.outstanding.drain(..).map(|entry| entry.0).collect();
    state.stream = Stream::default();
    state.decoded.clear();
    state.position = 0.0;
    state.decoder = None;
    state.epoch += 1;
    flushed
}
