//! `UIKeyCommand` (keyboard shortcuts) and `UIPointerInteraction` (a mouse or trackpad pointer).
//!
//! Both are for iPads with a keyboard or a mouse. A phone has neither, so the objects keep what the
//! game gives them and answer it back, and nothing ever triggers a shortcut or moves a pointer.
//!
//! Used by `super::register`. Uses `super::helpers`, `crate::apple::shared` and
//! `crate::apple_objects::runtime`.
//!
//! Main parts, in order: `register`, key commands, and pointer regions and styles.

use super::helpers::{copied, OBJECT_INSTANCE_SIZE};
use crate::apple::graphics::geometry::{Point, Rect};
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple::shared::stored_settings::{stored_settings, Setting};
use crate::apple::shared::stubs;
use crate::apple_objects::runtime::{self, Class, Id, Sel};

/// Where a pointer region keeps its rectangle: after the object's class pointer.
const REGION_RECT_OFFSET: usize = 8;
const REGION_INSTANCE_SIZE: usize = REGION_RECT_OFFSET + std::mem::size_of::<Rect>();

/// Registers the shortcut and pointer classes.
pub(super) fn register() {
    define_class("UIMenuElement", "NSObject", OBJECT_INSTANCE_SIZE);
    define_class("UICommand", "UIMenuElement", OBJECT_INSTANCE_SIZE);
    let command = define_class("UIKeyCommand", "UICommand", OBJECT_INSTANCE_SIZE);
    class_methods(
        command,
        &[
            ("keyCommandWithInput:modifierFlags:action:", command_with as usize),
            (
                "keyCommandWithInput:modifierFlags:action:discoverabilityTitle:",
                command_with_title as usize,
            ),
        ],
    );
    methods(
        command,
        &[
            ("input", command_input as usize),
            ("modifierFlags", command_modifiers as usize),
            ("action", command_action as usize),
        ],
    );
    stored_settings(
        command,
        &[
            ("discoverabilityTitle", Setting::Copied),
            ("image", Setting::Object),
            ("attributes", Setting::Integer(0)),
            ("state", Setting::Integer(0)),
            ("wantsPriorityOverSystemBehavior", Setting::Flag(false)),
            ("allowsAutomaticLocalization", Setting::Flag(true)),
            ("allowsAutomaticMirroring", Setting::Flag(true)),
        ],
    );

    let interaction = define_class("UIPointerInteraction", "NSObject", OBJECT_INSTANCE_SIZE);
    methods(
        interaction,
        &[
            ("initWithDelegate:", interaction_init as usize),
            ("invalidate", stubs::return_nothing as usize),
        ],
    );
    stored_settings(
        interaction,
        &[
            ("delegate", Setting::Weak),
            ("view", Setting::Weak),
            ("enabled", Setting::Flag(true)),
            ("isEnabled", Setting::Flag(true)),
        ],
    );
    let region = define_class("UIPointerRegion", "NSObject", REGION_INSTANCE_SIZE);
    class_methods(region, &[("regionWithRect:identifier:", region_with as usize)]);
    methods(
        region,
        &[
            ("rect", region_rect as usize),
            ("identifier", region_identifier as usize),
            ("containsPoint:", region_contains as usize),
        ],
    );
    let style = define_class("UIPointerStyle", "NSObject", OBJECT_INSTANCE_SIZE);
    class_methods(
        style,
        &[
            ("hiddenPointerStyle", plain_style as usize),
            ("systemPointerStyle", plain_style as usize),
            ("styleWithEffect:shape:", style_with as usize),
            ("styleWithShape:constrainedAxes:", style_with as usize),
        ],
    );
}

fn new_command(class: Class, input: Id, modifiers: isize, action: Sel) -> Id {
    let command = runtime::alloc_instance(class);
    property_set_object(command, "input", copied(input));
    property_set(command, "modifierFlags", modifiers as u64);
    property_set(command, "action", action as u64);
    command
}

extern "C" fn command_with(class: Class, _: Sel, input: Id, modifiers: isize, action: Sel) -> Id {
    counted::autorelease(new_command(class, input, modifiers, action))
}

extern "C" fn command_with_title(class: Class, _: Sel, input: Id, modifiers: isize, action: Sel, title: Id) -> Id {
    let command = new_command(class, input, modifiers, action);
    runtime::send(command, "setDiscoverabilityTitle:", &[title]);
    counted::autorelease(command)
}

extern "C" fn command_input(this: Id, _: Sel) -> Id {
    property_get(this, "input").unwrap_or(0) as Id
}

extern "C" fn command_modifiers(this: Id, _: Sel) -> isize {
    property_get(this, "modifierFlags").unwrap_or(0) as isize
}

extern "C" fn command_action(this: Id, _: Sel) -> Sel {
    property_get(this, "action").unwrap_or(0) as Sel
}

extern "C" fn interaction_init(this: Id, _: Sel, delegate: Id) -> Id {
    if this != 0 {
        runtime::send(this, "setDelegate:", &[delegate]);
    }
    this
}

extern "C" fn region_with(class: Class, _: Sel, rect: Rect, identifier: Id) -> Id {
    let region = runtime::alloc_instance(class);
    unsafe { *((region + REGION_RECT_OFFSET) as *mut Rect) = rect };
    property_set_object(region, "identifier", identifier);
    counted::autorelease(region)
}

extern "C" fn region_rect(this: Id, _: Sel) -> Rect {
    unsafe { *((this + REGION_RECT_OFFSET) as *const Rect) }
}

extern "C" fn region_identifier(this: Id, _: Sel) -> Id {
    property_get(this, "identifier").unwrap_or(0) as Id
}

extern "C" fn region_contains(this: Id, selector: Sel, point: Point) -> bool {
    let Rect { origin, size } = region_rect(this, selector);
    (origin.x..origin.x + size.width).contains(&point.x) && (origin.y..origin.y + size.height).contains(&point.y)
}

extern "C" fn plain_style(class: Class, _: Sel) -> Id {
    counted::autorelease(runtime::alloc_instance(class))
}

extern "C" fn style_with(class: Class, selector: Sel, _effect_or_shape: Id, _shape_or_axes: Id) -> Id {
    plain_style(class, selector)
}
