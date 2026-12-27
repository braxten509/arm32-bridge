//! `GCControllerElement`, `GCControllerButtonInput`, and `GCControllerAxisInput`.
//!
//! Used by `super::{register, direction_pads, gamepads, devices}` and host input helpers. Stores
//! button/axis values, metadata, aliases, and block handlers while invoking callbacks outside locks.
//!
//! Uses `super::{devices, dispatch_on_queue, profiles, INSTANCE_SIZE}`, `crate::apple::core_data::string`,
//! `crate::apple::services::extras`, `crate::apple::shared::{handler_blocks, object, properties}`,
//! `crate::apple_objects::runtime`, and `crate::apple_system::mach`.
//!
//! Main parts, in order: property keys and `ButtonState`, `register`, internal constructors and
//! input-application helpers, and Objective-C element, button, and axis methods.

use std::collections::HashMap;
use std::sync::Mutex;

use super::{devices, dispatch_on_queue, profiles, INSTANCE_SIZE};
use crate::apple::core_data::string;
use crate::apple::services::extras;
use crate::apple::shared::handler_blocks;
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::{
    define_property, property_get, property_set, property_set_held, property_set_new, property_set_object,
};
use crate::apple_objects::runtime::{self, Id, Sel};
use crate::apple_system::mach::BlockHeader;

const KEY_COLLECTION: &str = "gcElementCollection";
const KEY_PROFILE: &str = "gcElementProfile";
const KEY_ANALOG: &str = "gcElementAnalog";
const KEY_ALIASES: &str = "gcElementAliases";
const KEY_LOCALIZED_NAME: &str = "gcLocalizedName";
const KEY_UNMAPPED_LOCALIZED_NAME: &str = "gcUnmappedLocalizedName";
const KEY_SF_SYMBOLS_NAME: &str = "gcSfSymbolsName";
const KEY_UNMAPPED_SF_SYMBOLS_NAME: &str = "gcUnmappedSfSymbolsName";

pub(super) const HANDLER_VALUE: &str = "gcValueChangedHandler";
const HANDLER_PRESSED: &str = "gcPressedChangedHandler";
const HANDLER_TOUCHED: &str = "gcTouchedChangedHandler";

pub(super) const PRESS_THRESHOLD: f32 = 0.001;

#[derive(Clone, Copy, Default)]
pub(super) struct ButtonState {
    pub value: f32,
    pub pressed: bool,
    pub touched: bool,
}

static BUTTON_STATES: Mutex<Option<HashMap<Id, ButtonState>>> = Mutex::new(None);
static AXIS_VALUES: Mutex<Option<HashMap<Id, f32>>> = Mutex::new(None);

/// Registers `GCControllerElement`, `GCControllerButtonInput`, and `GCControllerAxisInput`.
pub(super) fn register() {
    let element = define_class("GCControllerElement", "NSObject", INSTANCE_SIZE);
    methods(
        element,
        &[
            ("collection", element_collection as usize),
            ("isAnalog", element_is_analog as usize),
            ("isBoundToSystemGesture", element_bound_gesture as usize),
            ("setBoundToSystemGesture:", element_set_bound_gesture as usize),
            ("preferredSystemGestureState", element_gesture_state as usize),
            ("setPreferredSystemGestureState:", element_set_gesture_state as usize),
            ("localizedName", element_localized_name as usize),
            ("setLocalizedName:", element_set_localized_name as usize),
            ("unmappedLocalizedName", element_unmapped_localized_name as usize),
            (
                "setUnmappedLocalizedName:",
                element_set_unmapped_localized_name as usize,
            ),
            ("sfSymbolsName", element_sf_symbols_name as usize),
            ("setSfSymbolsName:", element_set_sf_symbols_name as usize),
            ("unmappedSfSymbolsName", element_unmapped_sf_symbols_name as usize),
            (
                "setUnmappedSfSymbolsName:",
                element_set_unmapped_sf_symbols_name as usize,
            ),
            ("aliases", element_aliases as usize),
        ],
    );

    let button = define_class("GCControllerButtonInput", "GCControllerElement", INSTANCE_SIZE);
    methods(
        button,
        &[
            ("value", button_value as usize),
            ("isPressed", button_is_pressed as usize),
            ("isTouched", button_is_touched as usize),
            ("setValue:", button_set_value as usize),
            ("valueChangedHandler", element_value_handler as usize),
            ("setValueChangedHandler:", element_set_value_handler as usize),
            ("pressedChangedHandler", button_pressed_handler as usize),
            ("setPressedChangedHandler:", button_set_pressed_handler as usize),
            ("touchedChangedHandler", button_touched_handler as usize),
            ("setTouchedChangedHandler:", button_set_touched_handler as usize),
        ],
    );

    let axis = define_class("GCControllerAxisInput", "GCControllerElement", INSTANCE_SIZE);
    methods(
        axis,
        &[
            ("value", axis_value as usize),
            ("setValue:", axis_set_value as usize),
            ("valueChangedHandler", element_value_handler as usize),
            ("setValueChangedHandler:", element_set_value_handler as usize),
        ],
    );
}

/// Allocates and initializes a `GCControllerButtonInput` belonging to `profile`.
pub(super) fn make_button(profile: Id, collection: Id, name: &str, aliases: &[&str], analog: bool, symbol: &str) -> Id {
    make_button_of(
        "GCControllerButtonInput",
        profile,
        collection,
        name,
        aliases,
        analog,
        symbol,
    )
}

/// Like `make_button`, for a kind of button with its own class.
pub(super) fn make_button_of(
    class_name: &str,
    profile: Id,
    collection: Id,
    name: &str,
    aliases: &[&str],
    analog: bool,
    symbol: &str,
) -> Id {
    let button = runtime::alloc_instance(runtime::class_named(class_name));
    configure_element(button, profile, collection, name, aliases, analog, symbol);
    button
}

/// Allocates and initializes a `GCControllerAxisInput` belonging to `profile`.
pub(super) fn make_axis(profile: Id, collection: Id, name: &str, aliases: &[&str], symbol: &str) -> Id {
    let axis = runtime::alloc_instance(runtime::class_named("GCControllerAxisInput"));
    configure_element(axis, profile, collection, name, aliases, true, symbol);
    axis
}

/// Populates shared `GCControllerElement` metadata properties on `element`.
pub(super) fn configure_element(
    element: Id,
    profile: Id,
    collection: Id,
    name: &str,
    aliases: &[&str],
    analog: bool,
    symbol: &str,
) {
    property_set_held(element, KEY_PROFILE, profile);
    property_set(element, KEY_COLLECTION, collection as u64);
    property_set(element, KEY_ANALOG, u64::from(analog));
    let name_object = string::make(&shown_name(name));
    let symbol_object = if symbol.is_empty() { 0 } else { string::make(symbol) };
    property_set_object(element, KEY_LOCALIZED_NAME, name_object);
    property_set_new(element, KEY_UNMAPPED_LOCALIZED_NAME, name_object);
    property_set_object(element, KEY_SF_SYMBOLS_NAME, symbol_object);
    property_set_new(element, KEY_UNMAPPED_SF_SYMBOLS_NAME, symbol_object);
    let alias_strings: Vec<Id> = aliases.iter().map(|alias| string::hand_out(alias)).collect();
    property_set_new(element, KEY_ALIASES, extras::set_from(&alias_strings));
}

/// The name a player reads for the input `name`, such as "A Button" for "Button A".
fn shown_name(name: &str) -> String {
    match name {
        "Left Shoulder" => return "L1 Button".to_string(),
        "Right Shoulder" => return "R1 Button".to_string(),
        "Left Trigger" => return "L2 Button".to_string(),
        "Right Trigger" => return "R2 Button".to_string(),
        _ => {}
    }
    if let Some(letter) = name.strip_prefix("Button ") {
        return format!("{letter} Button");
    }
    for (ending, shown) in [("X Axis", "Horizontal"), ("Y Axis", "Vertical")] {
        if let Some(holder) = name.strip_suffix(ending) {
            return format!("{holder}({shown})");
        }
    }
    for side in ["Up", "Down", "Left", "Right"] {
        if let Some(holder) = name.strip_suffix(side).filter(|holder| !holder.is_empty()) {
            return format!("{holder}({side})");
        }
    }
    name.to_string()
}

/// Returns the owning `GCPhysicalInputProfile` for `element`.
pub(super) fn element_profile(element: Id) -> Id {
    property_get(element, KEY_PROFILE).unwrap_or(0) as Id
}

/// Limits a button value to `0.0..=1.0`, reading NaN as released.
pub(super) fn button_range(value: f32) -> f32 {
    if value.is_nan() {
        0.0
    } else {
        value.clamp(0.0, 1.0)
    }
}

/// Limits an axis value to `-1.0..=1.0`, reading NaN as centred.
pub(super) fn axis_range(value: f32) -> f32 {
    if value.is_nan() {
        0.0
    } else {
        value.clamp(-1.0, 1.0)
    }
}

/// Returns the direction pad or touchpad that holds `element`, or `0` for a free-standing one.
pub(super) fn element_parent(element: Id) -> Id {
    property_get(element, KEY_COLLECTION).unwrap_or(0) as Id
}

/// Reads the current `(value, pressed, touched)` state of a button without firing handlers.
pub(super) fn read_button_state(button: Id) -> (f32, bool, bool) {
    let state = BUTTON_STATES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|map| map.get(&button).copied())
        .unwrap_or_default();
    (state.value, state.pressed, state.touched)
}

/// Copies a button's state silently (used when capturing snapshots).
pub(super) fn copy_button_state(source: Id, destination: Id) {
    let (value, pressed, touched) = read_button_state(source);
    let mut table = BUTTON_STATES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    table.get_or_insert_with(HashMap::new).insert(
        destination,
        ButtonState {
            value,
            pressed,
            touched,
        },
    );
}

/// Reads the current numeric value of an axis.
pub(super) fn read_axis_value(axis: Id) -> f32 {
    AXIS_VALUES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|map| map.get(&axis).copied())
        .unwrap_or(0.0)
}

/// Stores an axis value directly and returns its previous value.
pub(super) fn set_axis_raw(axis: Id, value: f32) -> f32 {
    if axis == 0 {
        return 0.0;
    }
    let mut table = AXIS_VALUES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let map = table.get_or_insert_with(HashMap::new);
    map.insert(axis, value).unwrap_or(0.0)
}

/// Stores a button value directly and returns its previous state.
pub(super) fn store_button_state(button: Id, value: f32) -> ButtonState {
    if button == 0 {
        return ButtonState::default();
    }
    let pressed = value >= PRESS_THRESHOLD;
    let mut table = BUTTON_STATES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let map = table.get_or_insert_with(HashMap::new);
    map.insert(
        button,
        ButtonState {
            value,
            pressed,
            touched: pressed,
        },
    )
    .unwrap_or_default()
}

/// Fires any changed button handlers after `store_button_state` updated `button`.
pub(super) fn fire_button_diff(button: Id, old: ButtonState, value: f32) {
    if button == 0 {
        return;
    }
    let pressed = value >= PRESS_THRESHOLD;
    if (old.value - value).abs() > f32::EPSILON || old.pressed != pressed {
        invoke_button_handler(button, HANDLER_VALUE, value, pressed);
    }
    if old.pressed != pressed {
        invoke_button_handler(button, HANDLER_PRESSED, value, pressed);
        invoke_button_touched_handler(button, value, pressed, pressed);
    }
}

/// Updates `button` state and dispatches all affected handlers on `queue` (or inline if `queue == 0`).
pub(super) fn apply_button_input(button: Id, value: f32, pressed: bool, touched: bool, queue: Id) {
    let previous = {
        let mut table = BUTTON_STATES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let map = table.get_or_insert_with(HashMap::new);
        let old = map.get(&button).copied().unwrap_or_default();
        map.insert(
            button,
            ButtonState {
                value,
                pressed,
                touched,
            },
        );
        old
    };
    let profile = element_profile(button);
    profiles::touch_timestamp(profile);
    let value_changed = (previous.value - value).abs() > f32::EPSILON || previous.pressed != pressed;
    let pressed_changed = previous.pressed != pressed;
    let touched_changed = previous.touched != touched;
    let run = move || {
        if value_changed {
            invoke_button_handler(button, HANDLER_VALUE, value, pressed);
        }
        if pressed_changed {
            invoke_button_handler(button, HANDLER_PRESSED, value, pressed);
        }
        if touched_changed {
            invoke_button_touched_handler(button, value, pressed, touched);
        }
        if value_changed || pressed_changed {
            profiles::notify_profile_element_changed(profile, button);
        }
    };
    dispatch_or_inline(queue, run);
}

/// Updates `axis` state and dispatches its handler and profile handler.
pub(super) fn apply_axis_input(axis: Id, value: f32, queue: Id) {
    let previous = set_axis_raw(axis, value);
    let profile = element_profile(axis);
    profiles::touch_timestamp(profile);
    if (previous - value).abs() <= f32::EPSILON {
        return;
    }
    dispatch_or_inline(queue, move || {
        invoke_axis_handler(axis, value);
        profiles::notify_profile_element_changed(profile, axis);
    });
}

/// Runs `work` inline when `queue == 0`, or posts it onto `queue` otherwise.
pub(super) fn dispatch_or_inline(queue: Id, work: impl FnOnce() + Send + 'static) {
    if queue == 0 {
        work();
    } else {
        dispatch_on_queue(queue, Box::new(work));
    }
}

/// Invokes an axis `valueChangedHandler` outside any lock.
pub(super) fn invoke_axis_handler(axis: Id, value: f32) {
    let block = handler_blocks::copy_for_call(axis, HANDLER_VALUE);
    if block == 0 {
        return;
    }
    let header = block as *const BlockHeader;
    let invoke: extern "C" fn(usize, Id, f32) = unsafe { std::mem::transmute((*header).invoke) };
    invoke(block, axis, value);
    handler_blocks::release(block);
}

/// Shared `valueChangedHandler` getter for elements, axes, buttons, and direction pads.
pub(super) extern "C" fn element_value_handler(this: Id, _: Sel) -> usize {
    handler_blocks::get(this, HANDLER_VALUE)
}

/// Shared `setValueChangedHandler:` setter for elements, axes, buttons, and direction pads.
pub(super) extern "C" fn element_set_value_handler(this: Id, _: Sel, block: usize) {
    handler_blocks::set(this, HANDLER_VALUE, block);
}

fn invoke_button_handler(button: Id, key: &'static str, value: f32, pressed: bool) {
    let block = handler_blocks::copy_for_call(button, key);
    if block == 0 {
        return;
    }
    let header = block as *const BlockHeader;
    let invoke: extern "C" fn(usize, Id, f32, u8) = unsafe { std::mem::transmute((*header).invoke) };
    invoke(block, button, value, u8::from(pressed));
    handler_blocks::release(block);
}

fn invoke_button_touched_handler(button: Id, value: f32, pressed: bool, touched: bool) {
    let block = handler_blocks::copy_for_call(button, HANDLER_TOUCHED);
    if block == 0 {
        return;
    }
    let header = block as *const BlockHeader;
    let invoke: extern "C" fn(usize, Id, f32, u8, u8) = unsafe { std::mem::transmute((*header).invoke) };
    invoke(block, button, value, u8::from(pressed), u8::from(touched));
    handler_blocks::release(block);
}

define_property!(
    element_bound_gesture,
    element_set_bound_gesture,
    "gcBoundToSystemGesture",
    bool,
    false
);
define_property!(
    element_gesture_state,
    element_set_gesture_state,
    "gcPreferredSystemGestureState",
    isize,
    0
);
define_property!(
    element_localized_name,
    element_set_localized_name,
    "gcLocalizedName",
    copy,
    0
);
define_property!(
    element_unmapped_localized_name,
    element_set_unmapped_localized_name,
    "gcUnmappedLocalizedName",
    copy,
    0
);
define_property!(
    element_sf_symbols_name,
    element_set_sf_symbols_name,
    "gcSfSymbolsName",
    copy,
    0
);
define_property!(
    element_unmapped_sf_symbols_name,
    element_set_unmapped_sf_symbols_name,
    "gcUnmappedSfSymbolsName",
    copy,
    0
);

extern "C" fn element_collection(this: Id, _: Sel) -> Id {
    property_get(this, KEY_COLLECTION).unwrap_or(0) as Id
}

extern "C" fn element_is_analog(this: Id, _: Sel) -> bool {
    property_get(this, KEY_ANALOG).is_some_and(|value| value != 0)
}

extern "C" fn element_aliases(this: Id, _: Sel) -> Id {
    let stored = property_get(this, KEY_ALIASES).unwrap_or(0) as Id;
    if stored != 0 {
        stored
    } else {
        extras::set_autoreleased(&[])
    }
}

extern "C" fn button_value(this: Id, _: Sel) -> f32 {
    read_button_state(this).0
}

extern "C" fn button_is_pressed(this: Id, _: Sel) -> bool {
    read_button_state(this).1
}

extern "C" fn button_is_touched(this: Id, _: Sel) -> bool {
    read_button_state(this).2
}

extern "C" fn button_set_value(this: Id, _: Sel, value: f32) {
    let clamped = button_range(value);
    let pressed = clamped >= PRESS_THRESHOLD;
    apply_button_input(this, clamped, pressed, pressed, queue_of(this));
}

/// Where the handlers of `element` run when a game sets its value itself: never inside that call.
pub(super) fn queue_of(element: Id) -> Id {
    devices::controller_handler_queue(profiles::profile_device(element_profile(element)))
}

extern "C" fn button_pressed_handler(this: Id, _: Sel) -> usize {
    handler_blocks::get(this, HANDLER_PRESSED)
}

extern "C" fn button_set_pressed_handler(this: Id, _: Sel, block: usize) {
    handler_blocks::set(this, HANDLER_PRESSED, block);
}

extern "C" fn button_touched_handler(this: Id, _: Sel) -> usize {
    handler_blocks::get(this, HANDLER_TOUCHED)
}

extern "C" fn button_set_touched_handler(this: Id, _: Sel, block: usize) {
    handler_blocks::set(this, HANDLER_TOUCHED, block);
}

extern "C" fn axis_value(this: Id, _: Sel) -> f32 {
    read_axis_value(this)
}

extern "C" fn axis_set_value(this: Id, _: Sel, value: f32) {
    apply_axis_input(this, axis_range(value), queue_of(this));
}
