//! A made-up controller for tests on the PC, moved by the text in `IOS_CONTROLLER`.
//!
//! Used by `super::register`. Uses `super::phone_input`, `crate::apple::core_data::run_loop` and
//! `crate::apple::services::haptics::output`.
//!
//! Main parts, in order: the text's steps, `arm` (plans them), and one step.
//!
//! Example: `1 join; 2 buttons=1; 2.1 buttons=0; 3 left=0.5,-1; 4 trigger=0.7,0; 9 leave`. The
//! numbers are seconds after the start; what the game makes felt goes to the log.

use std::sync::Arc;

use super::phone_input::{self, ControllerState};
use crate::apple::core_data::run_loop;
use crate::apple::services::haptics::output;

const DEVICE: i32 = 7;
/// An Xbox controller's numbers.
const VENDOR: i32 = 0x045e;
const PRODUCT: i32 = 0x0b13;

/// Plans every step of `IOS_CONTROLLER`, when it is set.
pub(super) fn arm() {
    let Ok(text) = std::env::var("IOS_CONTROLLER") else {
        return;
    };
    output::set_haptic_sink(Some(Arc::new(|feeling| crate::log!("felt: {feeling:?}"))), true);
    let mut state = ControllerState::default();
    for step in text.split(';').map(str::trim) {
        let Some((moment, action)) = step.split_once(' ') else {
            continue;
        };
        apply(&mut state, action);
        let (action, now) = (action.to_string(), state);
        let moment = moment.parse().unwrap_or(0.0);
        run_loop::post_after(moment, Box::new(move || run(&action, now)));
    }
}

fn apply(state: &mut ControllerState, action: &str) {
    let Some((part, values)) = action.split_once('=') else {
        return;
    };
    let mut numbers = values.split(',').map(|value| value.trim().parse().unwrap_or(0.0));
    let pair = (numbers.next().unwrap_or(0.0), numbers.next().unwrap_or(0.0));
    match part {
        "left" => state.left_stick = pair,
        "right" => state.right_stick = pair,
        "pad" => state.direction_pad = pair,
        "trigger" => (state.left_trigger, state.right_trigger) = pair,
        "buttons" => state.buttons = pair.0 as u32,
        _ => crate::log!("IOS_CONTROLLER: unknown step {action}"),
    }
}

fn run(action: &str, state: ControllerState) {
    match action {
        "join" => phone_input::controller_joined(DEVICE, "Xbox Wireless Controller".into(), VENDOR, PRODUCT, true),
        "leave" => phone_input::controller_left(DEVICE),
        _ => phone_input::controller_moved(DEVICE, state),
    }
}
