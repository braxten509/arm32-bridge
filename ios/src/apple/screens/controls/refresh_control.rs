//! `UIRefreshControl`: pulling a list down past its upper end to load it anew.
//!
//! Used by `super::register`, by `super::scroll` when content moves, by `scroll_drag` when a finger lets go, and by
//! `modern::control_settings` and `tables` for the setters. Uses `super::{control, control_parts, helpers, scroll}`,
//! `graphics::{drawing, geometry}`, `screens::views`, `services::haptics`, `shared` and `apple_objects::runtime`.
//!
//! The control lies above the content. Its wheel grows spoke by spoke as the list is pulled; once whole, the list is
//! asked to load, and the control keeps room for itself above the content until the game says it is done.
//!
//! Main parts, in order: `register`, coming to a list, where it lies, pulling, and beginning and ending.

use super::control::send_actions;
use super::control_parts::{color_or, kept_part, view_init, write, ALIGN_CENTER, VALUE_CHANGED};
use super::fonts::system_font;
use super::helpers::{
    class_is, frame_of, get_flag, get_float, get_id, set_float, set_float_of, set_frame, text_of, view_class,
};
use super::scroll::{clamp_content_offset, content_offset_of, insets_around, scroll_to_offset};
use crate::apple::core_data::collections;
use crate::apple::graphics::drawing::growing_wheel_picture;
use crate::apple::graphics::geometry::Rect;
use crate::apple::screens::views::{animate_here, view_state};
use crate::apple::services::haptics::output::{self, Touch};
use crate::apple::shared::counted;
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};

/// Kept by a scroll view: its control, and the room it makes above the content.
const CONTROL: &str = "refresher";
pub(super) const ROOM: &str = "refreshRoom";
const DEFAULT_WIDTH: f64 = 320.0;
const HEIGHT: f64 = 60.0;
const TITLE_EXTRA: f64 = 21.3333;
const WHEEL_SIDE: f64 = 30.0;
const TITLE_HEIGHT: f64 = 16.0;
const TITLE_SIZE: f64 = 12.0;
const SPOKES: usize = 8;
/// How far content is pulled when the first spoke shows, and when the list is asked to load.
const FIRST_SPOKE: f64 = 24.0;
const WHOLE: f64 = 90.0;
const GRAY: [f64; 4] = [0.6, 0.6, 0.6, 1.0];
const FADE_SECONDS: f64 = 0.25;
const TAP: Touch = Touch {
    intensity: 0.7,
    sharpness: 0.6,
};

pub(super) fn register() {
    let class = view_class("UIRefreshControl", "UIControl");
    methods(
        class,
        &[
            ("init", init as usize),
            ("initWithFrame:", init_with_frame as usize),
            ("isRefreshing", is_refreshing as usize),
            ("beginRefreshing", begin as usize),
            ("endRefreshing", end as usize),
            ("tintColor", tint as usize),
            ("setTintColor:", set_tint as usize),
            ("attributedTitle", title as usize),
            ("setAttributedTitle:", set_title as usize),
            ("didMoveToSuperview", came as usize),
            ("layoutSubviews", lay_out as usize),
        ],
    );
}

extern "C" fn init(this: Id, selector: Sel) -> Id {
    init_with_frame(this, selector, Rect::default())
}

/// Its size is always its own.
extern "C" fn init_with_frame(this: Id, _: Sel, _frame: Rect) -> Id {
    view_init(this, Rect::new(0.0, 0.0, DEFAULT_WIDTH, HEIGHT))
}

fn control_height(control: Id) -> f64 {
    let words = title(control, 0);
    let has_title = words != 0 && !text_of(runtime::send(words, "string", &[])).is_empty();
    if has_title {
        HEIGHT + TITLE_EXTRA
    } else {
        HEIGHT
    }
}

// ----- Coming to a list -----

fn scroll_of(control: Id) -> Id {
    let parent = view_state(control).superview;
    if parent != 0 && class_is(parent, "UIScrollView") {
        parent
    } else {
        0
    }
}

/// `-[UIScrollView setRefreshControl:]`: puts the control behind the content.
pub(super) fn set_for(scroll: Id, control: Id) {
    let old = get_id(scroll, "refreshControl");
    if old == control {
        return;
    }
    if old != 0 && scroll_of(old) == scroll {
        runtime::send(old, "removeFromSuperview", &[]);
    }
    property_set_object(scroll, "refreshControl", control);
    if control != 0 {
        runtime::send(scroll, "insertSubview:atIndex:", &[control, 0]);
    }
}

/// Some games just add the control to their list as a view.
extern "C" fn came(this: Id, _: Sel) {
    let (scroll, before) = (scroll_of(this), get_id(this, "refreshedList"));
    if before != 0 && before != scroll && get_id(before, CONTROL) == this {
        property_set(before, CONTROL, 0);
        set_float(before, ROOM, 0.0);
    }
    property_set(this, "refreshedList", scroll as u64);
    if scroll != 0 {
        property_set(scroll, CONTROL, this as u64);
        if get_flag(this, "refreshing", false) {
            set_float(scroll, ROOM, HEIGHT);
        }
        scrolled(scroll);
    }
}

// ----- Where it lies -----

/// How far a list is pulled past its upper end, without the room for the control.
fn pulled(scroll: Id) -> f64 {
    let end = insets_around(scroll).top - get_float(scroll, ROOM, 0.0);
    -(content_offset_of(scroll).y + end)
}

/// Keeps the control at the upper edge of what is seen, once it is seen as a whole.
fn put_in_place(scroll: Id, control: Id, pulled: f64) {
    let width = frame_of(scroll).size.width;
    let height = control_height(control);
    let top = if pulled > 0.0 { (-pulled).min(-height) } else { 0.0 };
    let place = Rect::new(0.0, top, width, height);
    if frame_of(control) != place {
        set_frame(control, place);
    }
    let is_seen = pulled > 0.0;
    if get_flag(control, "hidden", false) == is_seen {
        runtime::send(control, "setHidden:", &[usize::from(!is_seen)]);
    }
}

extern "C" fn lay_out(this: Id, _: Sel) {
    let size = frame_of(this).size;
    let words = title(this, 0);
    let has_title = words != 0 && !text_of(runtime::send(words, "string", &[])).is_empty();
    let high = if has_title {
        WHEEL_SIDE + TITLE_HEIGHT
    } else {
        WHEEL_SIDE
    };
    let top = (size.height - high) / 2.0;
    let wheel = Rect::new((size.width - WHEEL_SIDE) / 2.0, top, WHEEL_SIDE, WHEEL_SIDE);
    let picture = kept_part(this, "wheel", this, "UIImageView");
    set_frame(picture, wheel);
    if has_title {
        let label = kept_part(this, "titleLabel", this, "UILabel");
        let place = Rect::new(0.0, top + WHEEL_SIDE, size.width, TITLE_HEIGHT);
        write(label, place, "", system_font(0, TITLE_SIZE), GRAY);
        runtime::send(label, "setAttributedText:", &[words]);
        runtime::send(label, "setTextAlignment:", &[ALIGN_CENTER]);
    }
}

/// Shows this many spokes, or lets the whole wheel turn.
fn show_wheel(control: Id, spokes: usize, is_turning: bool) {
    let rgba = color_or(control, "refreshTint", GRAY);
    let picture = kept_part(control, "wheel", control, "UIImageView");
    let shown = if is_turning { SPOKES + 1 } else { spokes } as u64;
    let look = shown | rgba.iter().fold(0, |sum, channel| sum * 256 + (channel * 255.0) as u64) << 8;
    if property_get(control, "wheelLook") == Some(look) {
        return;
    }
    property_set(control, "wheelLook", look);
    runtime::send(picture, "stopAnimating", &[]);
    if is_turning {
        let steps = super::spinners::wheel(WHEEL_SIDE, rgba);
        runtime::send(picture, "setImage:", &[collections::array_items(steps)[0]]);
        runtime::send(picture, "setAnimationImages:", &[steps]);
        set_float_of(picture, "setAnimationDuration:", 1.0);
        runtime::send(picture, "startAnimating", &[]);
    } else {
        runtime::send(picture, "setAnimationImages:", &[0]);
        runtime::send(
            picture,
            "setImage:",
            &[growing_wheel_picture(WHEEL_SIDE, SPOKES, spokes, rgba)],
        );
    }
}

// ----- Pulling -----

/// The content of a list with a control moved.
pub(super) fn scrolled(scroll: Id) {
    let control = get_id(scroll, CONTROL);
    if control == 0 {
        return;
    }
    let pulled = pulled(scroll);
    put_in_place(scroll, control, pulled);
    if get_flag(control, "refreshing", false) {
        show_wheel(control, SPOKES, true);
        return;
    }
    let grown = ((pulled - FIRST_SPOKE) / (WHOLE - FIRST_SPOKE)).clamp(0.0, 1.0);
    show_wheel(control, (grown * SPOKES as f64).floor() as usize, false);
    if grown >= 1.0 && get_flag(scroll, "dragging", false) && !get_flag(control, "refreshDone", false) {
        property_set(control, "refreshing", 1);
        show_wheel(control, SPOKES, true);
        output::taps(&[(0.0, TAP)]);
        send_actions(control, VALUE_CHANGED, 0);
    } else if pulled <= FIRST_SPOKE {
        property_set(control, "refreshDone", 0);
    }
}

/// A finger lets go: a list that loads stays far enough down to show the control.
pub(super) fn finger_let_go(scroll: Id) {
    let control = get_id(scroll, CONTROL);
    if control != 0 && get_flag(control, "refreshing", false) {
        set_float(scroll, ROOM, HEIGHT);
    }
}

// ----- Beginning and ending -----

extern "C" fn is_refreshing(this: Id, _: Sel) -> bool {
    get_flag(this, "refreshing", false)
}

/// Makes room for the control, but leaves it to the game to scroll there.
extern "C" fn begin(this: Id, _: Sel) {
    if get_flag(this, "refreshing", false) {
        return;
    }
    property_set(this, "refreshing", 1);
    show_wheel(this, SPOKES, true);
    let scroll = scroll_of(this);
    if scroll != 0 && !get_flag(scroll, "dragging", false) {
        set_float(scroll, ROOM, HEIGHT);
    }
}

extern "C" fn end(this: Id, _: Sel) {
    if !get_flag(this, "refreshing", false) {
        return;
    }
    property_set(this, "refreshing", 0);
    let scroll = scroll_of(this);
    if scroll == 0 {
        show_wheel(this, 0, false);
        return;
    }
    // One pull asks once, also when the finger is still down.
    property_set(this, "refreshDone", 1);
    set_float(scroll, ROOM, 0.0);
    animate_here(
        FADE_SECONDS,
        None,
        || set_wheel_alpha(this, 0.0),
        Some(Box::new(move |_| {
            set_wheel_alpha(this, 1.0);
            if get_id(scroll, CONTROL) == this {
                scrolled(scroll);
            }
        })),
    );
    if !get_flag(scroll, "dragging", false) {
        let rest = clamp_content_offset(scroll, content_offset_of(scroll));
        if rest != content_offset_of(scroll) {
            scroll_to_offset(scroll, rest, true);
        }
    }
}

fn set_wheel_alpha(control: Id, alpha: f64) {
    let wheel = kept_part(control, "wheel", control, "UIImageView");
    set_float_of(wheel, "setAlpha:", alpha);
}

extern "C" fn tint(this: Id, _: Sel) -> Id {
    get_id(this, "refreshTint")
}

extern "C" fn set_tint(this: Id, _: Sel, color: Id) {
    property_set_object(this, "refreshTint", color);
    let scroll = scroll_of(this);
    if scroll != 0 {
        scrolled(scroll);
    }
}

extern "C" fn title(this: Id, _: Sel) -> Id {
    get_id(this, "attributedTitle")
}

extern "C" fn set_title(this: Id, _: Sel, words: Id) {
    let kept = if words == 0 {
        0
    } else {
        runtime::send(words, "copy", &[])
    };
    property_set_object(this, "attributedTitle", kept);
    if kept != 0 {
        counted::release(kept);
    }
    let scroll = scroll_of(this);
    if scroll != 0 {
        scrolled(scroll);
    } else {
        let mut frame = frame_of(this);
        frame.size.height = control_height(this);
        set_frame(this, frame);
    }
    runtime::send(this, "setNeedsLayout", &[]);
}
