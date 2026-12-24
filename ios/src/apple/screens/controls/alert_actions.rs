//! `UIAlertAction`: one button of an alert controller, with the block it runs.
//!
//! Used by `alert_controller` and `super::register`. Uses `super::helpers`, `shared`,
//! `apple_objects::runtime`, and `apple_system::mach`.
//!
//! Main parts, in order: `register`, making and freeing actions, running the handler, and the
//! Objective-C methods.
//!
//! Actions are reference counted: the handler block is let go with the last holder.

use super::helpers::{copied, get_flag, get_id, OBJECT_INSTANCE_SIZE};
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{define_property, property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::apple_system::mach::{block_copy, block_release, BlockHeader};

/// `UIAlertActionStyleCancel` and `UIAlertActionStyleDestructive`.
pub(super) const STYLE_CANCEL: isize = 1;
pub(super) const STYLE_DESTRUCTIVE: isize = 2;

/// Registers `UIAlertAction`.
pub(super) fn register() {
    let class = define_class("UIAlertAction", "NSObject", OBJECT_INSTANCE_SIZE);
    counted::count_class(class);
    class_methods(class, &[("actionWithTitle:style:handler:", action_with as usize)]);
    methods(
        class,
        &[
            ("title", title as usize),
            ("style", style as usize),
            ("isEnabled", enabled as usize),
            ("setEnabled:", set_enabled as usize),
            ("copyWithZone:", copy as usize),
        ],
    );
}

define_property!(enabled, set_enabled_value, "enabled", bool, true);

extern "C" fn action_with(class: Class, _: Sel, title: Id, style: isize, handler: usize) -> Id {
    let this = runtime::alloc_instance(class);
    counted::track(this, clean_up);
    property_set_object(this, "title", copied(title));
    property_set(this, "style", style as u64);
    if handler != 0 {
        property_set(this, "handler", block_copy(handler as *mut _) as u64);
    }
    counted::autorelease(this)
}

fn clean_up(this: Id) {
    if let Some(block) = property_get(this, "handler").filter(|&block| block != 0) {
        property_set(this, "handler", 0);
        block_release(block as usize as *mut _);
    }
    property_set_object(this, "title", 0);
}

/// Runs the action's handler, if it has one.
pub(super) fn run_handler(this: Id) {
    let Some(block) = property_get(this, "handler").filter(|&block| block != 0) else {
        return;
    };
    let block = block as usize;
    let header = block as *const BlockHeader;
    // The handler is a `void (^)(UIAlertAction *)` block, copied when the action was made.
    let invoke: extern "C" fn(usize, Id) = unsafe { std::mem::transmute((*header).invoke) };
    invoke(block, this);
}

extern "C" fn title(this: Id, _: Sel) -> Id {
    get_id(this, "title")
}

extern "C" fn style(this: Id, _: Sel) -> isize {
    property_get(this, "style").unwrap_or(0) as isize
}

/// Also greys or restores the button showing this action, if one is up.
extern "C" fn set_enabled(this: Id, selector: Sel, on: u8) {
    set_enabled_value(this, selector, on);
    let button = get_id(this, "shownButton");
    if button != 0 {
        runtime::send(button, "setEnabled:", &[usize::from(get_flag(this, "enabled", true))]);
    }
}

extern "C" fn copy(this: Id, _: Sel, _zone: usize) -> Id {
    counted::retain(this)
}
