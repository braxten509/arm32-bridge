//! `GCKeyboard`, `GCKeyboardInput`, `GCMouse`, and `GCMouseInput`.
//!
//! Used by `super::register`. No host keyboard or mouse is connected yet, so the class lists
//! are empty; a game can still make these objects and set their handlers.
//!
//! Uses `super::{devices, direction_pads, elements, profiles, INSTANCE_SIZE}`,
//! `crate::apple::core_data::string`, `crate::apple::shared::{handler_blocks, object,
//! properties, stubs}`, and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: storage keys and the key table, `register`, mouse input setup, and
//! Objective-C keyboard and mouse methods.

use std::collections::HashMap;
use std::sync::Mutex;

use super::devices::{
    device_handler_queue, device_product_category, device_set_handler_queue, device_vendor_name, empty_array,
    KEY_PRODUCT_CATEGORY, KEY_VENDOR_NAME,
};
use super::{direction_pads, elements, profiles, INSTANCE_SIZE};
use crate::apple::core_data::string;
use crate::apple::shared::handler_blocks;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{property_get, property_set_new, property_set_object};
use crate::apple::shared::stubs;
use crate::apple_objects::runtime::{self, Class, Id, Sel};

const KEY_KEYBOARD_INPUT: &str = "gcKeyboardInput";
const KEY_MOUSE_INPUT: &str = "gcMouseInput";
const KEY_MOUSE_SCROLL: &str = "gcMouseScroll";
const KEY_MOUSE_LEFT: &str = "gcMouseLeftButton";
const KEY_MOUSE_RIGHT: &str = "gcMouseRightButton";
const KEY_MOUSE_MIDDLE: &str = "gcMouseMiddleButton";
const KEY_MOUSE_AUXILIARY: &str = "gcMouseAuxiliaryButtons";
const HANDLER_KEY_CHANGED: &str = "gcKeyboardKeyChangedHandler";
const HANDLER_MOUSE_MOVED: &str = "gcMouseMovedHandler";

static KEYBOARD_KEYS: Mutex<Option<HashMap<(Id, isize), Id>>> = Mutex::new(None);

/// Registers the keyboard and mouse classes and their input profiles.
pub(super) fn register(device_protocol: usize) {
    let keyboard_input = define_class("GCKeyboardInput", "GCPhysicalInputProfile", INSTANCE_SIZE);
    methods(
        keyboard_input,
        &[
            ("keyChangedHandler", keyboard_key_handler as usize),
            ("setKeyChangedHandler:", keyboard_set_key_handler as usize),
            ("isAnyKeyPressed", keyboard_is_any_key_pressed as usize),
            ("buttonForKeyCode:", keyboard_button_for_code as usize),
        ],
    );

    let keyboard = define_class("GCKeyboard", "NSObject", INSTANCE_SIZE);
    runtime::add_protocols(keyboard, &[device_protocol]);
    class_methods(keyboard, &[("coalescedKeyboard", stubs::class_return_nil as usize)]);
    methods(
        keyboard,
        &[
            ("init", keyboard_init as usize),
            ("keyboardInput", keyboard_input_property as usize),
            ("physicalInputProfile", keyboard_input_property as usize),
            ("vendorName", device_vendor_name as usize),
            ("productCategory", device_product_category as usize),
            ("handlerQueue", device_handler_queue as usize),
            ("setHandlerQueue:", device_set_handler_queue as usize),
        ],
    );

    let mouse_input = define_class("GCMouseInput", "GCPhysicalInputProfile", INSTANCE_SIZE);
    methods(
        mouse_input,
        &[
            ("init", mouse_input_init as usize),
            ("mouseMovedHandler", mouse_moved_handler as usize),
            ("setMouseMovedHandler:", mouse_set_moved_handler as usize),
            ("scroll", mouse_scroll as usize),
            ("leftButton", mouse_left_button as usize),
            ("rightButton", mouse_right_button as usize),
            ("middleButton", mouse_middle_button as usize),
            ("auxiliaryButtons", mouse_auxiliary_buttons as usize),
        ],
    );

    let mouse = define_class("GCMouse", "NSObject", INSTANCE_SIZE);
    runtime::add_protocols(mouse, &[device_protocol]);
    class_methods(
        mouse,
        &[
            ("current", stubs::class_return_nil as usize),
            ("mice", mouse_list as usize),
        ],
    );
    methods(
        mouse,
        &[
            ("init", mouse_init as usize),
            ("mouseInput", mouse_input_property as usize),
            ("physicalInputProfile", mouse_input_property as usize),
            ("vendorName", device_vendor_name as usize),
            ("productCategory", device_product_category as usize),
            ("handlerQueue", device_handler_queue as usize),
            ("setHandlerQueue:", device_set_handler_queue as usize),
        ],
    );
}

fn populate_mouse_input(mouse_input: Id) {
    if property_get(mouse_input, KEY_MOUSE_LEFT).unwrap_or(0) != 0 {
        return;
    }
    let scroll = direction_pads::make_dpad_of(
        "GCDeviceCursor",
        mouse_input,
        "Mouse Scroll",
        &["scroll"],
        true,
        "computermouse",
    );
    let left = elements::make_button(mouse_input, 0, "Left Button", &["leftButton"], false, "computermouse");
    let right = elements::make_button(mouse_input, 0, "Right Button", &["rightButton"], false, "computermouse");
    let middle = elements::make_button(
        mouse_input,
        0,
        "Middle Button",
        &["middleButton"],
        false,
        "computermouse",
    );
    property_set_object(mouse_input, KEY_MOUSE_SCROLL, scroll);
    property_set_object(mouse_input, KEY_MOUSE_LEFT, left);
    property_set_object(mouse_input, KEY_MOUSE_RIGHT, right);
    property_set_object(mouse_input, KEY_MOUSE_MIDDLE, middle);
    property_set_object(mouse_input, KEY_MOUSE_AUXILIARY, empty_array());
    profiles::register_profile_element(
        mouse_input,
        "Mouse Scroll",
        &["scroll"],
        scroll,
        profiles::ElementKind::DirectionPad,
    );
    profiles::register_profile_element(
        mouse_input,
        "Left Button",
        &["leftButton"],
        left,
        profiles::ElementKind::Button,
    );
    profiles::register_profile_element(
        mouse_input,
        "Right Button",
        &["rightButton"],
        right,
        profiles::ElementKind::Button,
    );
    profiles::register_profile_element(
        mouse_input,
        "Middle Button",
        &["middleButton"],
        middle,
        profiles::ElementKind::Button,
    );
}

extern "C" fn keyboard_init(this: Id, _: Sel) -> Id {
    if property_get(this, KEY_KEYBOARD_INPUT).unwrap_or(0) == 0 {
        let input = runtime::alloc_instance(runtime::class_named("GCKeyboardInput"));
        profiles::set_profile_device(input, this);
        property_set_new(this, KEY_KEYBOARD_INPUT, input);
        property_set_new(this, KEY_VENDOR_NAME, string::make("Keyboard"));
        property_set_new(this, KEY_PRODUCT_CATEGORY, string::make("Keyboard"));
    }
    this
}

extern "C" fn keyboard_input_property(this: Id, _: Sel) -> Id {
    property_get(this, KEY_KEYBOARD_INPUT).unwrap_or(0) as Id
}

extern "C" fn keyboard_key_handler(this: Id, _: Sel) -> usize {
    handler_blocks::get(this, HANDLER_KEY_CHANGED)
}

extern "C" fn keyboard_set_key_handler(this: Id, _: Sel, block: usize) {
    handler_blocks::set(this, HANDLER_KEY_CHANGED, block);
}

extern "C" fn keyboard_is_any_key_pressed(this: Id, _: Sel) -> bool {
    let buttons: Vec<Id> = KEYBOARD_KEYS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .map(|table| {
            table
                .iter()
                .filter(|&(&(owner, _), _)| owner == this)
                .map(|(_, &button)| button)
                .collect()
        })
        .unwrap_or_default();
    buttons.into_iter().any(|button| elements::read_button_state(button).1)
}

extern "C" fn keyboard_button_for_code(this: Id, _: Sel, code: isize) -> Id {
    let existing = KEYBOARD_KEYS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|table| table.get(&(this, code)).copied());
    if let Some(button) = existing {
        return button;
    }
    let name = format!("Key {code}");
    let button = elements::make_button(this, 0, &name, &[&name], false, "keyboard");
    profiles::register_profile_element(this, &name, &[], button, profiles::ElementKind::Button);
    KEYBOARD_KEYS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_or_insert_with(HashMap::new)
        .insert((this, code), button);
    button
}

extern "C" fn mouse_list(_class: Class, _: Sel) -> Id {
    empty_array()
}

extern "C" fn mouse_init(this: Id, _: Sel) -> Id {
    if property_get(this, KEY_MOUSE_INPUT).unwrap_or(0) == 0 {
        let input = runtime::send(
            runtime::send(runtime::class_named("GCMouseInput"), "alloc", &[]),
            "init",
            &[],
        );
        profiles::set_profile_device(input, this);
        property_set_object(this, KEY_MOUSE_INPUT, input);
        property_set_new(this, KEY_VENDOR_NAME, string::make("Mouse"));
        property_set_new(this, KEY_PRODUCT_CATEGORY, string::make("Mouse"));
    }
    this
}

extern "C" fn mouse_input_property(this: Id, _: Sel) -> Id {
    property_get(this, KEY_MOUSE_INPUT).unwrap_or(0) as Id
}

extern "C" fn mouse_input_init(this: Id, _: Sel) -> Id {
    populate_mouse_input(this);
    this
}

extern "C" fn mouse_moved_handler(this: Id, _: Sel) -> usize {
    handler_blocks::get(this, HANDLER_MOUSE_MOVED)
}

extern "C" fn mouse_set_moved_handler(this: Id, _: Sel, block: usize) {
    handler_blocks::set(this, HANDLER_MOUSE_MOVED, block);
}

extern "C" fn mouse_scroll(this: Id, _: Sel) -> Id {
    property_get(this, KEY_MOUSE_SCROLL).unwrap_or(0) as Id
}

extern "C" fn mouse_left_button(this: Id, _: Sel) -> Id {
    property_get(this, KEY_MOUSE_LEFT).unwrap_or(0) as Id
}

extern "C" fn mouse_right_button(this: Id, _: Sel) -> Id {
    property_get(this, KEY_MOUSE_RIGHT).unwrap_or(0) as Id
}

extern "C" fn mouse_middle_button(this: Id, _: Sel) -> Id {
    property_get(this, KEY_MOUSE_MIDDLE).unwrap_or(0) as Id
}

extern "C" fn mouse_auxiliary_buttons(this: Id, _: Sel) -> Id {
    let stored = property_get(this, KEY_MOUSE_AUXILIARY).unwrap_or(0) as Id;
    if stored != 0 {
        stored
    } else {
        empty_array()
    }
}
