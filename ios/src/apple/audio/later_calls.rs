//! Later ways to make sound units and converters.
//!
//! Used by `crate::apple::register`, after the plain calls it hands over to. Uses `done_blocks`,
//! `crate::apple_system::mach` (blocks) and `crate::loader::symbols`.
//!
//! Main parts, in order: `register`, and making units and converters.

use crate::apple::shared::done_blocks;
use crate::apple_system::mach::BlockHeader;
use crate::loader::symbols::{self, Registry};

/// `kAudioUnitErr_InvalidParameter`.
const WRONG_PARAMETER: i32 = -10878;

pub fn register(registry: &mut Registry) {
    macro_rules! functions {
        ($($name:literal: $function:expr),* $(,)?) => { $(registry.function($name, $function as usize);)* };
    }
    functions!(
        "AudioComponentInstantiate": make_unit, "AudioConverterNewWithOptions": make_converter,
        "AudioConverterPrepare": prepare_converters,
    );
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
