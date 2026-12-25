//! `GCControllerDirectionPad`, `GCDeviceCursor`, and `GCControllerTouchpad` composite elements.
//!
//! Used by `super::{register, profiles, gamepads, devices, update_dpad}`. Maintains child axes,
//! directional buttons, touchpad surface state, and calls value and touch handlers outside locks.
//!
//! Uses `super::{elements, profiles, INSTANCE_SIZE}`, `crate::apple::shared::{handler_blocks,
//! object, properties}`, `crate::apple_objects::runtime`, and `crate::apple_system::mach`.
//!
//! Main parts, in order: storage keys and touch-state constants, `register`, internal constructors
//! and input helpers, and Objective-C direction-pad and touchpad methods.

use super::elements::{
    self, axis_range, button_range, configure_element, dispatch_or_inline, element_profile, element_set_value_handler,
    element_value_handler, fire_button_diff, invoke_axis_handler, make_axis, make_button, read_axis_value,
    set_axis_raw, store_button_state, HANDLER_VALUE, PRESS_THRESHOLD,
};
use super::{profiles, INSTANCE_SIZE};
use crate::apple::shared::handler_blocks;
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::{define_property, property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};
use crate::apple_system::mach::BlockHeader;

const KEY_X_AXIS: &str = "gcDpadXAxis";
const KEY_Y_AXIS: &str = "gcDpadYAxis";
const KEY_UP: &str = "gcDpadUp";
const KEY_DOWN: &str = "gcDpadDown";
const KEY_LEFT: &str = "gcDpadLeft";
const KEY_RIGHT: &str = "gcDpadRight";
const KEY_TOUCHPAD_BUTTON: &str = "gcTouchpadButton";
const KEY_TOUCHPAD_SURFACE: &str = "gcTouchpadSurface";
const KEY_TOUCH_STATE: &str = "gcTouchpadState";

const HANDLER_TOUCH_DOWN: &str = "gcTouchDownHandler";
const HANDLER_TOUCH_MOVED: &str = "gcTouchMovedHandler";
const HANDLER_TOUCH_UP: &str = "gcTouchUpHandler";

const TOUCH_STATE_UP: isize = 0;
const TOUCH_STATE_DOWN: isize = 1;
const TOUCH_STATE_MOVING: isize = 2;

/// Registers `GCControllerDirectionPad`, `GCDeviceCursor`, and `GCControllerTouchpad`.
pub(super) fn register() {
    let dpad = define_class("GCControllerDirectionPad", "GCControllerElement", INSTANCE_SIZE);
    methods(
        dpad,
        &[
            ("xAxis", dpad_x_axis as usize),
            ("yAxis", dpad_y_axis as usize),
            ("up", dpad_up as usize),
            ("down", dpad_down as usize),
            ("left", dpad_left as usize),
            ("right", dpad_right as usize),
            ("valueChangedHandler", element_value_handler as usize),
            ("setValueChangedHandler:", element_set_value_handler as usize),
            ("setValueForXAxis:yAxis:", dpad_set_value_xy as usize),
        ],
    );

    // A mouse's scroll wheel: a direction pad with its own class name.
    define_class("GCDeviceCursor", "GCControllerDirectionPad", INSTANCE_SIZE);

    let touchpad = define_class("GCControllerTouchpad", "GCControllerElement", INSTANCE_SIZE);
    methods(
        touchpad,
        &[
            ("init", touchpad_init as usize),
            ("button", touchpad_button as usize),
            ("touchSurface", touchpad_surface as usize),
            ("touchState", touchpad_touch_state as usize),
            ("reportsAbsoluteTouchSurfaceValues", touchpad_reports_absolute as usize),
            (
                "setReportsAbsoluteTouchSurfaceValues:",
                touchpad_set_reports_absolute as usize,
            ),
            ("touchDown", touchpad_down_handler as usize),
            ("setTouchDown:", touchpad_set_down_handler as usize),
            ("touchMoved", touchpad_moved_handler as usize),
            ("setTouchMoved:", touchpad_set_moved_handler as usize),
            ("touchUp", touchpad_up_handler as usize),
            ("setTouchUp:", touchpad_set_up_handler as usize),
            (
                "setValueForXAxis:yAxis:touchDown:buttonValue:",
                touchpad_set_values as usize,
            ),
        ],
    );
}

/// Allocates and initializes a `GCControllerDirectionPad` with child axes and directional buttons.
pub(super) fn make_dpad(profile: Id, name: &str, aliases: &[&str], analog: bool, symbol: &str) -> Id {
    make_dpad_of("GCControllerDirectionPad", profile, name, aliases, analog, symbol)
}

/// Like `make_dpad`, for a named direction pad class such as `GCDeviceCursor`.
pub(super) fn make_dpad_of(
    class_name: &str,
    profile: Id,
    name: &str,
    aliases: &[&str],
    analog: bool,
    symbol: &str,
) -> Id {
    let dpad = runtime::alloc_instance(runtime::class_named(class_name));
    let side = |name: &str| format!("{symbol}.{name}.fill");
    configure_element(dpad, profile, 0, name, aliases, analog, symbol);
    let x_name = format!("{name} X Axis");
    let y_name = format!("{name} Y Axis");
    let up_name = format!("{name} Up");
    let down_name = format!("{name} Down");
    let left_name = format!("{name} Left");
    let right_name = format!("{name} Right");
    let x_axis = make_axis(profile, dpad, &x_name, &[&x_name], "");
    let y_axis = make_axis(profile, dpad, &y_name, &[&y_name], "");
    let up = make_button(profile, dpad, &up_name, &[&up_name], analog, &side("up"));
    let down = make_button(profile, dpad, &down_name, &[&down_name], analog, &side("down"));
    let left = make_button(profile, dpad, &left_name, &[&left_name], analog, &side("left"));
    let right = make_button(profile, dpad, &right_name, &[&right_name], analog, &side("right"));
    property_set_object(dpad, KEY_X_AXIS, x_axis);
    property_set_object(dpad, KEY_Y_AXIS, y_axis);
    property_set_object(dpad, KEY_UP, up);
    property_set_object(dpad, KEY_DOWN, down);
    property_set_object(dpad, KEY_LEFT, left);
    property_set_object(dpad, KEY_RIGHT, right);
    dpad
}

/// Reads `(x, y)` from a direction pad's child axes.
pub(super) fn dpad_xy_values(dpad: Id) -> (f32, f32) {
    (
        read_axis_value(dpad_x_axis(dpad, 0)),
        read_axis_value(dpad_y_axis(dpad, 0)),
    )
}

/// Updates `dpad` axes, directional buttons, and fires child, dpad, and profile handlers cleanly.
pub(super) fn apply_dpad_input(dpad: Id, x: f32, y: f32, queue: Id) {
    let x_axis = dpad_x_axis(dpad, 0);
    let y_axis = dpad_y_axis(dpad, 0);
    let up = dpad_up(dpad, 0);
    let down = dpad_down(dpad, 0);
    let left = dpad_left(dpad, 0);
    let right = dpad_right(dpad, 0);
    let old_x = set_axis_raw(x_axis, x);
    let old_y = set_axis_raw(y_axis, y);
    let up_value = y.max(0.0);
    let down_value = (-y).max(0.0);
    let right_value = x.max(0.0);
    let left_value = (-x).max(0.0);
    let old_up = store_button_state(up, up_value);
    let old_down = store_button_state(down, down_value);
    let old_left = store_button_state(left, left_value);
    let old_right = store_button_state(right, right_value);
    let profile = element_profile(dpad);
    profiles::touch_timestamp(profile);
    let changed_x = (old_x - x).abs() > f32::EPSILON;
    let changed_y = (old_y - y).abs() > f32::EPSILON;
    let run = move || {
        if changed_x {
            invoke_axis_handler(x_axis, x);
        }
        if changed_y {
            invoke_axis_handler(y_axis, y);
        }
        fire_button_diff(up, old_up, up_value);
        fire_button_diff(down, old_down, down_value);
        fire_button_diff(left, old_left, left_value);
        fire_button_diff(right, old_right, right_value);
        if changed_x || changed_y {
            invoke_dpad_handler(dpad, x, y);
            profiles::notify_profile_element_changed(profile, dpad);
        }
    };
    dispatch_or_inline(queue, run);
}

fn invoke_dpad_handler(dpad: Id, x: f32, y: f32) {
    let block = handler_blocks::copy_for_call(dpad, HANDLER_VALUE);
    if block == 0 {
        return;
    }
    let header = block as *const BlockHeader;
    let invoke: extern "C" fn(usize, Id, f32, f32) = unsafe { std::mem::transmute((*header).invoke) };
    invoke(block, dpad, x, y);
    handler_blocks::release(block);
}

fn invoke_touchpad_handler(touchpad: Id, key: &'static str, x: f32, y: f32, button_value: f32, pressed: bool) {
    let block = handler_blocks::copy_for_call(touchpad, key);
    if block == 0 {
        return;
    }
    let header = block as *const BlockHeader;
    let invoke: extern "C" fn(usize, Id, f32, f32, f32, u8) = unsafe { std::mem::transmute((*header).invoke) };
    invoke(block, touchpad, x, y, button_value, u8::from(pressed));
    handler_blocks::release(block);
}

define_property!(
    touchpad_reports_absolute,
    touchpad_set_reports_absolute,
    "gcTouchpadAbsolute",
    bool,
    false
);

extern "C" fn dpad_x_axis(this: Id, _: Sel) -> Id {
    property_get(this, KEY_X_AXIS).unwrap_or(0) as Id
}

extern "C" fn dpad_y_axis(this: Id, _: Sel) -> Id {
    property_get(this, KEY_Y_AXIS).unwrap_or(0) as Id
}

extern "C" fn dpad_up(this: Id, _: Sel) -> Id {
    property_get(this, KEY_UP).unwrap_or(0) as Id
}

extern "C" fn dpad_down(this: Id, _: Sel) -> Id {
    property_get(this, KEY_DOWN).unwrap_or(0) as Id
}

extern "C" fn dpad_left(this: Id, _: Sel) -> Id {
    property_get(this, KEY_LEFT).unwrap_or(0) as Id
}

extern "C" fn dpad_right(this: Id, _: Sel) -> Id {
    property_get(this, KEY_RIGHT).unwrap_or(0) as Id
}

extern "C" fn dpad_set_value_xy(this: Id, _: Sel, x: f32, y: f32) {
    apply_dpad_input(this, axis_range(x), axis_range(y), elements::queue_of(this));
}

extern "C" fn touchpad_init(this: Id, _: Sel) -> Id {
    if property_get(this, KEY_TOUCHPAD_SURFACE).unwrap_or(0) == 0 {
        let symbol = "hand.point.up.left";
        configure_element(this, 0, 0, "Touchpad", &["Touchpad"], true, symbol);
        let surface = make_dpad(0, "Touchpad Surface", &["Touchpad Surface"], true, symbol);
        let button = make_button(0, this, "Touchpad Button", &["Touchpad Button"], false, symbol);
        property_set_object(this, KEY_TOUCHPAD_SURFACE, surface);
        property_set_object(this, KEY_TOUCHPAD_BUTTON, button);
    }
    this
}

extern "C" fn touchpad_button(this: Id, _: Sel) -> Id {
    property_get(this, KEY_TOUCHPAD_BUTTON).unwrap_or(0) as Id
}

extern "C" fn touchpad_surface(this: Id, _: Sel) -> Id {
    property_get(this, KEY_TOUCHPAD_SURFACE).unwrap_or(0) as Id
}

extern "C" fn touchpad_touch_state(this: Id, _: Sel) -> isize {
    property_get(this, KEY_TOUCH_STATE).map_or(TOUCH_STATE_UP, |value| value as isize)
}

extern "C" fn touchpad_down_handler(this: Id, _: Sel) -> usize {
    handler_blocks::get(this, HANDLER_TOUCH_DOWN)
}

extern "C" fn touchpad_set_down_handler(this: Id, _: Sel, block: usize) {
    handler_blocks::set(this, HANDLER_TOUCH_DOWN, block);
}

extern "C" fn touchpad_moved_handler(this: Id, _: Sel) -> usize {
    handler_blocks::get(this, HANDLER_TOUCH_MOVED)
}

extern "C" fn touchpad_set_moved_handler(this: Id, _: Sel, block: usize) {
    handler_blocks::set(this, HANDLER_TOUCH_MOVED, block);
}

extern "C" fn touchpad_up_handler(this: Id, _: Sel) -> usize {
    handler_blocks::get(this, HANDLER_TOUCH_UP)
}

extern "C" fn touchpad_set_up_handler(this: Id, _: Sel, block: usize) {
    handler_blocks::set(this, HANDLER_TOUCH_UP, block);
}

extern "C" fn touchpad_set_values(this: Id, _: Sel, x: f32, y: f32, touch_down: u8, button_value: f32) {
    let clamped_x = axis_range(x);
    let clamped_y = axis_range(y);
    let clamped_button = button_range(button_value);
    let pressed = clamped_button >= PRESS_THRESHOLD;
    let previous_state = touchpad_touch_state(this, 0);
    let next_state = if touch_down != 0 {
        if previous_state == TOUCH_STATE_UP {
            TOUCH_STATE_DOWN
        } else {
            TOUCH_STATE_MOVING
        }
    } else {
        TOUCH_STATE_UP
    };
    property_set(this, KEY_TOUCH_STATE, next_state as u64);
    let surface = touchpad_surface(this, 0);
    if surface != 0 {
        apply_dpad_input(surface, clamped_x, clamped_y, 0);
    }
    let button = touchpad_button(this, 0);
    if button != 0 {
        elements::apply_button_input(button, clamped_button, pressed, pressed, 0);
    }
    let handler_key = match (previous_state, next_state) {
        (TOUCH_STATE_UP, TOUCH_STATE_DOWN) => Some(HANDLER_TOUCH_DOWN),
        (_, TOUCH_STATE_MOVING) => Some(HANDLER_TOUCH_MOVED),
        (TOUCH_STATE_DOWN | TOUCH_STATE_MOVING, TOUCH_STATE_UP) => Some(HANDLER_TOUCH_UP),
        _ => None,
    };
    // Inline, after the surface and button handlers, like every other game-driven `setValue`.
    if let Some(key) = handler_key {
        invoke_touchpad_handler(this, key, clamped_x, clamped_y, clamped_button, pressed);
    }
}
