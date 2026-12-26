//! OpenAL ALC device and context lifecycle, suspension, and Apple mixer-rate extensions.
//!
//! Used by `openal::functions` for `alc*` C functions and by `openal::mixer` to check whether a
//! context is current. Uses `openal` state, `sound::{start, output_rate}`, and `loader::symbols`.
//!
//! Main parts, in order: device/context statics, internal handle helpers, ALC C ABI entry
//! points, and context cleanup.

use std::sync::atomic::{AtomicI32, Ordering};
use std::sync::OnceLock;

use super::super::sound;
use super::{
    with_devices, Device, ALC_ALL_ATTRIBUTES, ALC_ATTRIBUTES_SIZE, ALC_DEFAULT_DEVICE_SPECIFIER, ALC_DEVICE_SPECIFIER,
    ALC_EXTENSIONS, ALC_FREQUENCY, ALC_INVALID_CONTEXT, ALC_INVALID_DEVICE, ALC_INVALID_ENUM, ALC_MAJOR_VERSION,
    ALC_MINOR_VERSION,
};
use crate::loader::symbols::{leak, leak_cstr};

static ALC_ERROR: AtomicI32 = AtomicI32::new(0);

pub(super) extern "C" fn alc_open_device(_name: *const libc::c_char) -> usize {
    let handle = leak(0u64);
    with_devices(|state| state.devices.insert(handle, Device::default()));
    handle
}

pub(super) extern "C" fn alc_close_device(device_handle: usize) -> u8 {
    with_devices(|state| {
        let Some(device) = state.devices.get(&device_handle) else {
            ALC_ERROR.store(ALC_INVALID_DEVICE, Ordering::Relaxed);
            return 0;
        };
        if !device.contexts.is_empty() {
            return 0;
        }
        u8::from(state.devices.remove(&device_handle).is_some())
    })
}

pub(super) extern "C" fn alc_create_context(device_handle: usize, _attributes: *const i32) -> usize {
    with_devices(|state| {
        let Some(device) = state.devices.get_mut(&device_handle) else {
            ALC_ERROR.store(ALC_INVALID_DEVICE, Ordering::Relaxed);
            return 0;
        };
        let handle = leak(0u64);
        device.contexts.insert(handle, Default::default());
        handle
    })
}

pub(super) extern "C" fn alc_make_context_current(context: usize) -> u8 {
    let made = with_devices(|state| {
        if context != 0
            && !state
                .devices
                .values()
                .any(|device| device.contexts.contains_key(&context))
        {
            ALC_ERROR.store(ALC_INVALID_CONTEXT, Ordering::Relaxed);
            return false;
        }
        state.current = context;
        true
    });
    if made && context != 0 {
        sound::start();
    }
    u8::from(made)
}

pub(super) extern "C" fn alc_destroy_context(context: usize) {
    with_devices(|state| {
        if state
            .devices
            .values_mut()
            .any(|device| device.contexts.remove(&context).is_some())
        {
            if state.current == context {
                state.current = 0;
            }
        } else {
            ALC_ERROR.store(ALC_INVALID_CONTEXT, Ordering::Relaxed);
        }
    });
}

fn set_suspended(context: usize, suspended: bool) {
    with_devices(|state| {
        if let Some(context) = state
            .devices
            .values_mut()
            .find_map(|device| device.contexts.get_mut(&context))
        {
            context.suspended = suspended;
        } else {
            ALC_ERROR.store(ALC_INVALID_CONTEXT, Ordering::Relaxed);
        }
    });
}

pub(super) extern "C" fn alc_process_context(context: usize) {
    set_suspended(context, false);
}

pub(super) extern "C" fn alc_suspend_context(context: usize) {
    set_suspended(context, true);
}

pub(super) extern "C" fn alc_get_current_context() -> usize {
    with_devices(|state| state.current)
}

pub(super) extern "C" fn alc_get_contexts_device(context: usize) -> usize {
    with_devices(|state| {
        state
            .devices
            .iter()
            .find(|(_, device)| device.contexts.contains_key(&context))
            .map_or(0, |(&handle, _)| handle)
    })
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
