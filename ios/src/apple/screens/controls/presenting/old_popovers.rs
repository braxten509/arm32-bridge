//! `UIPopoverController`, with which iPad programs showed boxes before iOS 8.
//!
//! Used by `super::register`. Uses `super::{container, popover_box, popovers}`, `controls::helpers`,
//! `graphics::geometry`, `screens::views` and `shared`.
//!
//! It isn't a presentation: the box simply lies over the window, and its content is told that it comes and goes.
//!
//! Main parts, in order: `register`, showing, laying out, going away, and the messages.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};

use super::container;
use super::popover_box::{self, find_place, Edge, Wish};
use super::popovers::{color_for, size_of, within};
use super::transition::room_in;
use crate::apple::graphics::geometry::{Rect, Size};
use crate::apple::graphics::layers::send_struct;
use crate::apple::screens::controls::helpers::{get_float, get_id, insets_property, later, object_dealloc, tell};
use crate::apple::screens::controls::Insets;
use crate::apple::screens::views::{
    allows_cross_shape, animate_here, appeared_at_once, attach, convert_rect_between, did_appear, did_disappear,
    disappeared_at_once, key_window, may_animate, place_upright, take_out, will_appear, will_disappear, window_of,
};
use crate::apple::shared::asking::ask;
use crate::apple::shared::counted;
use crate::apple::shared::described::Kind::{Copied, Flag, Strong, Weak};
use crate::apple::shared::described::{describe, Described, BARE};
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::{property_get, property_set, property_set_held, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

const CLASS: &str = "UIPopoverController";
const MARGIN: f64 = 10.0;
const SECONDS: f64 = 0.25;
/// `UIPopoverArrowDirectionUnknown`.
const UNKNOWN_ARROW: isize = isize::MAX;

struct WeakView {
    slot: Box<Id>,
}

impl WeakView {
    fn new(object: Id) -> Self {
        let mut slot = Box::new(0usize);
        counted::store_weak(&mut *slot, object);
        Self { slot }
    }

    fn load_retained(&self) -> Id {
        counted::load_weak_retained(&*self.slot)
    }
}

impl Drop for WeakView {
    fn drop(&mut self) {
        counted::store_weak(&mut *self.slot, 0);
    }
}

#[derive(Clone)]
struct Anchor {
    source: Option<Arc<WeakView>>,
    rect: Rect,
}

fn anchors() -> &'static Mutex<HashMap<Id, Anchor>> {
    static STORE: OnceLock<Mutex<HashMap<Id, Anchor>>> = OnceLock::new();
    STORE.get_or_init(|| Mutex::new(HashMap::new()))
}

pub(super) fn register() {
    describe(&[Described {
        name: CLASS,
        properties: &[
            ("delegate", Weak),
            ("passthroughViews", Copied),
            ("backgroundColor", Copied),
            ("popoverVisible", Flag(false)),
            ("contentViewController", Strong),
        ],
        ..BARE
    }]);
    methods(
        runtime::class_named(CLASS),
        &[
            ("initWithContentViewController:", start as usize),
            ("dealloc", dealloc as usize),
            ("setContentViewController:", set_content as usize),
            ("setContentViewController:animated:", set_content_animated as usize),
            ("popoverContentSize", size as usize),
            ("setPopoverContentSize:", set_size as usize),
            ("setPopoverContentSize:animated:", set_size_animated as usize),
            ("popoverArrowDirection", arrow as usize),
            ("popoverLayoutMargins", margins as usize),
            ("setPopoverLayoutMargins:", set_margins as usize),
            ("popoverBackgroundViewClass", background as usize),
            ("setPopoverBackgroundViewClass:", set_background as usize),
            (
                "presentPopoverFromRect:inView:permittedArrowDirections:animated:",
                show_from_rect as usize,
            ),
            (
                "presentPopoverFromBarButtonItem:permittedArrowDirections:animated:",
                show_from_item as usize,
            ),
            ("dismissPopoverAnimated:", dismiss as usize),
            ("containerViewWillLayoutSubviews", lay_out_message as usize),
            ("containerViewDidLayoutSubviews", nothing as usize),
            ("gamebridgeTappedBeside", tapped_beside as usize),
        ],
    );
}

extern "C" fn nothing(_: Id, _: Sel) {}

fn content_of(this: Id) -> Id {
    get_id(this, "contentViewController")
}

// ----- Showing -----

/// Shows the box beside a place in a view; without a view it is in the middle.
fn show(this: Id, place: Rect, view: Id, arrows: usize, is_animated: bool) {
    remove(this, false);
    let content = content_of(this);
    let window = match window_of(view) {
        0 => key_window(),
        window => window,
    };
    property_set(this, "popoverVisible", 1);
    if window == 0 || content == 0 {
        return;
    }
    let shown = container::make(this, room_in(window));
    place_upright(window, shown);
    attach(window, shown, None);
    property_set_object(this, "container", shown);
    counted::release(shown);
    let beside = if view == 0 {
        let room = room_in(shown);
        Rect::new(room.size.width / 2.0, room.size.height / 2.0, 0.0, 0.0)
    } else {
        convert_rect_between(view, shown, place)
    };
    keep_place(this, beside, arrows);
    if allows_cross_shape() {
        keep_anchor(this, view, place);
    }
    container::add_shade(shown, this, 0.0);
    let comes = will_appear(content, is_animated);
    let made = popover_box::make(runtime::send(content, "view", &[]), background(this, 0));
    property_set_object(this, "box", made);
    counted::release(made);
    runtime::send(shown, "addSubview:", &[made]);
    lay_out(this);
    if is_animated && may_animate() {
        send_struct(made, "setAlpha:", 0.0f64);
        counted::retain(content);
        let end: Box<dyn FnOnce(bool) + Send> = Box::new(move |_| {
            if comes {
                did_appear(content, true);
            }
            counted::release(content);
        });
        animate_here(SECONDS, None, || send_struct(made, "setAlpha:", 1.0f64), Some(end));
    } else if comes {
        appeared_at_once(content);
    }
    answer_for_absent(content);
}

/// Screens of services this phone lacks close themselves as if the user did.
fn answer_for_absent(content: Id) {
    const MESSAGE: &str = "gamebridgeAnswerShown";
    if runtime::responds(content, MESSAGE) {
        later(move || {
            runtime::send(content, MESSAGE, &[]);
        });
    }
}

fn keep_place(this: Id, beside: Rect, arrows: usize) {
    for (name, value) in [
        ("beside.x", beside.origin.x),
        ("beside.y", beside.origin.y),
        ("beside.w", beside.size.width),
        ("beside.h", beside.size.height),
    ] {
        property_set(this, name, value.to_bits());
    }
    property_set(this, "allowedArrows", arrows as u64);
}

fn keep_anchor(this: Id, source_view: Id, source_rect: Rect) {
    let anchor = Anchor {
        source: (source_view != 0).then(|| Arc::new(WeakView::new(source_view))),
        rect: source_rect,
    };
    let old = anchors()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(this, anchor);
    drop(old);
}

fn clear_anchor(this: Id) {
    let old = anchors()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .remove(&this);
    drop(old);
}

fn current_beside(this: Id, container: Id) -> Rect {
    let part = |name| get_float(this, name, 0.0);
    if allows_cross_shape() && container != 0 {
        let anchor = anchors()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get(&this)
            .cloned();
        if let Some(anchor) = anchor {
            let Some(weak) = anchor.source else {
                let room = room_in(container);
                return Rect::new(room.size.width / 2.0, room.size.height / 2.0, 0.0, 0.0);
            };
            let source = weak.load_retained();
            if source != 0 {
                let converted = (window_of(source) == window_of(container))
                    .then(|| convert_rect_between(source, container, anchor.rect));
                counted::release(source);
                if let Some(rect) = converted {
                    return rect;
                }
            }
        }
    }
    Rect::new(part("beside.x"), part("beside.y"), part("beside.w"), part("beside.h"))
}

// ----- Laying out -----

fn lay_out(this: Id) {
    let view = get_id(this, "box");
    if view == 0 {
        return;
    }
    let container = get_id(this, "container");
    let beside = current_beside(this, container);
    let edge = Edge::of(background(this, 0));
    let spot = find_place(Wish {
        content: size(this, 0),
        beside,
        room: within(room_in(container), margins(this, 0)),
        allowed: property_get(this, "allowedArrows").unwrap_or(0) as usize,
        edge,
    });
    property_set(this, "arrowDirection", spot.arrow as u64);
    let content = runtime::send(content_of(this), "view", &[]);
    popover_box::lay_out(view, spot, edge, color_for(get_id(this, "backgroundColor"), content));
}

extern "C" fn lay_out_message(this: Id, _: Sel) {
    lay_out(this);
}

// ----- Going away -----

fn remove(this: Id, is_animated: bool) {
    clear_anchor(this);
    let shown = get_id(this, "container");
    property_set(this, "popoverVisible", 0);
    if shown == 0 {
        return;
    }
    let (content, view) = (content_of(this), get_id(this, "box"));
    counted::retain(shown);
    counted::retain(content);
    container::let_go(shown);
    property_set_object(this, "container", 0);
    property_set_object(this, "box", 0);
    let goes = will_disappear(content, is_animated);
    let end = move || {
        take_out(shown);
        match (goes, is_animated) {
            (true, true) => did_disappear(content, true),
            (true, false) => disappeared_at_once(content),
            _ => {}
        }
        counted::release(content);
        counted::release(shown);
    };
    if is_animated && may_animate() {
        let fade = || send_struct(view, "setAlpha:", 0.0f64);
        animate_here(SECONDS, None, fade, Some(Box::new(move |_| end())));
    } else {
        end();
    }
}

extern "C" fn dismiss(this: Id, _: Sel, is_animated: u8) {
    remove(this, is_animated != 0);
}

extern "C" fn tapped_beside(this: Id, _: Sel) {
    let delegate = get_id(this, "delegate");
    let answer = tell(delegate, "popoverControllerShouldDismissPopover:", &[this]);
    if answer.is_some_and(|answer| answer & 0xFF == 0) {
        return;
    }
    remove(this, true);
    tell(delegate, "popoverControllerDidDismissPopover:", &[this]);
}

/// A box doesn't outlive its popover.
extern "C" fn dealloc(this: Id, selector: Sel) {
    remove(this, false);
    object_dealloc(this, selector);
}

// ----- The messages -----

extern "C" fn start(this: Id, _: Sel, content: Id) -> Id {
    property_set_held(this, "contentViewController", content);
    this
}

extern "C" fn set_content(this: Id, _: Sel, content: Id) {
    let is_shown = get_id(this, "container") != 0;
    if content == content_of(this) {
        return;
    }
    if !is_shown {
        property_set_held(this, "contentViewController", content);
        return;
    }
    let part = |name| get_float(this, name, 0.0);
    let beside = Rect::new(part("beside.x"), part("beside.y"), part("beside.w"), part("beside.h"));
    let window = window_of(get_id(this, "container"));
    let arrows = property_get(this, "allowedArrows").unwrap_or(0) as usize;
    remove(this, false);
    property_set_held(this, "contentViewController", content);
    show(this, beside, window, arrows, false);
}

extern "C" fn set_content_animated(this: Id, selector: Sel, content: Id, _is_animated: u8) {
    set_content(this, selector, content);
}

/// The size a program set, else the one its content wants.
extern "C" fn size(this: Id, _: Sel) -> Size {
    if property_get(this, "size.w").is_none() {
        return size_of(content_of(this));
    }
    Size {
        width: get_float(this, "size.w", 0.0),
        height: get_float(this, "size.h", 0.0),
    }
}

extern "C" fn set_size(this: Id, _: Sel, size: Size) {
    property_set(this, "size.w", size.width.to_bits());
    property_set(this, "size.h", size.height.to_bits());
    lay_out(this);
}

extern "C" fn set_size_animated(this: Id, selector: Sel, size: Size, is_animated: u8) {
    if is_animated != 0 && may_animate() {
        animate_here(SECONDS, None, || set_size(this, selector, size), None);
    } else {
        set_size(this, selector, size);
    }
}

extern "C" fn arrow(this: Id, _: Sel) -> isize {
    property_get(this, "arrowDirection").map_or(UNKNOWN_ARROW, |arrow| arrow as isize)
}

insets_property!(margins_set, set_margins, "popoverLayoutMargins");

extern "C" fn margins(this: Id, selector: Sel) -> Insets {
    if property_get(this, "popoverLayoutMargins").is_some() {
        return margins_set(this, selector);
    }
    Insets {
        top: MARGIN,
        left: MARGIN,
        bottom: MARGIN,
        right: MARGIN,
    }
}

extern "C" fn background(this: Id, _: Sel) -> Class {
    property_get(this, "backgroundClass").unwrap_or(0) as Class
}

extern "C" fn set_background(this: Id, _: Sel, class: Class) {
    property_set(this, "backgroundClass", class as u64);
}

extern "C" fn show_from_rect(this: Id, _: Sel, place: Rect, view: Id, arrows: usize, is_animated: u8) {
    show(this, place, view, arrows, is_animated != 0);
}

extern "C" fn show_from_item(this: Id, _: Sel, item: Id, arrows: usize, is_animated: u8) {
    let view = if item != 0 && runtime::responds(item, "gamebridgeShownView") {
        runtime::send(item, "gamebridgeShownView", &[])
    } else {
        0
    };
    let place = if view == 0 {
        Rect::default()
    } else {
        ask(view, "bounds")
    };
    show(this, place, view, arrows, is_animated != 0);
}
