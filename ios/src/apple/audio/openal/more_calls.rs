//! The rarer OpenAL calls: whole-number and list forms, global values, and recording.
//!
//! Used by `openal::functions`. Uses the sibling modules' own calls, so that both forms agree.
//!
//! Main parts, in order: `functions`, buffer forms, listener and source forms, global values,
//! and recording, which an iPhone without permission for the microphone answers with no device.

use super::buffers::{al_get_bufferf, al_get_bufferi};
use super::listener::{
    al_get_float, al_get_integer, al_get_listener3f, al_get_listenerf, al_get_listenerfv, al_listener3f, al_listenerfv,
    al_listeneri,
};
use super::sources::al_get_source3f;
use super::{with, AL_INVALID_ENUM, AL_INVALID_VALUE, AL_ORIENTATION, AL_POSITION, AL_VELOCITY};

/// `AL_DOPPLER_VELOCITY` of OpenAL 1.0 scales the speed of sound.
const SPEED_OF_SOUND: f32 = 343.3;

/// The calls and their names.
pub(super) fn functions() -> [(&'static str, usize); 31] {
    [
        ("alBufferf", buffer_refuse_one as usize),
        ("alBuffer3f", buffer_refuse_one as usize),
        ("alBufferfv", buffer_refuse_one as usize),
        ("alBufferi", buffer_refuse_one as usize),
        ("alBuffer3i", buffer_refuse_one as usize),
        ("alBufferiv", buffer_refuse_one as usize),
        ("alGetBufferfv", al_get_bufferf as usize),
        ("alGetBufferiv", al_get_bufferi as usize),
        ("alGetBuffer3f", buffer_refuse_one as usize),
        ("alGetBuffer3i", buffer_refuse_one as usize),
        ("alListener3i", listener_three as usize),
        ("alListeneriv", listener_list as usize),
        ("alGetListeneri", get_listener_one as usize),
        ("alGetListener3i", get_listener_three as usize),
        ("alGetListeneriv", get_listener_list as usize),
        ("alGetSource3i", get_source_three as usize),
        ("alEnable", refuse_switch as usize),
        ("alDisable", refuse_switch as usize),
        ("alIsEnabled", is_enabled as usize),
        ("alGetBoolean", get_boolean as usize),
        ("alGetDouble", get_double as usize),
        ("alGetBooleanv", get_boolean_list as usize),
        ("alGetIntegerv", get_integer_list as usize),
        ("alGetFloatv", get_float_list as usize),
        ("alGetDoublev", get_double_list as usize),
        ("alDopplerVelocity", doppler_velocity as usize),
        ("alcCaptureOpenDevice", capture_open as usize),
        ("alcCaptureCloseDevice", capture_close as usize),
        ("alcCaptureStart", capture_nothing as usize),
        ("alcCaptureStop", capture_nothing as usize),
        ("alcCaptureSamples", capture_nothing as usize),
    ]
}

/// Buffers have no property of this form.
extern "C" fn buffer_refuse_one(_buffer: u32, _parameter: i32) {
    with(|state| state.fail(AL_INVALID_ENUM));
}

extern "C" fn listener_three(parameter: i32, x: i32, y: i32, z: i32) {
    al_listener3f(parameter, x as f32, y as f32, z as f32);
}

/// How many numbers a listener's property has.
fn listener_size(parameter: i32) -> usize {
    match parameter {
        AL_ORIENTATION => 6,
        AL_POSITION | AL_VELOCITY => 3,
        _ => 1,
    }
}

unsafe extern "C" fn listener_list(parameter: i32, values: *const i32) {
    if values.is_null() {
        return with(|state| state.fail(AL_INVALID_VALUE));
    }
    let size = listener_size(parameter);
    if size == 1 {
        return al_listeneri(parameter, *values);
    }
    let floats: Vec<f32> = (0..size).map(|index| *values.add(index) as f32).collect();
    al_listenerfv(parameter, floats.as_ptr());
}

unsafe extern "C" fn get_listener_one(parameter: i32, out: *mut i32) {
    let mut value = 0.0;
    al_get_listenerf(parameter, &mut value);
    if !out.is_null() {
        *out = value as i32;
    }
}

/// Stores three numbers where the game wants them, if it wants all three.
unsafe fn store_three(values: [f32; 3], places: [*mut i32; 3]) {
    if places.iter().all(|place| !place.is_null()) {
        for (place, value) in places.into_iter().zip(values) {
            *place = value as i32;
        }
    }
}

unsafe extern "C" fn get_listener_three(parameter: i32, x: *mut i32, y: *mut i32, z: *mut i32) {
    let [mut first, mut second, mut third] = [0.0f32; 3];
    al_get_listener3f(parameter, &mut first, &mut second, &mut third);
    store_three([first, second, third], [x, y, z]);
}

unsafe extern "C" fn get_listener_list(parameter: i32, out: *mut i32) {
    if out.is_null() {
        return with(|state| state.fail(AL_INVALID_VALUE));
    }
    let mut values = [0.0f32; 6];
    al_get_listenerfv(parameter, values.as_mut_ptr());
    for (index, value) in values.into_iter().take(listener_size(parameter)).enumerate() {
        *out.add(index) = value as i32;
    }
}

unsafe extern "C" fn get_source_three(source: u32, parameter: i32, x: *mut i32, y: *mut i32, z: *mut i32) {
    let [mut first, mut second, mut third] = [0.0f32; 3];
    al_get_source3f(source, parameter, &mut first, &mut second, &mut third);
    store_three([first, second, third], [x, y, z]);
}

/// OpenAL 1.1 has nothing that can be switched on or off.
extern "C" fn refuse_switch(_capability: i32) {
    with(|state| state.fail(AL_INVALID_ENUM));
}

extern "C" fn is_enabled(capability: i32) -> u8 {
    refuse_switch(capability);
    0
}

extern "C" fn get_boolean(parameter: i32) -> u8 {
    u8::from(al_get_float(parameter) != 0.0)
}

extern "C" fn get_double(parameter: i32) -> f64 {
    f64::from(al_get_float(parameter))
}

unsafe extern "C" fn get_boolean_list(parameter: i32, out: *mut u8) {
    if !out.is_null() {
        *out = get_boolean(parameter);
    }
}

unsafe extern "C" fn get_integer_list(parameter: i32, out: *mut i32) {
    if !out.is_null() {
        *out = al_get_integer(parameter);
    }
}

unsafe extern "C" fn get_float_list(parameter: i32, out: *mut f32) {
    if !out.is_null() {
        *out = al_get_float(parameter);
    }
}

unsafe extern "C" fn get_double_list(parameter: i32, out: *mut f64) {
    if !out.is_null() {
        *out = get_double(parameter);
    }
}

extern "C" fn doppler_velocity(value: f32) {
    if value > 0.0 {
        with(|state| state.context.speed_of_sound = SPEED_OF_SOUND * value);
    } else {
        with(|state| state.fail(AL_INVALID_VALUE));
    }
}

extern "C" fn capture_open(_name: usize, _frequency: u32, _format: i32, _size: i32) -> usize {
    0
}

extern "C" fn capture_close(_device: usize) -> u8 {
    0
}

extern "C" fn capture_nothing(_device: usize) {}
