//! Objective-C method handlers and state tables for `GCControllerLiveInput` elements.
//!
//! Used by `super::live_elements` to store live button, axis, two-axis, and switch states and
//! expose the Objective-C getters, handler blocks, and state updaters for each input object.
//!
//! Uses `crate::apple::core_data::string::Range`, `crate::apple::services::extras`,
//! `crate::apple::shared::{handler_blocks, properties}`, `crate::apple_objects::runtime`, and
//! `crate::apple_system::mach`.
//!
//! Main parts, in order: storage keys and state structs, global state tables, state copy and
//! update helpers, block invocation helpers, and Objective-C method entry points.

use std::collections::HashMap;
use std::sync::Mutex;

use crate::apple::core_data::string::Range;
use crate::apple::services::extras;
use crate::apple::shared::handler_blocks;
use crate::apple::shared::properties::property_get;
use crate::apple_objects::runtime::{Id, Sel};
use crate::apple_system::mach::BlockHeader;

pub(super) const KEY_ALIASES: &str = "gcLiveAliases";
pub(super) const KEY_LOCALIZED_NAME: &str = "gcLiveLocalizedName";
pub(super) const KEY_SYMBOLS_NAME: &str = "gcLiveSfSymbolsName";
pub(super) const KEY_ANALOG: &str = "gcLiveAnalog";
pub(super) const KEY_DIRECTION: &str = "gcLiveSourceDirection";
pub(super) const KEY_SOURCES: &str = "gcLiveSources";
pub(super) const KEY_OWNER_ELEMENT: &str = "gcLiveOwnerElement";

pub(super) const KEY_PRESSED_INPUT: &str = "gcLivePressedInput";
pub(super) const KEY_TOUCHED_INPUT: &str = "gcLiveTouchedInput";
pub(super) const KEY_ABSOLUTE_INPUT: &str = "gcLiveAbsoluteInput";
pub(super) const KEY_RELATIVE_INPUT: &str = "gcLiveRelativeInput";
pub(super) const KEY_POSITION_INPUT: &str = "gcLivePositionInput";
pub(super) const KEY_XY_AXES: &str = "gcLiveXyAxes";
pub(super) const KEY_X_AXIS: &str = "gcLiveXAxis";
pub(super) const KEY_Y_AXIS: &str = "gcLiveYAxis";
pub(super) const KEY_UP: &str = "gcLiveUp";
pub(super) const KEY_DOWN: &str = "gcLiveDown";
pub(super) const KEY_LEFT: &str = "gcLiveLeft";
pub(super) const KEY_RIGHT: &str = "gcLiveRight";

const HANDLER_VALUE: &str = "gcLiveValueHandler";
const HANDLER_PRESSED: &str = "gcLivePressedHandler";
const HANDLER_TOUCHED: &str = "gcLiveTouchedHandler";
const HANDLER_DELTA: &str = "gcLiveDeltaHandler";
const HANDLER_POSITION: &str = "gcLivePositionHandler";

const PRESS_THRESHOLD: f32 = 0.001;

/// C-ABI `GCPoint2` structure returned by `GCAxis2DInput -value`.
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub(super) struct Point2 {
    pub x: f32,
    pub y: f32,
}

#[derive(Clone, Copy, Default)]
pub(super) struct LiveButtonState {
    pub value: f32,
    pub pressed: bool,
    pub touched: bool,
    pub value_time: f64,
    pub pressed_time: f64,
    pub touched_time: f64,
}

#[derive(Clone, Copy, Default)]
pub(super) struct LiveAxisState {
    pub value: f32,
    pub delta: f32,
    pub value_time: f64,
    pub delta_time: f64,
}

#[derive(Clone, Copy, Default)]
pub(super) struct LiveTwoAxisState {
    pub x: f32,
    pub y: f32,
    pub value_time: f64,
}

#[derive(Clone, Copy)]
pub(super) struct LiveSwitchState {
    pub position: isize,
    pub range: Range,
    pub sequential: bool,
    pub can_wrap: bool,
    pub position_time: f64,
}

impl Default for LiveSwitchState {
    fn default() -> Self {
        Self {
            position: 0,
            range: Range { location: 0, length: 0 },
            sequential: false,
            can_wrap: false,
            position_time: 0.0,
        }
    }
}

static BUTTON_STATES: Mutex<Option<HashMap<Id, LiveButtonState>>> = Mutex::new(None);
static AXIS_STATES: Mutex<Option<HashMap<Id, LiveAxisState>>> = Mutex::new(None);
static TWO_AXIS_STATES: Mutex<Option<HashMap<Id, LiveTwoAxisState>>> = Mutex::new(None);
static SWITCH_STATES: Mutex<Option<HashMap<Id, LiveSwitchState>>> = Mutex::new(None);

pub(super) fn copy_button_input_state(source: Id, target: Id) {
    let state = read_button_input(source);
    BUTTON_STATES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_or_insert_with(HashMap::new)
        .insert(target, state);
}

pub(super) fn copy_axis_input_state(source: Id, target: Id) {
    let state = read_axis_input(source);
    AXIS_STATES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_or_insert_with(HashMap::new)
        .insert(target, state);
}

pub(super) fn copy_two_axis_input_state(source: Id, target: Id) {
    let state = read_two_axis_input(source);
    TWO_AXIS_STATES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_or_insert_with(HashMap::new)
        .insert(target, state);
}

/// Applies a live button update and returns a closure that invokes changed input handlers.
pub(super) fn update_live_button(
    element: Id,
    value: f32,
    pressed: bool,
    touched: bool,
    timestamp: f64,
) -> Option<Box<dyn FnOnce() + Send>> {
    let input = element_pressed_input(element, 0);
    if input == 0 {
        return None;
    }
    let flags = update_button_input_state(input, value, pressed, touched, timestamp);
    if !flags.0 && !flags.1 && !flags.2 {
        return None;
    }
    Some(Box::new(move || {
        fire_button_input_handlers(element, input, value, pressed, touched, flags);
    }))
}

/// Applies a live axis update and returns a closure that invokes changed input handlers.
pub(super) fn update_live_axis(element: Id, value: f32, timestamp: f64) -> Option<Box<dyn FnOnce() + Send>> {
    let input = element_absolute_input(element, 0);
    if input == 0 {
        return None;
    }
    if !update_axis_input_state(input, value, timestamp) {
        return None;
    }
    Some(Box::new(move || {
        invoke_float_handler(input, HANDLER_VALUE, element, value);
    }))
}

/// Applies a live direction-pad update and returns a closure invoking all changed sub-input handlers.
pub(super) fn update_live_dpad(element: Id, x: f32, y: f32, timestamp: f64) -> Option<Box<dyn FnOnce() + Send>> {
    let xy_axes = element_xy_axes(element, 0);
    let x_axis = element_x_axis(element, 0);
    let y_axis = element_y_axis(element, 0);
    let sides = [
        (element_up(element, 0), y.max(0.0)),
        (element_down(element, 0), (-y).max(0.0)),
        (element_left(element, 0), (-x).max(0.0)),
        (element_right(element, 0), x.max(0.0)),
    ];

    let xy_changed = {
        let mut table = TWO_AXIS_STATES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let map = table.get_or_insert_with(HashMap::new);
        let mut state = map.get(&xy_axes).copied().unwrap_or_default();
        let changed = (state.x - x).abs() > f32::EPSILON || (state.y - y).abs() > f32::EPSILON;
        if changed {
            state.x = x;
            state.y = y;
            state.value_time = timestamp;
            map.insert(xy_axes, state);
        }
        changed
    };
    let x_changed = update_axis_input_state(x_axis, x, timestamp);
    let y_changed = update_axis_input_state(y_axis, y, timestamp);
    let side_updates: Vec<(Id, f32, bool, (bool, bool, bool))> = sides
        .into_iter()
        .map(|(side_input, level)| {
            let pressed = level >= PRESS_THRESHOLD;
            let flags = update_button_input_state(side_input, level, pressed, pressed, timestamp);
            (side_input, level, pressed, flags)
        })
        .collect();

    if !xy_changed && !x_changed && !y_changed {
        return None;
    }
    Some(Box::new(move || {
        if xy_changed {
            invoke_point2_handler(xy_axes, element, Point2 { x, y });
        }
        if x_changed {
            invoke_float_handler(x_axis, HANDLER_VALUE, element, x);
        }
        if y_changed {
            invoke_float_handler(y_axis, HANDLER_VALUE, element, y);
        }
        for (side_input, level, pressed, flags) in side_updates {
            fire_button_input_handlers(element, side_input, level, pressed, pressed, flags);
        }
    }))
}

fn update_button_input_state(
    input: Id,
    value: f32,
    pressed: bool,
    touched: bool,
    timestamp: f64,
) -> (bool, bool, bool) {
    let mut table = BUTTON_STATES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let map = table.get_or_insert_with(HashMap::new);
    let mut state = map.get(&input).copied().unwrap_or_default();
    let value_changed = (state.value - value).abs() > f32::EPSILON;
    let pressed_changed = state.pressed != pressed;
    let touched_changed = state.touched != touched;
    if value_changed {
        state.value = value;
        state.value_time = timestamp;
    }
    if pressed_changed {
        state.pressed = pressed;
        state.pressed_time = timestamp;
    }
    if touched_changed {
        state.touched = touched;
        state.touched_time = timestamp;
    }
    map.insert(input, state);
    (value_changed, pressed_changed, touched_changed)
}

fn update_axis_input_state(input: Id, value: f32, timestamp: f64) -> bool {
    let mut table = AXIS_STATES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let map = table.get_or_insert_with(HashMap::new);
    let mut state = map.get(&input).copied().unwrap_or_default();
    let changed = (state.value - value).abs() > f32::EPSILON;
    if changed {
        state.delta = value - state.value;
        state.value = value;
        state.value_time = timestamp;
        state.delta_time = timestamp;
        map.insert(input, state);
    }
    changed
}

fn fire_button_input_handlers(
    element: Id,
    input: Id,
    value: f32,
    pressed: bool,
    touched: bool,
    flags: (bool, bool, bool),
) {
    if flags.0 {
        invoke_float_handler(input, HANDLER_VALUE, element, value);
    }
    if flags.1 {
        invoke_bool_handler(input, HANDLER_PRESSED, element, pressed);
    }
    if flags.2 {
        invoke_bool_handler(input, HANDLER_TOUCHED, element, touched);
    }
}

fn invoke_float_handler(input: Id, key: &'static str, element: Id, value: f32) {
    let block = handler_blocks::copy_for_call(input, key);
    if block == 0 {
        return;
    }
    let header = block as *const BlockHeader;
    let invoke: extern "C" fn(usize, Id, Id, f32) = unsafe { std::mem::transmute((*header).invoke) };
    invoke(block, element, input, value);
    handler_blocks::release(block);
}

fn invoke_bool_handler(input: Id, key: &'static str, element: Id, flag: bool) {
    let block = handler_blocks::copy_for_call(input, key);
    if block == 0 {
        return;
    }
    let header = block as *const BlockHeader;
    let invoke: extern "C" fn(usize, Id, Id, u8) = unsafe { std::mem::transmute((*header).invoke) };
    invoke(block, element, input, u8::from(flag));
    handler_blocks::release(block);
}

fn invoke_point2_handler(input: Id, element: Id, value: Point2) {
    let block = handler_blocks::copy_for_call(input, HANDLER_VALUE);
    if block == 0 {
        return;
    }
    let header = block as *const BlockHeader;
    let invoke: extern "C" fn(usize, Id, Id, Point2) = unsafe { std::mem::transmute((*header).invoke) };
    invoke(block, element, input, value);
    handler_blocks::release(block);
}

fn read_button_input(input: Id) -> LiveButtonState {
    BUTTON_STATES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|map| map.get(&input).copied())
        .unwrap_or_default()
}

fn read_axis_input(input: Id) -> LiveAxisState {
    AXIS_STATES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|map| map.get(&input).copied())
        .unwrap_or_default()
}

fn read_two_axis_input(input: Id) -> LiveTwoAxisState {
    TWO_AXIS_STATES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|map| map.get(&input).copied())
        .unwrap_or_default()
}

fn read_switch_input(input: Id) -> LiveSwitchState {
    SWITCH_STATES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|map| map.get(&input).copied())
        .unwrap_or_default()
}

pub(super) extern "C" fn element_aliases(this: Id, _: Sel) -> Id {
    let stored = property_get(this, KEY_ALIASES).unwrap_or(0) as Id;
    if stored != 0 {
        stored
    } else {
        extras::set_autoreleased(&[])
    }
}

pub(super) extern "C" fn element_localized_name(this: Id, _: Sel) -> Id {
    property_get(this, KEY_LOCALIZED_NAME).unwrap_or(0) as Id
}

pub(super) extern "C" fn element_sf_symbols_name(this: Id, _: Sel) -> Id {
    property_get(this, KEY_SYMBOLS_NAME).unwrap_or(0) as Id
}

pub(super) extern "C" fn source_direction(this: Id, _: Sel) -> usize {
    property_get(this, KEY_DIRECTION).unwrap_or(0) as usize
}

pub(super) extern "C" fn input_is_analog(this: Id, _: Sel) -> bool {
    property_get(this, KEY_ANALOG).is_some_and(|value| value != 0)
}

pub(super) extern "C" fn return_false(_this: Id, _: Sel) -> bool {
    false
}

pub(super) extern "C" fn zero_time(_this: Id, _: Sel) -> f64 {
    0.0
}

pub(super) extern "C" fn input_sources(this: Id, _: Sel) -> Id {
    let stored = property_get(this, KEY_SOURCES).unwrap_or(0) as Id;
    if stored != 0 {
        stored
    } else {
        extras::set_autoreleased(&[])
    }
}

pub(super) extern "C" fn button_input_value(this: Id, _: Sel) -> f32 {
    read_button_input(this).value
}

pub(super) extern "C" fn button_input_pressed(this: Id, _: Sel) -> bool {
    read_button_input(this).pressed
}

pub(super) extern "C" fn button_input_touched(this: Id, _: Sel) -> bool {
    read_button_input(this).touched
}

pub(super) extern "C" fn button_input_value_time(this: Id, _: Sel) -> f64 {
    read_button_input(this).value_time
}

pub(super) extern "C" fn button_input_pressed_time(this: Id, _: Sel) -> f64 {
    read_button_input(this).pressed_time
}

pub(super) extern "C" fn button_input_touched_time(this: Id, _: Sel) -> f64 {
    read_button_input(this).touched_time
}

pub(super) extern "C" fn axis_input_value(this: Id, _: Sel) -> f32 {
    read_axis_input(this).value
}

pub(super) extern "C" fn axis_input_delta(this: Id, _: Sel) -> f32 {
    read_axis_input(this).delta
}

pub(super) extern "C" fn axis_input_value_time(this: Id, _: Sel) -> f64 {
    read_axis_input(this).value_time
}

pub(super) extern "C" fn axis_input_delta_time(this: Id, _: Sel) -> f64 {
    read_axis_input(this).delta_time
}

pub(super) extern "C" fn two_axis_input_value(this: Id, _: Sel) -> Point2 {
    let state = read_two_axis_input(this);
    Point2 { x: state.x, y: state.y }
}

pub(super) extern "C" fn two_axis_input_time(this: Id, _: Sel) -> f64 {
    read_two_axis_input(this).value_time
}

pub(super) extern "C" fn switch_input_position(this: Id, _: Sel) -> isize {
    read_switch_input(this).position
}

pub(super) extern "C" fn switch_input_range(this: Id, _: Sel) -> Range {
    read_switch_input(this).range
}

pub(super) extern "C" fn switch_input_sequential(this: Id, _: Sel) -> bool {
    read_switch_input(this).sequential
}

pub(super) extern "C" fn switch_input_can_wrap(this: Id, _: Sel) -> bool {
    read_switch_input(this).can_wrap
}

pub(super) extern "C" fn switch_input_time(this: Id, _: Sel) -> f64 {
    read_switch_input(this).position_time
}

pub(super) extern "C" fn get_value_handler(this: Id, _: Sel) -> usize {
    handler_blocks::get(this, HANDLER_VALUE)
}

pub(super) extern "C" fn set_value_handler(this: Id, _: Sel, block: usize) {
    handler_blocks::set(this, HANDLER_VALUE, block);
}

pub(super) extern "C" fn get_pressed_handler(this: Id, _: Sel) -> usize {
    handler_blocks::get(this, HANDLER_PRESSED)
}

pub(super) extern "C" fn set_pressed_handler(this: Id, _: Sel, block: usize) {
    handler_blocks::set(this, HANDLER_PRESSED, block);
}

pub(super) extern "C" fn get_touched_handler(this: Id, _: Sel) -> usize {
    handler_blocks::get(this, HANDLER_TOUCHED)
}

pub(super) extern "C" fn set_touched_handler(this: Id, _: Sel, block: usize) {
    handler_blocks::set(this, HANDLER_TOUCHED, block);
}

pub(super) extern "C" fn get_delta_handler(this: Id, _: Sel) -> usize {
    handler_blocks::get(this, HANDLER_DELTA)
}

pub(super) extern "C" fn set_delta_handler(this: Id, _: Sel, block: usize) {
    handler_blocks::set(this, HANDLER_DELTA, block);
}

pub(super) extern "C" fn get_position_handler(this: Id, _: Sel) -> usize {
    handler_blocks::get(this, HANDLER_POSITION)
}

pub(super) extern "C" fn set_position_handler(this: Id, _: Sel, block: usize) {
    handler_blocks::set(this, HANDLER_POSITION, block);
}

pub(super) extern "C" fn element_pressed_input(this: Id, _: Sel) -> Id {
    property_get(this, KEY_PRESSED_INPUT).unwrap_or(0) as Id
}

pub(super) extern "C" fn element_touched_input(this: Id, _: Sel) -> Id {
    property_get(this, KEY_TOUCHED_INPUT).unwrap_or(0) as Id
}

pub(super) extern "C" fn element_absolute_input(this: Id, _: Sel) -> Id {
    property_get(this, KEY_ABSOLUTE_INPUT).unwrap_or(0) as Id
}

pub(super) extern "C" fn element_relative_input(this: Id, _: Sel) -> Id {
    property_get(this, KEY_RELATIVE_INPUT).unwrap_or(0) as Id
}

pub(super) extern "C" fn element_position_input(this: Id, _: Sel) -> Id {
    property_get(this, KEY_POSITION_INPUT).unwrap_or(0) as Id
}

pub(super) extern "C" fn element_xy_axes(this: Id, _: Sel) -> Id {
    property_get(this, KEY_XY_AXES).unwrap_or(0) as Id
}

pub(super) extern "C" fn element_x_axis(this: Id, _: Sel) -> Id {
    property_get(this, KEY_X_AXIS).unwrap_or(0) as Id
}

pub(super) extern "C" fn element_y_axis(this: Id, _: Sel) -> Id {
    property_get(this, KEY_Y_AXIS).unwrap_or(0) as Id
}

pub(super) extern "C" fn element_up(this: Id, _: Sel) -> Id {
    property_get(this, KEY_UP).unwrap_or(0) as Id
}

pub(super) extern "C" fn element_down(this: Id, _: Sel) -> Id {
    property_get(this, KEY_DOWN).unwrap_or(0) as Id
}

pub(super) extern "C" fn element_left(this: Id, _: Sel) -> Id {
    property_get(this, KEY_LEFT).unwrap_or(0) as Id
}

pub(super) extern "C" fn element_right(this: Id, _: Sel) -> Id {
    property_get(this, KEY_RIGHT).unwrap_or(0) as Id
}
