//! AudioQueue properties, property listeners, playback parameters, and timeline queries.
//!
//! Used by `audio_queue::register` for `AudioQueue{Get,Set}Property*`, property listener
//! registration, volume/pan parameters, and `AudioQueueGetCurrentTime`. Uses `audio_queue`
//! state, `audio_file`, and `sound::output_rate`.
//!
//! Main parts, in order: parameter/layout constants, C ABI property and listener entry points,
//! parameter and timeline entry points, and private property serialization.

use super::super::audio_file::{four, Asbd};
use super::super::microphone;
use super::super::sound;
use super::input;
use super::{queue, State, INVALID_PARAMETER, INVALID_PROPERTY, INVALID_PROPERTY_SIZE, MAX_CHANNELS, PARAMETER};

const ASBD_SIZE: usize = 40;
const AUDIO_TIMESTAMP_SIZE: usize = 64;
const VOLUME: u32 = 1;
const PLAY_RATE: u32 = 2;
const PITCH: u32 = 3;
const VOLUME_RAMP_TIME: u32 = 4;
const PAN: u32 = 13;

/// `AudioQueueSetProperty(queue, id, data, size)`.
pub(super) extern "C" fn set_property(handle: usize, id: u32, data: *const u8, size: u32) -> i32 {
    let Some(queue_ref) = queue(handle) else {
        return PARAMETER;
    };
    let bytes = if data.is_null() {
        &[][..]
    } else {
        unsafe { std::slice::from_raw_parts(data, size as usize) }
    };
    let mut state = queue_ref.lock();
    match &id.to_be_bytes() {
        b"aqmc" => {
            state.cookie = bytes.to_vec();
            state.decoder = None;
        }
        b"aqcl" => state.layout = bytes.to_vec(),
        // Metering (meters read as silence), time-pitch, codec policy and
        // decode buffer size: kept so they read back; the sound is the same.
        b"aqme" | b"q_tp" | b"qtpa" | b"qtpb" | b"aqcp" | b"dcbf" => {
            if bytes.len() < 4 {
                return INVALID_PROPERTY_SIZE;
            }
            state.settings.insert(id, bytes[..4].to_vec());
        }
        // Output device and channel assignments: there is one output.
        b"aqcd" | b"aqca" => {}
        other => {
            crate::log!("AudioQueueSetProperty '{}': not known", String::from_utf8_lossy(other));
            return INVALID_PROPERTY;
        }
    }
    0
}

/// `AudioQueueGetProperty(queue, id, data, *size)`.
pub(super) extern "C" fn get_property(handle: usize, id: u32, data: *mut u8, size: *mut u32) -> i32 {
    let Some(queue_ref) = queue(handle) else {
        return PARAMETER;
    };
    let Some(value) = property(&queue_ref.lock(), id) else {
        return INVALID_PROPERTY;
    };
    if size.is_null() || data.is_null() {
        return PARAMETER;
    }
    let room = unsafe { *size } as usize;
    if room < value.len() && !matches!(&id.to_be_bytes(), b"aqmc" | b"aqcl" | b"aqmv" | b"aqmd") {
        return INVALID_PROPERTY_SIZE;
    }
    let copied = room.min(value.len());
    unsafe {
        std::ptr::copy_nonoverlapping(value.as_ptr(), data, copied);
        *size = copied as u32;
    }
    0
}

/// `AudioQueueGetPropertySize(queue, id, *size)`.
pub(super) extern "C" fn get_property_size(handle: usize, id: u32, size: *mut u32) -> i32 {
    let Some(queue_ref) = queue(handle) else {
        return PARAMETER;
    };
    let Some(value) = property(&queue_ref.lock(), id) else {
        return INVALID_PROPERTY;
    };
    if !size.is_null() {
        unsafe { *size = value.len() as u32 };
    }
    0
}

/// `AudioQueueAddPropertyListener(queue, id, proc, data)`.
pub(super) extern "C" fn add_listener(handle: usize, id: u32, listener: usize, data: usize) -> i32 {
    let Some(queue_ref) = queue(handle) else {
        return PARAMETER;
    };
    if listener == 0 {
        return PARAMETER;
    }
    queue_ref.lock().listeners.push((id, listener, data));
    0
}

/// `AudioQueueRemovePropertyListener(queue, id, proc, data)`.
pub(super) extern "C" fn remove_listener(handle: usize, id: u32, listener: usize, data: usize) -> i32 {
    let Some(queue_ref) = queue(handle) else {
        return PARAMETER;
    };
    queue_ref
        .lock()
        .listeners
        .retain(|&entry| entry != (id, listener, data));
    0
}

/// `AudioQueueSetParameter(queue, id, value)`.
pub(super) extern "C" fn set_parameter(handle: usize, id: u32, value: f32) -> i32 {
    let Some(queue_ref) = queue(handle) else {
        return PARAMETER;
    };
    let mut state = queue_ref.lock();
    match id {
        VOLUME => state.volume = value.clamp(0.0, 1.0),
        PAN => state.pan = value.clamp(-1.0, 1.0),
        // Play rate, pitch and volume ramp time.
        PLAY_RATE..=VOLUME_RAMP_TIME => {}
        _ => return INVALID_PARAMETER,
    }
    0
}

/// `AudioQueueGetParameter(queue, id, *value)`.
pub(super) extern "C" fn get_parameter(handle: usize, id: u32, value: *mut f32) -> i32 {
    let Some(queue_ref) = queue(handle) else {
        return PARAMETER;
    };
    if value.is_null() {
        return PARAMETER;
    }
    let state = queue_ref.lock();
    unsafe {
        *value = match id {
            VOLUME => state.volume,
            PAN => state.pan,
            PLAY_RATE => 1.0,
            PITCH | VOLUME_RAMP_TIME => 0.0,
            _ => return INVALID_PARAMETER,
        }
    };
    0
}

/// `AudioQueueGetCurrentTime(queue, timeline, *timeStamp, *discontinuity)`.
pub(super) extern "C" fn get_current_time(
    handle: usize,
    _timeline: usize,
    stamp: *mut u8,
    discontinuity: *mut u8,
) -> i32 {
    let Some(queue_ref) = queue(handle) else {
        return PARAMETER;
    };
    if !stamp.is_null() {
        let played = queue_ref.lock().played;
        unsafe {
            std::ptr::write_bytes(stamp, 0, AUDIO_TIMESTAMP_SIZE);
            (stamp as *mut f64).write_unaligned(played);
            (stamp.add(56) as *mut u32).write_unaligned(1);
        }
    }
    if !discontinuity.is_null() {
        unsafe { *discontinuity = 0 };
    }
    0
}

fn property(state: &State, id: u32) -> Option<Vec<u8>> {
    if let Some(value) = state.settings.get(&id) {
        return Some(value.clone());
    }
    let format = unsafe { std::slice::from_raw_parts(&state.format as *const Asbd as *const u8, ASBD_SIZE) };
    Some(match &id.to_be_bytes() {
        b"aqrn" => (state.running as u32).to_ne_bytes().to_vec(),
        b"aqft" => format.to_vec(),
        b"aqmc" => state.cookie.clone(),
        b"aqcl" if !state.layout.is_empty() => state.layout.clone(),
        b"aqsr" if state.is_input => microphone::RATE.to_ne_bytes().to_vec(),
        b"aqsr" => (sound::output_rate() as f64).to_ne_bytes().to_vec(),
        b"aqdc" if state.is_input => 1u32.to_ne_bytes().to_vec(),
        b"aqdc" => 2u32.to_ne_bytes().to_vec(),
        // A recording queue has no largest packet to tell.
        b"xops" if state.is_input => return None,
        b"xops" | b"dcbf" => 4096u32.to_ne_bytes().to_vec(),
        // Off / default policy / no converter error.
        b"aqcp" | b"aqme" | b"q_tp" | b"qtpb" | b"qcve" => 0u32.to_ne_bytes().to_vec(),
        // kAudioQueueTimePitchAlgorithm_TimeDomain, the iPhone's default.
        b"qtpa" => four(b"tido").to_ne_bytes().to_vec(),
        // AudioQueueLevelMeterState (average, peak) per channel: what a recording queue hears, else silence.
        b"aqmv" if state.is_input => input::meters(state, false),
        b"aqmd" if state.is_input => input::meters(state, true),
        b"aqmv" => vec![0; 8 * state.format.channels.clamp(1, MAX_CHANNELS) as usize],
        b"aqmd" => (0..2 * state.format.channels.clamp(1, MAX_CHANNELS))
            .flat_map(|_| (-120.0f32).to_ne_bytes())
            .collect(),
        _ => return None,
    })
}
