//! `UIPreviewInteraction`, `UIPreviewAction`, `UIPreviewActionGroup`, and view-controller previewing.
//!
//! Used by `super::register` and sibling `peek_overlay`. Uses `super::peek_overlay`, `super::super::helpers`,
//! `screens::touch`, `core_data::collections`, `graphics::{geometry, layers}`, `shared`, `apple_objects::runtime`,
//! and `apple_system::mach`.
//!
//! Main parts, in order: constants, `register`, `UIPreviewAction` and `UIPreviewActionGroup`,
//! `UIPreviewInteraction`, and `UIViewControllerPreviewing`.

use super::peek_overlay::{hide_peek_overlay, register_overlay, show_peek_overlay};
use crate::apple::core_data::collections;
use crate::apple::graphics::geometry::{Point, Rect};
use crate::apple::graphics::layers::send_struct;
use crate::apple::screens::controls::helpers::{copied, get_id, tell, OBJECT_INSTANCE_SIZE};
use crate::apple::screens::touch::point_in_view;
use crate::apple::shared::counted;
use crate::apple::shared::handler_blocks;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::apple_system::mach::BlockHeader;

const HANDLER_KEY: &str = "previewActionHandler";
const RECOGNIZER_KEY: &str = "previewGestureRecognizer";

/// `UIGestureRecognizerState`.
const STATE_BEGAN: usize = 1;
const STATE_CHANGED: usize = 2;
const STATE_ENDED: usize = 3;
const STATE_CANCELLED: usize = 4;
const STATE_FAILED: usize = 5;

const PRESS_SECONDS: f64 = 0.30;

/// Registers `UIPreviewAction`, `UIPreviewActionGroup`, `UIPreviewInteraction`, and previewing hooks.
pub(super) fn register() {
    runtime::on_object_finished(forget);
    register_actions();
    register_interaction();
    register_previewing();
}

fn register_actions() {
    let action = define_class("UIPreviewAction", "NSObject", OBJECT_INSTANCE_SIZE);
    class_methods(action, &[("actionWithTitle:style:handler:", action_make as usize)]);
    methods(
        action,
        &[
            ("title", action_title as usize),
            ("style", action_style as usize),
            ("handler", action_handler as usize),
            ("copyWithZone:", action_copy as usize),
        ],
    );
    let group = define_class("UIPreviewActionGroup", "NSObject", OBJECT_INSTANCE_SIZE);
    class_methods(group, &[("actionGroupWithTitle:style:actions:", group_make as usize)]);
    methods(
        group,
        &[
            ("title", action_title as usize),
            ("style", action_style as usize),
            ("actions", group_actions as usize),
            ("copyWithZone:", group_copy as usize),
        ],
    );
}

fn register_interaction() {
    let interaction = define_class("UIPreviewInteraction", "NSObject", OBJECT_INSTANCE_SIZE);
    methods(
        interaction,
        &[
            ("initWithView:", interaction_init as usize),
            ("view", interaction_view as usize),
            ("delegate", interaction_delegate as usize),
            ("setDelegate:", interaction_set_delegate as usize),
            ("locationInCoordinateSpace:", interaction_location as usize),
            ("cancelInteraction", interaction_cancel as usize),
            ("_previewPressed:", interaction_pressed as usize),
        ],
    );
}

fn register_previewing() {
    let context = define_class("_UIViewControllerPreviewingContext", "NSObject", OBJECT_INSTANCE_SIZE);
    methods(
        context,
        &[
            ("delegate", context_delegate as usize),
            ("sourceView", context_source_view as usize),
            ("sourceRect", context_source_rect as usize),
            ("setSourceRect:", context_set_source_rect as usize),
            (
                "previewingGestureRecognizerForFailureRelationship",
                context_recognizer as usize,
            ),
            ("previewInteractionShouldBegin:", context_should_begin as usize),
            (
                "previewInteraction:didUpdatePreviewTransition:ended:",
                context_did_update_preview as usize,
            ),
            ("previewInteractionDidCancel:", context_did_cancel as usize),
        ],
    );
    register_overlay();
    methods(
        runtime::class_named("UIViewController"),
        &[
            (
                "registerForPreviewingWithDelegate:sourceView:",
                controller_register_previewing as usize,
            ),
            (
                "unregisterForPreviewingWithContext:",
                controller_unregister_previewing as usize,
            ),
        ],
    );
}

// ----- UIPreviewAction and UIPreviewActionGroup -----

extern "C" fn action_make(class: Class, _: Sel, title: Id, style: isize, handler: usize) -> Id {
    let made = runtime::send(runtime::send(class, "alloc", &[]), "init", &[]);
    property_set_object(made, "title", copied(title));
    property_set(made, "style", style as u64);
    handler_blocks::set(made, HANDLER_KEY, handler);
    counted::autorelease(made)
}

extern "C" fn action_title(this: Id, _: Sel) -> Id {
    get_id(this, "title")
}

extern "C" fn action_style(this: Id, _: Sel) -> isize {
    property_get(this, "style").unwrap_or(0) as isize
}

extern "C" fn action_handler(this: Id, _: Sel) -> usize {
    handler_blocks::get(this, HANDLER_KEY)
}

extern "C" fn action_copy(this: Id, _: Sel, _zone: usize) -> Id {
    let class = runtime::class_named("UIPreviewAction");
    let copy = runtime::send(runtime::send(class, "alloc", &[]), "init", &[]);
    property_set_object(copy, "title", copied(get_id(this, "title")));
    property_set(copy, "style", property_get(this, "style").unwrap_or(0));
    handler_blocks::set(copy, HANDLER_KEY, handler_blocks::get(this, HANDLER_KEY));
    copy
}

extern "C" fn group_make(class: Class, _: Sel, title: Id, style: isize, actions: Id) -> Id {
    let made = runtime::send(runtime::send(class, "alloc", &[]), "init", &[]);
    property_set_object(made, "title", copied(title));
    property_set(made, "style", style as u64);
    let kept = collections::array_from(&collections::array_items(actions));
    property_set_object(made, "actions", kept);
    counted::release(kept);
    counted::autorelease(made)
}

extern "C" fn group_actions(this: Id, _: Sel) -> Id {
    let stored = get_id(this, "actions");
    if stored != 0 {
        stored
    } else {
        collections::array_autoreleased(&[])
    }
}

extern "C" fn group_copy(this: Id, _: Sel, _zone: usize) -> Id {
    let class = runtime::class_named("UIPreviewActionGroup");
    let copy = runtime::send(runtime::send(class, "alloc", &[]), "init", &[]);
    property_set_object(copy, "title", copied(get_id(this, "title")));
    property_set(copy, "style", property_get(this, "style").unwrap_or(0));
    let kept = collections::array_from(&collections::array_items(get_id(this, "actions")));
    property_set_object(copy, "actions", kept);
    counted::release(kept);
    copy
}

pub(super) fn invoke_preview_action(action: Id, preview_controller: Id) {
    let block = handler_blocks::copy_for_call(action, HANDLER_KEY);
    if block == 0 {
        return;
    }
    let header = block as *const BlockHeader;
    let invoke: extern "C" fn(usize, Id, Id) = unsafe { std::mem::transmute((*header).invoke) };
    invoke(block, action, preview_controller);
    handler_blocks::release(block);
}

// ----- UIPreviewInteraction -----

extern "C" fn interaction_init(this: Id, _: Sel, view: Id) -> Id {
    if view == 0 {
        counted::release(this);
        return 0;
    }
    property_set(this, "view", view as u64);
    let recognizer = runtime::send(runtime::class_named("UILongPressGestureRecognizer"), "alloc", &[]);
    let recognizer = runtime::send(
        recognizer,
        "initWithTarget:action:",
        &[this, runtime::sel("_previewPressed:")],
    );
    send_struct(recognizer, "setMinimumPressDuration:", PRESS_SECONDS);
    runtime::send(recognizer, "setCancelsTouchesInView:", &[0]);
    runtime::send(view, "addGestureRecognizer:", &[recognizer]);
    property_set_object(this, RECOGNIZER_KEY, recognizer);
    counted::release(recognizer);
    this
}

extern "C" fn interaction_view(this: Id, _: Sel) -> Id {
    property_get(this, "view").unwrap_or(0) as Id
}

extern "C" fn interaction_delegate(this: Id, _: Sel) -> Id {
    property_get(this, "delegate").unwrap_or(0) as Id
}

extern "C" fn interaction_set_delegate(this: Id, _: Sel, delegate: Id) {
    property_set(this, "delegate", delegate as u64);
}

fn recognizer_point(recognizer: Id, target_view: Id) -> Point {
    let selector = runtime::sel("locationInView:");
    let Some(function) = runtime::imp_for(recognizer, selector).filter(|_| recognizer != 0) else {
        return Point::default();
    };
    let ask: extern "C" fn(Id, Sel, Id) -> Point = unsafe { std::mem::transmute(function) };
    ask(recognizer, selector, target_view)
}

extern "C" fn interaction_location(this: Id, _: Sel, space: Id) -> Point {
    let recognizer = get_id(this, RECOGNIZER_KEY);
    let host_view = interaction_view(this, 0);
    if space == 0 || space == host_view {
        return recognizer_point(recognizer, host_view);
    }
    if runtime::is_kind_of(space, runtime::class_named("UIView")) {
        return recognizer_point(recognizer, space);
    }
    let window_point = recognizer_point(recognizer, 0);
    point_in_view(space, window_point)
}

extern "C" fn interaction_cancel(this: Id, _: Sel) {
    let was_active = property_get(this, "previewActive").unwrap_or(0) != 0;
    property_set(this, "previewActive", 0);
    property_set(this, "previewEnded", 0);
    if was_active {
        let delegate = interaction_delegate(this, 0);
        tell(delegate, "previewInteractionDidCancel:", &[this]);
    }
}

fn send_transition(delegate: Id, selector_name: &str, interaction: Id, progress: f64, ended: bool) {
    let selector = runtime::sel(selector_name);
    let Some(function) = runtime::imp_to_tell(delegate, selector)
        .filter(|_| delegate != 0 && runtime::responds(delegate, selector_name))
    else {
        return;
    };
    let call: extern "C" fn(Id, Sel, Id, f64, u8) = unsafe { std::mem::transmute(function) };
    call(delegate, selector, interaction, progress, u8::from(ended));
}

extern "C" fn interaction_pressed(this: Id, _: Sel, recognizer: Id) {
    let delegate = interaction_delegate(this, 0);
    let state = runtime::send(recognizer, "state", &[]);
    match state {
        STATE_BEGAN => {
            let allowed = if delegate != 0 && runtime::responds(delegate, "previewInteractionShouldBegin:") {
                runtime::send(delegate, "previewInteractionShouldBegin:", &[this]) & 0xFF != 0
            } else {
                true
            };
            if !allowed {
                return;
            }
            property_set(this, "previewActive", 1);
            property_set(this, "previewEnded", 0);
            send_transition(
                delegate,
                "previewInteraction:didUpdatePreviewTransition:ended:",
                this,
                0.5,
                false,
            );
            if property_get(this, "previewActive").unwrap_or(0) != 0 {
                property_set(this, "previewEnded", 1);
                send_transition(
                    delegate,
                    "previewInteraction:didUpdatePreviewTransition:ended:",
                    this,
                    1.0,
                    true,
                );
            }
        }
        STATE_CHANGED => {
            if property_get(this, "previewActive").unwrap_or(0) != 0
                && property_get(this, "previewEnded").unwrap_or(0) == 0
            {
                property_set(this, "previewEnded", 1);
                send_transition(
                    delegate,
                    "previewInteraction:didUpdatePreviewTransition:ended:",
                    this,
                    1.0,
                    true,
                );
            }
        }
        STATE_ENDED => {
            if property_get(this, "previewActive").unwrap_or(0) != 0 {
                property_set(this, "previewActive", 0);
                property_set(this, "previewEnded", 0);
                send_transition(
                    delegate,
                    "previewInteraction:didUpdateCommitTransition:ended:",
                    this,
                    1.0,
                    true,
                );
            }
        }
        STATE_CANCELLED | STATE_FAILED => interaction_cancel(this, 0),
        _ => {}
    }
}

// ----- UIViewControllerPreviewing -----

const SOURCE_RECT_KEYS: [&str; 4] = ["sourceRectX", "sourceRectY", "sourceRectWidth", "sourceRectHeight"];

pub(super) extern "C" fn context_delegate(this: Id, _: Sel) -> Id {
    property_get(this, "delegate").unwrap_or(0) as Id
}

extern "C" fn context_source_view(this: Id, _: Sel) -> Id {
    property_get(this, "sourceView").unwrap_or(0) as Id
}

extern "C" fn context_source_rect(this: Id, _: Sel) -> Rect {
    let [x, y, width, height] = SOURCE_RECT_KEYS.map(|key| property_get(this, key).map_or(0.0, f64::from_bits));
    Rect::new(x, y, width, height)
}

extern "C" fn context_set_source_rect(this: Id, _: Sel, area: Rect) {
    let values = [area.origin.x, area.origin.y, area.size.width, area.size.height];
    for (key, value) in SOURCE_RECT_KEYS.into_iter().zip(values) {
        property_set(this, key, value.to_bits());
    }
}

extern "C" fn context_recognizer(this: Id, _: Sel) -> Id {
    let interaction = get_id(this, "previewInteraction");
    if interaction != 0 {
        get_id(interaction, RECOGNIZER_KEY)
    } else {
        0
    }
}

extern "C" fn controller_register_previewing(this: Id, _: Sel, delegate: Id, source_view: Id) -> Id {
    if delegate == 0 || source_view == 0 {
        return 0;
    }
    let context_class = runtime::class_named("_UIViewControllerPreviewingContext");
    let context = runtime::send(runtime::send(context_class, "alloc", &[]), "init", &[]);
    property_set(context, "delegate", delegate as u64);
    property_set(context, "sourceView", source_view as u64);
    let interaction_class = runtime::class_named("UIPreviewInteraction");
    let allocated = runtime::send(interaction_class, "alloc", &[]);
    let interaction = runtime::send(allocated, "initWithView:", &[source_view]);
    runtime::send(interaction, "setDelegate:", &[context]);
    property_set_object(context, "previewInteraction", interaction);
    counted::release(interaction);

    let mut list = collections::array_items(get_id(this, "previewingContexts"));
    list.push(context);
    let kept = collections::array_from(&list);
    property_set_object(this, "previewingContexts", kept);
    counted::release(kept);
    counted::release(context);
    context
}

extern "C" fn controller_unregister_previewing(this: Id, _: Sel, context: Id) {
    if context == 0 {
        return;
    }
    let interaction = get_id(context, "previewInteraction");
    if interaction != 0 {
        detach_recognizer(interaction);
        property_set_object(context, "previewInteraction", 0);
    }
    let mut list = collections::array_items(get_id(this, "previewingContexts"));
    list.retain(|&entry| entry != context);
    let kept = collections::array_from(&list);
    property_set_object(this, "previewingContexts", kept);
    counted::release(kept);
}

extern "C" fn context_should_begin(this: Id, _: Sel, _interaction: Id) -> bool {
    context_delegate(this, 0) != 0
}

extern "C" fn context_did_update_preview(this: Id, _: Sel, interaction: Id, _progress: f64, ended: u8) {
    if ended & 1 == 0 {
        return;
    }
    let delegate = context_delegate(this, 0);
    let source_view = context_source_view(this, 0);
    let point = interaction_location(interaction, 0, source_view);
    let selector = runtime::sel("previewingContext:viewControllerForLocation:");
    let Some(function) = runtime::imp_to_tell(delegate, selector)
        .filter(|_| delegate != 0 && runtime::responds(delegate, "previewingContext:viewControllerForLocation:"))
    else {
        return;
    };
    let ask: extern "C" fn(Id, Sel, Id, Point) -> Id = unsafe { std::mem::transmute(function) };
    let preview_controller = ask(delegate, selector, this, point);
    if preview_controller != 0 {
        show_peek_overlay(this, preview_controller);
    }
}

extern "C" fn context_did_cancel(this: Id, _: Sel, _interaction: Id) {
    hide_peek_overlay(this);
}

fn detach_recognizer(interaction: Id) {
    let recognizer = get_id(interaction, RECOGNIZER_KEY);
    let host_view = interaction_view(interaction, 0);
    if recognizer != 0 && host_view != 0 {
        runtime::send(host_view, "removeGestureRecognizer:", &[recognizer]);
    }
    property_set_object(interaction, RECOGNIZER_KEY, 0);
}

fn forget(object: Id) {
    handler_blocks::set(object, HANDLER_KEY, 0);
}
