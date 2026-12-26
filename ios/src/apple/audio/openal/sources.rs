//! OpenAL source management, property getters/setters, transport controls, and buffer queuing.
//!
//! Used by `openal::functions` for `alGenSources`, `alSource*`, `alGetSource*`, `alSourcePlay*`,
//! and `alSource{Queue,Unqueue}Buffers`. Uses `openal` state and `sound::start`.
//!
//! Main parts, in order: source creation/deletion, property setters and getters, playback
//! controls, buffer queuing, and private property/offset/transport helpers.

use std::collections::HashMap;
use std::sync::{Arc, Once};

use super::super::sound;
use super::{
    with, with_source, Samples, Source, AL_BUFFER, AL_BUFFERS_PROCESSED, AL_BUFFERS_QUEUED, AL_BYTE_OFFSET,
    AL_CONE_INNER_ANGLE, AL_CONE_OUTER_ANGLE, AL_CONE_OUTER_GAIN, AL_DIRECTION, AL_GAIN, AL_INITIAL, AL_INVALID_ENUM,
    AL_INVALID_NAME, AL_INVALID_OPERATION, AL_INVALID_VALUE, AL_LOOPING, AL_MAX_DISTANCE, AL_MAX_GAIN, AL_MIN_GAIN,
    AL_NO_ERROR, AL_PAUSED, AL_PITCH, AL_PLAYING, AL_POSITION, AL_REFERENCE_DISTANCE, AL_ROLLOFF_FACTOR,
    AL_SAMPLE_OFFSET, AL_SEC_OFFSET, AL_SOURCE_RELATIVE, AL_SOURCE_STATE, AL_SOURCE_TYPE, AL_STATIC, AL_STOPPED,
    AL_STREAMING, AL_UNDETERMINED, AL_VELOCITY,
};

pub(super) extern "C" fn al_gen_sources(count: i32, out: *mut u32) {
    if count < 0 || out.is_null() {
        return with(|state| state.fail(AL_INVALID_VALUE));
    }
    with(|state| {
        for index in 0..count as usize {
            let name = state.new_name();
            state.context.sources.insert(name, Source::default());
            unsafe { *out.add(index) = name };
        }
    })
}

pub(super) extern "C" fn al_delete_sources(count: i32, names: *const u32) {
    if count < 0 || (count > 0 && names.is_null()) {
        return with(|state| state.fail(AL_INVALID_VALUE));
    }
    with(|state| {
        for index in 0..count as usize {
            let name = unsafe { *names.add(index) };
            if state.context.sources.remove(&name).is_none() {
                state.fail(AL_INVALID_NAME);
            }
        }
    })
}

pub(super) extern "C" fn al_is_source(name: u32) -> u8 {
    with(|state| state.context.sources.contains_key(&name) as u8)
}

pub(super) extern "C" fn al_sourcef(name: u32, parameter: i32, value: f32) {
    let mut error = AL_NO_ERROR;
    with_source(name, |source, buffers| {
        let result = match parameter {
            AL_SEC_OFFSET | AL_SAMPLE_OFFSET | AL_BYTE_OFFSET => seek(source, buffers, parameter, value as f64),
            _ => set_float(source, parameter, value),
        };
        if let Err(code) = result {
            error = code;
        }
    });
    if error != AL_NO_ERROR {
        with(|state| state.fail(error));
    }
}

pub(super) extern "C" fn al_source3f(name: u32, parameter: i32, x: f32, y: f32, z: f32) {
    let mut error = AL_NO_ERROR;
    with_source(name, |source, _| {
        if let Err(code) = set_vector(source, parameter, [x, y, z]) {
            error = code;
        }
    });
    if error != AL_NO_ERROR {
        with(|state| state.fail(error));
    }
}

pub(super) extern "C" fn al_sourcefv(name: u32, parameter: i32, values: *const f32) {
    if values.is_null() {
        return with(|state| state.fail(AL_INVALID_VALUE));
    }
    match parameter {
        AL_POSITION | AL_VELOCITY | AL_DIRECTION => unsafe {
            al_source3f(name, parameter, *values, *values.add(1), *values.add(2))
        },
        _ => al_sourcef(name, parameter, unsafe { *values }),
    }
}

pub(super) extern "C" fn al_sourcei(name: u32, parameter: i32, value: i32) {
    let mut error = AL_NO_ERROR;
    with_source(name, |source, buffers| {
        if let Err(code) = set_int(source, buffers, parameter, value) {
            error = code;
        }
    });
    if error != AL_NO_ERROR {
        with(|state| state.fail(error));
    }
}

pub(super) extern "C" fn al_source3i(name: u32, parameter: i32, x: i32, y: i32, z: i32) {
    al_source3f(name, parameter, x as f32, y as f32, z as f32)
}

pub(super) extern "C" fn al_sourceiv(name: u32, parameter: i32, values: *const i32) {
    if values.is_null() {
        return with(|state| state.fail(AL_INVALID_VALUE));
    }
    match parameter {
        AL_POSITION | AL_VELOCITY | AL_DIRECTION => unsafe {
            al_source3i(name, parameter, *values, *values.add(1), *values.add(2))
        },
        _ => al_sourcei(name, parameter, unsafe { *values }),
    }
}

pub(super) extern "C" fn al_get_sourcei(name: u32, parameter: i32, out: *mut i32) {
    let mut error = AL_NO_ERROR;
    with_source(name, |source, buffers| match get_int(source, buffers, parameter) {
        Ok(value) if !out.is_null() => unsafe { *out = value },
        Ok(_) => error = AL_INVALID_VALUE,
        Err(code) => error = code,
    });
    if error != AL_NO_ERROR {
        with(|state| state.fail(error));
    }
}

pub(super) extern "C" fn al_get_sourcef(name: u32, parameter: i32, out: *mut f32) {
    let mut error = AL_NO_ERROR;
    with_source(name, |source, buffers| match get_float(source, buffers, parameter) {
        Ok(value) if !out.is_null() => unsafe { *out = value },
        Ok(_) => error = AL_INVALID_VALUE,
        Err(code) => error = code,
    });
    if error != AL_NO_ERROR {
        with(|state| state.fail(error));
    }
}

pub(super) extern "C" fn al_get_source3f(name: u32, parameter: i32, x: *mut f32, y: *mut f32, z: *mut f32) {
    let mut error = AL_NO_ERROR;
    with_source(name, |source, _| {
        let value = match parameter {
            AL_POSITION => source.position,
            AL_VELOCITY => source.velocity,
            AL_DIRECTION => source.direction,
            _ => return error = AL_INVALID_ENUM,
        };
        if x.is_null() || y.is_null() || z.is_null() {
            return error = AL_INVALID_VALUE;
        }
        unsafe { (*x, *y, *z) = (value[0], value[1], value[2]) };
    });
    if error != AL_NO_ERROR {
        with(|state| state.fail(error));
    }
}

pub(super) extern "C" fn al_get_sourcefv(name: u32, parameter: i32, out: *mut f32) {
    if out.is_null() {
        return with(|state| state.fail(AL_INVALID_VALUE));
    }
    match parameter {
        AL_POSITION | AL_VELOCITY | AL_DIRECTION => unsafe {
            al_get_source3f(name, parameter, out, out.add(1), out.add(2))
        },
        _ => al_get_sourcef(name, parameter, out),
    }
}

pub(super) extern "C" fn al_get_sourceiv(name: u32, parameter: i32, out: *mut i32) {
    if out.is_null() {
        return with(|state| state.fail(AL_INVALID_VALUE));
    }
    match parameter {
        AL_POSITION | AL_VELOCITY | AL_DIRECTION => {
            let mut value = [0.0f32; 3];
            al_get_source3f(name, parameter, &mut value[0], &mut value[1], &mut value[2]);
            for (index, item) in value.iter().enumerate() {
                unsafe { *out.add(index) = *item as i32 };
            }
        }
        _ => al_get_sourcei(name, parameter, out),
    }
}

pub(super) extern "C" fn al_source_play(name: u32) {
    each_source(1, &name, play)
}

pub(super) extern "C" fn al_source_stop(name: u32) {
    each_source(1, &name, stop)
}

pub(super) extern "C" fn al_source_pause(name: u32) {
    each_source(1, &name, pause)
}

pub(super) extern "C" fn al_source_rewind(name: u32) {
    each_source(1, &name, rewind)
}

pub(super) extern "C" fn al_source_playv(count: i32, names: *const u32) {
    each_source(count, names, play)
}

pub(super) extern "C" fn al_source_stopv(count: i32, names: *const u32) {
    each_source(count, names, stop)
}

pub(super) extern "C" fn al_source_pausev(count: i32, names: *const u32) {
    each_source(count, names, pause)
}

pub(super) extern "C" fn al_source_rewindv(count: i32, names: *const u32) {
    each_source(count, names, rewind)
}

pub(super) extern "C" fn al_source_queue_buffers(name: u32, count: i32, buffers: *const u32) {
    if count < 0 || (count > 0 && buffers.is_null()) {
        return with(|state| state.fail(AL_INVALID_VALUE));
    }
    with(|state| {
        let names: Vec<u32> = (0..count as usize).map(|i| unsafe { *buffers.add(i) }).collect();
        if names
            .iter()
            .any(|buffer| *buffer != 0 && !state.buffers.contains_key(buffer))
        {
            return state.fail(AL_INVALID_NAME);
        }
        let Some(source) = state.context.sources.get_mut(&name) else {
            return state.fail(AL_INVALID_NAME);
        };
        if source.source_type == AL_STATIC {
            return state.fail(AL_INVALID_OPERATION);
        }
        source.source_type = AL_STREAMING;
        source.queue.extend(names);
    })
}

pub(super) extern "C" fn al_source_unqueue_buffers(name: u32, count: i32, out: *mut u32) {
    if count < 0 || (count > 0 && out.is_null()) {
        return with(|state| state.fail(AL_INVALID_VALUE));
    }
    with(|state| {
        let Some(source) = state.context.sources.get_mut(&name) else {
            return state.fail(AL_INVALID_NAME);
        };
        let count = count as usize;
        if count > processed(source) {
            return state.fail(AL_INVALID_VALUE);
        }
        for index in 0..count {
            let buffer = source.queue.pop_front().unwrap_or(0);
            unsafe { *out.add(index) = buffer };
        }
        source.current = source.current.saturating_sub(count);
        if source.queue.is_empty() {
            source.source_type = AL_UNDETERMINED;
        }
    })
}

pub(super) fn processed(source: &Source) -> usize {
    match source.state {
        AL_STOPPED => source.queue.len(),
        AL_INITIAL => 0,
        _ if source.looping => 0,
        _ => source.current.min(source.queue.len()),
    }
}

pub(super) fn play(source: &mut Source) {
    if source.state != AL_PAUSED {
        // From the start (also after it stopped): every buffer pending again.
        source.current = 0;
        source.offset = 0.0;
    }
    source.state = if source.queue.is_empty() {
        AL_STOPPED
    } else {
        AL_PLAYING
    };
    static FIRST: Once = Once::new();
    if source.state == AL_PLAYING {
        FIRST.call_once(|| crate::log!("OpenAL: first sound playing"));
    }
    sound::start();
}

fn set_float(source: &mut Source, parameter: i32, value: f32) -> Result<(), i32> {
    let check = |ok: bool| if ok { Ok(()) } else { Err(AL_INVALID_VALUE) };
    match parameter {
        AL_GAIN => check(value >= 0.0).map(|_| source.gain = value),
        AL_MIN_GAIN => check((0.0..=1.0).contains(&value)).map(|_| source.min_gain = value),
        AL_MAX_GAIN => check((0.0..=1.0).contains(&value)).map(|_| source.max_gain = value),
        AL_PITCH => check(value > 0.0).map(|_| source.pitch = value),
        AL_REFERENCE_DISTANCE => check(value >= 0.0).map(|_| source.reference_distance = value),
        AL_ROLLOFF_FACTOR => check(value >= 0.0).map(|_| source.rolloff = value),
        AL_MAX_DISTANCE => check(value >= 0.0).map(|_| source.max_distance = value),
        AL_CONE_INNER_ANGLE => {
            let _: () = source.cone[0] = value;
            Ok(())
        }
        AL_CONE_OUTER_ANGLE => {
            let _: () = source.cone[1] = value;
            Ok(())
        }
        AL_CONE_OUTER_GAIN => {
            let _: () = source.cone[2] = value;
            Ok(())
        }
        AL_SEC_OFFSET | AL_SAMPLE_OFFSET | AL_BYTE_OFFSET => Err(AL_INVALID_OPERATION),
        _ => Err(AL_INVALID_ENUM),
    }
}

/// Seeks a source to an offset counted over its whole queue.
fn seek(source: &mut Source, buffers: &HashMap<u32, Arc<Samples>>, parameter: i32, value: f64) -> Result<(), i32> {
    let mut left = value.max(0.0);
    for (index, name) in source.queue.iter().enumerate() {
        let Some(samples) = buffers.get(name) else {
            continue;
        };
        let frames = match parameter {
            AL_SEC_OFFSET => left * samples.rate,
            AL_SAMPLE_OFFSET => left,
            _ => left / (samples.channels * samples.bits as usize / 8) as f64,
        };
        if frames < samples.frames() as f64 {
            source.current = index;
            source.offset = frames;
            return Ok(());
        }
        left -= match parameter {
            AL_SEC_OFFSET => samples.frames() as f64 / samples.rate,
            AL_SAMPLE_OFFSET => samples.frames() as f64,
            _ => (samples.data.len() * samples.bits as usize / 8) as f64,
        };
    }
    Err(AL_INVALID_VALUE)
}

fn set_vector(source: &mut Source, parameter: i32, value: [f32; 3]) -> Result<(), i32> {
    match parameter {
        AL_POSITION => {
            let _: () = source.position = value;
            Ok(())
        }
        AL_VELOCITY => {
            let _: () = source.velocity = value;
            Ok(())
        }
        AL_DIRECTION => {
            let _: () = source.direction = value;
            Ok(())
        }
        _ => Err(AL_INVALID_ENUM),
    }
}

fn set_int(source: &mut Source, buffers: &HashMap<u32, Arc<Samples>>, parameter: i32, value: i32) -> Result<(), i32> {
    match parameter {
        AL_LOOPING => {
            let _: () = source.looping = value != 0;
            Ok(())
        }
        AL_SOURCE_RELATIVE => {
            let _: () = source.relative = value != 0;
            Ok(())
        }
        AL_BUFFER => {
            if source.state == AL_PLAYING || source.state == AL_PAUSED {
                return Err(AL_INVALID_OPERATION);
            }
            let buffer = value as u32;
            if buffer != 0 && !buffers.contains_key(&buffer) {
                return Err(AL_INVALID_VALUE);
            }
            source.queue.clear();
            source.current = 0;
            source.offset = 0.0;
            if buffer == 0 {
                source.source_type = AL_UNDETERMINED;
            } else {
                source.queue.push_back(buffer);
                source.source_type = AL_STATIC;
            }
            Ok(())
        }
        AL_SEC_OFFSET | AL_SAMPLE_OFFSET | AL_BYTE_OFFSET => seek(source, buffers, parameter, value as f64),
        AL_REFERENCE_DISTANCE | AL_ROLLOFF_FACTOR | AL_MAX_DISTANCE | AL_CONE_INNER_ANGLE | AL_CONE_OUTER_ANGLE => {
            set_float(source, parameter, value as f32)
        }
        _ => Err(AL_INVALID_ENUM),
    }
}

/// Where a source is in its queue, counted from the queue's start.
fn offset_of(source: &Source, buffers: &HashMap<u32, Arc<Samples>>, parameter: i32) -> f64 {
    let mut total = 0.0;
    for (index, name) in source.queue.iter().enumerate() {
        let Some(samples) = buffers.get(name) else {
            continue;
        };
        let frames = if index < source.current {
            samples.frames() as f64
        } else if index == source.current {
            source.offset
        } else {
            break;
        };
        total += match parameter {
            AL_SEC_OFFSET => frames / samples.rate,
            AL_SAMPLE_OFFSET => frames,
            _ => frames * (samples.channels * samples.bits as usize / 8) as f64,
        };
    }
    total
}

fn get_int(source: &Source, buffers: &HashMap<u32, Arc<Samples>>, parameter: i32) -> Result<i32, i32> {
    Ok(match parameter {
        AL_SOURCE_STATE => source.state,
        AL_BUFFERS_QUEUED => source.queue.len() as i32,
        AL_BUFFERS_PROCESSED => processed(source) as i32,
        AL_LOOPING => source.looping as i32,
        AL_SOURCE_RELATIVE => source.relative as i32,
        AL_SOURCE_TYPE => source.source_type,
        AL_BUFFER => source
            .queue
            .get(source.current.min(source.queue.len().saturating_sub(1)))
            .copied()
            .unwrap_or(0) as i32,
        AL_SEC_OFFSET | AL_SAMPLE_OFFSET | AL_BYTE_OFFSET => offset_of(source, buffers, parameter) as i32,
        _ => get_float(source, buffers, parameter)? as i32,
    })
}

fn get_float(source: &Source, buffers: &HashMap<u32, Arc<Samples>>, parameter: i32) -> Result<f32, i32> {
    Ok(match parameter {
        AL_GAIN => source.gain,
        AL_MIN_GAIN => source.min_gain,
        AL_MAX_GAIN => source.max_gain,
        AL_PITCH => source.pitch,
        AL_REFERENCE_DISTANCE => source.reference_distance,
        AL_ROLLOFF_FACTOR => source.rolloff,
        AL_MAX_DISTANCE => source.max_distance,
        AL_CONE_INNER_ANGLE => source.cone[0],
        AL_CONE_OUTER_ANGLE => source.cone[1],
        AL_CONE_OUTER_GAIN => source.cone[2],
        AL_SEC_OFFSET | AL_SAMPLE_OFFSET | AL_BYTE_OFFSET => offset_of(source, buffers, parameter) as f32,
        AL_SOURCE_STATE | AL_BUFFERS_QUEUED | AL_BUFFERS_PROCESSED | AL_LOOPING | AL_SOURCE_RELATIVE
        | AL_SOURCE_TYPE | AL_BUFFER => get_int(source, buffers, parameter)? as f32,
        _ => return Err(AL_INVALID_ENUM),
    })
}

fn stop(source: &mut Source) {
    if source.state != AL_INITIAL {
        source.state = AL_STOPPED;
        source.current = source.queue.len();
        source.offset = 0.0;
    }
}

fn rewind(source: &mut Source) {
    source.state = AL_INITIAL;
    source.current = 0;
    source.offset = 0.0;
}

fn pause(source: &mut Source) {
    if source.state == AL_PLAYING {
        source.state = AL_PAUSED;
    }
}

fn each_source(count: i32, names: *const u32, action: fn(&mut Source)) {
    if count < 0 || (count > 0 && names.is_null()) {
        return with(|state| state.fail(AL_INVALID_VALUE));
    }
    with(|state| {
        for index in 0..count as usize {
            let name = unsafe { *names.add(index) };
            match state.context.sources.get_mut(&name) {
                Some(source) => action(source),
                None => state.fail(AL_INVALID_NAME),
            }
        }
    })
}
