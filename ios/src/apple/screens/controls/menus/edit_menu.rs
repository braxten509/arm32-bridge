//! `UIEditMenuInteraction` and the older `UIMenuController`: a program's own cut, copy and paste menus.
//!
//! Used by `super::register`. Uses `super::{edit_bar, animators, text_commands}`, `core_data::foundation` for the older
//! class's notices, `shared` and `apple_objects::runtime`.
//!
//! Main parts, in order: `register`, the interaction, its configuration, and the older controller.

use super::animators::tell_with_animator;
use super::showing::place_in_window;
use super::text_commands::{suggested, Command};
use super::{edit_bar, text_commands};
use crate::apple::core_data::{collections, foundation};
use crate::apple::graphics::geometry::{Point, Rect};
use crate::apple::screens::controls::helpers::{get_float, get_id, later, set_float, text_of};
use crate::apple::screens::touch::view_to_window;
use crate::apple::screens::views::{convert_rect, first_responder_for, window_of};
use crate::apple::shared::counted;
use crate::apple::shared::described::Kind::{Copied, Whole};
use crate::apple::shared::described::{describe, Described, BARE};
use crate::apple::shared::object::{class_methods, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

const SECONDS: f64 = 0.15;
/// `UIEditMenuArrowDirectionUp`: the arrow points up, so the menu lies below.
const ARROW_UP: usize = 1;
const OPEN: &str = "openConfiguration";

const CLASSES: &[Described] = &[Described {
    name: "UIEditMenuConfiguration",
    properties: &[("identifier", Copied), ("preferredArrowDirection", Whole(0))],
    ..BARE
}];

pub(super) fn register() {
    describe(CLASSES);
    let configuration = runtime::class_named("UIEditMenuConfiguration");
    class_methods(
        configuration,
        &[("configurationWithIdentifier:sourcePoint:", configuration_at as usize)],
    );
    methods(configuration, &[("sourcePoint", source_point as usize)]);
    methods(
        runtime::class_named("UIEditMenuInteraction"),
        &[
            ("willMoveToView:", will_move as usize),
            ("didMoveToView:", did_move as usize),
            ("presentEditMenuWithConfiguration:", present as usize),
            ("dismissMenu", dismiss as usize),
            ("reloadVisibleMenu", reload as usize),
            ("updateVisibleMenuPositionAnimated:", update_place as usize),
            ("locationInView:", location as usize),
        ],
    );
    methods(
        runtime::class_named("UIMenuController"),
        &[
            ("isMenuVisible", is_visible as usize),
            ("setMenuVisible:", set_visible as usize),
            ("setMenuVisible:animated:", set_visible_animated as usize),
            ("setTargetRect:inView:", set_target as usize),
            ("showMenuFromView:rect:", show_from as usize),
            ("hideMenu", hide as usize),
            ("hideMenuFromView:", hide_from as usize),
            ("menuFrame", menu_frame as usize),
            ("update", update as usize),
        ],
    );
}

// ----- The interaction -----

fn delegate_of(this: Id) -> Id {
    runtime::send(this, "delegate", &[])
}

fn view_of(this: Id) -> Id {
    property_get(this, "view").unwrap_or(0) as Id
}

extern "C" fn will_move(this: Id, selector: Sel, _view: Id) {
    dismiss(this, selector);
}

extern "C" fn did_move(this: Id, _: Sel, view: Id) {
    property_set(this, "view", view as u64);
}

extern "C" fn configuration_at(class: Class, _: Sel, identifier: Id, point: Point) -> Id {
    let made = runtime::send(runtime::send(class, "alloc", &[]), "init", &[]);
    runtime::send(made, "setIdentifier:", &[identifier]);
    set_float(made, "source.x", point.x);
    set_float(made, "source.y", point.y);
    counted::autorelease(made)
}

extern "C" fn source_point(this: Id, _: Sel) -> Point {
    Point {
        x: get_float(this, "source.x", 0.0),
        y: get_float(this, "source.y", 0.0),
    }
}

/// What the menu lies above, in the view: the delegate's answer, or the source point.
fn target(this: Id, configuration: Id) -> Rect {
    let (delegate, name) = (delegate_of(this), "editMenuInteraction:targetRectForConfiguration:");
    let selector = runtime::sel(name);
    if delegate != 0 && runtime::responds(delegate, name) {
        if let Some(imp) = runtime::imp_to_tell(delegate, selector) {
            let ask: extern "C" fn(Id, Sel, Id, Id) -> Rect = unsafe { std::mem::transmute(imp) };
            return ask(delegate, selector, this, configuration);
        }
    }
    let point = source_point(configuration, 0);
    Rect::new(point.x, point.y, 0.0, 0.0)
}

extern "C" fn present(this: Id, selector: Sel, configuration: Id) {
    let (view, delegate) = (view_of(this), delegate_of(this));
    if configuration == 0 || window_of(view) == 0 {
        return;
    }
    dismiss(this, selector);
    let commands = suggested(view, &[]);
    let name = "editMenuInteraction:menuForConfiguration:suggestedActions:";
    let menu = match delegate != 0 && runtime::responds(delegate, name) {
        true => runtime::send(
            delegate,
            name,
            &[this, configuration, collections::array_from(&commands)],
        ),
        false => text_commands::menu_with(&commands),
    };
    if menu == 0 {
        return;
    }
    let place = convert_rect(view_to_window(view), target(this, configuration));
    counted::retain(this);
    counted::retain(configuration);
    let closing = move || {
        let name = "editMenuInteraction:willDismissMenuForConfiguration:animator:";
        tell_with_animator(delegate_of(this), name, this, configuration, SECONDS);
        property_set_object(this, OPEN, 0);
        later(move || {
            counted::release(configuration);
            counted::release(this);
        });
    };
    let name = "editMenuInteraction:willPresentMenuForConfiguration:animator:";
    tell_with_animator(delegate, name, this, configuration, SECONDS);
    edit_bar::put_next_below(runtime::send(configuration, "preferredArrowDirection", &[]) == ARROW_UP);
    if edit_bar::show(menu, view, window_of(view), place, Box::new(closing)) {
        property_set_object(this, OPEN, configuration);
    }
}

extern "C" fn dismiss(this: Id, _: Sel) {
    if get_id(this, OPEN) != 0 {
        edit_bar::close();
    }
}

/// Asks for the menu again and shows it in place of the open one.
extern "C" fn reload(this: Id, selector: Sel) {
    let configuration = get_id(this, OPEN);
    if configuration != 0 {
        counted::retain(configuration);
        present(this, selector, configuration);
        counted::release(configuration);
    }
}

extern "C" fn update_place(this: Id, selector: Sel, _animated: bool) {
    reload(this, selector);
}

extern "C" fn location(this: Id, _: Sel, view: Id) -> Point {
    let point = source_point(get_id(this, OPEN), 0);
    crate::apple::screens::touch::point_in_view(
        view,
        convert_rect(view_to_window(view_of(this)), Rect::new(point.x, point.y, 0.0, 0.0)).origin,
    )
}

// ----- The older controller -----

extern "C" fn is_visible(this: Id, _: Sel) -> bool {
    property_get(this, "visible") == Some(1) && edit_bar::is_open()
}

extern "C" fn set_target(this: Id, _: Sel, rect: Rect, view: Id) {
    property_set_object(this, "targetView", view);
    let parts = [rect.origin.x, rect.origin.y, rect.size.width, rect.size.height];
    for (name, part) in ["target.x", "target.y", "target.width", "target.height"]
        .into_iter()
        .zip(parts)
    {
        set_float(this, name, part);
    }
}

extern "C" fn set_visible(this: Id, selector: Sel, visible: bool) {
    set_visible_animated(this, selector, visible, true);
}

extern "C" fn set_visible_animated(this: Id, selector: Sel, visible: bool, _animated: bool) {
    if !visible {
        if is_visible(this, selector) {
            edit_bar::close();
        }
        return;
    }
    let view = get_id(this, "targetView");
    if view == 0 {
        // Without a view to point at, an iPhone leaves the menu hidden.
        return;
    }
    let responder = match first_responder_for(view) {
        (responder, true) => counted::autorelease(responder),
        _ => view,
    };
    let own: Vec<Command> = collections::array_items(runtime::send(this, "menuItems", &[]))
        .into_iter()
        .map(|item| {
            (
                text_of(runtime::send(item, "title", &[])),
                runtime::send(item, "action", &[]),
            )
        })
        .collect();
    let commands = suggested(responder, &own);
    let Some((window, _)) = place_in_window(view).filter(|_| !commands.is_empty()) else {
        return;
    };
    let [x, y, width, height] =
        ["target.x", "target.y", "target.width", "target.height"].map(|name| get_float(this, name, 0.0));
    let place = convert_rect(view_to_window(view), Rect::new(x, y, width, height));
    let tell = move |name: &str| foundation::post(name, this, 0);
    let closing = move || {
        tell("UIMenuControllerWillHideMenuNotification");
        property_set(this, "visible", 0);
        later(move || tell("UIMenuControllerDidHideMenuNotification"));
    };
    tell("UIMenuControllerWillShowMenuNotification");
    let menu = text_commands::menu_with(&commands);
    if edit_bar::show(menu, responder, window, place, Box::new(closing)) {
        property_set(this, "visible", 1);
        tell("UIMenuControllerMenuFrameDidChangeNotification");
        later(move || tell("UIMenuControllerDidShowMenuNotification"));
    }
}

extern "C" fn show_from(this: Id, selector: Sel, view: Id, rect: Rect) {
    set_target(this, selector, rect, view);
    set_visible(this, selector, true);
}

extern "C" fn hide(this: Id, selector: Sel) {
    set_visible(this, selector, false);
}

extern "C" fn hide_from(this: Id, selector: Sel, view: Id) {
    if get_id(this, "targetView") == view {
        set_visible(this, selector, false);
    }
}

extern "C" fn menu_frame(_: Id, _: Sel) -> Rect {
    edit_bar::frame()
}

/// Shows the menu anew with what can be done now.
extern "C" fn update(this: Id, selector: Sel) {
    if is_visible(this, selector) {
        set_visible(this, selector, true);
    }
}
