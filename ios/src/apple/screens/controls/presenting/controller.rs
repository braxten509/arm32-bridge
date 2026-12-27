//! `UIPresentationController`: where a shown screen lies in its container, and what happens around its coming.
//!
//! Used by `super::{register, styles, showing, hiding, motions, sheets, popovers}`. Uses `super::transition`,
//! `controls::helpers`, `graphics::geometry`, `screens::traits`, `shared` and `apple_objects::runtime`.
//!
//! Main parts, in order: `register`, the questions we ask one, and the base class's own answers.

use super::transition::room_in;
use crate::apple::graphics::geometry::{Rect, Size};
use crate::apple::screens::controls::helpers::{get_id, object_dealloc};
use crate::apple::shared::asking::ask;
use crate::apple::shared::described::Answer::Nothing;
use crate::apple::shared::described::Answer::Whole;
use crate::apple::shared::described::Kind::{Strong, Weak};
use crate::apple::shared::described::{describe, Described, BARE};
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};

pub(super) const CLASS: &str = "UIPresentationController";
/// Screens that fill the window, or the place of the controller they belong to.
pub(super) const WHOLE: &str = "_UIFullscreenPresentationController";
pub(super) const OVER: &str = "_UIOverFullscreenPresentationController";
pub(super) const INSIDE: &str = "_UICurrentContextPresentationController";
pub(super) const OVER_INSIDE: &str = "_UIOverCurrentContextPresentationController";
/// `UIModalPresentationNone`.
pub(super) const NO_STYLE: isize = -1;

const CLASSES: &[Described] = &[
    Described {
        name: CLASS,
        properties: &[
            ("delegate", Weak),
            ("overrideTraitCollection", Strong),
            ("containerView", Strong),
        ],
        of_object: &[
            ("shouldPresentInFullscreen", Whole(1)),
            ("shouldRemovePresentersView", Whole(0)),
            ("containerViewWillLayoutSubviews", Nothing),
            ("containerViewDidLayoutSubviews", Nothing),
            ("presentationTransitionWillBegin", Nothing),
            ("presentationTransitionDidEnd:", Nothing),
            ("dismissalTransitionWillBegin", Nothing),
            ("dismissalTransitionDidEnd:", Nothing),
            ("preferredContentSizeDidChangeForChildContentContainer:", Nothing),
            ("systemLayoutFittingSizeDidChangeForChildContentContainer:", Nothing),
            ("willTransitionToTraitCollection:withTransitionCoordinator:", Nothing),
            ("traitCollectionDidChange:", Nothing),
            ("setNeedsFocusUpdate", Nothing),
            ("updateFocusIfNeeded", Nothing),
        ],
        ..BARE
    },
    Described {
        name: WHOLE,
        parent: CLASS,
        of_object: &[("shouldRemovePresentersView", Whole(1))],
        ..BARE
    },
    Described {
        name: OVER,
        parent: CLASS,
        ..BARE
    },
    Described {
        name: INSIDE,
        parent: CLASS,
        of_object: &[
            ("shouldPresentInFullscreen", Whole(0)),
            ("shouldRemovePresentersView", Whole(1)),
        ],
        ..BARE
    },
    Described {
        name: OVER_INSIDE,
        parent: CLASS,
        of_object: &[("shouldPresentInFullscreen", Whole(0))],
        ..BARE
    },
];

pub(super) fn register() {
    describe(CLASSES);
    methods(
        runtime::class_named(CLASS),
        &[
            (
                "initWithPresentedViewController:presentingViewController:",
                start as usize,
            ),
            ("dealloc", dealloc as usize),
            ("presentedViewController", presented as usize),
            ("presentingViewController", presenting as usize),
            ("presentationStyle", style as usize),
            ("adaptivePresentationStyle", adaptive_style as usize),
            (
                "adaptivePresentationStyleForTraitCollection:",
                adaptive_style_for as usize,
            ),
            ("frameOfPresentedViewInContainerView", place as usize),
            ("presentedView", presented_view as usize),
            ("preferredContentSize", content_size as usize),
            (
                "sizeForChildContentContainer:withParentContainerSize:",
                size_for_child as usize,
            ),
            ("viewWillTransitionToSize:withTransitionCoordinator:", new_size as usize),
        ],
    );
}

// ----- What we ask -----

/// Whether a presentation controller answers a question with yes.
pub(super) fn says(presentation: Id, question: &str) -> bool {
    presentation != 0 && runtime::send(presentation, question, &[]) & 0xFF != 0
}

pub(super) fn presented_of(presentation: Id) -> Id {
    get_id(presentation, "presentedViewController")
}

pub(super) fn presenting_of(presentation: Id) -> Id {
    get_id(presentation, "presentingViewController")
}

pub(super) fn container_of(presentation: Id) -> Id {
    get_id(presentation, "containerView")
}

/// The view that moves: the shown screen's own, or one around it.
pub(super) fn view_of(presentation: Id) -> Id {
    runtime::send(presentation, "presentedView", &[])
}

pub(super) fn place_of(presentation: Id) -> Rect {
    ask(presentation, "frameOfPresentedViewInContainerView")
}

/// Has one of ours put its parts where they belong.
pub(super) fn lay_out_now(presentation: Id) {
    if presentation != 0 && runtime::responds(presentation, "gamebridgeLayOut") {
        runtime::send(presentation, "gamebridgeLayOut", &[]);
    }
}

// ----- The base class -----

extern "C" fn start(this: Id, _: Sel, presented: Id, presenting: Id) -> Id {
    // Neither is held: the shown screen has its presentation controller.
    property_set(this, "presentedViewController", presented as u64);
    property_set(this, "presentingViewController", presenting as u64);
    this
}

extern "C" fn dealloc(this: Id, selector: Sel) {
    let container = container_of(this);
    if container != 0 {
        super::container::let_go(container);
        property_set_object(this, "containerView", 0);
    }
    object_dealloc(this, selector);
}

extern "C" fn presented(this: Id, _: Sel) -> Id {
    presented_of(this)
}

extern "C" fn presenting(this: Id, _: Sel) -> Id {
    presenting_of(this)
}

extern "C" fn style(this: Id, _: Sel) -> isize {
    property_get(this, "presentationStyle").map_or(NO_STYLE, |style| style as isize)
}

extern "C" fn adaptive_style(this: Id, _: Sel) -> isize {
    let traits = runtime::send(this, "traitCollection", &[]);
    runtime::send(this, "adaptivePresentationStyleForTraitCollection:", &[traits]) as isize
}

extern "C" fn adaptive_style_for(this: Id, _: Sel, traits: Id) -> isize {
    super::styles::adapted(this, traits)
}

extern "C" fn place(this: Id, _: Sel) -> Rect {
    match container_of(this) {
        0 => Rect::default(),
        container => room_in(container),
    }
}

extern "C" fn presented_view(this: Id, _: Sel) -> Id {
    match presented_of(this) {
        0 => 0,
        presented => runtime::send(presented, "view", &[]),
    }
}

extern "C" fn content_size(this: Id, _: Sel) -> Size {
    match presented_of(this) {
        0 => Size::default(),
        presented => ask(presented, "preferredContentSize"),
    }
}

extern "C" fn size_for_child(_: Id, _: Sel, _child: Id, room: Size) -> Size {
    room
}

/// Hands the news on to the shown screen.
extern "C" fn new_size(this: Id, selector: Sel, size: Size, coordinator: Id) {
    let presented = presented_of(this);
    if let Some(found) = runtime::imp_for(presented, selector).filter(|_| presented != 0) {
        // SAFETY: a view controller's method of this name has the same shape.
        let tell: extern "C" fn(Id, Sel, Size, Id) = unsafe { std::mem::transmute(found) };
        tell(presented, selector, size, coordinator);
    }
}
