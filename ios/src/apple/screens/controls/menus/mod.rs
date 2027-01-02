//! Pop-up menus: from buttons and bar items, long presses, lists, and over selected text.
//!
//! Used by `controls::modern::register`, `controls::{control, bar_layout, text_kit}` and `screens::typing`.
//! Uses UIKit's own views, `screens::{gestures, touch, views}`, `graphics::drawing` and `shared`.
//!
//! Main parts, in order: the submodules, the further kinds of menu elements, and `register`.

mod animators;
mod builder;
mod buttons;
mod context;
mod edit_bar;
mod edit_menu;
mod edits;
mod elements;
mod lists;
mod panel;
mod peek;
mod peek_overlay;
mod previews;
mod showing;
mod text_commands;

use crate::apple::graphics::geometry::Rect;
use crate::apple::screens::touch::view_to_window;
use crate::apple::screens::views::{convert_rect, send_rect};
use crate::apple::shared::asking::ask;
use crate::apple_objects::runtime::{self, Id};

/// The room between a lifted preview and what it was lifted from.
const PREVIEW_GAP: f64 = 8.0;

pub(super) use animators::{tell_with_animator, Animator, CLASS as ANIMATOR};
pub(crate) use builder::shortcut_commands;
pub(crate) use buttons::{control_event, give_menu};
pub(super) use context::READY_MENU;
pub(super) use previews::picture_of;
pub(super) use showing::place_in_window;
pub(crate) use text_commands::{is_offered, offer};

/// Opens `menu` beside `rect` of `view`, with `preview` lifted above it if there is one; false if nothing showed.
pub(super) fn pop_up(view: Id, rect: Rect, menu: Id, preview: Id, closing: Box<dyn FnOnce() + Send>) -> bool {
    let window = runtime::send(view, "window", &[]);
    if window == 0 || (menu == 0 && preview == 0) {
        return false;
    }
    let anchor = convert_rect(view_to_window(view), rect);
    let mut behind = Vec::new();
    if preview != 0 {
        let size: Rect = ask(preview, "frame");
        let above = (anchor.origin.y - size.size.height - PREVIEW_GAP).max(PREVIEW_GAP);
        let frame = Rect::new(anchor.origin.x, above, size.size.width, size.size.height);
        send_rect(preview, "setFrame:", frame);
        behind.push(preview);
    }
    let request = showing::Request {
        menu,
        source: view,
        window,
        anchor,
        order: showing::Order::Automatic,
        behind,
        closing,
    };
    showing::show(request, None)
}

use crate::apple::shared::described::Answer::Make;
use crate::apple::shared::described::Kind::{Copied, Flag, Strong, Text, Weak, Whole};
use crate::apple::shared::described::{describe, Described, BARE};

const ELEMENTS: &[Described] = &[
    Described {
        name: "UICommand",
        parent: "UIMenuElement",
        properties: &[
            ("action", Whole(0)),
            ("propertyList", Copied),
            ("alternates", Copied),
            ("attributes", Whole(0)),
            ("state", Whole(0)),
            ("discoverabilityTitle", Copied),
            ("sender", Weak),
            ("selectedImage", Strong),
        ],
        of_class: &[
            (
                "commandWithTitle:image:action:propertyList:",
                Make(&["title", "image", "action", "propertyList"]),
            ),
            (
                "commandWithTitle:image:action:propertyList:alternates:",
                Make(&["title", "image", "action", "propertyList", "alternates"]),
            ),
        ],
        ..BARE
    },
    Described {
        name: "UICommandAlternate",
        properties: &[("title", Copied), ("action", Whole(0)), ("modifierFlags", Whole(0))],
        of_class: &[(
            "alternateWithTitle:action:modifierFlags:",
            Make(&["title", "action", "modifierFlags"]),
        )],
        ..BARE
    },
    Described {
        name: "UIDeferredMenuElement",
        parent: "UIMenuElement",
        properties: &[
            ("title", Text("Loading…")),
            ("elementProvider", Copied),
            ("uncached", Flag(false)),
        ],
        of_class: &[("elementWithProvider:", Make(&["elementProvider"]))],
        ..BARE
    },
];

pub(super) fn register() {
    describe(ELEMENTS);
    elements::register();
    animators::register();
    previews::register();
    showing::register();
    edit_bar::register();
    context::register();
    buttons::register();
    lists::register();
    edit_menu::register();
    text_commands::register();
    builder::register();
    peek::register();
}
