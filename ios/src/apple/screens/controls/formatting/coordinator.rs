//! `UITextFormattingCoordinator`: a formatting panel for a program that keeps its own text, told as conversions.
//!
//! Used by `super::register`. Uses `super::{applying, panel, values}`, `super::super::helpers`, `screens::typing`,
//! `shared::answer_blocks` and `apple_objects::runtime`.
//!
//! Main parts, in order: `register`, one for each scene, showing the panel, and passing changes on.

use std::sync::Mutex;

use super::{applying, values};
use crate::apple::screens::controls::helpers::{get_id, new_object, presenter};
use crate::apple::screens::typing;
use crate::apple::shared::answer_blocks::converting_block;
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

/// The panel a coordinator has up: the controller and the coordinator; 0 while none is.
static SHOWN: Mutex<[Id; 2]> = Mutex::new([0; 2]);

fn shown() -> std::sync::MutexGuard<'static, [Id; 2]> {
    SHOWN.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

pub(super) fn register() {
    let class = define_class("UITextFormattingCoordinator", "NSObject", 8);
    class_methods(
        class,
        &[
            ("textFormattingCoordinatorForWindowScene:", for_scene as usize),
            ("isFontPanelVisible", is_visible as usize),
            ("toggleFontPanel:", toggle as usize),
        ],
    );
    methods(
        class,
        &[
            ("initWithWindowScene:", init_with_scene as usize),
            ("delegate", delegate as usize),
            ("setDelegate:", set_delegate as usize),
            ("setSelectedAttributes:isMultiple:", set_selected as usize),
            ("textFormattingViewController:didChangeValue:", did_change as usize),
            ("textFormattingDidFinish:", did_finish as usize),
        ],
    );
}

extern "C" fn init_with_scene(this: Id, _: Sel, scene: Id) -> Id {
    property_set(this, "windowScene", scene as u64);
    if scene != 0 {
        property_set_object(scene, "textFormattingCoordinator", this);
    }
    this
}

extern "C" fn for_scene(class: Class, _: Sel, scene: Id) -> Id {
    if scene != 0 {
        if let Some(known) = property_get(scene, "textFormattingCoordinator").filter(|&known| known != 0) {
            return known as Id;
        }
    }
    let made = init_with_scene(runtime::alloc_instance(class), 0, scene);
    counted::autorelease(made)
}

extern "C" fn delegate(this: Id, _: Sel) -> Id {
    get_id(this, "delegate")
}

extern "C" fn set_delegate(this: Id, _: Sel, delegate: Id) {
    property_set(this, "delegate", delegate as u64);
}

extern "C" fn is_visible(_: Class, _: Sel) -> bool {
    shown()[0] != 0
}

fn close() {
    let [controller, coordinator] = std::mem::take(&mut *shown());
    if controller != 0 {
        runtime::send(controller, "dismissViewControllerAnimated:completion:", &[1, 0]);
        counted::release(controller);
        counted::release(coordinator);
    }
}

extern "C" fn toggle(class: Class, _: Sel, _sender: Id) {
    if shown()[0] != 0 {
        close();
        return;
    }
    let mut text = 0;
    typing::with_responder(|responder| text = responder);
    // A text view that formats itself has its own panel.
    if text != 0 && applying::may_format(text) {
        let name = match super::panel::shown_for(text) {
            0 => "_showTextFormatting:",
            _ => "textFormattingDidFinish:",
        };
        runtime::send(text, name, &[super::panel::shown_for(text)]);
        return;
    }
    let presenter = presenter();
    if presenter == 0 {
        return;
    }
    let scene = runtime::send(runtime::send(presenter, "view", &[]), "window", &[]);
    let scene = if scene == 0 {
        0
    } else {
        runtime::send(scene, "windowScene", &[])
    };
    let coordinator = counted::retain(for_scene(class, 0, scene));
    let controller = new_object("UITextFormattingViewController");
    runtime::send(controller, "setDelegate:", &[coordinator]);
    let selected = get_id(coordinator, "selectedAttributes");
    if selected != 0 {
        let descriptor = values::new("FormattingDescriptor");
        values::describe_runs(descriptor, &[selected]);
        runtime::send(controller, "setFormattingDescriptor:", &[descriptor]);
        counted::release(descriptor);
    }
    *shown() = [controller, coordinator];
    let parts = [controller, 1, 0];
    runtime::send(presenter, "presentViewController:animated:completion:", &parts);
}

extern "C" fn set_selected(this: Id, _: Sel, attributes: Id, _multiple: bool) {
    property_set_object(this, "selectedAttributes", attributes);
    let [controller, coordinator] = *shown();
    if coordinator == this && attributes != 0 {
        let descriptor = values::new("FormattingDescriptor");
        values::describe_runs(descriptor, &[attributes]);
        runtime::send(controller, "setFormattingDescriptor:", &[descriptor]);
        counted::release(descriptor);
    }
}

extern "C" fn did_change(this: Id, _: Sel, controller: Id, value: Id) {
    let delegate = delegate(this, 0);
    let name = "updateTextAttributesWithConversionHandler:";
    if delegate == 0 || !runtime::responds(delegate, name) {
        return;
    }
    counted::retain(value);
    counted::retain(controller);
    let held = Held([value, controller]);
    let handler = converting_block(Box::new(move |attributes| {
        let [value, controller] = held.0;
        match applying::told_change(value, controller) {
            Some(change) => applying::converted(attributes, &change),
            None => attributes,
        }
    }));
    runtime::send(delegate, name, &[handler]);
    crate::apple_system::mach::block_release(handler as *mut _);
}

/// What a handler keeps while the program may still call it.
struct Held([Id; 2]);

impl Drop for Held {
    fn drop(&mut self) {
        for object in self.0 {
            counted::release(object);
        }
    }
}

extern "C" fn did_finish(_: Id, _: Sel, controller: Id) {
    if shown()[0] == controller {
        close();
    }
}
