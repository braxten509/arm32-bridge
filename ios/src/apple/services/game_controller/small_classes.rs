//! Apple's lesser controller classes.
//!
//! A view controller that keeps presses for the game, a controller's light and motion, and the
//! old snapshot kinds.
//!
//! Used by `super::register`. Uses `super::INSTANCE_SIZE`,
//! `crate::apple::shared::{counted, object, properties, stubs}` and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: `register` and the methods.

use super::INSTANCE_SIZE;
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{define_property, property_get, property_set};
use crate::apple::shared::stubs;
use crate::apple_objects::runtime::{self, Class, Id, Sel};

const COLOR_PARTS: [&str; 3] = ["gcRed", "gcGreen", "gcBlue"];

/// Registers the classes; the gamepad kinds have to be there already.
pub(super) fn register() {
    let screen = define_class("GCEventViewController", "UIViewController", INSTANCE_SIZE);
    methods(
        screen,
        &[
            ("controllerUserInteractionEnabled", interaction as usize),
            ("setControllerUserInteractionEnabled:", set_interaction as usize),
        ],
    );
    let color = define_class("GCColor", "NSObject", INSTANCE_SIZE);
    methods(
        color,
        &[
            ("initWithRed:green:blue:", color_init as usize),
            ("red", color_red as usize),
            ("green", color_green as usize),
            ("blue", color_blue as usize),
        ],
    );
    class_methods(color, &[("colorWithRed:green:blue:", color_with as usize)]);
    let light = define_class("GCDeviceLight", "NSObject", INSTANCE_SIZE);
    methods(
        light,
        &[("color", light_color as usize), ("setColor:", light_set_color as usize)],
    );
    let motion = define_class("GCMotion", "NSObject", INSTANCE_SIZE);
    methods(
        motion,
        &[
            ("hasAttitude", stubs::return_false as usize),
            ("hasRotationRate", stubs::return_false as usize),
            ("hasAttitudeAndRotationRate", stubs::return_false as usize),
            ("hasGravityAndUserAcceleration", stubs::return_false as usize),
            ("sensorsRequireManualActivation", stubs::return_false as usize),
            ("sensorsActive", stubs::return_false as usize),
        ],
    );
    for (class, parent) in [
        ("GCDirectionalGamepad", "GCMicroGamepad"),
        ("GCMicroGamepadSnapshot", "GCMicroGamepad"),
        ("GCGamepadSnapshot", "GCGamepad"),
        ("GCExtendedGamepadSnapshot", "GCExtendedGamepad"),
    ] {
        define_class(class, parent, INSTANCE_SIZE);
    }
}

define_property!(interaction, set_interaction, "gcUserInteraction", bool, false);
define_property!(light_color, light_set_color, "gcLightColor", id, 0);

extern "C" fn color_with(class: Class, _: Sel, red: f32, green: f32, blue: f32) -> Id {
    let color = color_init(runtime::send(class, "alloc", &[]), 0, red, green, blue);
    counted::autorelease(color)
}

extern "C" fn color_init(this: Id, _: Sel, red: f32, green: f32, blue: f32) -> Id {
    for (key, part) in COLOR_PARTS.into_iter().zip([red, green, blue]) {
        property_set(this, key, u64::from(part.to_bits()));
    }
    this
}

fn color_part(color: Id, index: usize) -> f32 {
    property_get(color, COLOR_PARTS[index]).map_or(0.0, |bits| f32::from_bits(bits as u32))
}

extern "C" fn color_red(this: Id, _: Sel) -> f32 {
    color_part(this, 0)
}

extern "C" fn color_green(this: Id, _: Sel) -> f32 {
    color_part(this, 1)
}

extern "C" fn color_blue(this: Id, _: Sel) -> f32 {
    color_part(this, 2)
}
