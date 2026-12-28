//! Fingers on a web page, and where the page is scrolled to.
//!
//! Used by `super` (news of scrolling), and by `screens::controls::web_views`, which gives both kinds of
//! web view these methods and their scroll view its class. Uses `screens::{touch, views}`.
//!
//! Main parts, in order: `register_touches`, the fingers, `scroll_view`, and scrolling both ways.

use super::{ask, flag, is_open, token_of};
use crate::apple::core_data::collections;
use crate::apple::graphics::geometry::{Point, Rect, Size};
use crate::apple::graphics::layers::send_struct;
use crate::apple::screens::controls::new_view_named;
use crate::apple::screens::touch;
use crate::apple::screens::views::{pass_touch, state::view_frame};
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

/// The scroll views of web views, as Apple calls them.
const SCROLL_CLASS: &str = "WKScrollView";
const OLD_SCROLL_CLASS: &str = "_UIWebViewScrollView";
const SCROLL_KEY: &str = "scrollView";
/// The number of the page a scroll view belongs to.
const PAGE_OF_SCROLL: &str = "webPageOfScroll";
const VIEW_INSTANCE_SIZE: usize = 16;
/// Set while the page itself tells where it is, so that it isn't sent there again.
const FROM_PAGE: &str = "scrolledByPage";

/// Gives a class of web view the fingers of its pages.
pub(in crate::apple::screens) fn register_touches(class: Class) {
    if runtime::class_named(SCROLL_CLASS) == 0 {
        for name in [SCROLL_CLASS, OLD_SCROLL_CLASS] {
            let scroll = define_class(name, "UIScrollView", VIEW_INSTANCE_SIZE);
            methods(
                scroll,
                &[
                    ("setContentOffset:", set_offset as usize),
                    ("setScrollEnabled:", set_enabled as usize),
                ],
            );
        }
    }
    methods(
        class,
        &[
            ("touchesBegan:withEvent:", began as usize),
            ("touchesMoved:withEvent:", moved as usize),
            ("touchesEnded:withEvent:", ended as usize),
            ("touchesCancelled:withEvent:", cancelled as usize),
        ],
    );
}

// ----- Fingers -----

/// Hands fingers to the page; without one they go on to the next view, as for any view.
fn fingers(view: Id, name: &'static str, phase: &str, touches: Id, event: Id) {
    let token = token_of(view);
    if token == 0 {
        return pass_touch(view, name, touches, event);
    }
    for finger in collections::array_items(runtime::send(touches, "allObjects", &[])) {
        let place = touch::objects::location_in(finger, view);
        let words = [phase, &finger.to_string(), &place.x.to_string(), &place.y.to_string()];
        ask(token, "touch", &words);
    }
}

extern "C" fn began(this: Id, _: Sel, touches: Id, event: Id) {
    fingers(this, "touchesBegan:withEvent:", "began", touches, event);
}

extern "C" fn moved(this: Id, _: Sel, touches: Id, event: Id) {
    fingers(this, "touchesMoved:withEvent:", "moved", touches, event);
}

extern "C" fn ended(this: Id, _: Sel, touches: Id, event: Id) {
    fingers(this, "touchesEnded:withEvent:", "ended", touches, event);
}

extern "C" fn cancelled(this: Id, _: Sel, touches: Id, event: Id) {
    fingers(this, "touchesCancelled:withEvent:", "cancelled", touches, event);
}

// ----- Scrolling -----

/// The scroll view a web view hands out, made when first asked for.
pub(in crate::apple::screens) fn scroll_view(web: Id) -> Id {
    if let Some(view) = property_get(web, SCROLL_KEY).filter(|&view| view != 0) {
        return view as Id;
    }
    let old = runtime::is_kind_of(web, runtime::class_named("UIWebView"));
    let name = if old { OLD_SCROLL_CLASS } else { SCROLL_CLASS };
    let frame = Rect {
        origin: Point::default(),
        size: view_frame(web, 0).size,
    };
    let view = new_view_named(name, frame);
    property_set(view, PAGE_OF_SCROLL, token_of(web));
    property_set_object(web, SCROLL_KEY, view);
    crate::apple::shared::counted::release(view);
    view
}

fn to_super<Value: Copy>(this: Id, selector: Sel, value: Value) {
    let parent = runtime::class_named("UIScrollView");
    let found = runtime::lock().lookup(parent, selector);
    if let Some(found) = found {
        // SAFETY: both of these `UIScrollView` methods take one value of this kind and answer nothing.
        let call: extern "C" fn(Id, Sel, Value) = unsafe { std::mem::transmute(found) };
        call(this, selector, value);
    }
}

fn page_of(scroll: Id) -> u64 {
    property_get(scroll, PAGE_OF_SCROLL).unwrap_or(0)
}

extern "C" fn set_offset(this: Id, selector: Sel, value: Point) {
    to_super(this, selector, value);
    let token = page_of(this);
    if token != 0 && property_get(this, FROM_PAGE).unwrap_or(0) == 0 {
        ask(token, "scroll", &[&value.x.to_string(), &value.y.to_string()]);
    }
}

extern "C" fn set_enabled(this: Id, selector: Sel, on: u8) {
    to_super(this, selector, on);
    follow_enabled(this);
}

/// Lets an open page scroll, or keeps it still, as its scroll view says.
fn follow_enabled(scroll: Id) {
    let token = page_of(scroll);
    if token != 0 {
        let on = runtime::send(scroll, "isScrollEnabled", &[]) & 0xFF != 0;
        ask(token, "scrolls", &[flag(on)]);
    }
}

/// The view's page has come or gone: its scroll view belongs to it from now on, as far as it says.
pub(super) fn page_changed(view: Id) {
    if let Some(scroll) = property_get(view, SCROLL_KEY).filter(|&scroll| scroll != 0) {
        property_set(scroll as Id, PAGE_OF_SCROLL, token_of(view));
        follow_enabled(scroll as Id);
    }
}

/// The page is at `place`: x, y, and the width and height of all of it.
pub(super) fn scrolled(view: Id, place: [f64; 4]) {
    if !is_open(view) {
        return;
    }
    let [x, y, width, height] = place;
    let scroll = scroll_view(view);
    property_set(scroll, FROM_PAGE, 1);
    let size = Size { width, height };
    send_struct::<Size>(scroll, "setContentSize:", size);
    send_struct::<Point>(scroll, "setContentOffset:", Point { x, y });
    property_set(scroll, FROM_PAGE, 0);
}
