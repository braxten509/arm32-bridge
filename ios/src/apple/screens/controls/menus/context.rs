//! `UIContextMenuInteraction`: a long press lifts what is under the finger and opens a menu beside it.
//!
//! Used by `super::{register, buttons, lists}`. Uses `super::{showing, animators, previews}`, `screens::gestures` for the
//! long press, `shared` and `apple_objects::runtime`.
//!
//! Main parts, in order: `register`, coming to a view, the long press, opening, the lifted preview, and closing.

use super::animators::{tell_with_animator, Animator};
use super::previews::{self, Lifted};
use super::showing::{self, Order, Request};
use crate::apple::core_data::{collections, string};
use crate::apple::graphics::geometry::Point;
use crate::apple::screens::controls::helpers::{get_id, later};
use crate::apple::shared::counted;
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::{property_set, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};
use crate::apple_system::mach::BlockHeader;

pub(super) const OPEN_SECONDS: f64 = 0.35;
pub(super) const CLOSE_SECONDS: f64 = 0.2;
/// A menu that is there already, in place of a block that makes one.
pub(in crate::apple::screens::controls) const READY_MENU: &str = "readyMenu";
const RECOGNIZER: &str = "menuRecognizer";
/// The configuration of the menu this interaction has open.
const OPEN: &str = "openConfiguration";
// `UIGestureRecognizerState`
const BEGAN: usize = 1;
const CHANGED: usize = 2;
const ENDED: usize = 3;
// `UIContextMenuInteractionAppearance`
const RICH: u64 = 1;
const COMPACT: u64 = 2;

pub(super) fn register() {
    methods(
        runtime::class_named("UIContextMenuInteraction"),
        &[
            ("willMoveToView:", will_move as usize),
            ("didMoveToView:", did_move as usize),
            ("locationInView:", location_in_view as usize),
            ("dismissMenu", dismiss as usize),
            ("updateVisibleMenuWithBlock:", update_visible as usize),
            ("_menuPressed:", pressed as usize),
            ("_previewTapped:", preview_tapped as usize),
        ],
    );
}

fn delegate_of(this: Id) -> Id {
    runtime::send(this, "delegate", &[])
}

fn view_of(this: Id) -> Id {
    runtime::send(this, "view", &[])
}

// ----- Coming to a view -----

extern "C" fn will_move(this: Id, selector: Sel, view: Id) {
    let recognizer = get_id(this, RECOGNIZER);
    let before = view_of(this);
    if view != 0 || before == 0 {
        return;
    }
    if get_id(this, OPEN) != 0 {
        dismiss(this, selector);
    }
    runtime::send(before, "removeGestureRecognizer:", &[recognizer]);
    property_set_object(this, RECOGNIZER, 0);
}

extern "C" fn did_move(this: Id, _: Sel, view: Id) {
    property_set(this, "view", view as u64);
    if view == 0 {
        return;
    }
    if runtime::is_kind_of(view, runtime::class_named("UIControl")) {
        property_set(this, "menuAppearance", COMPACT);
    }
    let recognizer = runtime::send(runtime::class_named("UILongPressGestureRecognizer"), "alloc", &[]);
    let action = runtime::sel("_menuPressed:");
    let recognizer = runtime::send(recognizer, "initWithTarget:action:", &[this, action]);
    runtime::send(view, "addGestureRecognizer:", &[recognizer]);
    property_set_object(this, RECOGNIZER, recognizer);
    counted::release(recognizer);
}

extern "C" fn location_in_view(this: Id, _: Sel, view: Id) -> Point {
    place(get_id(this, RECOGNIZER), view)
}

/// Where a recognizer's finger is in a view, or in the window for 0.
fn place(recognizer: Id, view: Id) -> Point {
    let selector = runtime::sel("locationInView:");
    let Some(imp) = runtime::imp_for(recognizer, selector).filter(|_| recognizer != 0) else {
        return Point::default();
    };
    let ask: extern "C" fn(Id, Sel, Id) -> Point = unsafe { std::mem::transmute(imp) };
    ask(recognizer, selector, view)
}

// ----- The long press -----

extern "C" fn pressed(this: Id, _: Sel, recognizer: Id) {
    let finger = place(recognizer, 0);
    match runtime::send(recognizer, "state", &[]) {
        BEGAN => {
            // A button that opens its menu at once has it open by now.
            if get_id(this, OPEN) == 0 {
                open(this, place(recognizer, view_of(this)), Some(finger));
            }
        }
        _ if get_id(this, OPEN) == 0 => {}
        CHANGED => showing::finger_moved(finger),
        ENDED => showing::finger_lifted(finger),
        _ => {}
    }
}

/// Asks the delegate for a menu at `point` of the view and opens it; whether there is one.
///
/// Controls open theirs beside themselves with nothing lifted (`UIContextMenuInteractionAppearanceCompact`).
pub(super) fn open(this: Id, point: Point, finger: Option<Point>) -> bool {
    let (view, delegate) = (view_of(this), delegate_of(this));
    let message = "contextMenuInteraction:configurationForMenuAtLocation:";
    let selector = runtime::sel(message);
    let Some(imp) =
        runtime::imp_to_tell(delegate, selector).filter(|_| delegate != 0 && runtime::responds(delegate, message))
    else {
        return false;
    };
    let ask: extern "C" fn(Id, Sel, Id, Point) -> Id = unsafe { std::mem::transmute(imp) };
    let configuration = ask(delegate, selector, this, point);
    if configuration == 0 {
        return false;
    }
    let menu = menu_of(configuration, &[]);
    let is_control = runtime::is_kind_of(view, runtime::class_named("UIControl"));
    let preview = if is_control {
        None
    } else {
        preview_controller(configuration)
    };
    if menu == 0 && preview.is_none() {
        return false;
    }
    let Some((window, whole)) = showing::place_in_window(view) else {
        return false;
    };
    let lifted = match is_control {
        true => None,
        false => Some(previews::lift(this, configuration, menu, window, preview, whole)),
    };
    let anchor = lifted.as_ref().map_or(whole, |lifted| lifted.frame);
    property_set_object(this, OPEN, configuration);
    property_set(this, "menuAppearance", if is_control { COMPACT } else { RICH });
    if let Some(lifted) = &lifted {
        listen_for_taps(this, lifted);
    }
    let order = runtime::send(configuration, "preferredMenuElementOrder", &[]);
    counted::retain(this);
    let request = Request {
        menu,
        source: view,
        window,
        anchor,
        order: match (Order::of(order), is_control) {
            (Order::Automatic, false) => Order::Fixed,
            (order, _) => order,
        },
        behind: lifted
            .as_ref()
            .map_or(Vec::new(), |lifted| vec![lifted.backdrop, lifted.view]),
        closing: Box::new(move || closed(this, configuration, lifted)),
    };
    let message = "contextMenuInteraction:willDisplayMenuForConfiguration:animator:";
    tell_with_animator(delegate, message, this, configuration, OPEN_SECONDS);
    if !showing::show(request, finger) {
        property_set_object(this, OPEN, 0);
        return false;
    }
    true
}

/// The menu a configuration's block makes from the system's own suggestions.
pub(super) fn menu_of(configuration: Id, suggested: &[Id]) -> Id {
    let ready = get_id(configuration, READY_MENU);
    let provider = get_id(configuration, "actionProvider") as usize;
    if ready != 0 {
        return ready;
    }
    if provider == 0 {
        return 0;
    }
    let header = provider as *const BlockHeader;
    let invoke: extern "C" fn(usize, Id) -> Id = unsafe { std::mem::transmute((*header).invoke) };
    invoke(provider, collections::array_from(suggested))
}

fn preview_controller(configuration: Id) -> Option<Id> {
    let provider = get_id(configuration, "previewProvider") as usize;
    if provider == 0 {
        return None;
    }
    let header = provider as *const BlockHeader;
    let invoke: extern "C" fn(usize) -> Id = unsafe { std::mem::transmute((*header).invoke) };
    Some(invoke(provider)).filter(|&controller| controller != 0)
}

// ----- The lifted preview -----

fn listen_for_taps(this: Id, lifted: &Lifted) {
    let tap = runtime::send(runtime::class_named("UITapGestureRecognizer"), "alloc", &[]);
    let tap = runtime::send(tap, "initWithTarget:action:", &[this, runtime::sel("_previewTapped:")]);
    runtime::send(lifted.view, "setUserInteractionEnabled:", &[1]);
    runtime::send(lifted.view, "addGestureRecognizer:", &[tap]);
    counted::release(tap);
}

/// A tap on the preview opens what it stands for.
extern "C" fn preview_tapped(this: Id, _: Sel, _tap: Id) {
    let configuration = get_id(this, OPEN);
    if configuration == 0 {
        return;
    }
    let (delegate, preview) = (delegate_of(this), get_id(configuration, previews::CONTROLLER));
    let message = "contextMenuInteraction:willPerformPreviewActionForMenuWithConfiguration:animator:";
    if delegate != 0 && runtime::responds(delegate, message) {
        let animator = Animator::new(preview);
        runtime::send(delegate, message, &[this, configuration, animator.0]);
        let seconds = if animator.grows() { OPEN_SECONDS } else { CLOSE_SECONDS };
        animator.run(seconds);
    }
    showing::close();
}

fn closed(this: Id, configuration: Id, lifted: Option<Lifted>) {
    let delegate = delegate_of(this);
    let message = "contextMenuInteraction:willEndForConfiguration:animator:";
    tell_with_animator(delegate, message, this, configuration, CLOSE_SECONDS);
    if let Some(lifted) = lifted {
        previews::put_back(this, configuration, lifted);
    }
    property_set_object(this, OPEN, 0);
    later(move || counted::release(this));
}

// ----- What programs ask -----

extern "C" fn dismiss(this: Id, _: Sel) {
    if get_id(this, OPEN) != 0 {
        showing::close();
    }
}

extern "C" fn update_visible(this: Id, _: Sel, block: usize) {
    if get_id(this, OPEN) == 0 || block == 0 {
        return;
    }
    showing::replace_menu(|menu| {
        let header = block as *const BlockHeader;
        let invoke: extern "C" fn(usize, Id) -> Id = unsafe { std::mem::transmute((*header).invoke) };
        invoke(block, menu)
    });
}

/// The identifiers a configuration asks previews for: its own first, then those of further items.
pub(super) fn identifiers(configuration: Id) -> Vec<Id> {
    let own = runtime::send(configuration, "identifier", &[]);
    let own = if own == 0 { string::hand_out("") } else { own };
    let further = get_id(configuration, "secondaryItemIdentifiers");
    let further = match further {
        0 => Vec::new(),
        set => collections::array_items(runtime::send(set, "allObjects", &[])),
    };
    std::iter::once(own)
        .chain(further.into_iter().filter(|&one| one != own))
        .collect()
}
