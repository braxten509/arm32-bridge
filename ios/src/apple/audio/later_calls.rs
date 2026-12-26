//! Later ways to make sound units and converters, and listeners to a unit's settings.
//!
//! Used by `crate::apple::register`, after the plain calls it hands over to. Uses `done_blocks`,
//! `crate::apple_system::mach` (blocks) and `crate::loader::symbols`.
//!
//! Main parts, in order: `register`, making units and converters, and listeners.

use crate::apple::shared::done_blocks;
use crate::apple_system::mach::BlockHeader;
use crate::loader::symbols::{self, leak, Registry};

/// `kAudioUnitErr_InvalidParameter`.
const WRONG_PARAMETER: i32 = -10878;

/// `AudioUnitParameter`: which setting of which unit.
#[repr(C)]
struct UnitParameter {
    unit: usize,
    number: u32,
    scope: u32,
    element: u32,
}

pub fn register(registry: &mut Registry) {
    macro_rules! functions {
        ($($name:literal: $function:expr),* $(,)?) => { $(registry.function($name, $function as usize);)* };
    }
    functions!(
        "AudioComponentInstantiate": make_unit, "AudioConverterNewWithOptions": make_converter,
        "AudioConverterPrepare": prepare_converters, "AUParameterSet": set_parameter,
        "AUListenerCreate": listener_sixth, "AUListenerCreateWithDispatchQueue": listener_first,
        "AUEventListenerCreate": listener_seventh, "AUEventListenerCreateWithDispatchQueue": listener_first,
        "AUListenerDispose": done, "AUListenerAddParameter": done, "AUListenerRemoveParameter": done,
        "AUParameterListenerNotify": done, "AUEventListenerAddEventType": done,
        "AUEventListenerRemoveEventType": done, "AUEventListenerNotify": done,
    );
}

extern "C" fn done() -> i32 {
    0
}

/// `AudioComponentInstantiate(component, options, block)`: the block gets the unit and a status before
/// this returns, as on an iPhone for units inside the program; a game may wait for it right after.
extern "C" fn make_unit(component: usize, _options: u32, block: usize) {
    let Some((make, _)) = symbols::lookup("AudioComponentInstanceNew") else {
        return;
    };
    let make: extern "C" fn(usize, *mut usize) -> i32 = unsafe { std::mem::transmute(make) };
    let mut unit = 0;
    let status = make(component, &mut unit);
    if block != 0 {
        let invoke = unsafe { (*(block as *const BlockHeader)).invoke };
        let invoke: extern "C" fn(usize, usize, i32) = unsafe { std::mem::transmute(invoke) };
        invoke(block, unit, status);
    }
}

extern "C" fn make_converter(source: usize, destination: usize, _options: u32, out: usize) -> i32 {
    let Some((make, _)) = symbols::lookup("AudioConverterNew") else {
        return WRONG_PARAMETER;
    };
    let make: extern "C" fn(usize, usize, usize) -> i32 = unsafe { std::mem::transmute(make) };
    make(source, destination, out)
}

/// Nothing needs getting ready here, so the block hears at once that all went well.
extern "C" fn prepare_converters(_flags: u32, _reserved: usize, block: usize) {
    done_blocks::tell_words(block, [0; 3], Vec::new());
}

/// Sets the unit itself. Listeners are not told: each belongs to a unit's own control panel, which no
/// phone game shows.
extern "C" fn set_parameter(
    _listener: usize,
    _sender: usize,
    parameter: *const UnitParameter,
    value: f32,
    frames: u32,
) -> i32 {
    let (Some(parameter), Some((set, _))) = (unsafe { parameter.as_ref() }, symbols::lookup("AudioUnitSetParameter"))
    else {
        return WRONG_PARAMETER;
    };
    let set: extern "C" fn(usize, u32, u32, u32, f32, u32) -> i32 = unsafe { std::mem::transmute(set) };
    set(
        parameter.unit,
        parameter.number,
        parameter.scope,
        parameter.element,
        value,
        frames,
    )
}

// ----- Listeners: only ever handed back to the calls here -----

unsafe fn make_listener(out: *mut usize) -> i32 {
    if !out.is_null() {
        *out = leak(0usize);
    }
    0
}

unsafe extern "C" fn listener_first(out: *mut usize) -> i32 {
    make_listener(out)
}

unsafe extern "C" fn listener_sixth(
    _function: usize,
    _context: usize,
    _run_loop: usize,
    _mode: usize,
    _interval: f32,
    out: *mut usize,
) -> i32 {
    make_listener(out)
}

unsafe extern "C" fn listener_seventh(
    _function: usize,
    _context: usize,
    _run_loop: usize,
    _mode: usize,
    _interval: f32,
    _steps: f32,
    out: *mut usize,
) -> i32 {
    make_listener(out)
}
