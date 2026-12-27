//! One remote video's shared state: what its loader thread fetched and what is still to be shown.
//!
//! Used by `super::{hls_player, file_loader, presenter, transfer}` and `super` itself. Uses
//! `super::access_logs`, `super::presenter::Screen` and the video and sound format types.
//!
//! Only packed (compressed) data is queued here; pictures and sound are unpacked one piece at a
//! time, as they are needed.
//!
//! Main parts, in order: queued packets, `Choice`, `Shared`, `Session`, and `on_main`.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use super::access_logs::ItemStreamPreferences;
use super::presenter::Screen;
use super::transfer::TransferMetrics;
use super::transport_security::TransportSecurity;
use crate::apple::audio::audio_file::Asbd;
use crate::apple::core_data::run_loop;
use crate::apple::graphics::geometry::Size;
use crate::apple::media::media::legible_parse::SubtitleCue;
use crate::apple::media::media::player_video_output::WeakSlot;
use crate::apple::media::video_toolbox::decoder::CodecConfig;
use crate::apple::shared::counted;
use crate::apple_objects::runtime::Id;

/// How many seconds are fetched ahead when the game asks for no particular amount.
const DEFAULT_AHEAD_SECONDS: f64 = 8.0;
/// The most seconds fetched ahead, whatever the game asks for.
const MOST_AHEAD_SECONDS: f64 = 60.0;
/// Playing starts, or goes on after a stall, with this many seconds buffered.
const ENOUGH_SECONDS: f64 = 1.0;
/// The most packed data kept waiting, whatever the seconds say.
const MOST_QUEUED_BYTES: usize = 64 << 20;

static NEXT_SESSION: AtomicU64 = AtomicU64::new(1);

/// One packed picture, in the order the decoder wants them.
pub(super) struct VideoUnit {
    pub(super) data: Vec<u8>,
    /// Seconds on the video's own time line.
    pub(super) time: f64,
    pub(super) config: Arc<CodecConfig>,
}

/// One packed piece of sound.
pub(super) struct AudioUnit {
    pub(super) data: Vec<u8>,
    pub(super) time: f64,
    pub(super) format: Arc<(Asbd, Vec<u8>)>,
}

/// The sound or subtitle track the game picked.
#[derive(Clone, Default)]
pub(super) struct Choice {
    pub(super) off: bool,
    /// Address of the picked rendition's playlist, when it has one of its own.
    pub(super) uri: Option<String>,
}

/// Told, on the main thread, that a jump was reached.
pub(super) type SeekDone = Box<dyn FnOnce(bool) + Send>;

/// Everything the loader thread and the main thread both read and change.
pub(super) struct Shared {
    pub(super) item: WeakSlot,
    pub(super) player: WeakSlot,
    /// The player showing this video (0: none), for finding the session; never sent messages.
    pub(super) player_key: Id,
    pub(super) preferences: ItemStreamPreferences,
    pub(super) video: VecDeque<VideoUnit>,
    pub(super) audio: VecDeque<AudioUnit>,
    queued_bytes: usize,
    /// Where the video is now, in seconds.
    pub(super) position: f64,
    pub(super) playing: bool,
    /// Counts the jumps; the loader starts over at `seek_target` when it sees a new number.
    pub(super) seek_serial: u64,
    pub(super) seek_target: f64,
    pub(super) buffered_start: f64,
    pub(super) buffered_end: f64,
    /// Nothing more follows what is buffered.
    pub(super) complete: bool,
    /// The video's length and size are known.
    pub(super) ready: bool,
    pub(super) failed: bool,
    /// The address is an HLS playlist rather than one file.
    pub(super) playlist: bool,
    /// It failed because the server answered with an error status.
    pub(super) refused: bool,
    /// `None` for a live stream that has not ended.
    pub(super) duration: Option<f64>,
    /// Start and length of the part that can be jumped to.
    pub(super) seekable: (f64, f64),
    pub(super) size: Size,
    pub(super) audio_choice: Option<Choice>,
    pub(super) subtitle_choice: Option<Choice>,
    /// Counts the picks, so the loader opens the picked renditions.
    pub(super) picks: u64,
    pub(super) cues: Vec<SubtitleCue>,
    /// The main thread has been told of new cues and has not taken them yet.
    pub(super) cues_posted: bool,
    pub(super) metrics: TransferMetrics,
}

/// One remote video.
pub(super) struct Session {
    /// Never used twice; names the sound track in the mixer.
    pub(super) number: u64,
    pub(super) url: String,
    /// When loading began, in seconds since 1970.
    pub(super) started: f64,
    shared: Mutex<Shared>,
    wake: Condvar,
    stopped: AtomicBool,
    /// Pictures and sound being unpacked; only the main thread takes this lock for long.
    pub(super) screen: Mutex<Screen>,
    /// What this film may load over plain http.
    pub(super) security: Arc<TransportSecurity>,
    /// The jump the game waits to hear of, by its number.
    waiter: Mutex<Option<(u64, SeekDone)>>,
}

impl Shared {
    /// Forgets all queued data and begins again at `seconds`.
    pub(super) fn jump_to(&mut self, seconds: f64) {
        self.seek_serial = self.seek_serial.wrapping_add(1);
        self.seek_target = seconds;
        self.position = seconds;
        self.video.clear();
        self.audio.clear();
        self.queued_bytes = 0;
        self.buffered_start = seconds;
        self.buffered_end = seconds;
        self.complete = false;
    }

    pub(super) fn push_video(&mut self, unit: VideoUnit) {
        self.queued_bytes += unit.data.len();
        self.video.push_back(unit);
    }

    pub(super) fn push_audio(&mut self, unit: AudioUnit) {
        self.queued_bytes += unit.data.len();
        self.audio.push_back(unit);
    }

    pub(super) fn pop_video(&mut self) -> Option<VideoUnit> {
        let unit = self.video.pop_front()?;
        self.queued_bytes = self.queued_bytes.saturating_sub(unit.data.len());
        Some(unit)
    }

    pub(super) fn pop_audio(&mut self) -> Option<AudioUnit> {
        let unit = self.audio.pop_front()?;
        self.queued_bytes = self.queued_bytes.saturating_sub(unit.data.len());
        Some(unit)
    }

    /// How many more packed bytes the queues take.
    pub(super) fn room(&self) -> usize {
        MOST_QUEUED_BYTES.saturating_sub(self.queued_bytes)
    }

    /// Whether the loader has fetched less than it should.
    pub(super) fn wants_more(&self) -> bool {
        let asked = self.preferences.forward_buffer_duration;
        let ahead = if asked > 0.0 {
            asked.min(MOST_AHEAD_SECONDS)
        } else {
            DEFAULT_AHEAD_SECONDS
        };
        // Never less than playing needs to start, or both would wait for each other.
        let ahead = ahead.max(ENOUGH_SECONDS);
        !self.complete && self.buffered_end - self.position < ahead && self.queued_bytes < MOST_QUEUED_BYTES
    }

    /// Whether playing can start at `now`: enough is there, or no more will come before it plays.
    pub(super) fn enough_at(&self, now: f64) -> bool {
        self.complete || self.buffered_end - now >= ENOUGH_SECONDS || self.queued_bytes >= MOST_QUEUED_BYTES
    }
}

impl Session {
    pub(super) fn new(url: &str, item: Id, preferences: ItemStreamPreferences) -> Arc<Session> {
        let position = 0.0;
        Arc::new(Session {
            number: NEXT_SESSION.fetch_add(1, Ordering::Relaxed),
            url: url.to_string(),
            started: unix_seconds(),
            shared: Mutex::new(Shared {
                item: WeakSlot::new(item),
                player: WeakSlot::new(0),
                player_key: 0,
                preferences,
                video: VecDeque::new(),
                audio: VecDeque::new(),
                queued_bytes: 0,
                position,
                playing: false,
                seek_serial: 0,
                seek_target: position,
                buffered_start: position,
                buffered_end: position,
                complete: false,
                ready: false,
                failed: false,
                playlist: false,
                refused: false,
                duration: None,
                seekable: (0.0, 0.0),
                size: Size::default(),
                audio_choice: None,
                subtitle_choice: None,
                picks: 0,
                cues: Vec::new(),
                cues_posted: false,
                metrics: TransferMetrics::default(),
            }),
            wake: Condvar::new(),
            stopped: AtomicBool::new(false),
            screen: Mutex::new(Screen::default()),
            security: Arc::new(TransportSecurity::for_film(url)),
            waiter: Mutex::new(None),
        })
    }

    pub(super) fn lock(&self) -> MutexGuard<'_, Shared> {
        self.shared.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// The name this playback has in the access and error logs.
    pub(super) fn name(&self) -> String {
        format!("gamebridge-{}-{}", self.started as u64, self.number)
    }

    /// Keeps `done` until jump `serial` is reached; an older one is forgotten.
    pub(super) fn wait_for_jump(&self, serial: u64, done: SeekDone) {
        let old = self
            .waiter
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .replace((serial, done));
        drop(old);
    }

    /// Takes what waits for a jump up to `serial`, to be called with no lock held.
    pub(super) fn reached(&self, serial: u64) -> Option<SeekDone> {
        let mut waiter = self.waiter.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if waiter.as_ref().is_some_and(|(waited, _)| *waited <= serial) {
            waiter.take().map(|(_, done)| done)
        } else {
            None
        }
    }

    /// Wakes the loader after `shared` changed.
    pub(super) fn wake(&self) {
        self.wake.notify_all();
    }

    /// Lets the loader sleep until something changes or `longest` passed.
    pub(super) fn rest(&self, longest: Duration) {
        let guard = self.lock();
        if !self.stopped() {
            drop(self.wake.wait_timeout(guard, longest));
        }
    }

    pub(super) fn stop(&self) {
        let guard = self.lock();
        self.stopped.store(true, Ordering::Release);
        drop(guard);
        self.wake();
    }

    pub(super) fn stopped(&self) -> bool {
        self.stopped.load(Ordering::Acquire)
    }
}

/// Runs `work` soon on the main thread with the session's item, if the item still lives.
pub(super) fn on_main(session: &Arc<Session>, work: impl FnOnce(&Arc<Session>, Id) + Send + 'static) {
    let session = Arc::clone(session);
    run_loop::post(run_loop::Work::Native(Box::new(move || {
        let item = session.lock().item.load_retained();
        if item != 0 {
            work(&session, item);
            counted::release(item);
        }
    })));
}

/// Seconds since 1970.
pub(super) fn unix_seconds() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0.0, |elapsed| elapsed.as_secs_f64())
}
