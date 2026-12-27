//! AudioToolbox Audio Unit v3 classes, CoreAudioKit UI classes, and missing C toolbox functions.
//!
//! Used by `crate::apple::register` to register `AUParameterNode`, `AUParameterGroup`,
//! `AUParameterTree`, `AUParameter`, `AUAudioUnitBus`, `AUAudioUnitBusArray`, `AUAudioUnitPreset`,
//! `AUAudioUnitV2Bridge`, `AUHeadTrackingBinauralRenderer`, `_AUMessageChannel`, all seven
//! CoreAudioKit classes, and all remaining AudioToolbox and CoreAudio C symbols.
//!
//! Uses `busses`, `core_audio_kit`, `parameter_values`, `parameters`, `toolbox_calls`,
//! `unit_extensions`, and `crate::loader::symbols`.
//!
//! Main parts, in order: submodules and `register`.

mod busses;
mod core_audio_kit;
mod older_unit_rendering;
mod parameter_values;
mod parameters;
mod toolbox_calls;
mod unit_extensions;
pub(crate) mod unit_parameters;
mod unit_presets;

use crate::loader::symbols::Registry;

pub(crate) use parameters::build_global_tree;
pub use parameters::{build_node_tree, NodeParameter};
pub(crate) use unit_extensions::{standalone_name_parts, standalone_tail_time, standalone_tree_entries};

/// Registers AudioToolbox v3 Audio Unit classes, CoreAudioKit classes, and missing C functions.
pub fn register(registry: &mut Registry) {
    older_unit_rendering::register();
    parameters::register();
    parameter_values::register(registry);
    busses::register();
    unit_extensions::register();
    unit_presets::register();
    core_audio_kit::register();
    toolbox_calls::register(registry);
}
