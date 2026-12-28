//! The two thin bars that show where a scroll view is in its content.
//!
//! Used by `scroll`, `scroll_drag`, `scroll_bar_drag` and `scroll_motion` when content moves or a finger comes or goes, and by
//! `screens::views` when a scroll view comes to a window. Uses `super::{control_parts, helpers, scroll}`,
//! `core_data::run_loop`, `graphics::{animation, geometry}`, `screens::views`, `shared::properties`, and
//! `apple_objects::runtime`.
//!
//! Main parts, in order: sizes and times, `register`, where a bar lies, making and removing bars,
//! showing and hiding them, and a finger that holds one.
//!
//! As on an iPhone they are two views inside the scroll view, clear until a finger scrolls or a game asks for them.

use super::control_parts::{round, slide_for};
use super::helpers::{
    class_is, frame_of, get_flag, get_float, get_id, new_view_named, set_float, set_frame, view_class, Insets,
};
use super::scroll::content_offset_of;
use crate::apple::core_data::run_loop;
use crate::apple::graphics::animation::Value;
use crate::apple::graphics::geometry::{Point, Rect, Size};
use crate::apple::screens::views::{animate_here, gray, screen_points, view_state, window_of};
use crate::apple::shared::counted;
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Id};

const BAR_CLASS: &str = "_UIScrollViewScrollIndicator";
const THICKNESS: f64 = 3.0;
/// How thick a bar is that a finger holds, and how far beside a bar a finger still takes it.
const HELD_THICKNESS: f64 = 8.0;
const REACH: f64 = 20.0;
/// Room between a bar and the edges of the scroll view.
const MARGIN: f64 = 3.0;
const SHORTEST: f64 = 36.0;
/// How short a bar gets when content is pulled past its end.
const SHORTEST_PULLED: f64 = 7.0;
/// What a bar leaves free at its end when content scrolls both ways, so that the two don't meet.
const CORNER_ROOM: f64 = 11.0 / 3.0;
const FADE_SECONDS: f64 = 0.5;
const HOLD_SECONDS: f64 = 0.2;
/// How long bars stay after a game asked for them, and after a finger let go.
const FLASH_SECONDS: f64 = 0.95;
const REST_SECONDS: f64 = 0.3;

const STYLE_BLACK: usize = 1;
const STYLE_WHITE: usize = 2;
const DARK_INTERFACE: usize = 2;
const RIGHT_TO_LEFT: usize = 4;
/// Flexible width and height.
const FILLS_PARENT: usize = 2 | 16;

/// One of the two bars, with where its scroll view keeps it and what turns it on.
pub(super) struct Bar {
    view: &'static str,
    /// Set while a finger holds it.
    held: &'static str,
    shows: &'static str,
    insets: &'static str,
    pub(super) is_upright: bool,
}

const UPRIGHT: Bar = Bar {
    view: "verticalBar",
    held: "holdsVerticalBar",
    shows: "showsVerticalScrollIndicator",
    insets: "verticalIndicatorInsets",
    is_upright: true,
};
const LEVEL: Bar = Bar {
    view: "horizontalBar",
    held: "holdsHorizontalBar",
    shows: "showsHorizontalScrollIndicator",
    insets: "horizontalIndicatorInsets",
    is_upright: false,
};

/// Registers the bars' own class, by whose name some games look for them.
pub(super) fn register() {
    view_class(BAR_CLASS, "UIView");
}

/// Where a bar begins and how long it is, for a view of `room` that shows `content` from `offset` on.
///
/// `track` is where the bar may be, `insets` the empty room before and after the content. The bar gets
/// shorter when content is pulled past an end.
fn place_along(track: (f64, f64), room: f64, content: f64, insets: (f64, f64), offset: f64, last: f64) -> (f64, f64) {
    let whole = (track.1 - track.0).max(0.0);
    let total = (content + insets.0 + insets.1).max(1.0);
    let length = (whole * room / total).max(SHORTEST).min(whole);
    let (least, most) = (-insets.0, content + insets.1 - room);
    let (start, length) = if offset < least {
        (track.0, (length - (least - offset)).max(SHORTEST_PULLED))
    } else if offset > most {
        let length = (length - (offset - most)).max(SHORTEST_PULLED);
        (track.1 - length, length)
    } else if most > least {
        (track.0 + (whole - length) * (offset - least) / (most - least), length)
    } else {
        (track.0, length)
    };
    (start.min(last - length), length)
}

fn thickness(scroll: Id, bar: &Bar) -> f64 {
    if get_flag(scroll, bar.held, false) {
        HELD_THICKNESS
    } else {
        THICKNESS
    }
}

fn insets_of(scroll: Id, key: &'static str) -> Insets {
    property_get(scroll, key).map_or_else(Insets::default, |pointer| unsafe { *(pointer as *const Insets) })
}

/// A bar's frame in its scroll view, on whole pixels.
fn frame_for(scroll: Id, bar: &Bar) -> Rect {
    let size = frame_of(scroll).size;
    let content = Size {
        width: get_float(scroll, "contentSize.w", 0.0),
        height: get_float(scroll, "contentSize.h", 0.0),
    };
    let (offset, around) = (content_offset_of(scroll), insets_of(scroll, "contentInset"));
    let is_mirrored = runtime::send(scroll, "semanticContentAttribute", &[]) == RIGHT_TO_LEFT;
    let (upright, own) = (insets_of(scroll, UPRIGHT.insets), insets_of(scroll, bar.insets));
    let (upright_thick, level_thick) = (thickness(scroll, &UPRIGHT), thickness(scroll, &LEVEL));
    let beside = if is_mirrored {
        MARGIN + upright.left
    } else {
        size.width - MARGIN - upright_thick - upright.right
    };
    let both = overflows(scroll, &UPRIGHT) && overflows(scroll, &LEVEL);
    let room_kept = if both { CORNER_ROOM } else { 0.0 };
    let frame = if bar.is_upright {
        let track = (MARGIN + own.top, size.height - MARGIN - own.bottom);
        let (start, length) = place_along(
            track,
            size.height,
            content.height,
            (around.top, around.bottom),
            offset.y,
            track.1 - room_kept,
        );
        Rect::new(beside, start, upright_thick, length)
    } else {
        let mut track = (MARGIN + own.left, size.width - MARGIN - own.right);
        if overflows(scroll, &UPRIGHT) {
            if is_mirrored {
                track.0 = track.0.max(beside + upright_thick);
            } else {
                track.1 = track.1.min(beside);
            }
        }
        let (start, length) = place_along(
            track,
            size.width,
            content.width,
            (around.left, around.right),
            offset.x,
            track.1 - room_kept,
        );
        Rect::new(
            start,
            size.height - MARGIN - level_thick - own.bottom,
            length,
            level_thick,
        )
    };
    let scale = screen_points().2.max(1.0);
    let whole = |value: f64| (value * scale).round() / scale;
    Rect::new(
        whole(offset.x + frame.origin.x),
        whole(offset.y + frame.origin.y),
        whole(frame.size.width),
        whole(frame.size.height),
    )
}

/// Whether there is more content than room along a bar.
fn overflows(scroll: Id, bar: &Bar) -> bool {
    let (size, around) = (frame_of(scroll).size, insets_of(scroll, "contentInset"));
    if bar.is_upright {
        get_float(scroll, "contentSize.h", 0.0) + around.top + around.bottom > size.height
    } else {
        get_float(scroll, "contentSize.w", 0.0) + around.left + around.right > size.width
    }
}

/// The bar's view, if there is one and the game didn't take it out.
fn view_of(scroll: Id, bar: &Bar) -> Option<Id> {
    Some(get_id(scroll, bar.view)).filter(|&view| view != 0 && view_state(view).superview == scroll)
}

/// The view inside a bar that has its color and round ends.
fn inner_of(view: Id) -> Id {
    view_state(view).subviews.first().copied().unwrap_or(0)
}

fn make(scroll: Id, bar: &Bar) {
    let view = new_view_named(BAR_CLASS, frame_for(scroll, bar));
    runtime::send(view, "setUserInteractionEnabled:", &[0]);
    set_alpha(view, 0.0);
    let size = frame_of(view).size;
    let inner = new_view_named("UIView", Rect::new(0.0, 0.0, size.width, size.height));
    runtime::send(inner, "setUserInteractionEnabled:", &[0]);
    runtime::send(inner, "setAutoresizingMask:", &[FILLS_PARENT]);
    round(inner, THICKNESS / 2.0);
    runtime::send(view, "addSubview:", &[inner]);
    counted::release(inner);
    color(scroll, view);
    property_set_object(scroll, bar.view, view);
    counted::release(view);
    runtime::send(scroll, "addSubview:", &[view]);
}

/// Gives a scroll view that comes to a window the bars it wants.
pub(crate) fn scroll_view_came(scroll: Id) {
    if !class_is(scroll, "UIScrollView") {
        return;
    }
    for bar in [&LEVEL, &UPRIGHT] {
        if get_id(scroll, bar.view) == 0 && get_flag(scroll, bar.shows, true) {
            make(scroll, bar);
        }
    }
}

/// Makes or removes a bar after a game turned it on or off.
pub(super) fn shows_changed(scroll: Id) {
    for bar in [&LEVEL, &UPRIGHT] {
        let is_wanted = get_flag(scroll, bar.shows, true);
        let view = get_id(scroll, bar.view);
        if view != 0 && !is_wanted {
            if view_state(view).superview == scroll {
                runtime::send(view, "removeFromSuperview", &[]);
            }
            property_set_object(scroll, bar.view, 0);
        } else if view == 0 && is_wanted && window_of(scroll) != 0 {
            make(scroll, bar);
        }
    }
}

/// Not through `setAlpha:`, so that a game's own animation around it doesn't fade the bar too.
fn set_alpha(view: Id, alpha: f64) {
    set_float(view, "alpha", alpha);
}

fn is_shown(view: Id) -> bool {
    get_float(view, "alpha", 1.0) > 0.0
}

/// Whether `view` is one of the scroll bars of `scroll`.
pub(super) fn is_bar(scroll: Id, view: Id) -> bool {
    [&UPRIGHT, &LEVEL].iter().any(|bar| view_of(scroll, bar) == Some(view))
}

/// Moves the bars along with the content, also while they are clear, as on an iPhone.
pub(super) fn follow(scroll: Id) {
    for bar in [&UPRIGHT, &LEVEL] {
        if let Some(view) = view_of(scroll, bar) {
            set_frame(view, frame_for(scroll, bar));
        }
    }
}

/// Gives a bar the color that suits its scroll view.
fn color(scroll: Id, view: Id) {
    let is_dark = || {
        let traits = runtime::send(scroll, "traitCollection", &[]);
        runtime::send(traits, "userInterfaceStyle", &[]) == DARK_INTERFACE
    };
    let (white, alpha) = match runtime::send(scroll, "indicatorStyle", &[]) {
        STYLE_BLACK => (0.0, 0.5),
        STYLE_WHITE => (1.0, 0.5),
        _ if is_dark() => (1.0, 0.5),
        _ => (0.0, 0.35),
    };
    let made = gray(white, alpha);
    runtime::send(inner_of(view), "setBackgroundColor:", &[made]);
    counted::release(made);
}

/// Shows the bars of the ways there is more to see in, in front of everything else.
///
/// Returns the number of this showing, which `hide_after` needs to leave a later one alone.
fn show(scroll: Id, is_slow: bool) {
    for bar in [&UPRIGHT, &LEVEL] {
        let Some(view) = view_of(scroll, bar).filter(|_| overflows(scroll, bar)) else {
            continue;
        };
        color(scroll, view);
        set_alpha(view, 1.0);
        set_frame(view, frame_for(scroll, bar));
        runtime::send(scroll, "bringSubviewToFront:", &[view]);
        if is_slow {
            slide_for(view, "opacity", Value::Number(0.0), FADE_SECONDS);
        }
    }
    property_set(scroll, "barsShown", property_get(scroll, "barsShown").unwrap_or(0) + 1);
}

fn hide_after(scroll: Id, seconds: f64) {
    if [&UPRIGHT, &LEVEL].iter().all(|bar| view_of(scroll, bar).is_none()) {
        return;
    }
    let showing = property_get(scroll, "barsShown");
    // The wait may outlive the game's own hold on the scroll view.
    counted::retain(scroll);
    let hide = move || {
        if property_get(scroll, "barsShown") == showing {
            for bar in [&UPRIGHT, &LEVEL] {
                if let Some(view) = view_of(scroll, bar).filter(|&view| is_shown(view)) {
                    set_alpha(view, 0.0);
                    slide_for(view, "opacity", Value::Number(1.0), FADE_SECONDS);
                }
            }
        }
        counted::release(scroll);
    };
    run_loop::post_after(seconds, Box::new(hide));
}

/// `-flashScrollIndicators`: shows the bars for a moment.
pub(super) fn flash(scroll: Id) {
    show(scroll, true);
    hide_after(scroll, FLASH_SECONDS);
}

/// Shows the bars as long as a finger scrolls and the content rolls on.
pub(super) fn scrolling_began(scroll: Id) {
    show(scroll, false);
}

/// Lets the bars go once the content came to rest.
pub(super) fn scrolling_ended(scroll: Id) {
    hide_after(scroll, REST_SECONDS);
}

// ----- A finger on a bar -----

/// The bar that is seen under a finger at `point` of the content, if there is one.
pub(super) fn bar_at(scroll: Id, point: Point) -> Option<&'static Bar> {
    [&UPRIGHT, &LEVEL].into_iter().find(|bar| {
        view_of(scroll, bar).filter(|&view| is_shown(view)).is_some_and(|view| {
            let frame = frame_of(view);
            let (across, along) = if bar.is_upright { (REACH, 0.0) } else { (0.0, REACH) };
            let inside = |at: f64, from: f64, length: f64, more: f64| at >= from - more && at <= from + length + more;
            inside(point.x, frame.origin.x, frame.size.width, across)
                && inside(point.y, frame.origin.y, frame.size.height, along)
        })
    })
}

/// Makes a bar thick while a finger holds it.
pub(super) fn hold(scroll: Id, bar: &Bar, is_held: bool) {
    property_set(scroll, bar.held, u64::from(is_held));
    let Some(view) = view_of(scroll, bar) else {
        return;
    };
    let change = || {
        set_frame(view, frame_for(scroll, bar));
        round(inner_of(view), thickness(scroll, bar) / 2.0);
    };
    animate_here(HOLD_SECONDS, None, change, None);
    if is_held {
        show(scroll, false);
    } else {
        hide_after(scroll, FLASH_SECONDS);
    }
}

/// How far content goes when its bar goes one point.
pub(super) fn content_per_point(scroll: Id, bar: &Bar) -> f64 {
    let (size, around) = (frame_of(scroll).size, insets_of(scroll, "contentInset"));
    let frame = frame_for(scroll, bar);
    let own = insets_of(scroll, bar.insets);
    let (content, room, track, length) = if bar.is_upright {
        let content = get_float(scroll, "contentSize.h", 0.0) + around.top + around.bottom;
        (
            content,
            size.height,
            size.height - own.top - own.bottom,
            frame.size.height,
        )
    } else {
        let content = get_float(scroll, "contentSize.w", 0.0) + around.left + around.right;
        (content, size.width, size.width - own.left - own.right, frame.size.width)
    };
    (content - room).max(0.0) / (track - 2.0 * MARGIN - length).max(1.0)
}
