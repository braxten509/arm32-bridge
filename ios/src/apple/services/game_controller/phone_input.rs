//! Real game controllers of the phone: joining, leaving, and every press and stick move.
//!
//! Used by `crate::loader::android_controllers`, which hears of them from Android on the
//! screen's thread; everything reaches the game on its main thread, in order.
//!
//! Uses `super::{connect_controller, disconnect_controller, update_button, update_dpad}` and
//! `crate::apple::core_data::run_loop`.
//!
//! Main parts, in order: `ControllerState` and the button list, joining and leaving, moves, and
//! what kind of controller Apple would call it.

use std::sync::{Mutex, MutexGuard};

use super::{connect_controller, disconnect_controller, update_button, update_dpad, NewController};
use crate::apple::core_data::run_loop::{self, Work};
use crate::apple_objects::runtime::Id;

/// The buttons a controller's state counts, in the order of its bits (`IosControllers.kt`'s order).
const BUTTONS: [&str; 11] = [
    "Button A",
    "Button B",
    "Button X",
    "Button Y",
    "Left Shoulder",
    "Right Shoulder",
    "Left Thumbstick Button",
    "Right Thumbstick Button",
    "Button Menu",
    "Button Options",
    "Button Home",
];

const SONY: i32 = 0x054c;
const MICROSOFT: i32 = 0x045e;
const NINTENDO: i32 = 0x057e;
const DUAL_SHOCK: [i32; 3] = [0x05c4, 0x09cc, 0x0ba0];
const DUAL_SENSE: [i32; 2] = [0x0ce6, 0x0df2];
const SWITCH_PRO: i32 = 0x2009;
/// The most states kept for a game that is busy; past it only the last counts.
const MOST_WAITING: usize = 64;

/// Everything held and moved on a controller at one moment.
///
/// Sticks and the direction pad go from -1 to 1 with up and right positive, triggers from 0 to 1.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ControllerState {
    pub left_stick: (f32, f32),
    pub right_stick: (f32, f32),
    pub direction_pad: (f32, f32),
    pub left_trigger: f32,
    pub right_trigger: f32,
    /// A bit for each of `BUTTONS`.
    pub buttons: u32,
}

impl ControllerState {
    /// Everything that is pressed or not: the buttons, the direction pad and the triggers.
    fn held(&self) -> (u32, (f32, f32), bool, bool) {
        let triggers = (self.left_trigger > 0.0, self.right_trigger > 0.0);
        (self.buttons, self.direction_pad, triggers.0, triggers.1)
    }
}

struct Joined {
    device: i32,
    controller: Id,
    /// What the game was last told.
    told: ControllerState,
    waiting: Vec<ControllerState>,
}

static JOINED: Mutex<Vec<Joined>> = Mutex::new(Vec::new());

fn joined() -> MutexGuard<'static, Vec<Joined>> {
    JOINED.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// A controller called `name` is there, under the phone's number `device`.
pub fn controller_joined(device: i32, name: String, vendor: i32, product: i32, vibrates: bool) {
    run_loop::post(Work::Native(Box::new(move || {
        if joined().iter().any(|joined| joined.device == device) {
            return;
        }
        let controller = connect_controller(&NewController {
            vendor_name: &name,
            product_category: category_of(vendor, product),
            felt_device: vibrates.then_some(device),
        });
        joined().push(Joined {
            device,
            controller,
            told: ControllerState::default(),
            waiting: Vec::new(),
        });
    })));
}

/// The controller with the phone's number `device` is gone: all it held is let go first.
pub fn controller_left(device: i32) {
    controller_moved(device, ControllerState::default());
    run_loop::post(Work::Native(Box::new(move || {
        let left = {
            let mut joined = joined();
            let Some(place) = joined.iter().position(|joined| joined.device == device) else {
                return;
            };
            joined.remove(place)
        };
        disconnect_controller(left.controller);
    })));
}

/// The controller with the phone's number `device` now stands at `state`.
pub fn controller_moved(device: i32, state: ControllerState) {
    let asleep = {
        let mut joined = joined();
        let Some(entry) = joined.iter_mut().find(|joined| joined.device == device) else {
            return;
        };
        let asleep = entry.waiting.is_empty();
        // A quick press and release both count; stick moves between them need only the last.
        let replaces = entry.waiting.last().is_some_and(|last| last.held() == state.held());
        if replaces || entry.waiting.len() >= MOST_WAITING {
            entry.waiting.pop();
        }
        entry.waiting.push(state);
        asleep
    };
    if asleep {
        run_loop::post(Work::Native(Box::new(move || tell(device))));
    }
}

/// Releases every held button, trigger, direction pad, and stick on all joined controllers.
#[cfg(target_os = "android")]
pub fn release_all() {
    let devices: Vec<i32> = joined().iter().map(|entry| entry.device).collect();
    for device in devices {
        controller_moved(device, ControllerState::default());
    }
}

/// Passes on every waiting state of `device`, only what changed in each.
fn tell(device: i32) {
    let (controller, mut told, states) = {
        let mut joined = joined();
        let Some(entry) = joined.iter_mut().find(|joined| joined.device == device) else {
            return;
        };
        let states = std::mem::take(&mut entry.waiting);
        let told = entry.told;
        if let Some(&last) = states.last() {
            entry.told = last;
        }
        (entry.controller, told, states)
    };
    for state in states {
        for (bit, name) in BUTTONS.iter().enumerate() {
            let held = state.buttons >> bit & 1;
            if held != told.buttons >> bit & 1 {
                update_button(controller, name, held as f32, held != 0);
            }
        }
        for (name, now, before) in [
            ("Left Trigger", state.left_trigger, told.left_trigger),
            ("Right Trigger", state.right_trigger, told.right_trigger),
        ] {
            if now != before {
                update_button(controller, name, now, now > 0.0);
            }
        }
        for (name, now, before) in [
            ("Direction Pad", state.direction_pad, told.direction_pad),
            ("Left Thumbstick", state.left_stick, told.left_stick),
            ("Right Thumbstick", state.right_stick, told.right_stick),
        ] {
            if now != before {
                update_dpad(controller, name, now.0, now.1);
            }
        }
        told = state;
    }
}

/// Apple's name for the kind of controller with these USB numbers.
fn category_of(vendor: i32, product: i32) -> &'static str {
    match vendor {
        SONY if DUAL_SHOCK.contains(&product) => super::CATEGORY_DUAL_SHOCK,
        SONY if DUAL_SENSE.contains(&product) => super::CATEGORY_DUAL_SENSE,
        MICROSOFT => super::CATEGORY_XBOX,
        NINTENDO if product == SWITCH_PRO => "Switch Pro Controller",
        _ => super::CATEGORY_MFI,
    }
}
