//! How a screen is to be shown: the style a program asks for, what this phone makes of it, and who looks after it.
//!
//! Used by `super::{register, controller, showing}` and `screens::views::presentation`. Uses
//! `super::{controller, sheets, popovers}`, `controls::helpers`, `screens::views`, `shared` and
//! `apple_objects::runtime`.
//!
//! Main parts, in order: the styles, `register`, the style asked for, making a presentation controller, fitting it
//! to the room there is, and what a view controller answers.

use super::controller::{self, NO_STYLE};
use super::{popovers, sheets};
use crate::apple::screens::controls::helpers::{class_is, get_flag, get_id, tell};
use crate::apple::screens::views::sdk_of_app;
use crate::apple::shared::counted;
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};

/// `UIModalPresentationStyle`.
pub(super) const AUTOMATIC: isize = -2;
pub(super) const FULL: isize = 0;
pub(super) const PAGE: isize = 1;
pub(super) const FORM: isize = 2;
pub(super) const INSIDE: isize = 3;
pub(super) const CUSTOM: isize = 4;
pub(super) const OVER: isize = 5;
pub(super) const OVER_INSIDE: isize = 6;
pub(super) const POPOVER: isize = 7;

/// The first system on which screens come as sheets unless a program says otherwise.
const FIRST_WITH_SHEETS: u32 = 13;
/// Screens of Apple's that fill everything although nobody asked for it.
const FILLING: [&str; 7] = [
    "AVPlayerViewController",
    "MPMoviePlayerViewController",
    "SFSafariViewController",
    "UISplitViewController",
    "UIDocumentBrowserViewController",
    "GKGameCenterViewController",
    "GKTurnBasedMatchmakerViewController",
];
/// Screens that come beside what they belong to on an iPad.
const BESIDE: [&str; 2] = [SHARE, "UIAlertController"];
/// The share sheet, which on an iPhone says it is a form.
const SHARE: &str = "UIActivityViewController";
/// The screen for choosing files, which says it is a form.
const FILES: &str = "UIDocumentPickerViewController";
/// `UIUserInterfaceSizeClassCompact`.
const COMPACT: usize = 1;
/// How far up a controller's parents are looked at.
const DEEPEST: usize = 64;

pub(super) fn register() {
    methods(
        runtime::class_named("UIViewController"),
        &[
            ("modalPresentationStyle", style as usize),
            ("setModalPresentationStyle:", set_style as usize),
            ("presentationController", presentation as usize),
            ("activePresentationController", active as usize),
            ("sheetPresentationController", sheet as usize),
            ("popoverPresentationController", popover as usize),
            ("transitionCoordinator", coordinator as usize),
        ],
    );
}

// ----- The style asked for -----

/// The style a screen has: what was set, or what Apple's own makes of "automatic".
pub(super) fn style_of(screen: Id) -> isize {
    let set = property_get(screen, "modalPresentationStyle").map(|style| style as isize);
    if let Some(style) = set.filter(|&style| style != AUTOMATIC) {
        return style;
    }
    if class_is(screen, FILES) {
        return FORM;
    }
    if BESIDE.iter().any(|name| class_is(screen, name)) {
        return match (is_pad(), class_is(screen, SHARE)) {
            (true, _) => POPOVER,
            (false, true) => FORM,
            (false, false) => OVER,
        };
    }
    let has_sheets = sdk_of_app().is_some_and(|sdk| sdk >= FIRST_WITH_SHEETS);
    if has_sheets && !FILLING.iter().any(|name| class_is(screen, name)) {
        PAGE
    } else {
        FULL
    }
}

/// Whether the device is told to be an iPad.
pub(in crate::apple::screens::controls) fn is_pad() -> bool {
    let device = runtime::send(runtime::class_named("UIDevice"), "currentDevice", &[]);
    runtime::send(device, "userInterfaceIdiom", &[]) == 1
}

/// Whether a screen simply takes the place of all others, as it always did, with nobody else to ask.
pub(in crate::apple::screens) fn is_plain(screen: Id) -> bool {
    style_of(screen) == FULL && get_id(screen, "transitioningDelegate") == 0
}

/// The controller that presents a screen for `source`: the outermost one, or for a screen that lies inside
/// another, the nearest that offers itself for that.
pub(in crate::apple::screens) fn presenter_for(source: Id, screen: Id) -> Id {
    if matches!(style_of(screen), INSIDE | OVER_INSIDE) {
        let mut current = source;
        for _ in 0..DEEPEST {
            if current == 0 {
                break;
            }
            if get_flag(current, "definesPresentationContext", false) {
                return current;
            }
            current = get_id(current, "parentController");
        }
    }
    outermost(source)
}

// ----- Making a presentation controller -----

/// The presentation controller of a screen, made when there is none for its style yet.
pub(super) fn of(screen: Id, presenting: Id, source: Id) -> Id {
    let style = style_of(screen);
    let known = get_id(screen, "ownPresentation");
    if known != 0 && property_get(screen, "ownPresentationStyle") == Some(style as u64) {
        if presenting != 0 {
            property_set(known, "presentingViewController", presenting as u64);
        }
        return known;
    }
    let delegate = get_id(screen, "transitioningDelegate");
    let question = "presentationControllerForPresentedViewController:presentingViewController:sourceViewController:";
    let custom = if style == CUSTOM {
        tell(delegate, question, &[screen, presenting, source]).unwrap_or(0)
    } else {
        0
    };
    let made = if custom != 0 {
        custom
    } else {
        made_for(class_for(style), screen, presenting)
    };
    property_set(made, "presentationStyle", style as u64);
    property_set_object(screen, "ownPresentation", made);
    property_set(screen, "ownPresentationStyle", style as u64);
    made
}

fn class_for(style: isize) -> &'static str {
    match style {
        PAGE | FORM => sheets::CLASS,
        POPOVER => popovers::CLASS,
        OVER => controller::OVER,
        INSIDE => controller::INSIDE,
        OVER_INSIDE => controller::OVER_INSIDE,
        CUSTOM => controller::CLASS,
        _ => controller::WHOLE,
    }
}

fn made_for(class: &str, screen: Id, presenting: Id) -> Id {
    let made = runtime::send(runtime::class_named(class), "alloc", &[]);
    let start = "initWithPresentedViewController:presentingViewController:";
    counted::autorelease(runtime::send(made, start, &[screen, presenting]))
}

// ----- Fitting it to the room -----

fn is_compact(traits: Id, side: &str) -> bool {
    traits != 0 && runtime::send(traits, side, &[]) == COMPACT
}

/// The style a presentation takes on where there is little room, or "none" to stay as it is.
pub(super) fn adapted(presentation: Id, traits: Id) -> isize {
    let style = runtime::send(presentation, "presentationStyle", &[]) as isize;
    let is_narrow = is_compact(traits, "horizontalSizeClass");
    let is_low = is_compact(traits, "verticalSizeClass");
    let usual = match style {
        // A box beside something has no room on a phone.
        POPOVER if is_narrow || is_low => {
            if sdk_of_app().is_some_and(|sdk| sdk >= FIRST_WITH_SHEETS) {
                FORM
            } else {
                FULL
            }
        }
        PAGE | FORM if is_narrow && sdk_of_app().is_none_or(|sdk| sdk < FIRST_WITH_SHEETS) => FULL,
        _ => NO_STYLE,
    };
    let can_change = matches!(style, PAGE | FORM | POPOVER | CUSTOM) && (is_narrow || is_low);
    if !can_change {
        return usual;
    }
    let delegate = get_id(presentation, "delegate");
    let newer = "adaptivePresentationStyleForPresentationController:traitCollection:";
    let older = "adaptivePresentationStyleForPresentationController:";
    tell(delegate, newer, &[presentation, traits])
        .or_else(|| tell(delegate, older, &[presentation]))
        .map_or(usual, |style| style as isize)
}

/// What really shows a screen: its own presentation controller, or the one for the style it takes on here.
///
/// The delegate may also give another screen for that style; it is the second part.
pub(super) fn fitted(own: Id, screen: Id, presenting: Id) -> (Id, Id) {
    let traits = runtime::send(presenting, "traitCollection", &[]);
    let selector = "adaptivePresentationStyleForTraitCollection:";
    let style = runtime::send(own, selector, &[traits]) as isize;
    let own_style = runtime::send(own, "presentationStyle", &[]) as isize;
    if style == NO_STYLE || style == own_style || style == AUTOMATIC {
        return (own, screen);
    }
    let delegate = get_id(own, "delegate");
    let question = "presentationController:viewControllerForAdaptivePresentationStyle:";
    let other = tell(delegate, question, &[own, style as usize]).unwrap_or(0);
    let shown = if other == 0 { screen } else { other };
    let made = if class_is(own, popovers::CLASS) && matches!(style, PAGE | FORM) {
        popovers::own_sheet(own)
    } else {
        made_for(class_for(style), shown, presenting)
    };
    property_set(made, "presentedViewController", shown as u64);
    property_set(made, "presentingViewController", presenting as u64);
    property_set(made, "presentationStyle", style as u64);
    if get_id(made, "delegate") == 0 {
        property_set(made, "delegate", delegate as u64);
    }
    tell(
        delegate,
        "presentationController:prepareAdaptivePresentationController:",
        &[own, made],
    );
    (made, shown)
}

// ----- What a view controller answers -----

extern "C" fn style(this: Id, _: Sel) -> isize {
    style_of(this)
}

extern "C" fn set_style(this: Id, _: Sel, style: isize) {
    property_set(this, "modalPresentationStyle", style as u64);
}

/// The outermost controller around one: it is what is shown.
pub(super) fn outermost(controller: Id) -> Id {
    let mut current = controller;
    for _ in 0..DEEPEST {
        match get_id(current, "parentController") {
            0 => break,
            parent => current = parent,
        }
    }
    current
}

extern "C" fn presentation(this: Id, _: Sel) -> Id {
    of(outermost(this), 0, this)
}

extern "C" fn active(this: Id, _: Sel) -> Id {
    get_id(outermost(this), "shownBy")
}

/// The sheet a controller is or will be shown in, if it is one.
extern "C" fn sheet(this: Id, selector: Sel) -> Id {
    let active = active(this, selector);
    if class_is(active, sheets::CLASS) {
        return active;
    }
    let own = presentation(this, selector);
    if class_is(own, sheets::CLASS) {
        own
    } else {
        0
    }
}

extern "C" fn popover(this: Id, selector: Sel) -> Id {
    let own = presentation(this, selector);
    if class_is(own, popovers::CLASS) {
        own
    } else {
        0
    }
}

extern "C" fn coordinator(this: Id, _: Sel) -> Id {
    if property_get(this, "hideCoordinator") == Some(1) {
        return 0;
    }
    super::transition::coordinator_of(this)
}
