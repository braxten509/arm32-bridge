//! OpenAL buffer allocation, sample conversion, and buffer property queries.
//!
//! Used by `openal::functions` to provide `alGenBuffers`, `alDeleteBuffers`, `alIsBuffer`,
//! `alBufferData`, `alBufferDataStatic`, and `alGetBuffer{i,f}`. Uses `openal` shared state.
//!
//! Main parts, in order: buffer C ABI entry points, PCM-to-float sample conversion, and
//! buffer attribute lookup.

use std::sync::Arc;

use super::{
    with, Samples, State, AL_BITS, AL_CHANNELS, AL_FORMAT_MONO16, AL_FORMAT_MONO8, AL_FORMAT_STEREO16,
    AL_FORMAT_STEREO8, AL_FREQUENCY, AL_INVALID_ENUM, AL_INVALID_NAME, AL_INVALID_OPERATION, AL_INVALID_VALUE,
    AL_PAUSED, AL_PLAYING, AL_SIZE,
};

pub(super) extern "C" fn al_gen_buffers(count: i32, out: *mut u32) {
    if count < 0 || out.is_null() {
        return with(|state| state.fail(AL_INVALID_VALUE));
    }
    with(|state| {
        for index in 0..count as usize {
            let name = state.new_name();
            state.buffers.insert(
                name,
                Arc::new(Samples {
                    data: Vec::new(),
                    channels: 1,
                    rate: 44100.0,
                    bits: 16,
                }),
            );
            unsafe { *out.add(index) = name };
        }
    })
}

pub(super) extern "C" fn al_delete_buffers(count: i32, names: *const u32) {
    if count < 0 || (count > 0 && names.is_null()) {
        return with(|state| state.fail(AL_INVALID_VALUE));
    }
    with(|state| {
        for index in 0..count as usize {
            let name = unsafe { *names.add(index) };
            if name != 0 && state.buffers.remove(&name).is_none() {
                state.fail(AL_INVALID_NAME);
            }
        }
    })
}

pub(super) extern "C" fn al_is_buffer(name: u32) -> u8 {
    with(|state| (name == 0 || state.buffers.contains_key(&name)) as u8)
}

pub(super) extern "C" fn al_buffer_data(buffer: u32, format: i32, data: *const u8, size: i32, rate: i32) {
    let converted = convert(format, data, size, rate);
    with(|state| {
        if !state.buffers.contains_key(&buffer) {
            return state.fail(AL_INVALID_NAME);
        }
        // A buffer still queued on a playing or paused source can't change.
        let in_use = state
            .sources
            .values()
            .any(|source| (source.state == AL_PLAYING || source.state == AL_PAUSED) && source.queue.contains(&buffer));
        if in_use {
            return state.fail(AL_INVALID_OPERATION);
        }
        match converted {
            Ok(samples) => {
                state.buffers.insert(buffer, Arc::new(samples));
            }
            Err(error) => state.fail(error),
        }
    })
}

/// Apple's `alBufferDataStatic`: copies the samples like `alBufferData`.
pub(super) extern "C" fn al_buffer_data_static(buffer: u32, format: i32, data: *const u8, size: i32, rate: i32) {
    al_buffer_data(buffer, format, data, size, rate)
}

pub(super) extern "C" fn al_get_bufferi(buffer: u32, parameter: i32, out: *mut i32) {
    with(|state| {
        if let Some(value) = buffer_value(state, buffer, parameter) {
            if !out.is_null() {
                unsafe { *out = value };
            }
        }
    })
}

pub(super) extern "C" fn al_get_bufferf(buffer: u32, parameter: i32, out: *mut f32) {
    with(|state| {
        if let Some(value) = buffer_value(state, buffer, parameter) {
            if !out.is_null() {
                unsafe { *out = value as f32 };
            }
        }
    })
}

/// Converts OpenAL 8-bit or 16-bit PCM bytes into float samples before taking the state lock.
pub(super) fn convert(format: i32, data: *const u8, size: i32, rate: i32) -> Result<Samples, i32> {
    let (channels, bits) = match format {
        AL_FORMAT_MONO8 => (1, 8),
        AL_FORMAT_MONO16 => (1, 16),
        AL_FORMAT_STEREO8 => (2, 8),
        AL_FORMAT_STEREO16 => (2, 16),
        _ => return Err(AL_INVALID_ENUM),
    };
    if size < 0 || rate <= 0 || (size > 0 && data.is_null()) {
        return Err(AL_INVALID_VALUE);
    }
    let bytes = if size == 0 {
        &[][..]
    } else {
        unsafe { std::slice::from_raw_parts(data, size as usize) }
    };
    let mut samples: Vec<f32> = if bits == 8 {
        bytes.iter().map(|&byte| (byte as f32 - 128.0) / 128.0).collect()
    } else {
        bytes
            .chunks_exact(2)
            .map(|pair| i16::from_le_bytes([pair[0], pair[1]]) as f32 / 32768.0)
            .collect()
    };
    let frames = samples.len() / channels;
    samples.truncate(frames * channels);
    Ok(Samples {
        data: samples,
        channels,
        rate: rate as f64,
        bits,
    })
}

fn buffer_value(state: &mut State, buffer: u32, parameter: i32) -> Option<i32> {
    let Some(samples) = state.buffers.get(&buffer) else {
        state.fail(AL_INVALID_NAME);
        return None;
    };
    let value = match parameter {
        AL_FREQUENCY => samples.rate as i32,
        AL_BITS => samples.bits,
        AL_CHANNELS => samples.channels as i32,
        AL_SIZE => (samples.data.len() * samples.bits as usize / 8) as i32,
        _ => {
            state.fail(AL_INVALID_ENUM);
            return None;
        }
    };
    Some(value)
}
