//! `UIPopoverPresentationController`: screens in a box beside what they belong to.
//!
//! Used by `super::{register, showing, styles}`. Uses `super::{container, controller, hiding, popover_box, sheets}`,
//! `controls::helpers`, `graphics::geometry`, `screens::{traits, views}` and `shared`.
//!
//! Main parts, in order: `register`, what goes before showing, where the box goes, and the messages.

use super::container;
use super::controller::{self, container_of, presented_of, presenting_of};
use super::popover_box::{self, find_place, Edge, Spot, Wish};
use super::transition::room_in;
use super::{hiding, sheets};
use crate::apple::graphics::geometry::{Rect, Size};
use crate::apple::screens::controls::helpers::{get_id, insets_property, tell};
use crate::apple::screens::controls::Insets;
use crate::apple::screens::views::convert_rect_between;
use crate::apple::shared::asking::ask;
use crate::apple::shared::counted;
use crate::apple::shared::described::Kind::{Copied, Flag, Strong, Whole};
use crate::apple::shared::described::{describe, Described, BARE};
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

pub(super) const CLASS: &str = "UIPopoverPresentationController";
const BACKGROUND: &str = "UIPopoverBackgroundView";
const ANY_ARROW: isize = 15;
/// The arrow's direction before a box has one.
const UNKNOWN_ARROW: isize = isize::MAX;
const USUAL_SIZE: Size = Size {
    width: 320.0,
    height: 480.0,
};
const MARGIN: f64 = 10.0;

pub(super) fn register() {
    describe(&[
        Described {
            name: CLASS,
            parent: controller::CLASS,
            properties: &[
                ("permittedArrowDirections", Whole(ANY_ARROW)),
                ("sourceView", Strong),
                ("sourceItem", Strong),
                ("barButtonItem", Strong),
                ("backgroundColor", Copied),
                ("passthroughViews", Copied),
                ("canOverlapSourceViewRect", Flag(false)),
            ],
            ..BARE
        },
        Described {
            name: BACKGROUND,
            parent: "UIView",
            ..BARE
        },
    ]);
    methods(
        runtime::class_named(CLASS),
        &[
            ("sourceRect", source_rect as usize),
            ("setSourceRect:", set_source_rect as usize),
            ("arrowDirection", arrow as usize),
            ("popoverLayoutMargins", margins as usize),
            ("setPopoverLayoutMargins:", set_margins as usize),
            ("popoverBackgroundViewClass", background as usize),
            ("setPopoverBackgroundViewClass:", set_background as usize),
            ("adaptiveSheetPresentationController", sheet as usize),
            ("presentedView", presented_view as usize),
            ("frameOfPresentedViewInContainerView", place as usize),
            ("containerViewWillLayoutSubviews", lay_out as usize),
            (
                "preferredContentSizeDidChangeForChildContentContainer:",
                content_changed as usize,
            ),
            ("gamebridgeLayOut", lay_out as usize),
            ("gamebridgeTappedBeside", tapped_beside as usize),
        ],
    );
    let class = runtime::class_named(BACKGROUND);
    crate::apple::shared::object::class_methods(class, &[("wantsDefaultContentAppearance", yes as usize)]);
    popover_box::register();
}

insets_property!(margins_set, set_margins, "popoverLayoutMargins");

extern "C" fn yes(_: Class, _: Sel) -> bool {
    true
}

extern "C" fn margins(this: Id, selector: Sel) -> Insets {
    if property_get(this, "popoverLayoutMargins").is_none() {
        return Insets {
            top: MARGIN,
            left: MARGIN,
            bottom: MARGIN,
            right: MARGIN,
        };
    }
    margins_set(this, selector)
}

// ----- Before showing -----

fn is_popover(presentation: Id) -> bool {
    crate::apple::screens::controls::helpers::class_is(presentation, CLASS)
}

/// The last moment for a program to say where a popover belongs.
pub(super) fn prepare(presentation: Id) {
    if is_popover(presentation) {
        let message = "prepareForPopoverPresentation:";
        tell(get_id(presentation, "delegate"), message, &[presentation]);
    }
}

/// The sheet a popover becomes where there is no room for a box.
pub(super) fn own_sheet(presentation: Id) -> Id {
    let known = get_id(presentation, "ownSheet");
    if known != 0 {
        return known;
    }
    let made = runtime::send(runtime::class_named(sheets::CLASS), "alloc", &[]);
    let arguments = [presented_of(presentation), presenting_of(presentation)];
    let start = "initWithPresentedViewController:presentingViewController:";
    let made = runtime::send(made, start, &arguments);
    property_set(made, "presentationStyle", super::styles::FORM as u64);
    property_set_object(presentation, "ownSheet", made);
    counted::release(made);
    made
}

extern "C" fn sheet(this: Id, _: Sel) -> Id {
    own_sheet(this)
}

// ----- Where the box goes -----

/// What a popover belongs to, in its container.
fn beside(this: Id) -> Rect {
    let container = container_of(this);
    let item = match get_id(this, "sourceItem") {
        0 => get_id(this, "barButtonItem"),
        item => item,
    };
    let is_view = item != 0 && runtime::is_kind_of(item, runtime::class_named("UIView"));
    let item_view = match item {
        0 => 0,
        _ if is_view => item,
        _ if runtime::responds(item, "gamebridgeShownView") => runtime::send(item, "gamebridgeShownView", &[]),
        _ => 0,
    };
    let source = if item_view != 0 {
        item_view
    } else {
        get_id(this, "sourceView")
    };
    if source == 0 {
        let room = room_in(container);
        return Rect::new(room.size.width / 2.0, room.size.height / 2.0, 0.0, 0.0);
    }
    let place = if item_view == 0 && property_get(this, "hasSourceRect") == Some(1) {
        source_rect(this, 0)
    } else {
        ask(source, "bounds")
    };
    convert_rect_between(source, container, place)
}

pub(super) fn size_of(screen: Id) -> Size {
    let wanted: Size = ask(screen, "preferredContentSize");
    let pick = |wanted: f64, usual: f64| if wanted > 0.0 { wanted } else { usual };
    Size {
        width: pick(wanted.width, USUAL_SIZE.width),
        height: pick(wanted.height, USUAL_SIZE.height),
    }
}

/// A container's bounds without the margins a box keeps.
pub(super) fn within(room: Rect, margins: Insets) -> Rect {
    Rect::new(
        room.origin.x + margins.left,
        room.origin.y + margins.top,
        room.size.width - margins.left - margins.right,
        room.size.height - margins.top - margins.bottom,
    )
}

fn edge_of(this: Id) -> Edge {
    Edge::of(background(this, 0))
}

fn spot_of(this: Id) -> Spot {
    find_place(Wish {
        content: size_of(presented_of(this)),
        beside: beside(this),
        room: within(room_in(container_of(this)), margins(this, 0)),
        allowed: runtime::send(this, "permittedArrowDirections", &[]),
        edge: edge_of(this),
    })
}

/// The color a box has when its program names none: that of its content, else the window's.
pub(super) fn color_for(chosen: Id, content: Id) -> Id {
    if chosen != 0 {
        return chosen;
    }
    match runtime::send(content, "backgroundColor", &[]) {
        0 => runtime::send(runtime::class_named("UIColor"), "systemBackgroundColor", &[]),
        color => color,
    }
}

extern "C" fn lay_out(this: Id, _: Sel) {
    let container = container_of(this);
    if container == 0 {
        return;
    }
    if get_id(container, "shade") == 0 {
        container::add_shade(container, this, 0.0);
    }
    let view = presented_view(this, 0);
    let spot = spot_of(this);
    property_set(this, "arrowDirection", spot.arrow as u64);
    let content = runtime::send(presented_of(this), "view", &[]);
    let color = color_for(get_id(this, "backgroundColor"), content);
    popover_box::lay_out(view, spot, edge_of(this), color);
}

// ----- The messages -----

extern "C" fn source_rect(this: Id, _: Sel) -> Rect {
    let part = |name| property_get(this, name).map_or(0.0, f64::from_bits);
    Rect::new(part("source.x"), part("source.y"), part("source.w"), part("source.h"))
}

extern "C" fn set_source_rect(this: Id, _: Sel, place: Rect) {
    property_set(this, "hasSourceRect", 1);
    for (name, value) in [
        ("source.x", place.origin.x),
        ("source.y", place.origin.y),
        ("source.w", place.size.width),
        ("source.h", place.size.height),
    ] {
        property_set(this, name, value.to_bits());
    }
    if container_of(this) != 0 {
        lay_out(this, 0);
    }
}

extern "C" fn arrow(this: Id, _: Sel) -> isize {
    property_get(this, "arrowDirection").map_or(UNKNOWN_ARROW, |arrow| arrow as isize)
}

extern "C" fn background(this: Id, _: Sel) -> Class {
    property_get(this, "backgroundClass").unwrap_or(0) as Class
}

extern "C" fn set_background(this: Id, _: Sel, class: Class) {
    property_set(this, "backgroundClass", class as u64);
}

/// The box, made around the shown screen's view when first asked for.
extern "C" fn presented_view(this: Id, _: Sel) -> Id {
    let known = get_id(this, "box");
    let screen = presented_of(this);
    if known != 0 || screen == 0 {
        return known;
    }
    let made = popover_box::make(runtime::send(screen, "view", &[]), background(this, 0));
    property_set_object(this, "box", made);
    counted::release(made);
    made
}

extern "C" fn place(this: Id, _: Sel) -> Rect {
    if container_of(this) == 0 {
        return Rect::default();
    }
    spot_of(this).frame
}

extern "C" fn content_changed(this: Id, _: Sel, _content: Id) {
    lay_out(this, 0);
}

/// Its own delegate messages from before there were those of every presentation are asked as well.
extern "C" fn tapped_beside(this: Id, _: Sel) {
    let delegate = get_id(this, "delegate");
    let question = "popoverPresentationControllerShouldDismissPopover:";
    if tell(delegate, question, &[this]).is_some_and(|answer| answer & 0xFF == 0) {
        return;
    }
    counted::autorelease(counted::retain(this));
    hiding::close_by_user(this);
    if get_id(presented_of(this), "presenting") != 0 {
        tell(delegate, "popoverPresentationControllerDidDismissPopover:", &[this]);
    }
}
