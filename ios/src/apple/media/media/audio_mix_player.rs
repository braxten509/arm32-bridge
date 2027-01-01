//! Lock-free streaming audio playback with `AVAudioMix` volume ramps and `MTAudioProcessingTap`.
//!
//! Used by `super::{video_player, video_playback}` and `crate::apple::audio::sound::mix` so an
//! `AVPlayer` with an `AVAudioMix`, alternate audio selection, or edited composition decodes via
//! `super::audio_mix_decode` and runs `MTAudioProcessingTap` and volume ramps on the audio render
//! thread with zero allocations and zero locks.
//!
//! Uses `super::audio_mix_decode`, `crate::apple::audio::{audio_file, sound}`,
//! `crate::apple::media::{core_media, video_assets}`, `crate::apple::shared`, and `runtime`.
//!
//! Main parts, in order: render scratch and slot table, player lifecycle/clock/selection hooks,
//! and lock-free `mix_audio_mix_players`.

use super::audio_mix_decode::{decode_worker_loop, PcmRing, SharedControl, MAX_CHANNELS, SCRATCH_FRAMES};
use super::tap_preparing::{prepare_for, sound_pieces};
use crate::apple::audio::sound;
use crate::apple::media::core_media::{process_tap_realtime, tap_is_post_effects, unprepare_tap};
use crate::apple::media::video_assets::{
    audio_mix_eval_ramps, audio_mix_parameters_for_item, audio_mix_snapshot_ramps, is_composition, VolumeRamp,
};
use crate::apple::shared::counted;
use crate::apple::shared::properties::property_get;
use crate::apple_objects::runtime::Id;
use std::cell::UnsafeCell;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};

/// A game may keep a player for each of its sounds.
const MAX_SLOTS: usize = 32;
const SYNC_DRIFT_SECONDS: f64 = 0.08;

const SLOT_EMPTY: usize = 0;
const SLOT_READY: usize = 1;
const SLOT_RENDERING: usize = 2;
const SLOT_RETIRING: usize = 3;

struct RenderScratch {
    planar_output: Box<[[f32; SCRATCH_FRAMES]; MAX_CHANNELS]>,
    planar_source: Box<[[f32; SCRATCH_FRAMES]; MAX_CHANNELS]>,
    interleaved: Box<[f32; SCRATCH_FRAMES * MAX_CHANNELS]>,
    stereo_stage: Box<[f32; SCRATCH_FRAMES * 2]>,
    stage_frames: usize,
    stage_phase: f64,
    last_seek_generation: u64,
    timeline_frame: i64,
    tap_started: bool,
}

impl RenderScratch {
    fn new() -> Self {
        Self {
            planar_output: Box::new([[0.0; SCRATCH_FRAMES]; MAX_CHANNELS]),
            planar_source: Box::new([[0.0; SCRATCH_FRAMES]; MAX_CHANNELS]),
            interleaved: Box::new([0.0; SCRATCH_FRAMES * MAX_CHANNELS]),
            stereo_stage: Box::new([0.0; SCRATCH_FRAMES * 2]),
            stage_frames: 0,
            stage_phase: 0.0,
            last_seek_generation: 0,
            timeline_frame: 0,
            tap_started: false,
        }
    }
}

struct MixStream {
    player: Id,
    item: Id,
    control: Arc<SharedControl>,
    ramps: Box<[VolumeRamp]>,
    mix_parameters: Id,
    tap: Id,
    scratch: RenderScratch,
    worker: Option<JoinHandle<()>>,
}

impl Drop for MixStream {
    fn drop(&mut self) {
        self.control.stop.store(true, Ordering::Release);
        if let Some(handle) = self.worker.take() {
            let _ = handle.join();
        }
        if self.tap != 0 {
            unprepare_tap(self.tap);
            counted::release(self.tap);
        }
        counted::release(self.mix_parameters);
    }
}

struct MixSlot {
    state: AtomicUsize,
    stream: UnsafeCell<Option<Box<MixStream>>>,
}

unsafe impl Sync for MixSlot {}

impl MixSlot {
    const fn empty() -> Self {
        Self {
            state: AtomicUsize::new(SLOT_EMPTY),
            stream: UnsafeCell::new(None),
        }
    }
}

static SLOTS: [MixSlot; MAX_SLOTS] = [const { MixSlot::empty() }; MAX_SLOTS];
static SLOT_CONTROL_LOCK: Mutex<()> = Mutex::new(());

#[derive(Clone, Debug)]
struct AudioSelection {
    disabled: bool,
    uri: Option<String>,
}

static ITEM_AUDIO_SELECTION: Mutex<Option<HashMap<Id, AudioSelection>>> = Mutex::new(None);

/// Reports whether `audio_mix_player` currently owns sound playback for `player`.
pub(super) fn owns_audio(player: Id) -> bool {
    if player == 0 {
        return false;
    }
    let _guard = SLOT_CONTROL_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    for slot in &SLOTS {
        if slot.state.load(Ordering::Acquire) == SLOT_EMPTY {
            continue;
        }
        let matches = unsafe {
            (*slot.stream.get())
                .as_ref()
                .is_some_and(|stream| stream.player == player)
        };
        if matches {
            return true;
        }
    }
    false
}

/// Records an `AVPlayerItem` audible media selection change (off or alternate audio URI/track).
pub(in crate::apple::media) fn audio_selection_changed(item: Id, _track_id: i32, uri: Option<String>, disabled: bool) {
    if item == 0 {
        return;
    }
    super::streaming::select(item, true, uri.clone(), disabled);
    ITEM_AUDIO_SELECTION
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_or_insert_with(HashMap::new)
        .insert(item, AudioSelection { disabled, uri });
    let _guard = SLOT_CONTROL_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    for slot in &SLOTS {
        if slot.state.load(Ordering::Acquire) == SLOT_EMPTY {
            continue;
        }
        unsafe {
            if let Some(stream) = (*slot.stream.get()).as_ref() {
                if stream.item == item {
                    stream.control.selection_muted.store(disabled, Ordering::Release);
                }
            }
        }
    }
}

/// Reports whether `item`'s audible media selection was explicitly turned off.
pub(super) fn item_audio_disabled(item: Id) -> bool {
    ITEM_AUDIO_SELECTION
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|table| table.get(&item))
        .is_some_and(|selection| selection.disabled)
}

/// The sound file or track that was chosen for `item` in place of its usual one.
pub(super) fn chosen_sound(item: Id) -> Option<String> {
    let selections = ITEM_AUDIO_SELECTION
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    selections.as_ref()?.get(&item)?.uri.clone()
}

/// Starts or resumes lock-free audio-mix/composition/selection playback for `player`'s `item`.
pub(super) fn start_for_player(player: Id, item: Id, start_seconds: f64, rate: f32, volume: f32, muted: bool) -> bool {
    if player == 0 || item == 0 {
        return false;
    }
    let selection = ITEM_AUDIO_SELECTION
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|table| table.get(&item).cloned());
    let mix_entry = audio_mix_parameters_for_item(item);
    let asset = property_get(item, "asset").unwrap_or(0) as Id;
    let needs_mix_player =
        mix_entry.is_some() || is_composition(asset) || selection.as_ref().is_some_and(|choice| choice.uri.is_some());
    let needs_mix_player = needs_mix_player || super::sound_only::is_sound_only(item);
    if !needs_mix_player {
        stop_for_player(player);
        return false;
    }

    let (parameters, tap) = mix_entry.unwrap_or((0, 0));
    {
        let _guard = SLOT_CONTROL_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        for slot in &SLOTS {
            if slot.state.load(Ordering::Acquire) == SLOT_EMPTY {
                continue;
            }
            let reused = unsafe {
                (*slot.stream.get()).as_ref().is_some_and(|stream| {
                    stream.player == player
                        && stream.item == item
                        && stream.mix_parameters == parameters
                        && stream.tap == tap
                })
            };
            if reused {
                unsafe {
                    if let Some(stream) = (*slot.stream.get()).as_ref() {
                        stream.control.rate_bits.store(rate.to_bits(), Ordering::Release);
                        stream.control.volume_bits.store(volume.to_bits(), Ordering::Release);
                        stream.control.muted.store(muted, Ordering::Release);
                        stream.control.paused.store(false, Ordering::Release);
                    }
                }
                return true;
            }
        }
    }

    stop_for_player(player);
    let chosen = selection.as_ref().and_then(|choice| choice.uri.as_deref());
    let Some(clips) = sound_pieces(item, chosen) else {
        return false;
    };
    let (source_rate, channels) = prepare_for(tap, &clips);

    let control = Arc::new(SharedControl {
        ring: PcmRing::new(channels),
        source_rate,
        source_channels: channels,
        paused: AtomicBool::new(false),
        muted: AtomicBool::new(muted),
        selection_muted: AtomicBool::new(selection.is_some_and(|choice| choice.disabled)),
        stop: AtomicBool::new(false),
        finished: AtomicBool::new(false),
        rate_bits: AtomicU32::new(rate.to_bits()),
        volume_bits: AtomicU32::new(volume.to_bits()),
        seek_generation: AtomicU64::new(1),
        seek_target_micros: AtomicU64::new((start_seconds.max(0.0) * 1e6).round() as u64),
        rendered_frames: AtomicU64::new((start_seconds.max(0.0) * source_rate).round() as u64),
        rendered_seek: AtomicU64::new(0),
    });
    let worker_control = Arc::clone(&control);
    let worker = thread::Builder::new()
        .name("ios-audio-mix-decode".into())
        .spawn(move || decode_worker_loop(worker_control, clips))
        .ok();
    let mut scratch = RenderScratch::new();
    scratch.timeline_frame = (start_seconds.max(0.0) * source_rate).round() as i64;
    scratch.last_seek_generation = 1;
    let stream = Box::new(MixStream {
        player,
        item,
        control,
        ramps: audio_mix_snapshot_ramps(parameters).into_boxed_slice(),
        mix_parameters: counted::retain(parameters),
        tap: counted::retain(tap),
        scratch,
        worker,
    });

    let installed = {
        let _guard = SLOT_CONTROL_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let mut placed = false;
        let mut pending = Some(stream);
        for slot in &SLOTS {
            if slot
                .state
                .compare_exchange(SLOT_EMPTY, SLOT_RETIRING, Ordering::AcqRel, Ordering::Acquire)
                .is_ok()
            {
                unsafe { *slot.stream.get() = pending.take() };
                slot.state.store(SLOT_READY, Ordering::Release);
                placed = true;
                break;
            }
        }
        placed
    };
    if !installed {
        return false;
    }
    sound::start();
    true
}

/// Pauses any active audio-mix stream for `player`.
pub(super) fn pause_for_player(player: Id) {
    update_player_control(player, |control| {
        control.paused.store(true, Ordering::Release);
    });
}

/// How far a player's sound has been heard, and whether that was all of it.
pub(super) struct Heard {
    pub(super) seconds: f64,
    pub(super) was_last: bool,
}

/// What was heard of `player`'s sound; nothing before its first sound, also after a seek.
pub(super) fn heard(player: Id) -> Option<Heard> {
    let mut answer = None;
    update_player_control(player, |control| {
        if control.rendered_seek.load(Ordering::Acquire) == control.seek_generation.load(Ordering::Acquire) {
            answer = Some(Heard {
                seconds: control.rendered_frames.load(Ordering::Acquire) as f64 / control.source_rate.max(1.0),
                was_last: control.finished.load(Ordering::Acquire) && control.ring.available_read() == 0,
            });
        }
    });
    answer
}

/// Updates playback speed for `player`'s audio-mix stream.
pub(super) fn set_rate_for_player(player: Id, rate: f32) {
    update_player_control(player, |control| {
        control.rate_bits.store(rate.to_bits(), Ordering::Release);
        control.paused.store(rate == 0.0, Ordering::Release);
    });
}

/// Updates volume and mute state for `player`'s audio-mix stream.
pub(super) fn set_volume_and_mute(player: Id, volume: f32, muted: bool) {
    update_player_control(player, |control| {
        control
            .volume_bits
            .store(volume.clamp(0.0, 1.0).to_bits(), Ordering::Release);
        control.muted.store(muted, Ordering::Release);
    });
}

/// Seeks any active audio-mix stream playing `item` to `seconds`.
pub(super) fn seek_for_item(item: Id, seconds: f64) {
    if item == 0 || !seconds.is_finite() {
        return;
    }
    let micros = (seconds.max(0.0) * 1e6).round() as u64;
    let _guard = SLOT_CONTROL_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    for slot in &SLOTS {
        if slot.state.load(Ordering::Acquire) == SLOT_EMPTY {
            continue;
        }
        unsafe {
            if let Some(stream) = (*slot.stream.get()).as_ref() {
                if stream.item == item {
                    stream.control.seek_target_micros.store(micros, Ordering::Release);
                    stream.control.seek_generation.fetch_add(1, Ordering::AcqRel);
                }
            }
        }
    }
}

/// Synchronizes `audio_mix_player` against `video_clock` when drift exceeds `SYNC_DRIFT_SECONDS`.
pub(super) fn sync_clock_for_item(item: Id, seconds: f64, rate: f64) {
    if item == 0 || !seconds.is_finite() {
        return;
    }
    let _guard = SLOT_CONTROL_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    for slot in &SLOTS {
        if slot.state.load(Ordering::Acquire) == SLOT_EMPTY {
            continue;
        }
        unsafe {
            if let Some(stream) = (*slot.stream.get()).as_ref() {
                if stream.item == item {
                    let rendered = stream.control.rendered_frames.load(Ordering::Acquire) as f64
                        / stream.control.source_rate.max(1.0);
                    if (rendered - seconds).abs() > SYNC_DRIFT_SECONDS {
                        stream
                            .control
                            .seek_target_micros
                            .store((seconds.max(0.0) * 1e6).round() as u64, Ordering::Release);
                        stream.control.seek_generation.fetch_add(1, Ordering::AcqRel);
                    }
                    if rate.is_finite() {
                        stream
                            .control
                            .rate_bits
                            .store((rate as f32).to_bits(), Ordering::Release);
                    }
                }
            }
        }
    }
}

/// Stops and unprepares any active audio-mix stream for `player`.
pub(super) fn stop_for_player(player: Id) {
    if player == 0 {
        return;
    }
    let retired = {
        let _guard = SLOT_CONTROL_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let mut found = None;
        for slot in &SLOTS {
            if slot.state.load(Ordering::Acquire) == SLOT_EMPTY {
                continue;
            }
            let matches = unsafe {
                (*slot.stream.get())
                    .as_ref()
                    .is_some_and(|stream| stream.player == player)
            };
            if !matches {
                continue;
            }
            unsafe {
                if let Some(stream) = (*slot.stream.get()).as_ref() {
                    stream.control.stop.store(true, Ordering::Release);
                }
            }
            while slot
                .state
                .compare_exchange(SLOT_READY, SLOT_RETIRING, Ordering::AcqRel, Ordering::Acquire)
                .is_err()
            {
                std::hint::spin_loop();
            }
            found = unsafe { (*slot.stream.get()).take() };
            slot.state.store(SLOT_EMPTY, Ordering::Release);
            break;
        }
        found
    };
    drop(retired);
}

fn update_player_control(player: Id, apply: impl FnOnce(&SharedControl)) {
    if player == 0 {
        return;
    }
    let _guard = SLOT_CONTROL_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    for slot in &SLOTS {
        if slot.state.load(Ordering::Acquire) == SLOT_EMPTY {
            continue;
        }
        unsafe {
            if let Some(stream) = (*slot.stream.get()).as_ref() {
                if stream.player == player {
                    apply(&stream.control);
                    return;
                }
            }
        }
    }
}

/// Mixes all playing `AVPlayer` audio-mix/tap streams into stereo `out` with zero locks and zero allocations.
pub fn mix_audio_mix_players(out: &mut [f32], frames: usize, out_rate: f64) {
    let rate = out_rate.max(1.0);
    for slot in &SLOTS {
        if slot
            .state
            .compare_exchange(SLOT_READY, SLOT_RENDERING, Ordering::AcqRel, Ordering::Relaxed)
            .is_err()
        {
            continue;
        }
        unsafe {
            if let Some(stream) = (*slot.stream.get()).as_deref_mut() {
                render_stream(stream, out, frames, rate);
            }
        }
        slot.state.store(SLOT_READY, Ordering::Release);
    }
}

fn render_stream(stream: &mut MixStream, out: &mut [f32], frames: usize, out_rate: f64) {
    let control = &stream.control;
    if control.paused.load(Ordering::Acquire) || control.stop.load(Ordering::Acquire) {
        return;
    }
    let seek_generation = control.seek_generation.load(Ordering::Acquire);
    if seek_generation != stream.scratch.last_seek_generation {
        stream.scratch.last_seek_generation = seek_generation;
        stream.scratch.stage_frames = 0;
        stream.scratch.stage_phase = 0.0;
        control.ring.clear_consumer();
        let target_seconds = control.seek_target_micros.load(Ordering::Acquire) as f64 * 1e-6;
        stream.scratch.timeline_frame = (target_seconds * control.source_rate).round() as i64;
    }
    let playback_rate = f32::from_bits(control.rate_bits.load(Ordering::Acquire)).abs();
    if playback_rate == 0.0 || !playback_rate.is_finite() {
        return;
    }
    let player_gain = if control.muted.load(Ordering::Acquire) || control.selection_muted.load(Ordering::Acquire) {
        0.0
    } else {
        f32::from_bits(control.volume_bits.load(Ordering::Acquire))
    };
    let step = (control.source_rate * f64::from(playback_rate)) / out_rate;
    let mut written = 0usize;
    while written < frames {
        if stream.scratch.stage_phase >= stream.scratch.stage_frames as f64 && !refill_stage_from_ring(stream) {
            break;
        }
        let stage_length = stream.scratch.stage_frames;
        let sample_index = stream.scratch.stage_phase as usize;
        if sample_index >= stage_length {
            break;
        }
        let next_index = (sample_index + 1).min(stage_length - 1);
        let fraction = (stream.scratch.stage_phase - sample_index as f64) as f32;
        let left_first = stream.scratch.stereo_stage[sample_index * 2];
        let right_first = stream.scratch.stereo_stage[sample_index * 2 + 1];
        let left_second = stream.scratch.stereo_stage[next_index * 2];
        let right_second = stream.scratch.stereo_stage[next_index * 2 + 1];
        out[written * 2] += (left_first + (left_second - left_first) * fraction) * player_gain;
        out[written * 2 + 1] += (right_first + (right_second - right_first) * fraction) * player_gain;
        stream.scratch.stage_phase += step;
        written += 1;
    }
}

fn refill_stage_from_ring(stream: &mut MixStream) -> bool {
    let channels = stream.control.source_channels;
    let pulled = stream
        .control
        .ring
        .pop_planar(&mut stream.scratch.planar_output, SCRATCH_FRAMES);
    if pulled == 0 {
        return false;
    }
    let start_frame = stream.scratch.timeline_frame;
    stream.scratch.timeline_frame = start_frame.saturating_add(pulled as i64);
    stream
        .control
        .rendered_frames
        .store(stream.scratch.timeline_frame.max(0) as u64, Ordering::Release);
    stream
        .control
        .rendered_seek
        .store(stream.scratch.last_seek_generation, Ordering::Release);
    let source_rate = stream.control.source_rate;
    let start_of_stream = !stream.scratch.tap_started;
    stream.scratch.tap_started = true;
    let end_of_stream = stream.control.finished.load(Ordering::Acquire) && stream.control.ring.available_read() == 0;

    let apply_ramps = |planar: &mut [[f32; SCRATCH_FRAMES]; MAX_CHANNELS], count: usize| {
        if stream.ramps.is_empty() {
            return;
        }
        for frame in 0..count {
            let seconds = (start_frame as f64 + frame as f64) / source_rate;
            let gain = audio_mix_eval_ramps(&stream.ramps, seconds);
            for plane in planar.iter_mut().take(channels) {
                plane[frame] *= gain;
            }
        }
    };

    let produced = if stream.tap != 0 {
        let post_effects = tap_is_post_effects(stream.tap);
        if post_effects {
            apply_ramps(&mut stream.scratch.planar_output, pulled);
        }
        let mut output_refs: [&mut [f32]; MAX_CHANNELS] = std::array::from_fn(|_| &mut [][..]);
        let mut source_refs: [&mut [f32]; MAX_CHANNELS] = std::array::from_fn(|_| &mut [][..]);
        let (output_planes, source_planes, interleaved) = (
            &mut *stream.scratch.planar_output,
            &mut *stream.scratch.planar_source,
            &mut *stream.scratch.interleaved,
        );
        for (slot_reference, plane) in output_refs.iter_mut().zip(output_planes.iter_mut()).take(channels) {
            *slot_reference = &mut plane[..pulled];
        }
        for (slot_reference, plane) in source_refs.iter_mut().zip(source_planes.iter_mut()).take(channels) {
            *slot_reference = &mut plane[..pulled];
        }
        let count = process_tap_realtime(
            stream.tap,
            &mut output_refs[..channels],
            &mut source_refs[..channels],
            &mut interleaved[..pulled * channels],
            source_rate,
            start_frame,
            start_of_stream,
            end_of_stream,
        );
        if !post_effects {
            apply_ramps(&mut stream.scratch.planar_output, count);
        }
        count
    } else {
        apply_ramps(&mut stream.scratch.planar_output, pulled);
        pulled
    };

    for frame in 0..produced {
        let left = stream.scratch.planar_output[0][frame];
        let right = if channels > 1 {
            stream.scratch.planar_output[1][frame]
        } else {
            left
        };
        stream.scratch.stereo_stage[frame * 2] = left;
        stream.scratch.stereo_stage[frame * 2 + 1] = right;
    }
    stream.scratch.stage_frames = produced;
    stream.scratch.stage_phase = 0.0;
    produced > 0
}
