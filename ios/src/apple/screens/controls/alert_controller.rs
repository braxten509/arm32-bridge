//! `UIAlertController`: alerts and action sheets with actions and text fields.
//!
//! Used by `super::register`; `views::presentation` shows and hides it over the window instead of
//! sliding a screen in. Uses `super::{alert_actions, alert_drawing, alerts, fonts, helpers}`,
//! `core_data::{collections, run_loop}`, `graphics::geometry`, `shared`, and
//! `apple_objects::runtime`.
//!
//! Main parts, in order: constants, `register`, making an alert, its actions and fields, drawing
//! it, answering it, and the view behind it.
//!
//! The drawing is the one `UIAlertView` and `UIActionSheet` use. Choosing an action dismisses the
//! alert and then runs the handler.

use super::alert_actions::{run_handler, STYLE_CANCEL, STYLE_DESTRUCTIVE};
use super::alert_drawing::{self, alert_draw, alert_redraw};
use super::alert_looks::{fill_preferred, NEWER_DESTRUCTIVE};
use super::alerts::{with_buttons, Buttons};
use super::fonts::{font, BOLD_FONT, SYSTEM_FONT};
use super::helpers::{copied, get_id, new_view_named, text_of, view_class, OBJECT_INSTANCE_SIZE};
use crate::apple::core_data::system_version::newer_looks;
use crate::apple::core_data::{collections, run_loop};
use crate::apple::graphics::geometry::Rect;
use crate::apple::screens::traits::{shade_color, Shade};
use crate::apple::screens::views::{allows_cross_shape, view_state};
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{
    define_property, property_get, property_set, property_set_new, property_set_object,
};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

/// `UIAlertControllerStyleActionSheet`; 1 is an alert.
const SHEET: isize = 0;
/// The pause before a chosen action's handler runs, while the alert goes away.
const DISMISS_SECONDS: f64 = 0.25;
const BUTTON_TEXT_SIZE: f64 = 17.0;
const DESTRUCTIVE_COLOR: Shade = ([1.0, 0.231, 0.188, 1.0], [1.0, 0.271, 0.227, 1.0]);

/// Registers `UIAlertController` and the view that draws it.
pub(super) fn register() {
    let class = define_class("UIAlertController", "UIViewController", OBJECT_INSTANCE_SIZE);
    counted::count_class(class);
    class_methods(
        class,
        &[("alertControllerWithTitle:message:preferredStyle:", alert_with as usize)],
    );
    methods(
        class,
        &[
            ("loadView", load_view as usize),
            ("title", title as usize),
            ("setTitle:", set_title as usize),
            ("message", message as usize),
            ("setMessage:", set_message as usize),
            ("preferredStyle", preferred_style as usize),
            ("actions", actions as usize),
            ("addAction:", add_action as usize),
            ("preferredAction", preferred_action as usize),
            ("setPreferredAction:", set_preferred_action as usize),
            ("addTextFieldWithConfigurationHandler:", add_text_field as usize),
            ("textFields", text_fields as usize),
            ("contentViewController", content_controller as usize),
            ("setContentViewController:", set_content_controller as usize),
            ("attributedTitle", attributed_title as usize),
            ("setAttributedTitle:", set_attributed_title as usize),
            ("attributedMessage", attributed_message as usize),
            ("setAttributedMessage:", set_attributed_message as usize),
            ("popoverPresentationController", no_popover as usize),
            ("gamebridgeShowOverlay", show as usize),
            ("gamebridgeHideOverlay", hide as usize),
        ],
    );
    let view = view_class("GameBridgeAlertControllerView", "UIView");
    methods(
        view,
        &[
            ("gamebridgeAlertButton:", button_tapped as usize),
            ("gamebridgeAlertTextChanged:", text_changed as usize),
            ("gamebridgeAlertReturn:", return_pressed as usize),
            ("touchesBegan:withEvent:", swallow as usize),
            ("touchesMoved:withEvent:", swallow as usize),
            ("touchesEnded:withEvent:", touches_ended as usize),
            ("touchesCancelled:withEvent:", swallow as usize),
            ("layoutSubviews", view_layout_subviews as usize),
        ],
    );
}

extern "C" fn alert_with(class: Class, _: Sel, title: Id, message: Id, style: isize) -> Id {
    let this = runtime::alloc_instance(class);
    counted::track(this, clean_up);
    property_set_object(this, "title", copied(title));
    property_set_object(this, "message", copied(message));
    property_set(this, "alertStyle", style as u64);
    counted::autorelease(this)
}

fn clean_up(this: Id) {
    runtime::send(this, "setView:", &[0]);
    for key in [
        "title",
        "message",
        "alertActions",
        "textFields",
        "contentViewController",
        "attributedTitle",
        "attributedMessage",
    ] {
        property_set_object(this, key, 0);
    }
}

extern "C" fn title(this: Id, _: Sel) -> Id {
    get_id(this, "title")
}

extern "C" fn set_title(this: Id, _: Sel, title: Id) {
    property_set_object(this, "title", copied(title));
    redraw(this);
}

extern "C" fn message(this: Id, _: Sel) -> Id {
    get_id(this, "message")
}

extern "C" fn set_message(this: Id, _: Sel, message: Id) {
    property_set_object(this, "message", copied(message));
    redraw(this);
}

extern "C" fn preferred_style(this: Id, _: Sel) -> isize {
    property_get(this, "alertStyle").unwrap_or(0) as isize
}

fn action_list(this: Id) -> Vec<Id> {
    collections::array_items(get_id(this, "alertActions"))
}

extern "C" fn actions(this: Id, _: Sel) -> Id {
    collections::array_from(&action_list(this))
}

fn is_cancel(action: Id) -> bool {
    runtime::send(action, "style", &[]) as isize == STYLE_CANCEL
}

extern "C" fn add_action(this: Id, _: Sel, action: Id) {
    if action == 0 {
        return;
    }
    let mut list = action_list(this);
    if is_cancel(action) && list.iter().any(|&other| is_cancel(other)) {
        collections::raise_named(
            "NSInternalInconsistencyException",
            "UIAlertController can only have one action with a style of UIAlertActionStyleCancel".to_string(),
        );
        return;
    }
    list.push(action);
    property_set_new(this, "alertActions", collections::array_from(&list));
    redraw(this);
}

extern "C" fn preferred_action(this: Id, _: Sel) -> Id {
    get_id(this, "preferredAction")
}

/// The action is one the controller holds already, so it is not kept a second time.
extern "C" fn set_preferred_action(this: Id, _: Sel, action: Id) {
    property_set(this, "preferredAction", action as u64);
    redraw(this);
}

extern "C" fn add_text_field(this: Id, _: Sel, configure: usize) {
    if preferred_style(this, 0) == SHEET {
        collections::raise_named(
            "NSInternalInconsistencyException",
            "Text fields can only be added to an alert controller of style UIAlertControllerStyleAlert".to_string(),
        );
        return;
    }
    let field = new_view_named("UITextField", Rect::default());
    let mut fields = collections::array_items(get_id(this, "textFields"));
    fields.push(field);
    property_set_new(this, "textFields", collections::array_from(&fields));
    if configure != 0 {
        // The configuration block is a `void (^)(UITextField *)`, run at once.
        let header = configure as *const crate::apple_system::mach::BlockHeader;
        let invoke: extern "C" fn(usize, Id) = unsafe { std::mem::transmute((*header).invoke) };
        invoke(configure, field);
    }
}

extern "C" fn text_fields(this: Id, _: Sel) -> Id {
    let fields = get_id(this, "textFields");
    if fields == 0 {
        0
    } else {
        collections::array_from(&collections::array_items(fields))
    }
}

// Apple's own keys that many apps set through `setValue:forKey:`: a screen of the app inside the box, and styled text.
define_property!(
    content_controller,
    keep_content_controller,
    "contentViewController",
    id,
    0
);
define_property!(attributed_title, keep_attributed_title, "attributedTitle", id, 0);
define_property!(attributed_message, keep_attributed_message, "attributedMessage", id, 0);

extern "C" fn set_content_controller(this: Id, selector: Sel, controller: Id) {
    keep_content_controller(this, selector, controller);
    redraw(this);
}

/// The box shows the words of styled text, without the style.
extern "C" fn set_attributed_title(this: Id, selector: Sel, text: Id) {
    keep_attributed_title(this, selector, text);
    set_title(this, selector, runtime::send(text, "string", &[]));
}

extern "C" fn set_attributed_message(this: Id, selector: Sel, text: Id) {
    keep_attributed_message(this, selector, text);
    set_message(this, selector, runtime::send(text, "string", &[]));
}

extern "C" fn no_popover(_this: Id, _: Sel) -> Id {
    0
}

extern "C" fn load_view(this: Id, _: Sel) {
    let view = new_view_named("GameBridgeAlertControllerView", Rect::default());
    property_set(view, "alertOwner", this as u64);
    runtime::send(this, "setView:", &[view]);
}

/// The actions in the order their buttons are shown: cancel first of two side by side, else last.
fn shown_order(this: Id) -> Vec<Id> {
    let mut list = action_list(this);
    let side_by_side = list.len() == 2 && preferred_style(this, 0) != SHEET;
    if let Some(at) = list.iter().position(|&action| is_cancel(action)) {
        let cancel = list.remove(at);
        if side_by_side {
            list.insert(0, cancel);
        } else {
            list.push(cancel);
        }
    }
    list
}

/// Draws the alert over the window from the controller's present state.
fn draw(this: Id) {
    draw_inner(this, false);
}

fn draw_inner(this: Id, is_relayout: bool) {
    let view = runtime::send(this, "view", &[]);
    let order = shown_order(this);
    let destructive = |action: &Id| runtime::send(*action, "style", &[]) as isize == STYLE_DESTRUCTIVE;
    let titles: Vec<String> = order
        .iter()
        .map(|&action| text_of(runtime::send(action, "title", &[])))
        .collect();
    let cancel = order.iter().position(|&action| is_cancel(action));
    let buttons = Buttons {
        titles: titles.clone(),
        cancel: cancel.map_or(-1, |at| at as isize),
        destructive: order.iter().position(destructive).map_or(-1, |at| at as isize),
        // No delegate decides whether the first other button is enabled.
        first_other: -1,
    };
    with_buttons(view, |kept| *kept = buttons);
    property_set(view, "title", get_id(this, "title") as u64);
    property_set(view, "message", get_id(this, "message") as u64);
    property_set(view, "textFields", get_id(this, "textFields") as u64);
    property_set(view, "contentController", content_controller(this, 0) as u64);
    property_set_new(view, "alertOrder", collections::array_from(&order));
    let sheet = preferred_style(this, 0) == SHEET;
    if !is_relayout {
        crate::log!(
            "alert controller shown: title \"{}\", message \"{}\", actions {titles:?}",
            text_of(get_id(this, "title")),
            text_of(get_id(this, "message"))
        );
    }
    let drawn = if is_relayout {
        alert_redraw(view, sheet)
    } else {
        alert_draw(view, sheet)
    };
    if !drawn {
        if !is_relayout {
            crate::log!("alert controller: no window to show it in, so it is not drawn");
        }
        return;
    }
    let preferred = preferred_action(this, 0);
    let shown = collections::array_items(get_id(view, "shownButtons"));
    for (&action, &button) in order.iter().zip(&shown) {
        if destructive(&action) {
            let red = if newer_looks() {
                NEWER_DESTRUCTIVE
            } else {
                DESTRUCTIVE_COLOR
            };
            runtime::send(button, "setTitleColor:forState:", &[shade_color(red), 0]);
        }
        if preferred != 0 {
            let weight = if action == preferred { BOLD_FONT } else { SYSTEM_FONT };
            let label = runtime::send(button, "titleLabel", &[]);
            runtime::send(label, "setFont:", &[font(weight, BUTTON_TEXT_SIZE)]);
        }
        if newer_looks() && action == preferred {
            fill_preferred(button);
        }
        let enabled = runtime::send(action, "isEnabled", &[]) & 0xFF != 0;
        runtime::send(button, "setEnabled:", &[usize::from(enabled)]);
        property_set(action, "shownButton", button as u64);
    }
}

fn redraw(this: Id) {
    if property_get(this, "overlayShown") == Some(1) {
        draw(this);
    }
}

extern "C" fn show(this: Id, _: Sel) {
    property_set(this, "overlayShown", 1);
    draw(this);
}

extern "C" fn hide(this: Id, _: Sel) {
    property_set(this, "overlayShown", 0);
    for action in action_list(this) {
        property_set(action, "shownButton", 0);
    }
    for field in collections::array_items(get_id(this, "textFields")) {
        runtime::send(field, "resignFirstResponder", &[]);
    }
    let view = runtime::send(this, "view", &[]);
    runtime::send(view, "removeFromSuperview", &[]);
}

/// Dismisses the alert and runs `action`'s handler once it has gone.
fn choose(view: Id, action: Id) {
    let this = get_id(view, "alertOwner");
    if this == 0 || action == 0 || property_get(this, "overlayShown") != Some(1) {
        return;
    }
    // Both live until the handler has run, even if the game lets go of the alert.
    counted::retain(this);
    counted::retain(action);
    runtime::send(this, "dismissViewControllerAnimated:completion:", &[1, 0]);
    run_loop::post_after(
        DISMISS_SECONDS,
        Box::new(move || {
            run_handler(action);
            counted::release(action);
            counted::release(this);
        }),
    );
}

extern "C" fn button_tapped(this: Id, _: Sel, button: Id) {
    let index = runtime::send(button, "tag", &[]);
    let order = collections::array_items(get_id(this, "alertOrder"));
    if let Some(&action) = order.get(index) {
        choose(this, action);
    }
}

extern "C" fn text_changed(_this: Id, _: Sel, _field: Id) {}

/// Return in a text field chooses the preferred action, or the only one besides cancel, if it is enabled.
extern "C" fn return_pressed(this: Id, _: Sel, _field: Id) {
    let action = match preferred_action(get_id(this, "alertOwner"), 0) {
        0 => {
            let order = collections::array_items(get_id(this, "alertOrder"));
            let enabled = |index: usize| {
                order
                    .get(index)
                    .is_some_and(|&action| runtime::send(action, "isEnabled", &[]) & 0xFF != 0)
            };
            let buttons = with_buttons(this, |buttons| buttons.clone());
            let index = buttons.pressed_by_return(enabled);
            index.and_then(|index| order.get(index).copied()).unwrap_or(0)
        }
        preferred => preferred,
    };
    if action != 0 && runtime::send(action, "isEnabled", &[]) & 0xFF != 0 {
        choose(this, action);
    }
}

/// Keeps touches on the alert from reaching the game underneath.
extern "C" fn swallow(_this: Id, _: Sel, _touches: Id, _event: Id) {}

/// A tap outside an action sheet chooses its cancel action.
extern "C" fn touches_ended(this: Id, _: Sel, touches: Id, _event: Id) {
    let owner = get_id(this, "alertOwner");
    if owner == 0 || preferred_style(owner, 0) != SHEET {
        return;
    }
    let touched = runtime::send(touches, "anyObject", &[]);
    if touched == 0 || runtime::send(touched, "view", &[]) != this {
        return;
    }
    if let Some(cancel) = action_list(owner).into_iter().find(|&action| is_cancel(action)) {
        choose(this, cancel);
    }
}

extern "C" fn view_layout_subviews(view: Id, _: Sel) {
    super::refresh(view);
    super::place_children(view);
    if !allows_cross_shape() || view_state(view).superview == 0 || !alert_drawing::needs_relayout(view) {
        return;
    }
    let owner = get_id(view, "alertOwner");
    if owner != 0 && property_get(owner, "overlayShown") == Some(1) {
        draw_inner(owner, true);
    }
}
