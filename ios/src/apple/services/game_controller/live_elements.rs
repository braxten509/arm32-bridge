//! Live-input element protocols, class registration, and constructors for `GCControllerLiveInput`.
//!
//! Used by `super::live_input` to populate `GCControllerLiveInput` and snapshot states with
//! button, axis, switch, and direction-pad elements conforming to Apple's physical input protocols.
//!
//! Uses `super::{live_element_methods, INSTANCE_SIZE}`, `crate::apple::core_data::{collections,
//! string}`, `crate::apple::services::extras`, `crate::apple::shared::{object, properties}`, and
//! `crate::apple_objects::runtime`.
//!
//! Main parts, in order: re-exported updaters, protocol and class `register`, element makers,
//! snapshot cloning, and alias collection helper.

use super::live_element_methods::{
    self as access, copy_axis_input_state, copy_button_input_state, copy_two_axis_input_state, KEY_ABSOLUTE_INPUT,
    KEY_ALIASES, KEY_ANALOG, KEY_DIRECTION, KEY_DOWN, KEY_LEFT, KEY_LOCALIZED_NAME, KEY_OWNER_ELEMENT,
    KEY_PRESSED_INPUT, KEY_RIGHT, KEY_SOURCES, KEY_SYMBOLS_NAME, KEY_TOUCHED_INPUT, KEY_UP, KEY_XY_AXES, KEY_X_AXIS,
    KEY_Y_AXIS,
};
use super::INSTANCE_SIZE;
use crate::apple::core_data::{collections, string};
use crate::apple::services::extras;
use crate::apple::shared::object::{define_class, methods, register_empty_protocol};
use crate::apple::shared::properties::{property_get, property_set, property_set_new, property_set_object};
use crate::apple_objects::runtime::{self, Id};

pub(super) use access::{update_live_axis, update_live_button, update_live_dpad};

/// Registers all live-input element protocols and concrete Objective-C classes.
pub(super) fn register() {
    let element_protocol = register_empty_protocol("GCPhysicalInputElement");
    let button_protocol = register_empty_protocol("GCButtonElement");
    let axis_protocol = register_empty_protocol("GCAxisElement");
    let switch_protocol = register_empty_protocol("GCSwitchElement");
    let dpad_protocol = register_empty_protocol("GCDirectionPadElement");
    let pressed_protocol = register_empty_protocol("GCPressedStateInput");
    let linear_protocol = register_empty_protocol("GCLinearInput");
    let touched_protocol = register_empty_protocol("GCTouchedStateInput");
    let axis_input_protocol = register_empty_protocol("GCAxisInput");
    let relative_protocol = register_empty_protocol("GCRelativeInput");
    let two_axis_protocol = register_empty_protocol("GCAxis2DInput");
    let switch_input_protocol = register_empty_protocol("GCSwitchPositionInput");
    let source_protocol = register_empty_protocol("GCPhysicalInputSource");

    let source = define_class("GCPhysicalInputSourceObject", "NSObject", INSTANCE_SIZE);
    runtime::add_protocols(source, &[source_protocol]);
    methods(
        source,
        &[
            ("elementAliases", access::element_aliases as usize),
            ("elementLocalizedName", access::element_localized_name as usize),
            ("sfSymbolsName", access::element_sf_symbols_name as usize),
            ("direction", access::source_direction as usize),
        ],
    );

    let button_input = define_class("GCLiveButtonInput", "NSObject", INSTANCE_SIZE);
    runtime::add_protocols(button_input, &[pressed_protocol, linear_protocol, touched_protocol]);
    methods(
        button_input,
        &[
            ("value", access::button_input_value as usize),
            ("isPressed", access::button_input_pressed as usize),
            ("isTouched", access::button_input_touched as usize),
            ("isAnalog", access::input_is_analog as usize),
            ("canWrap", access::return_false as usize),
            ("lastValueTimestamp", access::button_input_value_time as usize),
            ("lastValueLatency", access::zero_time as usize),
            ("lastPressedStateTimestamp", access::button_input_pressed_time as usize),
            ("lastPressedStateLatency", access::zero_time as usize),
            ("lastTouchedStateTimestamp", access::button_input_touched_time as usize),
            ("lastTouchedStateLatency", access::zero_time as usize),
            ("valueDidChangeHandler", access::get_value_handler as usize),
            ("setValueDidChangeHandler:", access::set_value_handler as usize),
            ("pressedDidChangeHandler", access::get_pressed_handler as usize),
            ("setPressedDidChangeHandler:", access::set_pressed_handler as usize),
            ("touchedDidChangeHandler", access::get_touched_handler as usize),
            ("setTouchedDidChangeHandler:", access::set_touched_handler as usize),
            ("sources", access::input_sources as usize),
        ],
    );

    let button_element = define_class("GCLiveButtonElement", "NSObject", INSTANCE_SIZE);
    runtime::add_protocols(button_element, &[element_protocol, button_protocol]);
    methods(
        button_element,
        &[
            ("aliases", access::element_aliases as usize),
            ("localizedName", access::element_localized_name as usize),
            ("sfSymbolsName", access::element_sf_symbols_name as usize),
            ("pressedInput", access::element_pressed_input as usize),
            ("touchedInput", access::element_touched_input as usize),
        ],
    );

    let axis_input = define_class("GCLiveAxisInput", "NSObject", INSTANCE_SIZE);
    runtime::add_protocols(axis_input, &[axis_input_protocol, relative_protocol]);
    methods(
        axis_input,
        &[
            ("value", access::axis_input_value as usize),
            ("delta", access::axis_input_delta as usize),
            ("isAnalog", access::input_is_analog as usize),
            ("canWrap", access::return_false as usize),
            ("lastValueTimestamp", access::axis_input_value_time as usize),
            ("lastValueLatency", access::zero_time as usize),
            ("lastDeltaTimestamp", access::axis_input_delta_time as usize),
            ("lastDeltaLatency", access::zero_time as usize),
            ("valueDidChangeHandler", access::get_value_handler as usize),
            ("setValueDidChangeHandler:", access::set_value_handler as usize),
            ("deltaDidChangeHandler", access::get_delta_handler as usize),
            ("setDeltaDidChangeHandler:", access::set_delta_handler as usize),
            ("sources", access::input_sources as usize),
        ],
    );

    let axis_element = define_class("GCLiveAxisElement", "NSObject", INSTANCE_SIZE);
    runtime::add_protocols(axis_element, &[element_protocol, axis_protocol]);
    methods(
        axis_element,
        &[
            ("aliases", access::element_aliases as usize),
            ("localizedName", access::element_localized_name as usize),
            ("sfSymbolsName", access::element_sf_symbols_name as usize),
            ("absoluteInput", access::element_absolute_input as usize),
            ("relativeInput", access::element_relative_input as usize),
            ("isAnalog", access::input_is_analog as usize),
        ],
    );

    let switch_input = define_class("GCLiveSwitchInput", "NSObject", INSTANCE_SIZE);
    runtime::add_protocols(switch_input, &[switch_input_protocol]);
    methods(
        switch_input,
        &[
            ("position", access::switch_input_position as usize),
            ("positionRange", access::switch_input_range as usize),
            ("isSequential", access::switch_input_sequential as usize),
            ("canWrap", access::switch_input_can_wrap as usize),
            ("lastPositionTimestamp", access::switch_input_time as usize),
            ("lastPositionLatency", access::zero_time as usize),
            ("positionDidChangeHandler", access::get_position_handler as usize),
            ("setPositionDidChangeHandler:", access::set_position_handler as usize),
            ("sources", access::input_sources as usize),
        ],
    );

    let switch_element = define_class("GCLiveSwitchElement", "NSObject", INSTANCE_SIZE);
    runtime::add_protocols(switch_element, &[element_protocol, switch_protocol]);
    methods(
        switch_element,
        &[
            ("aliases", access::element_aliases as usize),
            ("localizedName", access::element_localized_name as usize),
            ("sfSymbolsName", access::element_sf_symbols_name as usize),
            ("positionInput", access::element_position_input as usize),
        ],
    );

    let two_axis_input = define_class("GCLiveAxis2DInput", "NSObject", INSTANCE_SIZE);
    runtime::add_protocols(two_axis_input, &[two_axis_protocol]);
    methods(
        two_axis_input,
        &[
            ("value", access::two_axis_input_value as usize),
            ("isAnalog", access::input_is_analog as usize),
            ("canWrap", access::return_false as usize),
            ("lastValueTimestamp", access::two_axis_input_time as usize),
            ("lastValueLatency", access::zero_time as usize),
            ("valueDidChangeHandler", access::get_value_handler as usize),
            ("setValueDidChangeHandler:", access::set_value_handler as usize),
            ("sources", access::input_sources as usize),
        ],
    );

    let dpad_element = define_class("GCLiveDirectionPadElement", "NSObject", INSTANCE_SIZE);
    runtime::add_protocols(dpad_element, &[element_protocol, dpad_protocol]);
    methods(
        dpad_element,
        &[
            ("aliases", access::element_aliases as usize),
            ("localizedName", access::element_localized_name as usize),
            ("sfSymbolsName", access::element_sf_symbols_name as usize),
            ("xyAxes", access::element_xy_axes as usize),
            ("xAxis", access::element_x_axis as usize),
            ("yAxis", access::element_y_axis as usize),
            ("up", access::element_up as usize),
            ("down", access::element_down as usize),
            ("left", access::element_left as usize),
            ("right", access::element_right as usize),
        ],
    );
}

/// Creates a live button element carrying `pressedInput` and `touchedInput`.
pub(super) fn make_live_button(aliases: Id, localized_name: Id, symbol: Id, analog: bool) -> Id {
    let element = runtime::alloc_instance(runtime::class_named("GCLiveButtonElement"));
    attach_metadata(element, aliases, localized_name, symbol, analog);
    let input = make_button_input(element, aliases, localized_name, symbol, analog, 0);
    property_set_object(element, KEY_PRESSED_INPUT, input);
    property_set_object(element, KEY_TOUCHED_INPUT, input);
    element
}

/// Creates a live axis element carrying `absoluteInput`.
pub(super) fn make_live_axis(aliases: Id, localized_name: Id, symbol: Id, analog: bool) -> Id {
    let element = runtime::alloc_instance(runtime::class_named("GCLiveAxisElement"));
    attach_metadata(element, aliases, localized_name, symbol, analog);
    let input = make_axis_input(element, aliases, localized_name, symbol, analog, 0);
    property_set_object(element, KEY_ABSOLUTE_INPUT, input);
    element
}

/// Creates a live direction-pad element carrying `xyAxes`, `xAxis`, `yAxis`, and four side inputs.
pub(super) fn make_live_dpad(aliases: Id, localized_name: Id, symbol: Id, analog: bool) -> Id {
    let element = runtime::alloc_instance(runtime::class_named("GCLiveDirectionPadElement"));
    attach_metadata(element, aliases, localized_name, symbol, analog);

    let xy_axes = runtime::alloc_instance(runtime::class_named("GCLiveAxis2DInput"));
    property_set(xy_axes, KEY_OWNER_ELEMENT, element as u64);
    property_set(xy_axes, KEY_ANALOG, u64::from(analog));
    property_set_object(xy_axes, KEY_SOURCES, make_sources(aliases, localized_name, symbol, 15));

    let x_axis = make_axis_input(element, aliases, localized_name, symbol, analog, 10);
    let y_axis = make_axis_input(element, aliases, localized_name, symbol, analog, 5);
    let up = make_button_input(element, aliases, localized_name, symbol, analog, 1);
    let right = make_button_input(element, aliases, localized_name, symbol, analog, 2);
    let down = make_button_input(element, aliases, localized_name, symbol, analog, 4);
    let left = make_button_input(element, aliases, localized_name, symbol, analog, 8);

    property_set_new(element, KEY_XY_AXES, xy_axes);
    property_set_object(element, KEY_X_AXIS, x_axis);
    property_set_object(element, KEY_Y_AXIS, y_axis);
    property_set_object(element, KEY_UP, up);
    property_set_object(element, KEY_DOWN, down);
    property_set_object(element, KEY_LEFT, left);
    property_set_object(element, KEY_RIGHT, right);
    element
}

/// Clones a live button, axis, switch, or dpad element with its current state for snapshots.
pub(super) fn clone_element(source: Id) -> Id {
    let class = runtime::lock().class_of(source);
    let aliases = property_get(source, KEY_ALIASES).unwrap_or(0) as Id;
    let localized = property_get(source, KEY_LOCALIZED_NAME).unwrap_or(0) as Id;
    let symbol = property_get(source, KEY_SYMBOLS_NAME).unwrap_or(0) as Id;
    let analog = property_get(source, KEY_ANALOG).is_some_and(|flag| flag != 0);

    if class == runtime::class_named("GCLiveButtonElement") {
        let copy = make_live_button(aliases, localized, symbol, analog);
        copy_button_input_state(
            access::element_pressed_input(source, 0),
            access::element_pressed_input(copy, 0),
        );
        return copy;
    }
    if class == runtime::class_named("GCLiveAxisElement") {
        let copy = make_live_axis(aliases, localized, symbol, analog);
        copy_axis_input_state(
            access::element_absolute_input(source, 0),
            access::element_absolute_input(copy, 0),
        );
        return copy;
    }
    if class == runtime::class_named("GCLiveDirectionPadElement") {
        let copy = make_live_dpad(aliases, localized, symbol, analog);
        copy_two_axis_input_state(access::element_xy_axes(source, 0), access::element_xy_axes(copy, 0));
        copy_axis_input_state(access::element_x_axis(source, 0), access::element_x_axis(copy, 0));
        copy_axis_input_state(access::element_y_axis(source, 0), access::element_y_axis(copy, 0));
        copy_button_input_state(access::element_up(source, 0), access::element_up(copy, 0));
        copy_button_input_state(access::element_down(source, 0), access::element_down(copy, 0));
        copy_button_input_state(access::element_left(source, 0), access::element_left(copy, 0));
        copy_button_input_state(access::element_right(source, 0), access::element_right(copy, 0));
        return copy;
    }
    let copy = runtime::alloc_instance(class);
    attach_metadata(copy, aliases, localized, symbol, analog);
    copy
}

/// Builds a fresh set of aliases including the primary key and every name already on `legacy`.
pub(super) fn aliases_for(primary: &str, legacy: Id) -> Id {
    let mut names = vec![primary.to_string()];
    if legacy != 0 {
        let existing = runtime::send(legacy, "aliases", &[]);
        if existing != 0 {
            let objects = runtime::send(existing, "allObjects", &[]);
            for entry in collections::array_items(objects) {
                let text = string::get(entry);
                if !names.contains(&text) {
                    names.push(text);
                }
            }
        }
    }
    let made: Vec<Id> = names.iter().map(|name| string::hand_out(name)).collect();
    extras::set_from(&made)
}

fn attach_metadata(object: Id, aliases: Id, localized_name: Id, symbol: Id, analog: bool) {
    property_set_object(object, KEY_ALIASES, aliases);
    property_set_object(object, KEY_LOCALIZED_NAME, localized_name);
    property_set_object(object, KEY_SYMBOLS_NAME, symbol);
    property_set(object, KEY_ANALOG, u64::from(analog));
}

fn make_sources(aliases: Id, localized_name: Id, symbol: Id, direction: usize) -> Id {
    let source = runtime::alloc_instance(runtime::class_named("GCPhysicalInputSourceObject"));
    property_set_object(source, KEY_ALIASES, aliases);
    property_set_object(source, KEY_LOCALIZED_NAME, localized_name);
    property_set_object(source, KEY_SYMBOLS_NAME, symbol);
    property_set(source, KEY_DIRECTION, direction as u64);
    extras::set_from(&[source])
}

fn make_button_input(owner: Id, aliases: Id, localized_name: Id, symbol: Id, analog: bool, direction: usize) -> Id {
    let input = runtime::alloc_instance(runtime::class_named("GCLiveButtonInput"));
    property_set(input, KEY_OWNER_ELEMENT, owner as u64);
    property_set(input, KEY_ANALOG, u64::from(analog));
    property_set_object(
        input,
        KEY_SOURCES,
        make_sources(aliases, localized_name, symbol, direction),
    );
    input
}

fn make_axis_input(owner: Id, aliases: Id, localized_name: Id, symbol: Id, analog: bool, direction: usize) -> Id {
    let input = runtime::alloc_instance(runtime::class_named("GCLiveAxisInput"));
    property_set(input, KEY_OWNER_ELEMENT, owner as u64);
    property_set(input, KEY_ANALOG, u64::from(analog));
    property_set_object(
        input,
        KEY_SOURCES,
        make_sources(aliases, localized_name, symbol, direction),
    );
    input
}
