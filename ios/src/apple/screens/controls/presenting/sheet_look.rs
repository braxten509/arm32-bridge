//! What a sheet looks like: its card with round corners and a grabber, and the screen behind it, pushed back.
//!
//! Used by `super::{sheets, sheet_pulling, motions, hiding}`. Uses `super::{controller, showing, sheets, transition}`,
//! `controls::helpers`, `graphics::{geometry, layers}`, `screens::{traits, views}` and `shared`.
//!
//! Main parts, in order: making the card, placing it, the screen behind, and coming and going.

use super::controller::{container_of, presented_of, presenting_of};
use super::sheet_pulling;
use super::sheets::{self, corner_of, height_now, kind_of, resting, top_of, Kind};
use super::showing::SHOWN_BY;
use super::transition::{layer_of, room_in};
use crate::apple::graphics::geometry::{Rect, Transform, IDENTITY};
use crate::apple::graphics::layers::send_struct;
use crate::apple::screens::controls::helpers::{
    class_is, colored, get_float, get_id, new_view_named, set_float, set_frame, view_class,
};
use crate::apple::screens::traits::{shade_color, Shade};
use crate::apple::screens::views::view_state;
use crate::apple::shared::asking::ask;
use crate::apple::shared::counted;
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Id};

const CARD: &str = "UIDropShadowView";
/// `UIViewAutoresizingFlexibleWidth | UIViewAutoresizingFlexibleHeight`.
const FILLS: usize = 2 | 16;
const GRABBER_SIZE: (f64, f64) = (36.0, 5.0);
const GRABBER_TOP: f64 = 5.0;
const GRABBER: Shade = ([0.235, 0.235, 0.263, 0.3], [0.922, 0.922, 0.961, 0.3]);
/// The two upper corners, and all of them, as `CACornerMask`.
const UPPER_CORNERS: usize = 1 | 2;
const ALL_CORNERS: usize = 15;
/// How much narrower the screen behind gets on each side, and how far it looks out above the card.
const BEHIND_MARGIN: f64 = 16.0;
const BEHIND_ABOVE: f64 = 10.0;
const BEHIND_CORNER: f64 = 10.0;
const SHADOW_RADIUS: f64 = 20.0;
const SHADOW_STRENGTH: f32 = 0.15;

pub(super) fn register() {
    view_class(CARD, "UIView");
}

// ----- The card -----

/// Makes the card around the shown screen's view.
pub(super) fn make_card(presentation: Id) -> Id {
    let screen = presented_of(presentation);
    if screen == 0 {
        return 0;
    }
    let content = runtime::send(screen, "view", &[]);
    let place = ask::<Rect>(content, "bounds");
    let card = new_view_named(CARD, Rect::new(0.0, 0.0, place.size.width, place.size.height));
    property_set_object(presentation, "card", card);
    counted::release(card);
    runtime::send(content, "setAutoresizingMask:", &[FILLS]);
    // What is round is a view inside, so that the card can have a shadow.
    let inside = new_view_named("UIView", ask(card, "bounds"));
    runtime::send(inside, "setAutoresizingMask:", &[FILLS]);
    runtime::send(inside, "setClipsToBounds:", &[1]);
    runtime::send(card, "addSubview:", &[inside]);
    property_set_object(card, "inside", inside);
    counted::release(inside);
    set_frame(content, ask(inside, "bounds"));
    runtime::send(inside, "addSubview:", &[content]);
    sheet_pulling::watch(presentation, card);
    card
}

pub(super) fn place_card(presentation: Id, card: Id, place: Rect) {
    let inside = get_id(card, "inside");
    if view_state(card).frame != place {
        set_frame(card, place);
    }
    let layer = layer_of(inside);
    send_struct(layer, "setCornerRadius:", corner_of(presentation));
    let is_card = kind_of(presentation) == Kind::Centered;
    let corners = if is_card { ALL_CORNERS } else { UPPER_CORNERS };
    runtime::send(layer, "setMaskedCorners:", &[corners]);
    if is_card {
        let shadow = layer_of(card);
        send_struct(shadow, "setShadowRadius:", SHADOW_RADIUS);
        send_struct(shadow, "setShadowOpacity:", SHADOW_STRENGTH);
    }
    place_grabber(presentation, card, place.size.width);
}

fn place_grabber(presentation: Id, card: Id, width: f64) {
    let is_wanted = kind_of(presentation) == Kind::Attached
        && runtime::send(presentation, "prefersGrabberVisible", &[]) & 0xFF != 0;
    let known = get_id(card, "grabber");
    if !is_wanted {
        if known != 0 {
            runtime::send(known, "setHidden:", &[1]);
        }
        return;
    }
    let place = Rect::new(
        (width - GRABBER_SIZE.0) / 2.0,
        GRABBER_TOP,
        GRABBER_SIZE.0,
        GRABBER_SIZE.1,
    );
    if known != 0 {
        runtime::send(known, "setHidden:", &[0]);
        set_frame(known, place);
        runtime::send(card, "bringSubviewToFront:", &[known]);
        return;
    }
    let grabber = new_view_named("UIView", place);
    runtime::send(grabber, "setBackgroundColor:", &[shade_color(GRABBER)]);
    send_struct(layer_of(grabber), "setCornerRadius:", GRABBER_SIZE.1 / 2.0);
    runtime::send(grabber, "setUserInteractionEnabled:", &[0]);
    runtime::send(card, "addSubview:", &[grabber]);
    property_set_object(card, "grabber", grabber);
    counted::release(grabber);
}

// ----- The screen behind -----

/// What is pushed back: the presenting screen's view, or the card it is on itself.
fn behind(presentation: Id) -> Id {
    let presenting = presenting_of(presentation);
    if presenting == 0 {
        return 0;
    }
    let shown_by = get_id(presenting, SHOWN_BY);
    if shown_by == 0 {
        return runtime::send(presenting, "view", &[]);
    }
    if class_is(shown_by, sheets::CLASS) && kind_of(shown_by) == Kind::Attached {
        super::controller::view_of(shown_by)
    } else {
        0
    }
}

/// How far the screen behind is pushed back while the card is this high: all the way behind a large sheet.
fn share_at(presentation: Id, height: f64) -> f64 {
    let all = sheets::all_heights(presentation);
    let highest = room_in(container_of(presentation)).size.height - top_of(presentation);
    let is_large = all.last().is_some_and(|&(_, most)| most >= highest - 1.0);
    if !is_large || sheets::undimmed_height(presentation).is_some_and(|undimmed| undimmed >= highest - 1.0) {
        return 0.0;
    }
    let lower = if all.len() > 1 { all[all.len() - 2].1 } else { 0.0 };
    ((height - lower) / (highest - lower).max(1.0)).clamp(0.0, 1.0)
}

/// Pushes the screen behind back as far as the card's height asks for, or lets it come forward again.
pub(super) fn push_back(presentation: Id, is_there: bool) {
    let share = if is_there && kind_of(presentation) == Kind::Attached {
        share_at(
            presentation,
            if sheets::is_pulled(presentation) {
                height_now(presentation)
            } else {
                resting(presentation).1
            },
        )
    } else {
        0.0
    };
    push_to(presentation, share);
}

pub(super) fn push_to(presentation: Id, share: f64) {
    let view = behind(presentation);
    if view == 0 {
        return;
    }
    let is_pushed = property_get(view, "isPushedBack") == Some(1);
    if !is_pushed {
        // Something with a turn or a size of its own stays as it is.
        if share == 0.0 || ask::<Transform>(view, "transform") != IDENTITY {
            return;
        }
        property_set(view, "isPushedBack", 1);
        let target = wrap_in_window(view);
        let layer = layer_of(target);
        set_float(view, "cornerBefore", ask::<f64>(layer, "cornerRadius"));
        property_set(
            view,
            "clipsBefore",
            (runtime::send(target, "clipsToBounds", &[]) & 0xFF) as u64,
        );
        runtime::send(target, "setClipsToBounds:", &[1]);
        put_black_behind(target);
    }
    let wrapper = get_id(view, "pushWrapper");
    let target = if wrapper != 0 && view_state(view).superview == wrapper {
        wrapper
    } else {
        view
    };
    let size = ask::<Rect>(target, "bounds").size;
    let on_card = get_id(presenting_of(presentation), SHOWN_BY) != 0;
    let full = 1.0 - 2.0 * BEHIND_MARGIN / size.width.max(1.0);
    let scale = 1.0 - (1.0 - full) * share;
    // Its upper edge comes to lie a little above the card's.
    let top = if on_card {
        -BEHIND_ABOVE
    } else {
        top_of(presentation) - BEHIND_ABOVE
    };
    let down = top * share - size.height * (1.0 - scale) / 2.0;
    let turned = Transform {
        a: scale,
        d: scale,
        ty: if share == 0.0 { 0.0 } else { down },
        ..IDENTITY
    };
    send_struct(target, "setTransform:", turned);
    let before = get_float(view, "cornerBefore", 0.0);
    send_struct(
        layer_of(target),
        "setCornerRadius:",
        before + (BEHIND_CORNER - before) * share,
    );
}

/// Wraps a root view inside a `UIDropShadowView` while pushed back so its own frame stays intact.
fn wrap_in_window(view: Id) -> Id {
    let above = view_state(view).superview;
    if above == 0 || !class_is(above, "UIWindow") {
        return view;
    }
    let place = ask::<Rect>(view, "frame");
    let wrapper = new_view_named(CARD, place);
    let index = view_state(above).subviews.iter().position(|&child| child == view);
    runtime::send(above, "insertSubview:atIndex:", &[wrapper, index.unwrap_or(0)]);
    runtime::send(wrapper, "addSubview:", &[view]);
    set_frame(view, Rect::new(0.0, 0.0, place.size.width, place.size.height));
    // Unretained: the window retains `wrapper` while it sits in the hierarchy, avoiding a cycle with `view`.
    property_set(view, "pushWrapper", wrapper as u64);
    counted::release(wrapper);
    wrapper
}

/// Around a screen that is pushed back it is black.
fn put_black_behind(target: Id) {
    let above = view_state(target).superview;
    if above == 0 || !class_is(above, "UIWindow") {
        return;
    }
    let black = new_view_named("UIView", ask(above, "bounds"));
    runtime::send(black, "setAutoresizingMask:", &[FILLS]);
    runtime::send(black, "setBackgroundColor:", &[colored([0.0, 0.0, 0.0, 1.0])]);
    runtime::send(above, "insertSubview:belowSubview:", &[black, target]);
    property_set_object(target, "blackBehind", black);
    counted::release(black);
}

/// The screen behind is as it was before the sheet.
pub(super) fn restore(presentation: Id) {
    let view = behind(presentation);
    if view == 0 || property_get(view, "isPushedBack") != Some(1) {
        return;
    }
    push_to(presentation, 0.0);
    let wrapper = get_id(view, "pushWrapper");
    let wrapper = if wrapper != 0 && view_state(view).superview == wrapper {
        wrapper
    } else {
        property_set(view, "pushWrapper", 0);
        0
    };
    let target = if wrapper != 0 { wrapper } else { view };
    property_set(view, "isPushedBack", 0);
    let clips = property_get(view, "clipsBefore").unwrap_or(0) as usize;
    runtime::send(target, "setClipsToBounds:", &[clips]);
    let black = get_id(target, "blackBehind");
    if black != 0 {
        runtime::send(black, "removeFromSuperview", &[]);
        property_set_object(target, "blackBehind", 0);
    }
    if wrapper != 0 {
        counted::retain(wrapper);
        let above = view_state(wrapper).superview;
        let place = ask::<Rect>(wrapper, "frame");
        if above != 0 {
            let index = view_state(above).subviews.iter().position(|&child| child == wrapper);
            runtime::send(above, "insertSubview:atIndex:", &[view, index.unwrap_or(0)]);
            set_frame(view, place);
        }
        runtime::send(wrapper, "removeFromSuperview", &[]);
        property_set(view, "pushWrapper", 0);
        counted::release(wrapper);
    }
}

// ----- Coming and going -----

fn is_sheet(presentation: Id) -> bool {
    class_is(presentation, sheets::CLASS)
}

/// Before a sheet comes: nothing is dark yet.
pub(super) fn before_coming(presentation: Id) {
    if is_sheet(presentation) {
        let shade = get_id(container_of(presentation), "shade");
        property_set(shade, "lightWhenThere", ask::<f64>(shade, "alpha").to_bits());
        send_struct(shade, "setAlpha:", 0.0f64);
    }
}

/// What moves along with a sheet that comes or goes: the shade, and the screen behind.
pub(super) fn along(presentation: Id, is_leaving: bool) {
    if !is_sheet(presentation) {
        return;
    }
    let shade = get_id(container_of(presentation), "shade");
    let light = if is_leaving {
        0.0
    } else {
        get_float(shade, "lightWhenThere", 1.0)
    };
    send_struct(shade, "setAlpha:", light);
    push_back(presentation, !is_leaving);
}

/// After a sheet is gone for good.
pub(super) fn after_leaving(presentation: Id) {
    if is_sheet(presentation) {
        restore(presentation);
    }
}
