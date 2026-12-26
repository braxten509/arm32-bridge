//! The controller kinds games ask for: extended, DualShock, DualSense, Xbox, basic and micro.
//!
//! Used by `super::{register, devices}` to build the standard controller profiles.
//!
//! Uses `super::{direction_pads, dual_sense, elements, profiles, INSTANCE_SIZE}`,
//! `crate::apple::shared::{object, properties, stubs}`, and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: slot property keys, `register`, internal gamepad constructors,
//! profile builders, and Objective-C gamepad methods.

use super::profiles::{
    profile_capture, profile_device, profile_device_method, profile_set_state, profile_set_value_handler,
    profile_value_handler, register_profile_element, set_profile_device, ElementKind,
};
use super::{
    devices, direction_pads, dual_sense, elements, CATEGORY_DUAL_SENSE, CATEGORY_DUAL_SHOCK, CATEGORY_XBOX,
    INSTANCE_SIZE,
};
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::{define_property, property_get, property_set_object};
use crate::apple::shared::stubs;
use crate::apple_objects::runtime::{self, Id, Sel};

const KEY_DPAD: &str = "gcSlotDpad";
const KEY_BUTTON_SOUTH: &str = "gcSlotButtonA";
const KEY_BUTTON_EAST: &str = "gcSlotButtonB";
const KEY_BUTTON_WEST: &str = "gcSlotButtonX";
const KEY_BUTTON_NORTH: &str = "gcSlotButtonY";
const KEY_BUTTON_MENU: &str = "gcSlotButtonMenu";
const KEY_BUTTON_OPTIONS: &str = "gcSlotButtonOptions";
const KEY_BUTTON_HOME: &str = "gcSlotButtonHome";
const KEY_LEFT_STICK: &str = "gcSlotLeftThumbstick";
const KEY_RIGHT_STICK: &str = "gcSlotRightThumbstick";
const KEY_LEFT_SHOULDER: &str = "gcSlotLeftShoulder";
const KEY_RIGHT_SHOULDER: &str = "gcSlotRightShoulder";
const KEY_LEFT_TRIGGER: &str = "gcSlotLeftTrigger";
const KEY_RIGHT_TRIGGER: &str = "gcSlotRightTrigger";
const KEY_LEFT_STICK_BUTTON: &str = "gcSlotLeftThumbstickButton";
const KEY_RIGHT_STICK_BUTTON: &str = "gcSlotRightThumbstickButton";
const KEY_TOUCHPAD_BUTTON: &str = "gcSlotTouchpadButton";
const KEY_TOUCHPAD_PRIMARY: &str = "gcSlotTouchpadPrimary";
const KEY_TOUCHPAD_SECONDARY: &str = "gcSlotTouchpadSecondary";
const KEY_PADDLE_ONE: &str = "gcSlotPaddle1";
const KEY_PADDLE_TWO: &str = "gcSlotPaddle2";
const KEY_PADDLE_THREE: &str = "gcSlotPaddle3";
const KEY_PADDLE_FOUR: &str = "gcSlotPaddle4";

/// Registers every `GCPhysicalInputProfile` gamepad subclass.
pub(super) fn register() {
    let extended = define_class("GCExtendedGamepad", "GCPhysicalInputProfile", INSTANCE_SIZE);
    methods(
        extended,
        &[
            ("init", extended_init as usize),
            ("controller", profile_device_method as usize),
            ("valueChangedHandler", profile_value_handler as usize),
            ("setValueChangedHandler:", profile_set_value_handler as usize),
            ("dpad", slot_dpad as usize),
            ("buttonA", slot_button_south as usize),
            ("buttonB", slot_button_east as usize),
            ("buttonX", slot_button_west as usize),
            ("buttonY", slot_button_north as usize),
            ("buttonMenu", slot_button_menu as usize),
            ("buttonOptions", slot_button_options as usize),
            ("buttonHome", slot_button_home as usize),
            ("leftThumbstick", slot_left_stick as usize),
            ("rightThumbstick", slot_right_stick as usize),
            ("leftShoulder", slot_left_shoulder as usize),
            ("rightShoulder", slot_right_shoulder as usize),
            ("leftTrigger", slot_left_trigger as usize),
            ("rightTrigger", slot_right_trigger as usize),
            ("leftThumbstickButton", slot_left_stick_button as usize),
            ("rightThumbstickButton", slot_right_stick_button as usize),
            ("setStateFromExtendedGamepad:", profile_set_state as usize),
            ("saveSnapshot", profile_capture as usize),
        ],
    );

    let legacy = define_class("GCGamepad", "GCPhysicalInputProfile", INSTANCE_SIZE);
    methods(
        legacy,
        &[
            ("init", legacy_init as usize),
            ("controller", profile_device_method as usize),
            ("valueChangedHandler", profile_value_handler as usize),
            ("setValueChangedHandler:", profile_set_value_handler as usize),
            ("dpad", slot_dpad as usize),
            ("buttonA", slot_button_south as usize),
            ("buttonB", slot_button_east as usize),
            ("buttonX", slot_button_west as usize),
            ("buttonY", slot_button_north as usize),
            ("leftShoulder", slot_left_shoulder as usize),
            ("rightShoulder", slot_right_shoulder as usize),
            ("saveSnapshot", profile_capture as usize),
        ],
    );

    let micro = define_class("GCMicroGamepad", "GCPhysicalInputProfile", INSTANCE_SIZE);
    methods(
        micro,
        &[
            ("init", micro_init as usize),
            ("controller", profile_device_method as usize),
            ("valueChangedHandler", profile_value_handler as usize),
            ("setValueChangedHandler:", profile_set_value_handler as usize),
            ("dpad", slot_dpad as usize),
            ("buttonA", slot_button_south as usize),
            ("buttonX", slot_button_west as usize),
            ("buttonMenu", slot_button_menu as usize),
            ("reportsAbsoluteDpadValues", micro_reports_absolute as usize),
            ("setReportsAbsoluteDpadValues:", micro_set_reports_absolute as usize),
            ("allowsRotation", micro_allows_rotation as usize),
            ("setAllowsRotation:", micro_set_allows_rotation as usize),
            ("saveSnapshot", profile_capture as usize),
            ("setStateFromMicroGamepad:", profile_set_state as usize),
        ],
    );

    let dualshock = define_class("GCDualShockGamepad", "GCExtendedGamepad", INSTANCE_SIZE);
    methods(
        dualshock,
        &[
            ("init", dualshock_init as usize),
            ("touchpadButton", slot_touchpad_button as usize),
            ("touchpadPrimary", slot_touchpad_primary as usize),
            ("touchpadSecondary", slot_touchpad_secondary as usize),
        ],
    );

    let dual_sense = define_class("GCDualSenseGamepad", "GCExtendedGamepad", INSTANCE_SIZE);
    methods(
        dual_sense,
        &[
            ("init", dualshock_init as usize),
            ("touchpadButton", slot_touchpad_button as usize),
            ("touchpadPrimary", slot_touchpad_primary as usize),
            ("touchpadSecondary", slot_touchpad_secondary as usize),
        ],
    );

    let xbox = define_class("GCXboxGamepad", "GCExtendedGamepad", INSTANCE_SIZE);
    methods(
        xbox,
        &[
            ("init", xbox_init as usize),
            ("paddleButton1", slot_paddle_one as usize),
            ("paddleButton2", slot_paddle_two as usize),
            ("paddleButton3", slot_paddle_three as usize),
            ("paddleButton4", slot_paddle_four as usize),
            // Nil, as Apple allows for a controller without a share button.
            ("buttonShare", stubs::return_nil as usize),
        ],
    );
}

/// Creates the gamepad of `controller`: Apple's own class for its kind, all of them
/// `GCExtendedGamepad`s.
pub(super) fn create_extended_gamepad(controller: Id, product_category: &str) -> Id {
    let class_name = match product_category {
        CATEGORY_DUAL_SENSE => "GCDualSenseGamepad",
        CATEGORY_DUAL_SHOCK => "GCDualShockGamepad",
        CATEGORY_XBOX => "GCXboxGamepad",
        _ => "GCExtendedGamepad",
    };
    let gamepad = runtime::alloc_instance(runtime::class_named(class_name));
    set_profile_device(gamepad, controller);
    runtime::send(gamepad, "init", &[])
}

/// Creates a legacy `GCGamepad` attached to `controller`.
pub(super) fn create_legacy_gamepad(controller: Id) -> Id {
    let gamepad = runtime::alloc_instance(runtime::class_named("GCGamepad"));
    set_profile_device(gamepad, controller);
    populate_legacy_gamepad(gamepad);
    gamepad
}

/// Creates a `GCMicroGamepad` attached to `controller`.
pub(super) fn create_micro_gamepad(controller: Id) -> Id {
    let gamepad = runtime::alloc_instance(runtime::class_named("GCMicroGamepad"));
    set_profile_device(gamepad, controller);
    populate_micro_gamepad(gamepad);
    gamepad
}

fn populate_extended_gamepad(gamepad: Id) {
    if property_get(gamepad, KEY_BUTTON_SOUTH).unwrap_or(0) != 0 {
        return;
    }
    add_dpad(gamepad, KEY_DPAD, "Direction Pad", &["dpad"], false, "dpad");
    add_dpad(
        gamepad,
        KEY_LEFT_STICK,
        "Left Thumbstick",
        &["leftThumbstick"],
        true,
        "l.joystick",
    );
    add_dpad(
        gamepad,
        KEY_RIGHT_STICK,
        "Right Thumbstick",
        &["rightThumbstick"],
        true,
        "r.joystick",
    );
    add_button(gamepad, KEY_BUTTON_SOUTH, "Button A", &["buttonA"], false, "a.circle");
    add_button(gamepad, KEY_BUTTON_EAST, "Button B", &["buttonB"], false, "b.circle");
    add_button(gamepad, KEY_BUTTON_WEST, "Button X", &["buttonX"], false, "x.circle");
    add_button(gamepad, KEY_BUTTON_NORTH, "Button Y", &["buttonY"], false, "y.circle");
    add_button(
        gamepad,
        KEY_BUTTON_MENU,
        "Button Menu",
        &["buttonMenu"],
        false,
        "line.horizontal.3.circle",
    );
    add_button(
        gamepad,
        KEY_LEFT_SHOULDER,
        "Left Shoulder",
        &["leftShoulder"],
        false,
        "l1.rectangle.roundedbottom",
    );
    add_button(
        gamepad,
        KEY_RIGHT_SHOULDER,
        "Right Shoulder",
        &["rightShoulder"],
        false,
        "r1.rectangle.roundedbottom",
    );
    add_button(
        gamepad,
        KEY_LEFT_TRIGGER,
        "Left Trigger",
        &["leftTrigger"],
        true,
        "l2.rectangle.roundedtop",
    );
    add_button(
        gamepad,
        KEY_RIGHT_TRIGGER,
        "Right Trigger",
        &["rightTrigger"],
        true,
        "r2.rectangle.roundedtop",
    );
    if devices::is_drawn_on_screen(profile_device(gamepad)) {
        return;
    }
    add_button(
        gamepad,
        KEY_BUTTON_OPTIONS,
        "Button Options",
        &["buttonOptions"],
        false,
        "ellipsis.circle",
    );
    add_button(
        gamepad,
        KEY_BUTTON_HOME,
        "Button Home",
        &["buttonHome"],
        false,
        "house.circle",
    );
    add_button(
        gamepad,
        KEY_LEFT_STICK_BUTTON,
        "Left Thumbstick Button",
        &["leftThumbstickButton"],
        false,
        "l.joystick.down",
    );
    add_button(
        gamepad,
        KEY_RIGHT_STICK_BUTTON,
        "Right Thumbstick Button",
        &["rightThumbstickButton"],
        false,
        "r.joystick.press.down",
    );
}

fn populate_legacy_gamepad(gamepad: Id) {
    if property_get(gamepad, KEY_BUTTON_SOUTH).unwrap_or(0) != 0 {
        return;
    }
    add_dpad(gamepad, KEY_DPAD, "Direction Pad", &["dpad"], false, "dpad");
    add_button(gamepad, KEY_BUTTON_SOUTH, "Button A", &["buttonA"], false, "a.circle");
    add_button(gamepad, KEY_BUTTON_EAST, "Button B", &["buttonB"], false, "b.circle");
    add_button(gamepad, KEY_BUTTON_WEST, "Button X", &["buttonX"], false, "x.circle");
    add_button(gamepad, KEY_BUTTON_NORTH, "Button Y", &["buttonY"], false, "y.circle");
    add_button(
        gamepad,
        KEY_LEFT_SHOULDER,
        "Left Shoulder",
        &["leftShoulder"],
        false,
        "l1.rectangle.roundedbottom",
    );
    add_button(
        gamepad,
        KEY_RIGHT_SHOULDER,
        "Right Shoulder",
        &["rightShoulder"],
        false,
        "r1.rectangle.roundedbottom",
    );
}

fn populate_micro_gamepad(gamepad: Id) {
    if property_get(gamepad, KEY_BUTTON_SOUTH).unwrap_or(0) != 0 {
        return;
    }
    add_dpad(gamepad, KEY_DPAD, "Direction Pad", &["dpad"], true, "dpad");
    add_button(gamepad, KEY_BUTTON_SOUTH, "Button A", &["buttonA"], false, "a.circle");
    add_button(gamepad, KEY_BUTTON_WEST, "Button X", &["buttonX"], false, "x.circle");
    add_button(
        gamepad,
        KEY_BUTTON_MENU,
        "Button Menu",
        &["buttonMenu"],
        false,
        "line.horizontal.3.circle",
    );
}

/// A `GCDualSenseGamepad`, whose only analog buttons are its two triggers.
fn is_dual_sense(profile: Id) -> bool {
    let class = runtime::class_named("GCDualSenseGamepad");
    class != 0 && runtime::send(profile, "isKindOfClass:", &[class]) & 1 != 0
}

fn add_button(profile: Id, slot: &'static str, name: &str, aliases: &[&str], analog: bool, symbol: &str) {
    let class_name = if analog && is_dual_sense(profile) {
        dual_sense::ADAPTIVE_TRIGGER
    } else {
        "GCControllerButtonInput"
    };
    let button = elements::make_button_of(class_name, profile, 0, name, &[name], analog, symbol);
    property_set_object(profile, slot, button);
    register_profile_element(profile, name, aliases, button, ElementKind::Button);
}

fn add_dpad(profile: Id, slot: &'static str, name: &str, aliases: &[&str], analog: bool, symbol: &str) {
    let dpad = direction_pads::make_dpad(profile, name, &[name], analog, symbol);
    property_set_object(profile, slot, dpad);
    register_profile_element(profile, name, aliases, dpad, ElementKind::DirectionPad);
}

define_property!(
    micro_reports_absolute,
    micro_set_reports_absolute,
    "gcMicroReportsAbsolute",
    bool,
    false
);
define_property!(
    micro_allows_rotation,
    micro_set_allows_rotation,
    "gcMicroAllowsRotation",
    bool,
    false
);

extern "C" fn extended_init(this: Id, _: Sel) -> Id {
    populate_extended_gamepad(this);
    this
}

extern "C" fn legacy_init(this: Id, _: Sel) -> Id {
    populate_legacy_gamepad(this);
    this
}

extern "C" fn micro_init(this: Id, _: Sel) -> Id {
    populate_micro_gamepad(this);
    this
}

extern "C" fn dualshock_init(this: Id, _: Sel) -> Id {
    populate_extended_gamepad(this);
    if property_get(this, KEY_TOUCHPAD_BUTTON).unwrap_or(0) != 0 {
        return this;
    }
    add_button(
        this,
        KEY_TOUCHPAD_BUTTON,
        "Touchpad Button",
        &["touchpadButton"],
        false,
        "rectangle.and.hand.point.up.left",
    );
    // Apple types both DualShock touch surfaces as direction pads.
    add_dpad(
        this,
        KEY_TOUCHPAD_PRIMARY,
        "Touchpad 1",
        &["touchpadPrimary"],
        true,
        "hand.point.up.left",
    );
    add_dpad(
        this,
        KEY_TOUCHPAD_SECONDARY,
        "Touchpad 2",
        &["touchpadSecondary"],
        true,
        "hand.point.up.left",
    );
    this
}

extern "C" fn xbox_init(this: Id, _: Sel) -> Id {
    populate_extended_gamepad(this);
    if property_get(this, KEY_PADDLE_ONE).unwrap_or(0) != 0 {
        return this;
    }
    add_button(
        this,
        KEY_PADDLE_ONE,
        "Paddle 1",
        &["paddleButton1"],
        false,
        "p1.button.horizontal",
    );
    add_button(
        this,
        KEY_PADDLE_TWO,
        "Paddle 2",
        &["paddleButton2"],
        false,
        "p2.button.horizontal",
    );
    add_button(
        this,
        KEY_PADDLE_THREE,
        "Paddle 3",
        &["paddleButton3"],
        false,
        "p3.button.horizontal",
    );
    add_button(
        this,
        KEY_PADDLE_FOUR,
        "Paddle 4",
        &["paddleButton4"],
        false,
        "p4.button.horizontal",
    );
    this
}

extern "C" fn slot_dpad(this: Id, _: Sel) -> Id {
    property_get(this, KEY_DPAD).unwrap_or(0) as Id
}

extern "C" fn slot_button_south(this: Id, _: Sel) -> Id {
    property_get(this, KEY_BUTTON_SOUTH).unwrap_or(0) as Id
}

extern "C" fn slot_button_east(this: Id, _: Sel) -> Id {
    property_get(this, KEY_BUTTON_EAST).unwrap_or(0) as Id
}

extern "C" fn slot_button_west(this: Id, _: Sel) -> Id {
    property_get(this, KEY_BUTTON_WEST).unwrap_or(0) as Id
}

extern "C" fn slot_button_north(this: Id, _: Sel) -> Id {
    property_get(this, KEY_BUTTON_NORTH).unwrap_or(0) as Id
}

extern "C" fn slot_button_menu(this: Id, _: Sel) -> Id {
    property_get(this, KEY_BUTTON_MENU).unwrap_or(0) as Id
}

extern "C" fn slot_button_options(this: Id, _: Sel) -> Id {
    property_get(this, KEY_BUTTON_OPTIONS).unwrap_or(0) as Id
}

extern "C" fn slot_button_home(this: Id, _: Sel) -> Id {
    property_get(this, KEY_BUTTON_HOME).unwrap_or(0) as Id
}

extern "C" fn slot_left_stick(this: Id, _: Sel) -> Id {
    property_get(this, KEY_LEFT_STICK).unwrap_or(0) as Id
}

extern "C" fn slot_right_stick(this: Id, _: Sel) -> Id {
    property_get(this, KEY_RIGHT_STICK).unwrap_or(0) as Id
}

extern "C" fn slot_left_shoulder(this: Id, _: Sel) -> Id {
    property_get(this, KEY_LEFT_SHOULDER).unwrap_or(0) as Id
}

extern "C" fn slot_right_shoulder(this: Id, _: Sel) -> Id {
    property_get(this, KEY_RIGHT_SHOULDER).unwrap_or(0) as Id
}

extern "C" fn slot_left_trigger(this: Id, _: Sel) -> Id {
    property_get(this, KEY_LEFT_TRIGGER).unwrap_or(0) as Id
}

extern "C" fn slot_right_trigger(this: Id, _: Sel) -> Id {
    property_get(this, KEY_RIGHT_TRIGGER).unwrap_or(0) as Id
}

extern "C" fn slot_left_stick_button(this: Id, _: Sel) -> Id {
    property_get(this, KEY_LEFT_STICK_BUTTON).unwrap_or(0) as Id
}

extern "C" fn slot_right_stick_button(this: Id, _: Sel) -> Id {
    property_get(this, KEY_RIGHT_STICK_BUTTON).unwrap_or(0) as Id
}

extern "C" fn slot_touchpad_button(this: Id, _: Sel) -> Id {
    property_get(this, KEY_TOUCHPAD_BUTTON).unwrap_or(0) as Id
}

extern "C" fn slot_touchpad_primary(this: Id, _: Sel) -> Id {
    property_get(this, KEY_TOUCHPAD_PRIMARY).unwrap_or(0) as Id
}

extern "C" fn slot_touchpad_secondary(this: Id, _: Sel) -> Id {
    property_get(this, KEY_TOUCHPAD_SECONDARY).unwrap_or(0) as Id
}

extern "C" fn slot_paddle_one(this: Id, _: Sel) -> Id {
    property_get(this, KEY_PADDLE_ONE).unwrap_or(0) as Id
}

extern "C" fn slot_paddle_two(this: Id, _: Sel) -> Id {
    property_get(this, KEY_PADDLE_TWO).unwrap_or(0) as Id
}

extern "C" fn slot_paddle_three(this: Id, _: Sel) -> Id {
    property_get(this, KEY_PADDLE_THREE).unwrap_or(0) as Id
}

extern "C" fn slot_paddle_four(this: Id, _: Sel) -> Id {
    property_get(this, KEY_PADDLE_FOUR).unwrap_or(0) as Id
}
