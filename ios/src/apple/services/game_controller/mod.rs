//! Apple `GameController` framework: controllers, gamepads, keyboards, mice, and input dispatch.
//!
//! Used by `crate::apple::register` and host/Android controller bridges via `connect_controller`,
//! `disconnect_controller`, `update_button`, `update_axis`, and `update_dpad`.
//!
//! Uses `crate::apple::core_data::{collections, foundation, run_loop, string}`,
//! `crate::apple::services::extras`, `crate::apple::shared::{counted, handler_blocks, object,
//! properties}`, `crate::apple_objects::runtime`, `crate::apple_system::mach`, and
//! `crate::loader::symbols`.
//!
//! Main parts, in order: submodule declarations, notification and input-identifier constants,
//! `register`, public host input entry points, and queue dispatch helpers.

mod devices;
mod direction_pads;
mod dual_sense;
mod elements;
mod gamepads;
mod keyboard_mouse;
mod live_element_methods;
mod live_elements;
mod live_input;
mod missing_methods;
pub mod phone_input;
mod profiles;
mod scripted;
mod small_classes;
mod virtual_controller;

use crate::apple::core_data::run_loop::{self, Work};
use crate::apple::core_data::string;
use crate::apple_objects::runtime::Id;
use crate::apple_system::mach;
use crate::loader::symbols::{self, leak, Registry};

pub use devices::{connect_controller, disconnect_controller, NewController};

pub(super) const INSTANCE_SIZE: usize = 8;
pub(super) const UNSET_PLAYER_INDEX: isize = -1;
pub(super) const BATTERY_STATE_FULL: isize = 2;
pub(super) const FULL_BATTERY_LEVEL: f32 = 1.0;

pub(super) const CATEGORY_DUAL_SENSE: &str = "DualSense";
pub(super) const CATEGORY_DUAL_SHOCK: &str = "DualShock 4";
pub(super) const CATEGORY_MFI: &str = "MFi";
/// The one drawn on the screen.
pub(super) const CATEGORY_TOUCH: &str = "Touch Controller";
pub(super) const CATEGORY_XBOX: &str = "Xbox One";

pub(super) const CONTROLLER_DID_CONNECT: &str = "GCControllerDidConnectNotification";
pub(super) const CONTROLLER_DID_DISCONNECT: &str = "GCControllerDidDisconnectNotification";
pub(super) const CONTROLLER_DID_BECOME_CURRENT: &str = "GCControllerDidBecomeCurrentNotification";
pub(super) const CONTROLLER_DID_STOP_CURRENT: &str = "GCControllerDidStopBeingCurrentNotification";

const SELF_NAMED_NOTIFICATIONS: &[&str] = &[
    CONTROLLER_DID_CONNECT,
    CONTROLLER_DID_DISCONNECT,
    CONTROLLER_DID_BECOME_CURRENT,
    CONTROLLER_DID_STOP_CURRENT,
    "GCKeyboardDidConnectNotification",
    "GCKeyboardDidDisconnectNotification",
    "GCMouseDidConnectNotification",
    "GCMouseDidDisconnectNotification",
    "GCMouseDidBecomeCurrentNotification",
    "GCMouseDidStopBeingCurrentNotification",
    "GCControllerUserCustomizationsDidChangeNotification",
];

const MAPPED_CONSTANTS: &[(&str, &str)] = &[
    ("GCProductCategoryDualSense", CATEGORY_DUAL_SENSE),
    ("GCProductCategoryDualShock4", CATEGORY_DUAL_SHOCK),
    ("GCProductCategoryMFi", CATEGORY_MFI),
    ("GCProductCategoryXboxOne", CATEGORY_XBOX),
    ("GCProductCategoryHID", "HID"),
    ("GCProductCategoryArcadeStick", "Arcade Stick"),
    ("GCProductCategorySiriRemote1stGen", "Siri Remote (1st Generation)"),
    ("GCProductCategorySiriRemote2ndGen", "Siri Remote (2nd Generation)"),
    ("GCProductCategoryControlCenterRemote", "Control Center Remote"),
    (
        "GCProductCategoryUniversalElectronicsRemote",
        "Universal Electronics Remote",
    ),
    ("GCProductCategoryCoalescedRemote", "Coalesced Remote"),
    ("GCProductCategoryMouse", "Mouse"),
    ("GCProductCategoryKeyboard", "Keyboard"),
    ("GCInputLeftPaddle", "Left Paddle"),
    ("GCInputRightPaddle", "Right Paddle"),
    ("GCInputPedalAccelerator", "Accelerator Pedal"),
    ("GCInputPedalBrake", "Brake Pedal"),
    ("GCInputPedalClutch", "Clutch Pedal"),
    ("GCInputShifter", "Shifter"),
    ("GCInputSteeringWheel", "Steering Wheel"),
    ("GCInputLeftBumper", "Left Bumper"),
    ("GCInputRightBumper", "Right Bumper"),
    ("GCInputDirectionalDpad", "Direction Pad"),
    ("GCInputDirectionalCardinalDpad", "Cardinal Direction Pad"),
    ("GCInputDirectionalCenterButton", "Button Center"),
    ("GCInputDirectionalTouchSurfaceButton", "Button A"),
    ("GCInputMicroGamepadDpad", "Direction Pad"),
    ("GCInputMicroGamepadButtonA", "Button A"),
    ("GCInputMicroGamepadButtonX", "Button X"),
    ("GCInputMicroGamepadButtonMenu", "Button Menu"),
    ("GCInputButtonA", "Button A"),
    ("GCInputButtonB", "Button B"),
    ("GCInputButtonX", "Button X"),
    ("GCInputButtonY", "Button Y"),
    ("GCInputDirectionPad", "Direction Pad"),
    ("GCInputLeftThumbstick", "Left Thumbstick"),
    ("GCInputRightThumbstick", "Right Thumbstick"),
    ("GCInputLeftShoulder", "Left Shoulder"),
    ("GCInputRightShoulder", "Right Shoulder"),
    ("GCInputLeftTrigger", "Left Trigger"),
    ("GCInputRightTrigger", "Right Trigger"),
    ("GCInputLeftThumbstickButton", "Left Thumbstick Button"),
    ("GCInputRightThumbstickButton", "Right Thumbstick Button"),
    ("GCInputButtonMenu", "Button Menu"),
    ("GCInputButtonOptions", "Button Options"),
    ("GCInputButtonHome", "Button Home"),
    ("GCInputButtonShare", "Button Share"),
    ("GCInputDualShockTouchpadOne", "Touchpad 1"),
    ("GCInputDualShockTouchpadTwo", "Touchpad 2"),
    ("GCInputDualShockTouchpadButton", "Touchpad Button"),
    ("GCInputXboxPaddleOne", "Paddle 1"),
    ("GCInputXboxPaddleTwo", "Paddle 2"),
    ("GCInputXboxPaddleThree", "Paddle 3"),
    ("GCInputXboxPaddleFour", "Paddle 4"),
    ("GCHapticsLocalityDefault", "Default"),
    ("GCHapticsLocalityAll", "All"),
    ("GCHapticsLocalityHandles", "Handles"),
    ("GCHapticsLocalityLeftHandle", "Left Handle"),
    ("GCHapticsLocalityRightHandle", "Right Handle"),
    ("GCHapticsLocalityTriggers", "Triggers"),
    ("GCHapticsLocalityLeftTrigger", "Left Trigger"),
    ("GCHapticsLocalityRightTrigger", "Right Trigger"),
];

/// Registers all `GameController` constants, protocols, and Objective-C classes.
pub fn register(registry: &mut Registry) {
    for name in SELF_NAMED_NOTIFICATIONS {
        registry.data(name, leak(string::make(name)));
    }
    for &(symbol_name, value) in MAPPED_CONSTANTS {
        registry.data(symbol_name, leak(string::make(value)));
    }
    elements::register();
    direction_pads::register();
    dual_sense::register();
    profiles::register();
    gamepads::register();
    live_input::register();
    small_classes::register();
    let device_protocol = devices::register();
    keyboard_mouse::register(device_protocol);
    virtual_controller::register();
    missing_methods::register(registry, device_protocol);
    scripted::arm();
}

/// Updates a named button on `controller` and dispatches matching input handlers on its queue.
///
/// `input_name` may be either an Apple `GCInput*` string (such as `"Button A"`) or a property
/// name (such as `"buttonA"`).
pub fn update_button(controller: Id, input_name: &str, value: f32, pressed: bool) {
    if controller == 0 {
        return;
    }
    devices::became_used(controller);
    let clamped = elements::button_range(value);
    let touched = pressed || clamped > 0.0;
    let queue = devices::controller_handler_queue(controller);
    let profile_list = devices::controller_profiles(controller);
    let is_menu = matches!(input_name, "Button Menu" | "buttonMenu");
    // The pause handler fires once for each press, not for every report while the button is held.
    let was_pressed = is_menu
        && profile_list
            .iter()
            .any(|&profile| elements::read_button_state(profiles::lookup_element(profile, input_name)).1);
    for profile in profile_list {
        let button = profiles::lookup_element(profile, input_name);
        if button != 0 {
            elements::apply_button_input(button, clamped, pressed, touched, queue);
        }
    }
    live_input::notify_button(controller, input_name, clamped, pressed, touched, queue);
    if is_menu && pressed && !was_pressed {
        devices::dispatch_paused_handler(controller, queue);
    }
}

/// Updates a named axis on `controller` and dispatches matching input handlers on its queue.
pub fn update_axis(controller: Id, input_name: &str, value: f32) {
    if controller == 0 {
        return;
    }
    devices::became_used(controller);
    let clamped = elements::axis_range(value);
    let queue = devices::controller_handler_queue(controller);
    for profile in devices::controller_profiles(controller) {
        let axis = profiles::lookup_element(profile, input_name);
        if axis != 0 {
            elements::apply_axis_input(axis, clamped, queue);
        }
    }
    live_input::notify_axis(controller, input_name, clamped, queue);
}

/// Updates a named direction pad or thumbstick on `controller` and dispatches its handlers.
pub fn update_dpad(controller: Id, input_name: &str, x: f32, y: f32) {
    if controller == 0 {
        return;
    }
    devices::became_used(controller);
    let clamped_x = elements::axis_range(x);
    let clamped_y = elements::axis_range(y);
    let queue = devices::controller_handler_queue(controller);
    for profile in devices::controller_profiles(controller) {
        let dpad = profiles::lookup_element(profile, input_name);
        if dpad != 0 {
            direction_pads::apply_dpad_input(dpad, clamped_x, clamped_y, queue);
        }
    }
    live_input::notify_dpad(controller, input_name, clamped_x, clamped_y, queue);
}

/// Returns the `_dispatch_main_q` handle registered by `apple_system::mach`, or `0` if unavailable.
pub(super) fn main_queue_handle() -> Id {
    symbols::with(|table| table.get("_dispatch_main_q").map_or(0, |(address, _)| address))
}

/// Dispatches `work` onto `queue`, falling back to the main run loop when `queue` is `0`.
pub(in crate::apple::services) fn dispatch_on_queue(queue: Id, work: Box<dyn FnOnce() + Send>) {
    let target = if queue == 0 { main_queue_handle() } else { queue };
    if target == 0 {
        run_loop::post(Work::Native(work));
        return;
    }
    let context = Box::into_raw(Box::new(work)) as usize;
    let block = mach::function_block(context, run_boxed_work as usize);
    mach::send_copied(target, block);
}

extern "C" fn run_boxed_work(context: usize) {
    let work = unsafe { Box::from_raw(context as *mut Box<dyn FnOnce() + Send>) };
    work();
}
