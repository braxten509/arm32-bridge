//! Pop-up menus: from buttons and bar items, long presses, lists, and over selected text.
//!
//! Used by `controls::modern::register`, `controls::{control, bar_layout, text_kit}` and `screens::typing`. Uses UIKit's
//! own views, `screens::{gestures, touch, views}`, `graphics::drawing` and `shared`.
//!
//! Main parts, in order: the submodules, the further kinds of menu elements, and `register`.

mod animators;
mod buttons;
mod context;
mod edit_bar;
mod edit_menu;
mod elements;
mod lists;
mod panel;
mod previews;
mod showing;
mod text_commands;

pub(super) use animators::{tell_with_animator, Animator, CLASS as ANIMATOR};
pub(crate) use buttons::{control_event, give_menu};
pub(super) use previews::picture_of;
pub(super) use showing::place_in_window;
pub(crate) use text_commands::{is_offered, offer};

use crate::apple::shared::described::Answer::Make;
use crate::apple::shared::described::Kind::{Copied, Flag, Text, Weak, Whole};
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
}
