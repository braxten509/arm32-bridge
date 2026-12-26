//! Software keyboard visibility, frame notifications, and the Android host callback.
//!
//! Used by typing and auto layout. Uses the run loop to finish each keyboard transition.
//! Tracks keyboard state, publishes transitions, and builds the notification dictionaries.

use std::sync::{Mutex, OnceLock};

use super::super::{controls, views::screen_points};
use super::{with_keyboard_responder, INPUT_WINDOW};
use crate::apple::core_data::{collections, foundation, run_loop, string};
use crate::apple::graphics::geometry::{Point, Rect};
use crate::apple_objects::runtime::{self, Id, Sel};

const KEYBOARD_ANIMATION: f64 = 0.25;
const PORTRAIT_KEYBOARD_HEIGHT: f64 = 216.0;
const LANDSCAPE_KEYBOARD_HEIGHT: f64 = 162.0;
const KEYBOARD_ANIMATION_CURVE: i64 = 7;

static HOST: OnceLock<fn(bool)> = OnceLock::new();
static STATE: Mutex<State> = Mutex::new(State {
    shown: false,
    height: None,
    sequence: 0,
    pending: None,
});

struct State {
    shown: bool,
    height: Option<(bool, f64)>,
    sequence: usize,
    pending: Option<Slide>,
}

#[derive(Clone, Copy)]
struct Slide {
    begin: Rect,
    end: Rect,
    visibility: Option<bool>,
    sequence: usize,
}

pub fn set_keyboard_screen(show: fn(bool)) {
    let _ = HOST.set(show);
}

fn frame(up: bool, measured: Option<(bool, f64)>) -> Rect {
    let (wide, high, _) = screen_points();
    let portrait = wide < high;
    let height = match measured {
        Some((measured_portrait, height)) if measured_portrait == portrait => height,
        _ if portrait => PORTRAIT_KEYBOARD_HEIGHT,
        _ => LANDSCAPE_KEYBOARD_HEIGHT,
    };
    Rect::new(0.0, if up { high - height } else { high }, wide, height)
}

pub(crate) fn shown_frame() -> Option<Rect> {
    let (shown, height) = {
        let state = STATE.lock().unwrap();
        (state.shown, state.height)
    };
    shown.then(|| frame(true, height))
}

/// Reports Android IME insets, including system-initiated dismissal.
pub fn keyboard_reaches(top: Option<f64>) {
    let Some(window) = INPUT_WINDOW.with(std::cell::Cell::get) else {
        return;
    };
    let (wide, high, _) = screen_points();
    let measured = top.map(|top| (wide < high, (high - top).clamp(0.0, high)));
    if measured.is_some_and(|(_, height)| height < 1.0) {
        return;
    }
    if let Some(change) = move_to(measured.is_some(), measured) {
        announce(window, change);
    }
}

pub(super) fn show(object: Id, window: Id) {
    if let Some(change) = move_to(true, None) {
        request_host(true);
        announce(window, change);
    } else if let Some(frame) = shown_frame() {
        controls::box_above_keyboard(object, frame.size.height);
    }
}

pub(super) fn hide(window: Id) {
    if let Some(change) = move_to(false, None) {
        request_host(false);
        announce(window, change);
    }
}

fn request_host(up: bool) {
    if let Some(&show) = HOST.get() {
        controls::later(move || {
            let current = STATE.lock().unwrap().shown;
            if current == up {
                show(up);
            }
        });
    }
}

/// Keeps the same frame pair for both notifications, even if the keyboard moves again.
fn move_to(up: bool, measured: Option<(bool, f64)>) -> Option<Slide> {
    let mut state = STATE.lock().unwrap();
    let begin = frame(state.shown, state.height);
    let visibility = (state.shown != up).then_some(up);
    let height = measured.or(state.height);
    let end = frame(up, height);
    if visibility.is_none() && begin.origin.y == end.origin.y {
        return None;
    }
    state.shown = up;
    state.height = height;
    state.sequence += 1;
    Some(Slide {
        begin,
        end,
        visibility,
        sequence: state.sequence,
    })
}

fn announce(window: Id, change: Slide) {
    let previous = STATE.lock().unwrap().pending.take();
    // A measured frame can arrive before the initial show animation ends.
    // Finish the old change with its original frames before announcing the new one.
    if let Some(before) = previous {
        did_move(before);
    }
    let info = keyboard_info(change.begin, change.end);
    controls::keyboard_layout_changed(window);
    if let Some(up) = change.visibility {
        foundation::post(
            if up {
                "UIKeyboardWillShowNotification"
            } else {
                "UIKeyboardWillHideNotification"
            },
            0,
            info,
        );
    }
    foundation::post("UIKeyboardWillChangeFrameNotification", 0, info);
    {
        let mut state = STATE.lock().unwrap();
        if state.sequence != change.sequence {
            drop(state);
            did_move(change);
            return;
        }
        state.pending = Some(change);
    }
    if STATE.lock().unwrap().sequence != change.sequence {
        return;
    }
    if shown_frame().is_some() {
        with_keyboard_responder(|object| controls::box_above_keyboard(object, change.end.size.height));
    } else {
        controls::box_back();
    }
    run_loop::post_after(KEYBOARD_ANIMATION, Box::new(move || settle(change.sequence)));
}

fn settle(sequence: usize) {
    let change = {
        let mut state = STATE.lock().unwrap();
        if state.pending.is_none_or(|change| change.sequence != sequence) {
            return;
        }
        state.pending.take()
    };
    if let Some(change) = change {
        did_move(change);
    }
}

fn did_move(change: Slide) {
    let info = keyboard_info(change.begin, change.end);
    foundation::post("UIKeyboardDidChangeFrameNotification", 0, info);
    if let Some(up) = change.visibility {
        foundation::post(
            if up {
                "UIKeyboardDidShowNotification"
            } else {
                "UIKeyboardDidHideNotification"
            },
            0,
            info,
        );
    }
}

#[cfg(test)]
pub(crate) fn keyboard_settled() {
    let sequence = STATE.lock().unwrap().sequence;
    settle(sequence);
}

/// Builds the `userInfo` dictionary for `UIKeyboard` notifications of a move from `begin` to `end`.
fn keyboard_info(begin: Rect, end: Rect) -> Id {
    let rect_value = |rect: Rect| {
        let class = runtime::class_named("NSValue");
        let selector = runtime::sel("valueWithCGRect:");
        match runtime::imp_for(class as Id, selector) {
            Some(implementation) => unsafe {
                std::mem::transmute::<usize, extern "C" fn(Id, Sel, Rect) -> Id>(implementation)(
                    class as Id,
                    selector,
                    rect,
                )
            },
            None => 0,
        }
    };
    let point_value = |rect: Rect| {
        let class = runtime::class_named("NSValue");
        let selector = runtime::sel("valueWithCGPoint:");
        let center = Point {
            x: rect.origin.x + rect.size.width / 2.0,
            y: rect.origin.y + rect.size.height / 2.0,
        };
        match runtime::imp_for(class as Id, selector) {
            Some(implementation) => unsafe {
                std::mem::transmute::<usize, extern "C" fn(Id, Sel, Point) -> Id>(implementation)(
                    class as Id,
                    selector,
                    center,
                )
            },
            None => 0,
        }
    };
    let entries = [
        ("UIKeyboardFrameBeginUserInfoKey", rect_value(begin)),
        ("UIKeyboardFrameEndUserInfoKey", rect_value(end)),
        (
            "UIKeyboardBoundsUserInfoKey",
            rect_value(Rect::new(0.0, 0.0, end.size.width, end.size.height)),
        ),
        ("UIKeyboardCenterBeginUserInfoKey", point_value(begin)),
        ("UIKeyboardCenterEndUserInfoKey", point_value(end)),
        (
            "UIKeyboardAnimationDurationUserInfoKey",
            collections::number_float(KEYBOARD_ANIMATION),
        ),
        (
            "UIKeyboardAnimationCurveUserInfoKey",
            collections::number_int(KEYBOARD_ANIMATION_CURVE),
        ),
    ];
    let pairs: Vec<(Id, Id)> = entries
        .iter()
        .filter(|(_, value)| *value != 0)
        .map(|&(key, value)| (string::make(key), value))
        .collect();
    collections::dictionary_from(&pairs)
}
