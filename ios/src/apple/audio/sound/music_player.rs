//! `AVAudioPlayer` stand-in, per-player background decoding worker, and music mixing.
//!
//! Used by `sound::register`, `sound::mix`, and `sound::system_sounds` (which reuses `Player`
//! for one-shot system sounds). Uses `sound::music_decode`, `sound::graph_render`, `apple::shared`
//! (`counted`, `object`, `properties`, `stubs`), `apple::services::extras`, `apple_objects`, and
//! `fw::{data, runloop, string}`.
//!
//! Main parts, in order: buffer constants and player map, `Queue` and `Player` types, `register()`
//! and `mix_music()`, and private Objective-C method handlers.

use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, Once, OnceLock};
use std::time::{Duration, Instant};

use super::graph_render::{pan_gains, Stream};
use super::music_decode::{decode_packet, open, seek_opened, Opened, Source};
use super::music_meters::{register_methods as register_meter_methods, Meters};
use super::{soon_free, start};
use crate::apple::core_data::collections;
use crate::apple::core_data::data;
use crate::apple::core_data::run_loop;
use crate::apple::core_data::string;
use crate::apple::services::extras;
use crate::apple::shared::counted;
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple::shared::stubs;
use crate::apple_objects::runtime::{self, Id, Sel};

/// Seconds of decoded stereo audio buffered ahead per player.
const READY_SECONDS: f64 = 0.75;
const WORKER_POLL_MILLIS: u64 = 200;
const INVALID_AUDIO_STATUS: isize = 1954115647;

static PLAYERS: Mutex<Option<HashMap<Id, Arc<Player>>>> = Mutex::new(None);

/// Shared between game controls, the decoding worker, and the audio output thread.
#[derive(Default)]
pub(super) struct Queue {
    pub(super) stream: Stream,
    pub(super) rate: f64,
    /// Source frames pushed / played since the last seek.
    pub(super) pushed: f64,
    pub(super) played: f64,
    /// `played` frame where the current loop pass began, and its start time in seconds.
    pub(super) pass_start: f64,
    pub(super) pass_seconds: f64,
    /// `pushed` frame markers where a new loop pass begins.
    pub(super) boundaries: VecDeque<f64>,
    /// File reached end with no loops remaining.
    pub(super) ended: bool,
    pub(super) loops: isize,
    pub(super) loops_left: isize,
    /// Pending seek target in seconds.
    pub(super) seek: Option<f64>,
    /// Incremented on every seek so the worker drops stale decoded output.
    pub(super) epoch: u64,
    pub(super) quit: bool,
}

/// Opened each time a decoder thread has got further, or ended, so a test can wait for that.
#[cfg(feature = "own_tests")]
pub(super) static DECODER_MOVED: crate::apple::shared::test_gate::Gate = crate::apple::shared::test_gate::Gate::new();

pub(super) struct Player {
    source: Source,
    queue: Mutex<Queue>,
    pub(super) wake: Condvar,
    pub(super) playing: AtomicBool,
    volume: AtomicU32,
    /// The volume being faded to and the seconds left until it is reached.
    fade: Mutex<Option<(f32, f64)>>,
    pan: AtomicU32,
    enable_rate: AtomicBool,
    playback_rate: AtomicU32,
    pub(super) meters: Meters,
    duration: Mutex<Option<f64>>,
    worker: Once,
}

impl Player {
    pub(super) fn new(source: Source, rate: f64) -> Arc<Player> {
        Arc::new(Player {
            source,
            queue: Mutex::new(Queue {
                rate,
                ..Queue::default()
            }),
            wake: Condvar::new(),
            playing: AtomicBool::new(false),
            volume: AtomicU32::new(1f32.to_bits()),
            fade: Mutex::new(None),
            pan: AtomicU32::new(0f32.to_bits()),
            enable_rate: AtomicBool::new(false),
            playback_rate: AtomicU32::new(1f32.to_bits()),
            meters: Meters::default(),
            duration: Mutex::new(None),
            worker: Once::new(),
        })
    }

    pub(super) fn queue(&self) -> MutexGuard<'_, Queue> {
        self.queue.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    pub(super) fn ensure_worker(self: &Arc<Self>) {
        let player_ref = self.clone();
        self.worker.call_once(move || {
            std::thread::Builder::new()
                .name("ios-music".into())
                .spawn(move || {
                    player_ref.work();
                    #[cfg(feature = "own_tests")]
                    {
                        drop(player_ref);
                        DECODER_MOVED.open();
                    }
                })
                .expect("music thread");
        });
    }

    pub(super) fn current_time(&self) -> f64 {
        let queue = self.queue();
        if queue.rate <= 0.0 {
            return 0.0;
        }
        queue.pass_seconds + (queue.played - queue.pass_start) / queue.rate
    }

    pub(super) fn seek(&self, seconds: f64) {
        let mut queue = self.queue();
        queue.epoch += 1;
        queue.seek = Some(seconds.max(0.0));
        queue.stream = Stream::default();
        queue.pushed = 0.0;
        queue.played = 0.0;
        queue.pass_start = 0.0;
        queue.pass_seconds = seconds.max(0.0);
        queue.boundaries.clear();
        queue.ended = false;
        queue.loops_left = queue.loops;
        drop(queue);
        self.wake.notify_all();
    }

    /// Mixes into `out`; returns `true` when the track just reached its end.
    pub(super) fn mix_into(&self, out: &mut [f32], frames: usize, out_rate: f64) -> bool {
        let Some(queue) = soon_free(&self.queue) else {
            return false;
        };
        self.mix_queue(queue, out, frames, out_rate)
    }

    /// Does the mixing for [`Player::mix_into`], once the queue is held.
    pub(super) fn mix_queue(
        &self,
        mut queue: MutexGuard<'_, Queue>,
        out: &mut [f32],
        frames: usize,
        out_rate: f64,
    ) -> bool {
        if queue.rate <= 0.0 {
            return false;
        }
        let speed = if self.enable_rate.load(Ordering::Relaxed) {
            f64::from(f32::from_bits(self.playback_rate.load(Ordering::Relaxed))).clamp(0.5, 2.0)
        } else {
            1.0
        };
        let step = queue.rate * speed / out_rate;
        self.fade_by(frames as f64 / out_rate);
        let (left, right) = pan_gains(
            f32::from_bits(self.pan.load(Ordering::Relaxed)),
            f32::from_bits(self.volume.load(Ordering::Relaxed)),
            false,
        );
        self.meters.record(&queue.stream, frames, step, left, right);
        let advanced = queue.stream.mix_into(out, frames, step, left, right);
        queue.played += advanced;
        while let Some(&boundary) = queue.boundaries.front() {
            if queue.played < boundary {
                break;
            }
            queue.boundaries.pop_front();
            queue.pass_start = boundary;
            queue.pass_seconds = 0.0;
        }
        let low = (queue.stream.frames() as f64) < queue.rate * READY_SECONDS / 2.0;
        if queue.ended && queue.stream.frames() < 2 {
            // As on iPhone: stopped, back at the start, loops as set.
            queue.epoch += 1;
            queue.seek = Some(0.0);
            queue.stream = Stream::default();
            queue.pushed = 0.0;
            queue.played = 0.0;
            queue.pass_start = 0.0;
            queue.pass_seconds = 0.0;
            queue.boundaries.clear();
            queue.ended = false;
            queue.loops_left = queue.loops;
            drop(queue);
            self.playing.store(false, Ordering::Relaxed);
            self.wake.notify_all();
            return true;
        }
        drop(queue);
        if low {
            self.wake.notify_all();
        }
        false
    }

    /// Brings the volume the given seconds closer to where it is faded to.
    fn fade_by(&self, seconds: f64) {
        let Some(mut fade) = soon_free(&self.fade) else {
            return;
        };
        let Some((goal, left)) = *fade else { return };
        let volume = f32::from_bits(self.volume.load(Ordering::Relaxed));
        let share = if left > seconds { (seconds / left) as f32 } else { 1.0 };
        self.volume
            .store((volume + (goal - volume) * share).to_bits(), Ordering::Relaxed);
        *fade = (left > seconds).then_some((goal, left - seconds));
    }

    /// Sets the volume, over some seconds of playing if there are any.
    fn set_volume(&self, volume: f32, seconds: f64) {
        let goal = volume.clamp(0.0, 1.0);
        let mut fade = self.fade.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        *fade = (seconds > 0.0).then_some((goal, seconds));
        if fade.is_none() {
            self.volume.store(goal.to_bits(), Ordering::Relaxed);
        }
    }

    pub(super) fn duration(&self) -> f64 {
        let mut known = self.duration.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(seconds) = *known {
            return seconds;
        }
        let seconds = match open(&self.source) {
            Ok((Opened::Read { mut reader, track, .. }, rate)) => {
                let mut total = 0u64;
                while let Ok(packet) = reader.next_packet() {
                    if packet.track_id() == track {
                        total += packet.dur;
                    }
                }
                total as f64 / rate
            }
            Ok((Opened::Packets { file, .. }, _)) => file.valid_frames() as f64 / file.format.rate,
            Err(_) => 0.0,
        };
        *known = Some(seconds);
        seconds
    }

    fn work(&self) {
        let mut opened: Option<Opened> = None;
        let mut skip = 0usize;
        loop {
            let (epoch, seek) = {
                let mut queue = self.queue();
                loop {
                    if queue.quit {
                        return;
                    }
                    let hungry = queue.seek.is_some()
                        || (!queue.ended && (queue.stream.frames() as f64) < queue.rate.max(8000.0) * READY_SECONDS);
                    if hungry {
                        break;
                    }
                    queue = self
                        .wake
                        .wait_timeout(queue, Duration::from_millis(WORKER_POLL_MILLIS))
                        .unwrap_or_else(|poisoned| poisoned.into_inner())
                        .0;
                }
                (queue.epoch, queue.seek.take())
            };
            if let Some(seconds) = seek {
                opened = None;
                skip = 0;
                let mut actual = 0.0;
                if let Ok((mut fresh, rate)) = open(&self.source) {
                    if seconds > 0.0 {
                        if let Some(at) = seek_opened(&mut fresh, &self.source, seconds, rate) {
                            actual = at;
                            skip = ((seconds - actual).max(0.0) * rate) as usize;
                        }
                    }
                    let mut queue = self.queue();
                    if queue.epoch == epoch {
                        queue.rate = rate;
                        queue.pass_seconds = actual + skip as f64 / rate;
                    }
                    opened = Some(fresh);
                }
                continue;
            }
            if opened.is_none() {
                match open(&self.source) {
                    Ok((fresh, rate)) => {
                        self.queue().rate = rate;
                        opened = Some(fresh);
                    }
                    Err(error) => {
                        crate::log!("music: {error}");
                        let mut queue = self.queue();
                        if queue.epoch == epoch {
                            queue.ended = true;
                        }
                        #[cfg(feature = "own_tests")]
                        {
                            drop(queue);
                            DECODER_MOVED.open();
                        }
                        continue;
                    }
                }
            }
            let decoded = decode_packet(opened.as_mut().unwrap());
            let mut queue = self.queue();
            if queue.epoch != epoch {
                continue;
            }
            match decoded {
                Some(mut samples) => {
                    if skip > 0 {
                        let drop_count = (skip * 2).min(samples.len());
                        samples.drain(..drop_count);
                        skip -= drop_count / 2;
                    }
                    queue.pushed += (samples.len() / 2) as f64;
                    queue.stream.pending.extend_from_slice(&samples);
                }
                None if queue.loops_left != 0 => {
                    if queue.loops_left > 0 {
                        queue.loops_left -= 1;
                    }
                    let at = queue.pushed;
                    queue.boundaries.push_back(at);
                    opened = None;
                }
                None => queue.ended = true,
            }
            #[cfg(feature = "own_tests")]
            {
                drop(queue);
                DECODER_MOVED.open();
            }
        }
    }
}

/// Mixes all currently playing `AVAudioPlayer` instances into `out`.
pub(super) fn mix_music(out: &mut [f32], frames: usize, out_rate: f64) {
    let Some(guard) = soon_free(&PLAYERS) else { return };
    let playing: Vec<(Id, Arc<Player>)> = match guard.as_ref() {
        Some(players) => players
            .iter()
            .filter(|(_, player)| player.playing.load(Ordering::Relaxed))
            .map(|(&id, player)| (id, player.clone()))
            .collect(),
        None => return,
    };
    drop(guard);
    for (id, player) in playing {
        if player.mix_into(out, frames, out_rate) {
            finished(id);
        }
    }
}

/// Registers the `AVAudioPlayer` Objective-C class and its reference-counted methods.
pub(super) fn register() {
    let player = define_class("AVAudioPlayer", "NSObject", 8);
    methods(
        player,
        &[
            ("initWithContentsOfURL:error:", player_init_with_url as usize),
            ("initWithData:error:", player_init_with_data as usize),
            ("play", player_play as usize),
            ("prepareToPlay", player_prepare as usize),
            ("pause", player_pause as usize),
            ("stop", player_pause as usize),
            ("isPlaying", player_is_playing as usize),
            ("volume", player_volume as usize),
            ("setVolume:", player_set_volume as usize),
            ("setVolume:fadeDuration:", player_fade_volume as usize),
            ("currentDevice", stubs::return_nil as usize),
            ("setCurrentDevice:", stubs::ignore_object as usize),
            ("pan", player_pan as usize),
            ("setPan:", player_set_pan as usize),
            ("numberOfLoops", player_loops as usize),
            ("setNumberOfLoops:", player_set_loops as usize),
            ("currentTime", player_current_time as usize),
            ("setCurrentTime:", player_set_current_time as usize),
            ("duration", player_duration as usize),
            ("numberOfChannels", player_channels as usize),
            ("delegate", player_delegate as usize),
            ("setDelegate:", player_set_delegate as usize),
            ("url", player_url as usize),
            ("data", player_data as usize),
            ("setEnableRate:", player_set_enable_rate as usize),
            ("enableRate", player_enable_rate as usize),
            ("rate", player_rate as usize),
            ("setRate:", player_set_rate as usize),
            ("deviceCurrentTime", player_device_current_time as usize),
            ("playAtTime:", player_play_at_time as usize),
            ("channelAssignments", player_channel_assignments as usize),
            ("setChannelAssignments:", player_set_channel_assignments as usize),
            ("settings", player_settings as usize),
            ("dealloc", player_dealloc as usize),
            ("retain", player_retain as usize),
            ("release", player_release as usize),
            ("autorelease", player_autorelease as usize),
            ("retainCount", player_retain_count as usize),
        ],
    );
    register_meter_methods(player);
    // Players count references: one let go of while playing goes quiet.
    counted::count_class(player);
}

pub(super) fn player_of(player: Id) -> Option<Arc<Player>> {
    PLAYERS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()?
        .get(&player)
        .cloned()
}

fn add_player(player: Id, source: Source, error: *mut Id) -> Id {
    let rate = match open(&source) {
        Ok((_, rate)) => rate,
        Err(message) => {
            crate::log!("music: {message}");
            if !error.is_null() {
                unsafe { *error = extras::error_autoreleased("NSOSStatusErrorDomain", INVALID_AUDIO_STATUS, &message) };
            }
            return 0;
        }
    };
    let made = Player::new(source, rate);
    PLAYERS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_or_insert_with(HashMap::new)
        .insert(player, made);
    if !counted::is_tracked(player) {
        counted::track(player, player_gone);
    }
    player
}

/// Posts `audioPlayerDidFinishPlaying:successfully:` to the player's delegate on the main thread.
fn finished(player: Id) {
    run_loop::post(run_loop::Work::Native(Box::new(move || {
        let delegate = property_get(player, "delegate").unwrap_or(0) as Id;
        if delegate != 0 && runtime::responds(delegate, "audioPlayerDidFinishPlaying:successfully:") {
            runtime::send(delegate, "audioPlayerDidFinishPlaying:successfully:", &[player, 1]);
        }
    })));
}

/// Stops a player when its last Objective-C reference is released, matching `-dealloc`.
fn player_gone(this: Id) {
    player_dealloc(this, 0);
}

extern "C" fn player_init_with_url(this: Id, _: Sel, url: Id, error: *mut Id) -> Id {
    let path = string::get(runtime::send(url, "path", &[]));
    property_set_object(this, "url", url);
    add_player(this, Source::File(path), error)
}

extern "C" fn player_init_with_data(this: Id, _: Sel, audio_data: Id, error: *mut Id) -> Id {
    property_set_object(this, "data", audio_data);
    add_player(this, Source::Bytes(Arc::new(data::bytes(audio_data))), error)
}

extern "C" fn player_play(this: Id, _: Sel) -> bool {
    let Some(player) = player_of(this) else { return false };
    start();
    player.ensure_worker();
    player.playing.store(true, Ordering::Relaxed);
    player.wake.notify_all();
    // The music players report themselves once, so a log says whether a
    // game's background music started and how loud it is set.
    static FIRST: Once = Once::new();
    FIRST.call_once(|| {
        let volume = f32::from_bits(player.volume.load(Ordering::Relaxed));
        let loops = player.queue().loops;
        crate::log!("music: first player playing (volume {volume}, loops {loops})");
    });
    true
}

extern "C" fn player_pause(this: Id, _: Sel) {
    if let Some(player) = player_of(this) {
        player.playing.store(false, Ordering::Relaxed);
    }
}

extern "C" fn player_prepare(this: Id, _: Sel) -> bool {
    match player_of(this) {
        Some(player) => {
            player.ensure_worker();
            true
        }
        None => false,
    }
}

extern "C" fn player_is_playing(this: Id, _: Sel) -> bool {
    player_of(this).is_some_and(|player| player.playing.load(Ordering::Relaxed))
}

extern "C" fn player_set_volume(this: Id, _: Sel, volume: f32) {
    if let Some(player) = player_of(this) {
        player.set_volume(volume, 0.0);
    }
}

extern "C" fn player_fade_volume(this: Id, _: Sel, volume: f32, seconds: f64) {
    if let Some(player) = player_of(this) {
        player.set_volume(volume, seconds);
    }
}

extern "C" fn player_volume(this: Id, _: Sel) -> f32 {
    player_of(this)
        .map(|player| f32::from_bits(player.volume.load(Ordering::Relaxed)))
        .unwrap_or(0.0)
}

extern "C" fn player_set_pan(this: Id, _: Sel, pan: f32) {
    if let Some(player) = player_of(this) {
        player.pan.store(pan.clamp(-1.0, 1.0).to_bits(), Ordering::Relaxed);
    }
}

extern "C" fn player_pan(this: Id, _: Sel) -> f32 {
    player_of(this)
        .map(|player| f32::from_bits(player.pan.load(Ordering::Relaxed)))
        .unwrap_or(0.0)
}

extern "C" fn player_set_loops(this: Id, _: Sel, loops: isize) {
    if let Some(player) = player_of(this) {
        let mut queue = player.queue();
        queue.loops = loops;
        queue.loops_left = loops;
    }
}

extern "C" fn player_loops(this: Id, _: Sel) -> isize {
    player_of(this).map(|player| player.queue().loops).unwrap_or(0)
}

extern "C" fn player_current_time(this: Id, _: Sel) -> f64 {
    player_of(this).map(|player| player.current_time()).unwrap_or(0.0)
}

extern "C" fn player_set_current_time(this: Id, _: Sel, seconds: f64) {
    if let Some(player) = player_of(this) {
        player.ensure_worker();
        player.seek(seconds);
    }
}

extern "C" fn player_duration(this: Id, _: Sel) -> f64 {
    player_of(this).map(|player| player.duration()).unwrap_or(0.0)
}

extern "C" fn player_channels(_this: Id, _: Sel) -> usize {
    2
}

extern "C" fn player_set_delegate(this: Id, _: Sel, delegate: Id) {
    property_set(this, "delegate", delegate as u64);
}

extern "C" fn player_delegate(this: Id, _: Sel) -> Id {
    property_get(this, "delegate").unwrap_or(0) as Id
}

extern "C" fn player_url(this: Id, _: Sel) -> Id {
    property_get(this, "url").unwrap_or(0) as Id
}

extern "C" fn player_data(this: Id, _: Sel) -> Id {
    property_get(this, "data").unwrap_or(0) as Id
}

extern "C" fn player_retain(this: Id, _: Sel) -> Id {
    counted::root_retain(this)
}

extern "C" fn player_release(this: Id, _: Sel) {
    counted::root_release(this)
}

extern "C" fn player_autorelease(this: Id, _: Sel) -> Id {
    counted::autorelease(this)
}

extern "C" fn player_retain_count(this: Id, _: Sel) -> usize {
    counted::count(this).unwrap_or(1)
}

extern "C" fn player_dealloc(this: Id, _: Sel) {
    property_set_object(this, "url", 0);
    property_set_object(this, "data", 0);
    property_set_object(this, "channelAssignments", 0);
    let removed = PLAYERS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_mut()
        .and_then(|players| players.remove(&this));
    if let Some(player) = removed {
        player.queue().quit = true;
        player.wake.notify_all();
    }
}

extern "C" fn player_set_enable_rate(this: Id, _: Sel, enabled: bool) {
    property_set(this, "enableRate", u64::from(enabled));
    if let Some(player) = player_of(this) {
        player.enable_rate.store(enabled, Ordering::Relaxed);
    }
}

extern "C" fn player_enable_rate(this: Id, _: Sel) -> bool {
    property_get(this, "enableRate").unwrap_or(0) != 0
}

extern "C" fn player_rate(this: Id, _: Sel) -> f32 {
    property_get(this, "rate")
        .map(|bits| f32::from_bits(bits as u32))
        .unwrap_or(1.0)
}

extern "C" fn player_set_rate(this: Id, _: Sel, rate: f32) {
    let clamped = rate.clamp(0.5, 2.0);
    property_set(this, "rate", clamped.to_bits() as u64);
    if let Some(player) = player_of(this) {
        player.playback_rate.store(clamped.to_bits(), Ordering::Relaxed);
    }
}

extern "C" fn player_device_current_time(_: Id, _: Sel) -> f64 {
    static START: OnceLock<Instant> = OnceLock::new();
    START.get_or_init(Instant::now).elapsed().as_secs_f64()
}

extern "C" fn player_play_at_time(this: Id, selector: Sel, _time: f64) -> bool {
    player_play(this, selector)
}

extern "C" fn player_channel_assignments(this: Id, _: Sel) -> Id {
    property_get(this, "channelAssignments").unwrap_or(0) as Id
}

extern "C" fn player_set_channel_assignments(this: Id, _: Sel, assignments: Id) {
    property_set_object(this, "channelAssignments", assignments);
}

extern "C" fn player_settings(_: Id, _: Sel) -> Id {
    counted::autorelease(collections::dictionary_from(&[]))
}
