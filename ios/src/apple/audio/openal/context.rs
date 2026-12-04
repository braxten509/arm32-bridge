//! OpenAL ALC single-device, single-context lifecycle and Apple mixer-rate extensions.
//!
//! Used by `openal::functions` for `alc*` C functions and by `openal::mixer` to check whether a
//! context is current. Uses `openal` state, `sound::{start, output_rate}`, and `loader::symbols`.
//!
//! Main parts, in order: device/context statics, internal handle helpers, ALC C ABI entry
//! points, and context cleanup.

use std::sync::atomic::{AtomicI32, AtomicUsize, Ordering};
use std::sync::OnceLock;

use super::super::sound;
use super::{
    with, ALC_ALL_ATTRIBUTES, ALC_ATTRIBUTES_SIZE, ALC_DEFAULT_DEVICE_SPECIFIER, ALC_DEVICE_SPECIFIER, ALC_EXTENSIONS,
    ALC_FREQUENCY, ALC_INVALID_CONTEXT, ALC_INVALID_DEVICE, ALC_INVALID_ENUM, ALC_MAJOR_VERSION, ALC_MINOR_VERSION,
    AL_NO_ERROR,
};
use crate::loader::symbols::{leak, leak_cstr};

static DEVICE: OnceLock<usize> = OnceLock::new();
static CONTEXT: OnceLock<usize> = OnceLock::new();
static CURRENT: AtomicUsize = AtomicUsize::new(0);
static ALC_ERROR: AtomicI32 = AtomicI32::new(0);

pub(super) fn device() -> usize {
    *DEVICE.get_or_init(|| leak(0u64))
}

pub(super) fn has_current_context() -> bool {
    CURRENT.load(Ordering::Relaxed) != 0
}

pub(super) extern "C" fn alc_open_device(_name: *const libc::c_char) -> usize {
    crate::log!("OpenAL: device opened");
    device()
}

pub(super) extern "C" fn alc_close_device(device_handle: usize) -> u8 {
    if device_handle != device() {
        return 0;
    }
    forget_context();
    1
}

pub(super) extern "C" fn alc_create_context(device_handle: usize, _attributes: *const i32) -> usize {
    if device_handle != device() {
        ALC_ERROR.store(ALC_INVALID_DEVICE, Ordering::Relaxed);
        return 0;
    }
    *CONTEXT.get_or_init(|| leak(0u64))
}

pub(super) extern "C" fn alc_make_context_current(context: usize) -> u8 {
    CURRENT.store(context, Ordering::Relaxed);
    if context != 0 {
        sound::start();
    }
    1
}

pub(super) extern "C" fn alc_destroy_context(context: usize) {
    if context == 0 || CONTEXT.get() != Some(&context) {
        ALC_ERROR.store(ALC_INVALID_CONTEXT, Ordering::Relaxed);
        return;
    }
    if CURRENT.load(Ordering::Relaxed) == context {
        CURRENT.store(0, Ordering::Relaxed);
    }
    forget_context();
}

pub(super) extern "C" fn alc_nothing(_context: usize) {}

pub(super) extern "C" fn alc_get_current_context() -> usize {
    CURRENT.load(Ordering::Relaxed)
}

pub(super) extern "C" fn alc_get_contexts_device(context: usize) -> usize {
    if context == 0 {
        0
    } else {
        device()
    }
}

pub(super) extern "C" fn alc_get_error(_device: usize) -> i32 {
    ALC_ERROR.swap(0, Ordering::Relaxed)
}

pub(super) extern "C" fn alc_get_string(_device: usize, parameter: i32) -> usize {
    static NAME: OnceLock<usize> = OnceLock::new();
    static LIST: OnceLock<usize> = OnceLock::new();
    static EMPTY: OnceLock<usize> = OnceLock::new();
    match parameter {
        ALC_DEFAULT_DEVICE_SPECIFIER => *NAME.get_or_init(|| leak_cstr("Game Bridge")),
        // A list ends with two zero bytes.
        ALC_DEVICE_SPECIFIER => *LIST.get_or_init(|| leak_cstr("Game Bridge\0")),
        ALC_EXTENSIONS => *EMPTY.get_or_init(|| leak_cstr("")),
        _ => {
            ALC_ERROR.store(ALC_INVALID_ENUM, Ordering::Relaxed);
            0
        }
    }
}

pub(super) extern "C" fn alc_get_integerv(_device: usize, parameter: i32, size: i32, out: *mut i32) {
    if out.is_null() || size < 1 {
        return;
    }
    let value = match parameter {
        ALC_MAJOR_VERSION => 1,
        ALC_MINOR_VERSION => 1,
        ALC_FREQUENCY => sound::output_rate() as i32,
        ALC_ATTRIBUTES_SIZE => 1,
        ALC_ALL_ATTRIBUTES => 0,
        _ => {
            ALC_ERROR.store(ALC_INVALID_ENUM, Ordering::Relaxed);
            return;
        }
    };
    unsafe { *out = value };
}

pub(super) extern "C" fn alc_is_extension_present(_device: usize, _name: *const libc::c_char) -> u8 {
    0
}

/// Apple's `alcMacOSXMixerOutputRate`: the mixer follows the host output rate.
pub(super) extern "C" fn alc_mac_os_x_mixer_output_rate(_rate: f64) {}

pub(super) extern "C" fn alc_mac_os_x_get_mixer_output_rate() -> f64 {
    sound::output_rate() as f64
}

/// Clears active sources and buffers when destroying the context or closing the device.
fn forget_context() {
    with(|state| {
        state.sources.clear();
        state.buffers.clear();
        state.error = AL_NO_ERROR;
    });
}
