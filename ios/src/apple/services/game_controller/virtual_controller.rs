//! `GCVirtualController`: the controller a game asks to have drawn on the screen.
//!
//! Used by `super::register`. Uses `super::devices` for the controller the game sees,
//! `crate::apple::screens::controls::virtual_pad` for what the player sees, and `crate::apple::shared`.
//!
//! Main parts, in order: `register`, the configuration, one element's configuration, and the
//! virtual controller's own methods.

use super::devices::{connect_controller, disconnect_controller, NewController};
use super::{update_button, update_dpad, INSTANCE_SIZE};
use crate::apple::core_data::run_loop::is_main_thread;
use crate::apple::core_data::{collections, string};
use crate::apple::screens::controls::virtual_pad::{self, Part};
use crate::apple::screens::controls::{call_block_later, later};
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{define_property, property_get, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::apple_system::mach::BlockHeader;

const CONFIGURATION: &str = "gcVirtualConfiguration";
const CONTROLLER: &str = "gcVirtualDevice";
/// The settings of single elements by their names, an `NSMutableDictionary`.
const ELEMENT_SETTINGS: &str = "gcVirtualElements";
const ELEMENTS: &str = "gcElements";
const VENDOR: &str = "Apple Touch Controller";
const LEFT_STICK: &str = "Left Thumbstick";
const DIRECTION_PAD: &str = "Direction Pad";

/// Registers the three classes.
pub(super) fn register() {
    let configuration = define_class("GCVirtualControllerConfiguration", "NSObject", INSTANCE_SIZE);
    methods(
        configuration,
        &[
            ("elements", elements as usize),
            ("setElements:", set_elements as usize),
            ("isHidden", hidden as usize),
            ("setHidden:", set_hidden as usize),
        ],
    );
    let element = define_class("GCVirtualControllerElementConfiguration", "NSObject", INSTANCE_SIZE);
    methods(
        element,
        &[
            ("isHidden", hidden as usize),
            ("setHidden:", set_hidden as usize),
            ("path", path as usize),
            ("setPath:", set_path as usize),
            ("actsAsTouchpad", acts_as_touchpad as usize),
            ("setActsAsTouchpad:", set_acts_as_touchpad as usize),
        ],
    );
    let virtual_controller = define_class("GCVirtualController", "NSObject", INSTANCE_SIZE);
    class_methods(
        virtual_controller,
        &[("virtualControllerWithConfiguration:", with_configuration as usize)],
    );
    methods(
        virtual_controller,
        &[
            ("initWithConfiguration:", init_with_configuration as usize),
            ("controller", controller as usize),
            ("connectWithReplyHandler:", connect as usize),
            ("disconnect", disconnect as usize),
            (
                "updateConfigurationForElement:configuration:",
                update_configuration as usize,
            ),
            ("setValue:forButtonElement:", set_button_value as usize),
            ("setPosition:forDirectionPadElement:", set_pad_position as usize),
        ],
    );
    counted::count_class(virtual_controller);
}

define_property!(elements, set_elements, "gcElements", copy, 0);
define_property!(hidden, set_hidden, "gcHidden", bool, false);
define_property!(path, set_path, "gcPath", id, 0);
define_property!(acts_as_touchpad, set_acts_as_touchpad, "gcActsAsTouchpad", bool, false);

fn kept(object: Id, key: &'static str) -> Id {
    property_get(object, key).unwrap_or(0) as Id
}

/// The `GCController` while connected, else 0.
fn device_of(this: Id) -> Id {
    kept(this, CONTROLLER)
}

extern "C" fn with_configuration(class: Class, _: Sel, configuration: Id) -> Id {
    let made = runtime::send(class, "alloc", &[]);
    counted::autorelease(runtime::send(made, "initWithConfiguration:", &[configuration]))
}

extern "C" fn init_with_configuration(this: Id, _: Sel, configuration: Id) -> Id {
    let names = element_names(configuration);
    let asked = |wanted: &str| names.iter().any(|name| name == wanted);
    if asked(LEFT_STICK) && asked(DIRECTION_PAD) {
        let reason = "*** The configuration requests both 'Left Thumbstick' (GCInputLeftThumbstick) and 'Direction \
                      Pad' (GCInputDirectionPad) elements.  The Apple touch controller does not support both of these \
                      elements simultaneously.";
        collections::raise_named("NSInvalidArgumentException", reason.to_string());
        return 0;
    }
    // A game that lets go of it has its controls taken off the screen.
    // Its parts go a little later, as whoever let go of it may hold a lock.
    counted::track_and_free(this, |gone| {
        leave(gone, |device| later(move || virtual_pad::hide(device)))
    });
    property_set_object(this, CONFIGURATION, configuration);
    let settings = runtime::send(runtime::class_named("NSMutableDictionary"), "dictionary", &[]);
    property_set_object(this, ELEMENT_SETTINGS, settings);
    this
}

fn element_names(configuration: Id) -> Vec<String> {
    let elements = kept(configuration, ELEMENTS);
    let mut names: Vec<String> = collections::array_items(runtime::send(elements, "allObjects", &[]))
        .into_iter()
        .map(string::get)
        .collect();
    names.sort();
    names
}

extern "C" fn controller(this: Id, _: Sel) -> Id {
    device_of(this)
}

extern "C" fn connect(this: Id, _: Sel, reply: usize) {
    // No error. The answer comes before the messages that a controller is there, as on Apple.
    call_block_later(reply, [0; 3]);
    if device_of(this) == 0 {
        let device = connect_controller(&NewController {
            vendor_name: VENDOR,
            product_category: super::CATEGORY_TOUCH,
            felt_device: None,
        });
        property_set_object(this, CONTROLLER, device);
        redraw(this);
    }
}

extern "C" fn disconnect(this: Id, _: Sel) {
    leave(this, |device| {
        if is_main_thread() {
            virtual_pad::hide(device);
        } else {
            later(move || virtual_pad::hide(device));
        }
    });
}

/// Takes the controller away. First what the fingers held is let go (`hide`), then the game hears that it left.
fn leave(this: Id, hide: fn(Id)) {
    let device = device_of(this);
    if device != 0 {
        property_set_object(this, CONTROLLER, 0);
        hide(device);
        disconnect_controller(device);
    }
}

/// Draws the elements as they are set up now, if the controller is connected.
fn redraw(this: Id) {
    let device = device_of(this);
    if device == 0 {
        return;
    }
    let configuration = kept(this, CONFIGURATION);
    let all_hidden = property_get(configuration, "gcHidden").unwrap_or(0) != 0;
    let parts: Vec<Part> = element_names(configuration)
        .into_iter()
        .map(|name| {
            let settings = runtime::send(kept(this, ELEMENT_SETTINGS), "objectForKey:", &[string::make(&name)]);
            let flag = |key| property_get(settings, key).unwrap_or(0) != 0;
            Part {
                path: kept(settings, "gcPath"),
                hidden: all_hidden || flag("gcHidden"),
                touchpad: flag("gcActsAsTouchpad"),
                name,
            }
        })
        .collect();
    later(move || virtual_pad::show(device, &parts));
}

/// Asks the game's block for an element's new settings, giving it the present ones.
extern "C" fn update_configuration(this: Id, _: Sel, element: Id, change: usize) {
    if element == 0 || change == 0 {
        return;
    }
    let all = kept(this, ELEMENT_SETTINGS);
    let mut settings = runtime::send(all, "objectForKey:", &[element]);
    if settings == 0 {
        settings = runtime::send(
            runtime::class_named("GCVirtualControllerElementConfiguration"),
            "new",
            &[],
        );
        counted::autorelease(settings);
    }
    let header = change as *const BlockHeader;
    // SAFETY: the block takes a configuration and gives one back, as Apple's header says.
    let ask: extern "C" fn(usize, Id) -> Id = unsafe { std::mem::transmute((*header).invoke) };
    let changed = ask(change, settings);
    if changed != 0 {
        runtime::send(all, "setObject:forKey:", &[changed, element]);
    }
    redraw(this);
}

/// For a game that draws the controls itself.
extern "C" fn set_button_value(this: Id, _: Sel, value: f64, element: Id) {
    update_button(device_of(this), &string::get(element), value as f32, value > 0.0);
}

extern "C" fn set_pad_position(this: Id, _: Sel, x: f64, y: f64, element: Id) {
    update_dpad(device_of(this), &string::get(element), x as f32, y as f32);
}
