//! CoreMIDI registration entry point delegating to `super::core_midi`.
//!
//! Used by `crate::apple::register` to expose all CoreMIDI C functions, virtual MIDI routing,
//! packet/event list builders, and Objective-C classes. Uses `super::core_midi` and
//! `crate::loader::symbols`.
//!
//! Main parts, in order: `register`.

use crate::loader::symbols::Registry;

/// Registers the full CoreMIDI C API, property constants, and Objective-C classes.
pub fn register(registry: &mut Registry) {
    super::core_midi::register(registry);
}
