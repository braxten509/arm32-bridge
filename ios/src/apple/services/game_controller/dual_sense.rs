//! `GCDualSenseAdaptiveTrigger`: a trigger that can push back, which the phone cannot make it do.
//!
//! Used by `super::register` and `super::gamepads` (the triggers of a `GCDualSenseGamepad`).
//!
//! Uses `super::INSTANCE_SIZE`, `crate::apple::shared::{object, properties, stubs}`, and
//! `crate::apple_objects::runtime`.
//!
//! Main parts, in order: `register` and the methods. The mode asked for is remembered and told
//! back; the trigger itself stays loose.

use super::elements::read_button_state;
use super::INSTANCE_SIZE;
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::{property_get, property_set};
use crate::apple::shared::stubs;
use crate::apple_objects::runtime::{Id, Sel};

pub(super) const ADAPTIVE_TRIGGER: &str = "GCDualSenseAdaptiveTrigger";
const KEY_MODE: &str = "gcTriggerMode";

const MODE_OFF: u64 = 0;
const MODE_FEEDBACK: u64 = 1;
const MODE_WEAPON: u64 = 2;
const MODE_VIBRATION: u64 = 3;
const MODE_SLOPE_FEEDBACK: u64 = 4;

/// Registers `GCDualSenseAdaptiveTrigger`.
pub(super) fn register() {
    let trigger = define_class(ADAPTIVE_TRIGGER, "GCControllerButtonInput", INSTANCE_SIZE);
    methods(
        trigger,
        &[
            ("mode", mode as usize),
            ("status", stubs::return_nil as usize),
            ("armPosition", arm_position as usize),
            ("setModeOff", set_off as usize),
            (
                "setModeFeedbackWithStartPosition:resistiveStrength:",
                set_feedback as usize,
            ),
            ("setModeFeedbackWithResistiveStrengths:", set_feedback as usize),
            (
                "setModeWeaponWithStartPosition:endPosition:resistiveStrength:",
                set_weapon as usize,
            ),
            (
                "setModeVibrationWithStartPosition:amplitude:frequency:",
                set_vibration as usize,
            ),
            ("setModeVibrationWithAmplitudes:frequency:", set_vibration as usize),
            (
                "setModeSlopeFeedbackWithStartPosition:endPosition:startStrength:endStrength:",
                set_slope as usize,
            ),
        ],
    );
}

extern "C" fn mode(this: Id, _: Sel) -> isize {
    property_get(this, KEY_MODE).unwrap_or(MODE_OFF) as isize
}

/// Where the trigger's arm is: as far as it is pulled.
extern "C" fn arm_position(this: Id, _: Sel) -> f32 {
    read_button_state(this).0
}

extern "C" fn set_off(this: Id, _: Sel) {
    property_set(this, KEY_MODE, MODE_OFF);
}

extern "C" fn set_feedback(this: Id, _: Sel) {
    property_set(this, KEY_MODE, MODE_FEEDBACK);
}

extern "C" fn set_weapon(this: Id, _: Sel) {
    property_set(this, KEY_MODE, MODE_WEAPON);
}

extern "C" fn set_vibration(this: Id, _: Sel) {
    property_set(this, KEY_MODE, MODE_VIBRATION);
}

extern "C" fn set_slope(this: Id, _: Sel) {
    property_set(this, KEY_MODE, MODE_SLOPE_FEEDBACK);
}
