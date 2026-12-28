//! `UISheetPresentationController`: screens on a card that comes up from the bottom, or stands in the middle.
//!
//! Used by `super::{register, styles, popovers, sheet_pulling}`. Uses `super::{container, controller, detents,
//! sheet_look, sheet_pulling, hiding}`, `controls::helpers`, `graphics::geometry`, `screens::views` and `shared`.
//!
//! On a phone held upright a sheet lies at the bottom, over its whole width. On its side a sheet fills the phone,
//! unless the program wants it at the bottom. An iPad has room for a card in the middle.
//!
//! Main parts, in order: `register`, the kinds, heights, where it lies, laying out, and the messages.

use super::container;
use super::controller::{self, container_of, presented_of, presenting_of};
use super::detents::{heights, LARGE};
use super::styles::FORM;
use super::transition::room_in;
use super::{hiding, sheet_look, sheet_pulling};
use crate::apple::core_data::string;
use crate::apple::core_data::system_version::newer_looks;
use crate::apple::graphics::geometry::{Rect, Size};
use crate::apple::screens::controls::helpers::{get_flag, get_float, get_id, tell};
use crate::apple::screens::views::{animate_here, may_animate, view_state};
use crate::apple::shared::asking::ask;
use crate::apple::shared::described::Kind::{Copied, Flag, Real, Strong};
use crate::apple::shared::described::{describe, Described, BARE};
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::{property_get, property_set, property_set_new};
use crate::apple_objects::runtime::{self, Id, Sel};
use crate::apple_system::mach;

pub(super) const CLASS: &str = "UISheetPresentationController";
/// How far below the status bar a large sheet begins, and how high that bar is at least.
const BELOW_BAR: f64 = 10.0;
const BAR_HEIGHT: f64 = 20.0;
/// The sizes of the cards in the middle of an iPad.
const FORM_SIZE: (f64, f64) = (540.0, 620.0);
const PAGE_WIDTH: f64 = 704.0;
const PAGE_MARGIN: f64 = 20.0;
const DARKNESS: f64 = 0.2;
const SECONDS: f64 = 0.5;
/// `UISheetPresentationControllerAutomaticDimension`.
const AUTOMATIC: f64 = f64::MAX;
const CORNER: f64 = 10.0;
/// The round corners of a sheet in the newer looks.
const NEWER_CORNER: f64 = 38.0;
const COMPACT: usize = 1;

pub(super) fn register() {
    describe(&[Described {
        name: CLASS,
        parent: controller::CLASS,
        properties: &[
            ("sourceView", Strong),
            ("sourceItem", Strong),
            ("detents", Copied),
            ("prefersEdgeAttachedInCompactHeight", Flag(false)),
            ("widthFollowsPreferredContentSizeWhenEdgeAttached", Flag(false)),
            ("prefersGrabberVisible", Flag(false)),
            ("preferredCornerRadius", Real(AUTOMATIC)),
            ("largestUndimmedDetentIdentifier", Copied),
            ("prefersScrollingExpandsWhenScrolledToEdge", Flag(true)),
            ("prefersPageSizing", Flag(true)),
            ("backgroundEffect", Copied),
        ],
        ..BARE
    }]);
    methods(
        runtime::class_named(CLASS),
        &[
            ("selectedDetentIdentifier", selected as usize),
            ("setSelectedDetentIdentifier:", set_selected as usize),
            ("animateChanges:", animate_changes as usize),
            ("invalidateDetents", changed as usize),
            ("presentedView", presented_view as usize),
            ("frameOfPresentedViewInContainerView", place as usize),
            ("containerViewWillLayoutSubviews", lay_out_message as usize),
            (
                "preferredContentSizeDidChangeForChildContentContainer:",
                content_changed as usize,
            ),
            ("gamebridgeLayOut", lay_out_message as usize),
            ("gamebridgeTappedBeside", tapped_beside as usize),
        ],
    );
    sheet_pulling::register(runtime::class_named(CLASS));
}

// ----- What kind of sheet it is -----

#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum Kind {
    /// At the bottom, with heights to rest at.
    Attached,
    /// Fills everything, as on a phone on its side.
    Whole,
    /// A card in the middle.
    Centered,
}

fn traits_of(this: Id) -> Id {
    runtime::send(presenting_of(this), "traitCollection", &[])
}

pub(super) fn kind_of(this: Id) -> Kind {
    let traits = traits_of(this);
    let is = |side: &str| traits != 0 && runtime::send(traits, side, &[]) == COMPACT;
    if is("verticalSizeClass") {
        if get_flag(this, "prefersEdgeAttachedInCompactHeight", false) {
            Kind::Attached
        } else {
            Kind::Whole
        }
    } else if is("horizontalSizeClass") {
        Kind::Attached
    } else {
        Kind::Centered
    }
}

// ----- Heights -----

/// Where the room for a sheet begins and ends: below the status bar, and at the bottom.
fn highest(this: Id) -> f64 {
    let room = room_in(container_of(this)).size;
    match kind_of(this) {
        Kind::Attached => (room.height - top_of(this)).max(0.0),
        Kind::Whole => room.height,
        Kind::Centered => centered_size(this, room).height,
    }
}

pub(super) fn top_of(this: Id) -> f64 {
    let insets: crate::apple::screens::controls::Insets = ask(container_of(this), "safeAreaInsets");
    // Apple's newer sheets start right under a tall status bar, the older ones a little below it.
    if newer_looks() && insets.top > BAR_HEIGHT {
        insets.top
    } else {
        insets.top.max(BAR_HEIGHT) + BELOW_BAR
    }
}

pub(super) fn all_heights(this: Id) -> Vec<(String, f64)> {
    heights(get_id(this, "detents"), traits_of(this), highest(this))
}

/// The name and height at which the sheet rests: the chosen one, or the lowest.
pub(super) fn resting(this: Id) -> (String, f64) {
    let all = all_heights(this);
    let chosen = selected(this, 0);
    let chosen = if chosen == 0 {
        String::new()
    } else {
        string::get(chosen)
    };
    let found = all.iter().find(|(name, _)| *name == chosen);
    found.or(all.first()).cloned().unwrap_or((LARGE.to_string(), 0.0))
}

/// Up to which height what lies below stays light and can be touched, if at all.
pub(super) fn undimmed_height(this: Id) -> Option<f64> {
    let name = get_id(this, "largestUndimmedDetentIdentifier");
    if name == 0 {
        return None;
    }
    let name = string::get(name);
    let all = all_heights(this);
    all.iter().find(|(known, _)| *known == name).map(|&(_, height)| height)
}

// ----- Where it lies -----

fn centered_size(this: Id, room: Size) -> Size {
    let wanted: Size = ask(presented_of(this), "preferredContentSize");
    let style = runtime::send(this, "presentationStyle", &[]) as isize;
    let usual = if style == FORM {
        FORM_SIZE
    } else {
        (PAGE_WIDTH, room.height - 2.0 * PAGE_MARGIN)
    };
    let pick = |wanted: f64, usual: f64, most: f64| (if wanted > 0.0 { wanted } else { usual }).min(most);
    Size {
        width: pick(wanted.width, usual.0, room.width - 2.0 * PAGE_MARGIN),
        height: pick(wanted.height, usual.1, room.height - 2.0 * PAGE_MARGIN),
    }
}

/// The place of the card when it is this high.
pub(super) fn place_at(this: Id, height: f64) -> Rect {
    let room = room_in(container_of(this)).size;
    match kind_of(this) {
        Kind::Whole => Rect::new(0.0, 0.0, room.width, room.height),
        Kind::Attached => {
            let wanted: Size = ask(presented_of(this), "preferredContentSize");
            let follows = get_flag(this, "widthFollowsPreferredContentSizeWhenEdgeAttached", false);
            let width = if follows && wanted.width > 0.0 {
                wanted.width.min(room.width)
            } else {
                room.width
            };
            Rect::new(
                ((room.width - width) / 2.0).round(),
                room.height - height,
                width,
                height,
            )
        }
        Kind::Centered => {
            let size = centered_size(this, room);
            Rect::new(
                ((room.width - size.width) / 2.0).round(),
                ((room.height - height) / 2.0).round(),
                size.width,
                height,
            )
        }
    }
}

pub(super) fn corner_of(this: Id) -> f64 {
    let wanted = get_float(this, "preferredCornerRadius", AUTOMATIC);
    match kind_of(this) {
        Kind::Whole => 0.0,
        _ if wanted == AUTOMATIC && newer_looks() => NEWER_CORNER,
        _ if wanted == AUTOMATIC => CORNER,
        _ => wanted,
    }
}

// ----- Laying out -----

/// Puts the card and its surroundings where they belong when the card is `height` high.
pub(super) fn lay_out_at(this: Id, height: f64) {
    let container = container_of(this);
    if container == 0 {
        return;
    }
    let card = presented_view(this, 0);
    sheet_look::place_card(this, card, place_at(this, height));
    let undimmed = undimmed_height(this);
    let is_light = undimmed.is_some_and(|undimmed| height <= undimmed + 0.5);
    let shade = get_id(container, "shade");
    let shade = if shade == 0 {
        container::add_shade(container, this, DARKNESS)
    } else {
        shade
    };
    let is_whole = kind_of(this) == Kind::Whole;
    let light = if is_light || is_whole { 0.0f64 } else { 1.0 };
    crate::apple::graphics::layers::send_struct(shade, "setAlpha:", light);
    container::let_through(container, is_light);
}

fn lay_out(this: Id) {
    // A finger has it, or it is on its way out.
    if get_flag(this, "isPulled", false) || get_flag(presented_of(this), "beingDismissed", false) {
        return;
    }
    lay_out_at(this, resting(this).1);
}

extern "C" fn lay_out_message(this: Id, _: Sel) {
    lay_out(this);
}

/// Goes to where the sheet belongs now, moving if it may.
pub(super) fn settle(this: Id, is_animated: bool) {
    if container_of(this) == 0 {
        return;
    }
    if is_animated && may_animate() {
        animate_here(
            SECONDS,
            Some(1.0),
            || {
                lay_out(this);
                sheet_look::push_back(this, true);
            },
            None,
        );
    } else {
        lay_out(this);
        sheet_look::push_back(this, true);
    }
}

// ----- The messages -----

extern "C" fn selected(this: Id, _: Sel) -> Id {
    get_id(this, "selectedDetentIdentifier")
}

extern "C" fn set_selected(this: Id, _: Sel, name: Id) {
    let copy = if name == 0 { 0 } else { string::make(&string::get(name)) };
    property_set_new(this, "selectedDetentIdentifier", copy);
    settle(this, false);
}

/// Chooses a detent because the user pulled the sheet there, and tells.
pub(super) fn choose(this: Id, name: &str) {
    let before = resting(this).0;
    property_set_new(this, "selectedDetentIdentifier", string::make(name));
    if before != name {
        let message = "sheetPresentationControllerDidChangeSelectedDetentIdentifier:";
        tell(get_id(this, "delegate"), message, &[this]);
    }
}

extern "C" fn animate_changes(this: Id, _: Sel, changes: usize) {
    let work = || {
        if changes != 0 {
            // SAFETY: a program's block that takes nothing.
            unsafe { mach::call_block(changes) };
        }
        settle(this, false);
    };
    animate_here(SECONDS, Some(1.0), work, None);
}

extern "C" fn changed(this: Id, _: Sel) {
    settle(this, false);
}

extern "C" fn content_changed(this: Id, _: Sel, _content: Id) {
    settle(this, true);
}

/// The card, made around the shown screen's view when first asked for.
extern "C" fn presented_view(this: Id, _: Sel) -> Id {
    match get_id(this, "card") {
        0 => sheet_look::make_card(this),
        card => card,
    }
}

extern "C" fn place(this: Id, _: Sel) -> Rect {
    place_at(this, resting(this).1)
}

extern "C" fn tapped_beside(this: Id, _: Sel) {
    if kind_of(this) != Kind::Whole {
        hiding::close_by_user(this);
    }
}

/// How high the card is shown now.
pub(super) fn height_now(this: Id) -> f64 {
    view_state(presented_view(this, 0)).frame.size.height
}

/// Marks that a finger moves the sheet, so that laying out doesn't.
pub(super) fn set_pulled(this: Id, is_pulled: bool) {
    property_set(this, "isPulled", is_pulled.into());
}

pub(super) fn is_pulled(this: Id) -> bool {
    property_get(this, "isPulled") == Some(1)
}
