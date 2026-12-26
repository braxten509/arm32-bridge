//! OpenAL listener properties, global audio parameters, strings, and proc-address lookups.
//!
//! Used by `openal::functions` for `alListener*`, `alGetListener*`, distance/Doppler settings,
//! `alGetError`, `alGetString`, `alGetEnumValue`, and `al{,c}GetProcAddress`. Uses `openal`
//! state and `loader::symbols::leak_cstr`.
//!
//! Main parts, in order: listener setters and getters, global distance/Doppler/error functions,
//! and string/enum/proc-address queries.

use std::ffi::CStr;
use std::sync::OnceLock;

use super::{
    functions, with, AL_BUFFER, AL_DISTANCE_MODEL, AL_DOPPLER_FACTOR, AL_EXPONENT_DISTANCE,
    AL_EXPONENT_DISTANCE_CLAMPED, AL_EXTENSIONS, AL_FORMAT_MONO16, AL_FORMAT_STEREO16, AL_GAIN, AL_INVALID_ENUM,
    AL_INVALID_VALUE, AL_INVERSE_DISTANCE, AL_INVERSE_DISTANCE_CLAMPED, AL_LINEAR_DISTANCE, AL_LINEAR_DISTANCE_CLAMPED,
    AL_LOOPING, AL_NO_ERROR, AL_ORIENTATION, AL_PITCH, AL_PLAYING, AL_POSITION, AL_RENDERER, AL_SOURCE_RELATIVE,
    AL_SOURCE_STATE, AL_SPEED_OF_SOUND, AL_STOPPED, AL_VELOCITY, AL_VENDOR, AL_VERSION,
};
use crate::loader::symbols::leak_cstr;

pub(super) extern "C" fn al_listenerf(parameter: i32, value: f32) {
    with(|state| match parameter {
        AL_GAIN if value >= 0.0 => state.context.listener.gain = value,
        AL_GAIN => state.fail(AL_INVALID_VALUE),
        _ => state.fail(AL_INVALID_ENUM),
    })
}

pub(super) extern "C" fn al_listener3f(parameter: i32, x: f32, y: f32, z: f32) {
    with(|state| match parameter {
        AL_POSITION => state.context.listener.position = [x, y, z],
        AL_VELOCITY => state.context.listener.velocity = [x, y, z],
        _ => state.fail(AL_INVALID_ENUM),
    })
}

pub(super) extern "C" fn al_listenerfv(parameter: i32, values: *const f32) {
    if values.is_null() {
        return with(|state| state.fail(AL_INVALID_VALUE));
    }
    let read_at = |i: usize| unsafe { *values.add(i) };
    match parameter {
        AL_ORIENTATION => with(|state| {
            state.context.listener.at = [read_at(0), read_at(1), read_at(2)];
            state.context.listener.up = [read_at(3), read_at(4), read_at(5)];
        }),
        AL_POSITION | AL_VELOCITY => al_listener3f(parameter, read_at(0), read_at(1), read_at(2)),
        _ => al_listenerf(parameter, read_at(0)),
    }
}

pub(super) extern "C" fn al_listeneri(parameter: i32, value: i32) {
    al_listenerf(parameter, value as f32)
}

pub(super) extern "C" fn al_get_listenerf(parameter: i32, out: *mut f32) {
    with(|state| match parameter {
        AL_GAIN if !out.is_null() => unsafe { *out = state.context.listener.gain },
        AL_GAIN => state.fail(AL_INVALID_VALUE),
        _ => state.fail(AL_INVALID_ENUM),
    })
}

pub(super) extern "C" fn al_get_listenerfv(parameter: i32, out: *mut f32) {
    if out.is_null() {
        return with(|state| state.fail(AL_INVALID_VALUE));
    }
    with(|state| {
        let values: Vec<f32> = match parameter {
            AL_POSITION => state.context.listener.position.to_vec(),
            AL_VELOCITY => state.context.listener.velocity.to_vec(),
            AL_ORIENTATION => state
                .context
                .listener
                .at
                .iter()
                .chain(state.context.listener.up.iter())
                .copied()
                .collect(),
            AL_GAIN => vec![state.context.listener.gain],
            _ => return state.fail(AL_INVALID_ENUM),
        };
        for (index, value) in values.into_iter().enumerate() {
            unsafe { *out.add(index) = value };
        }
    })
}

pub(super) extern "C" fn al_get_listener3f(parameter: i32, x: *mut f32, y: *mut f32, z: *mut f32) {
    let mut value = [0.0f32; 6];
    al_get_listenerfv(parameter, value.as_mut_ptr());
    if !x.is_null() && !y.is_null() && !z.is_null() {
        unsafe { (*x, *y, *z) = (value[0], value[1], value[2]) };
    }
}

pub(super) extern "C" fn al_distance_model(model: i32) {
    with(|state| match model {
        0
        | AL_INVERSE_DISTANCE
        | AL_INVERSE_DISTANCE_CLAMPED
        | AL_LINEAR_DISTANCE
        | AL_LINEAR_DISTANCE_CLAMPED
        | AL_EXPONENT_DISTANCE
        | AL_EXPONENT_DISTANCE_CLAMPED => state.context.distance_model = model,
        _ => state.fail(AL_INVALID_VALUE),
    })
}

pub(super) extern "C" fn al_doppler_factor(value: f32) {
    with(|state| state.context.doppler = value)
}

pub(super) extern "C" fn al_speed_of_sound(value: f32) {
    with(|state| state.context.speed_of_sound = value)
}

pub(super) extern "C" fn al_get_error() -> i32 {
    with(|state| std::mem::replace(&mut state.context.error, AL_NO_ERROR))
}

pub(super) extern "C" fn al_get_integer(parameter: i32) -> i32 {
    with(|state| match parameter {
        AL_DISTANCE_MODEL => state.context.distance_model,
        AL_DOPPLER_FACTOR => state.context.doppler as i32,
        AL_SPEED_OF_SOUND => state.context.speed_of_sound as i32,
        _ => {
            state.fail(AL_INVALID_ENUM);
            0
        }
    })
}

pub(super) extern "C" fn al_get_float(parameter: i32) -> f32 {
    with(|state| match parameter {
        AL_DOPPLER_FACTOR => state.context.doppler,
        AL_SPEED_OF_SOUND => state.context.speed_of_sound,
        AL_DISTANCE_MODEL => state.context.distance_model as f32,
        _ => {
            state.fail(AL_INVALID_ENUM);
            0.0
        }
    })
}

pub(super) extern "C" fn al_get_string(parameter: i32) -> usize {
    static STRINGS: OnceLock<[usize; 4]> = OnceLock::new();
    let strings = STRINGS.get_or_init(|| {
        [
            leak_cstr("Game Bridge"),
            leak_cstr("1.1"),
            leak_cstr("Game Bridge mixer"),
            leak_cstr(""),
        ]
    });
    match parameter {
        AL_VENDOR => strings[0],
        AL_VERSION => strings[1],
        AL_RENDERER => strings[2],
        AL_EXTENSIONS => strings[3],
        _ => {
            with(|state| state.fail(AL_INVALID_ENUM));
            0
        }
    }
}

pub(super) extern "C" fn al_is_extension_present(_name: *const libc::c_char) -> u8 {
    0
}

/// Looks up OpenAL enum values by C symbol name.
pub(super) extern "C" fn al_get_enum_value(name: *const libc::c_char) -> i32 {
    if name.is_null() {
        return 0;
    }
    let name = unsafe { CStr::from_ptr(name) }.to_string_lossy();
    let known = [
        ("AL_NONE", 0),
        ("AL_FALSE", 0),
        ("AL_TRUE", 1),
        ("AL_SOURCE_RELATIVE", AL_SOURCE_RELATIVE),
        ("AL_PITCH", AL_PITCH),
        ("AL_POSITION", AL_POSITION),
        ("AL_VELOCITY", AL_VELOCITY),
        ("AL_LOOPING", AL_LOOPING),
        ("AL_BUFFER", AL_BUFFER),
        ("AL_GAIN", AL_GAIN),
        ("AL_SOURCE_STATE", AL_SOURCE_STATE),
        ("AL_PLAYING", AL_PLAYING),
        ("AL_STOPPED", AL_STOPPED),
        ("AL_FORMAT_MONO16", AL_FORMAT_MONO16),
        ("AL_FORMAT_STEREO16", AL_FORMAT_STEREO16),
    ];
    known
        .iter()
        .find(|(entry_name, _)| *entry_name == name)
        .map_or(0, |(_, value)| *value)
}

/// Resolves OpenAL/ALC entry points by name for `alGetProcAddress`.
pub(super) extern "C" fn al_get_proc_address(name: *const libc::c_char) -> usize {
    if name.is_null() {
        return 0;
    }
    let name = unsafe { CStr::from_ptr(name) }.to_string_lossy();
    functions()
        .into_iter()
        .find(|(entry_name, _)| *entry_name == name)
        .map_or(0, |(_, address)| address)
}

pub(super) extern "C" fn alc_get_proc_address(_device: usize, name: *const libc::c_char) -> usize {
    al_get_proc_address(name)
}

pub(super) extern "C" fn alc_get_enum_value(_device: usize, name: *const libc::c_char) -> i32 {
    al_get_enum_value(name)
}
