//! `AVSampleBufferAudioRenderer`: enqueues audio `CMSampleBuffer`s and mixes them into audio output.
//!
//! Used by `super::{mod, synchronizer}` and `crate::apple::audio::sound::mix`. Uses
//! `crate::apple::audio::{audio_file, audio_queue, sound}`, `crate::apple::media::{core_video,
//! video_toolbox}`, `crate::apple::core_data::string`, and `crate::apple::shared`.
//!
//! Main parts, in order: status constants and active renderer table, `register`, mixer hook
//! (`mix_renderers`), synchronizer timebase hook, and `AVSampleBufferAudioRenderer` handlers.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use crate::apple::audio::audio_file;
use crate::apple::audio::audio_queue;
use crate::apple::audio::sound::{self, Stream};
use crate::apple::core_data::string;
use crate::apple::media::core_video::{self, CmTime};
use crate::apple::media::video_toolbox::sample_buffers::read_sample_packet;
use crate::apple::shared::done_blocks::DoneBlock;
use crate::apple::shared::held::Kind;
use crate::apple::shared::object::methods;
use crate::apple::shared::{counted, done_blocks};
use crate::apple_objects::runtime::{self, Id, Sel};

const STATUS_UNKNOWN: isize = 0;
const STATUS_RENDERING: isize = 1;
const STATUS_FAILED: isize = 2;
const DEFAULT_SAMPLE_RATE: f64 = 44_100.0;
const MAX_QUEUED_SECONDS: f64 = 4.0;

struct AudioRendererState {
    stream: Stream,
    source_rate: f64,
    volume: f32,
    muted: bool,
    status: isize,
    error: Id,
    timebase: Id,
    synchronized: bool,
    time_pitch_algorithm: Id,
    allowed_spatialization: usize,
    output_device_id: Id,
    requesting: bool,
}

impl Drop for AudioRendererState {
    fn drop(&mut self) {
        counted::release(self.timebase);
        counted::release(self.error);
        counted::release(self.time_pitch_algorithm);
        counted::release(self.output_device_id);
    }
}

struct RendererHandle {
    object: Id,
    state: Arc<Mutex<AudioRendererState>>,
}

impl Drop for RendererHandle {
    fn drop(&mut self) {
        ACTIVE
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .as_mut()
            .map(|table| table.remove(&self.object));
    }
}

static ACTIVE: Mutex<Option<HashMap<Id, Arc<Mutex<AudioRendererState>>>>> = Mutex::new(None);
static AUDIO_RENDERERS: Kind<RendererHandle> = Kind::new("AVSampleBufferAudioRenderer");

/// Registers `AVSampleBufferAudioRenderer` and all its playback, flushing, and queue methods.
pub(super) fn register() {
    AUDIO_RENDERERS.define();
    let class = AUDIO_RENDERERS.class();
    methods(
        class,
        &[
            ("init", renderer_init as usize),
            ("status", renderer_status as usize),
            ("error", renderer_error as usize),
            ("isReadyForMoreMediaData", renderer_ready as usize),
            (
                "hasSufficientMediaDataForReliablePlaybackStart",
                renderer_sufficient as usize,
            ),
            ("volume", renderer_volume as usize),
            ("setVolume:", renderer_set_volume as usize),
            ("isMuted", renderer_muted as usize),
            ("setMuted:", renderer_set_muted as usize),
            ("audioTimePitchAlgorithm", renderer_pitch as usize),
            ("setAudioTimePitchAlgorithm:", renderer_set_pitch as usize),
            ("allowedAudioSpatializationFormats", renderer_spatialization as usize),
            (
                "setAllowedAudioSpatializationFormats:",
                renderer_set_spatialization as usize,
            ),
            ("audioOutputDeviceUniqueID", renderer_device_id as usize),
            ("setAudioOutputDeviceUniqueID:", renderer_set_device_id as usize),
            ("timebase", renderer_timebase as usize),
            ("enqueueSampleBuffer:", renderer_enqueue as usize),
            ("flush", renderer_flush as usize),
            (
                "flushFromSourceTime:completionHandler:",
                renderer_flush_from_time as usize,
            ),
            (
                "requestMediaDataWhenReadyOnQueue:usingBlock:",
                renderer_request_data as usize,
            ),
            ("stopRequestingMediaData", renderer_stop_requesting as usize),
        ],
    );
}

/// Mixes all active `AVSampleBufferAudioRenderer` streams into interleaved stereo `out`.
pub fn mix_renderers(out: &mut [f32], frames: usize, out_rate: f64) {
    let Ok(guard) = ACTIVE.try_lock() else {
        return;
    };
    let list: Vec<Arc<Mutex<AudioRendererState>>> = match guard.as_ref() {
        Some(table) => table.values().cloned().collect(),
        None => return,
    };
    drop(guard);
    for entry in list {
        let Ok(mut state) = entry.try_lock() else {
            continue;
        };
        if state.stream.frames() == 0 || state.source_rate <= 0.0 {
            continue;
        }
        let playback_rate = if state.synchronized && state.timebase != 0 {
            core_video::effective_rate(state.timebase)
        } else {
            1.0
        };
        if playback_rate <= 0.0 {
            continue;
        }
        let gain = if state.muted { 0.0 } else { state.volume };
        let step = state.source_rate * playback_rate / out_rate.max(1.0);
        let _ = state.stream.mix_into(out, frames, step, gain, gain);
    }
}

/// Connects an `AVSampleBufferAudioRenderer` to `timebase` owned by a render synchronizer.
pub(super) fn attach_timebase(renderer: Id, timebase: Id) -> bool {
    let Some(handle) = AUDIO_RENDERERS.value(renderer) else {
        return false;
    };
    let mut state = handle.state.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let old = std::mem::replace(&mut state.timebase, counted::retain(timebase));
    counted::release(old);
    state.synchronized = timebase != 0;
    true
}

extern "C" fn renderer_init(this: Id, _: Sel) -> Id {
    let timebase = super::synchronizer::create_host_timebase();
    let state = Arc::new(Mutex::new(AudioRendererState {
        stream: Stream::default(),
        source_rate: DEFAULT_SAMPLE_RATE,
        volume: 1.0,
        muted: false,
        status: STATUS_UNKNOWN,
        error: 0,
        timebase,
        synchronized: false,
        time_pitch_algorithm: string::make("Spectral"),
        allowed_spatialization: 0,
        output_device_id: 0,
        requesting: false,
    }));
    ACTIVE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_or_insert_with(HashMap::new)
        .insert(this, state.clone());
    AUDIO_RENDERERS.adopt(this, RendererHandle { object: this, state })
}

extern "C" fn renderer_status(this: Id, _: Sel) -> isize {
    AUDIO_RENDERERS.value(this).map_or(STATUS_UNKNOWN, |handle| {
        handle
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .status
    })
}

extern "C" fn renderer_error(this: Id, _: Sel) -> Id {
    AUDIO_RENDERERS.value(this).map_or(0, |handle| {
        handle
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .error
    })
}

extern "C" fn renderer_ready(this: Id, _: Sel) -> bool {
    AUDIO_RENDERERS.value(this).is_some_and(|handle| {
        let state = handle.state.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let queued_seconds = state.stream.frames() as f64 / state.source_rate.max(1.0);
        state.status != STATUS_FAILED && queued_seconds < MAX_QUEUED_SECONDS
    })
}

extern "C" fn renderer_sufficient(this: Id, _: Sel) -> bool {
    AUDIO_RENDERERS.value(this).is_some_and(|handle| {
        handle
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .stream
            .frames()
            > 0
    })
}

extern "C" fn renderer_volume(this: Id, _: Sel) -> f32 {
    AUDIO_RENDERERS.value(this).map_or(1.0, |handle| {
        handle
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .volume
    })
}

extern "C" fn renderer_set_volume(this: Id, _: Sel, volume: f32) {
    if let Some(handle) = AUDIO_RENDERERS.value(this) {
        handle
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .volume = volume.clamp(0.0, 1.0);
    }
}

extern "C" fn renderer_muted(this: Id, _: Sel) -> bool {
    AUDIO_RENDERERS.value(this).is_some_and(|handle| {
        handle
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .muted
    })
}

extern "C" fn renderer_set_muted(this: Id, _: Sel, muted: bool) {
    if let Some(handle) = AUDIO_RENDERERS.value(this) {
        handle
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .muted = muted;
    }
}

extern "C" fn renderer_pitch(this: Id, _: Sel) -> Id {
    AUDIO_RENDERERS.value(this).map_or(0, |handle| {
        handle
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .time_pitch_algorithm
    })
}

extern "C" fn renderer_set_pitch(this: Id, _: Sel, algorithm: Id) {
    let Some(handle) = AUDIO_RENDERERS.value(this) else {
        return;
    };
    let copied = if algorithm != 0 {
        runtime::send(algorithm, "copy", &[])
    } else {
        0
    };
    let old = {
        let mut state = handle.state.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        std::mem::replace(&mut state.time_pitch_algorithm, copied)
    };
    counted::release(old);
}

extern "C" fn renderer_spatialization(this: Id, _: Sel) -> usize {
    AUDIO_RENDERERS.value(this).map_or(0, |handle| {
        handle
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .allowed_spatialization
    })
}

extern "C" fn renderer_set_spatialization(this: Id, _: Sel, formats: usize) {
    if let Some(handle) = AUDIO_RENDERERS.value(this) {
        handle
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .allowed_spatialization = formats;
    }
}

extern "C" fn renderer_device_id(this: Id, _: Sel) -> Id {
    AUDIO_RENDERERS.value(this).map_or(0, |handle| {
        handle
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .output_device_id
    })
}

extern "C" fn renderer_set_device_id(this: Id, _: Sel, device_id: Id) {
    let Some(handle) = AUDIO_RENDERERS.value(this) else {
        return;
    };
    let copied = if device_id != 0 {
        runtime::send(device_id, "copy", &[])
    } else {
        0
    };
    let old = {
        let mut state = handle.state.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        std::mem::replace(&mut state.output_device_id, copied)
    };
    counted::release(old);
}

extern "C" fn renderer_timebase(this: Id, _: Sel) -> Id {
    AUDIO_RENDERERS.value(this).map_or(0, |handle| {
        handle
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .timebase
    })
}

extern "C" fn renderer_enqueue(this: Id, _: Sel, sample: Id) {
    if sample == 0 {
        return;
    }
    let Some(handle) = AUDIO_RENDERERS.value(this) else {
        return;
    };
    let Some((bytes, _, _, description)) = read_sample_packet(sample) else {
        return;
    };
    let format = core_video::with_sample_ref(sample, |entry| entry.format.as_deref().copied())
        .flatten()
        .or_else(|| {
            let description = if description != 0 {
                description
            } else {
                core_video::sample_format_description(sample)
            };
            core_video::with_part_ref(description, |part| part.format.as_deref().copied()).flatten()
        })
        .unwrap_or_else(|| audio_file::pcm(DEFAULT_SAMPLE_RATE, 2, 16, false, false));
    if format.format != audio_file::LPCM || !audio_queue::pcm_supported(&format) {
        return;
    }
    let channels = format.channels.max(1) as usize;
    let mut decoded = Vec::new();
    audio_queue::read_pcm(&bytes, &format, &mut decoded);
    let mut stereo = Vec::with_capacity((decoded.len() / channels) * 2);
    audio_queue::remap(&decoded, channels, 2, &mut stereo);
    if stereo.is_empty() {
        return;
    }
    sound::start();
    let mut state = handle.state.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    state.source_rate = format.rate.max(1.0);
    state.status = STATUS_RENDERING;
    state.stream.pending.extend_from_slice(&stereo);
}

extern "C" fn renderer_flush(this: Id, _: Sel) {
    if let Some(handle) = AUDIO_RENDERERS.value(this) {
        handle
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .stream = Stream::default();
    }
}

extern "C" fn renderer_flush_from_time(this: Id, _: Sel, _source_time: CmTime, handler: usize) {
    renderer_flush(this, 0);
    done_blocks::tell(handler, &[1]);
}

extern "C" fn renderer_request_data(this: Id, _: Sel, queue: usize, block: usize) {
    if let Some(handle) = AUDIO_RENDERERS.value(this) {
        handle
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .requesting = true;
    }
    if let Some(done) = DoneBlock::new(block, &[]) {
        done_blocks::run(queue, move || done.give(&[]));
    }
}

extern "C" fn renderer_stop_requesting(this: Id, _: Sel) {
    if let Some(handle) = AUDIO_RENDERERS.value(this) {
        handle
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .requesting = false;
    }
}
