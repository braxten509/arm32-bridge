//! Software keyboard visibility, frame notifications, and the Android host callback.
//!
//! Used by typing and auto layout. Uses the run loop to finish each keyboard transition.
//! Tracks keyboard state, publishes transitions, and builds the notification dictionaries.

use std::sync::{Mutex, OnceLock};

use super::super::controls::{self, input_views};
use super::super::views::screen_points;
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
    own: None,
    bar: 0.0,
    sequence: 0,
    pending: None,
});

struct State {
    shown: bool,
    height: Option<(bool, f64)>,
    /// The height of a program's own keyboard (none: the phone's), and of the bar above it.
    own: Option<f64>,
    bar: f64,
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

/// Re-requests the phone's software keyboard after the Android activity is rebuilt while typing.
pub fn rebind_host() {
    let should_show = {
        let state = STATE.lock().unwrap();
        state.shown && state.own.is_none()
    };
    if should_show {
        request_host(true);
    }
}

fn usual_height() -> f64 {
    let (wide, high, _) = screen_points();
    if wide < high {
        PORTRAIT_KEYBOARD_HEIGHT
    } else {
        LANDSCAPE_KEYBOARD_HEIGHT
    }
}

fn frame(up: bool, state: &State) -> Rect {
    let (wide, high, _) = screen_points();
    let portrait = wide < high;
    let keyboard = match (state.own, state.height) {
        (Some(own), _) => own,
        (None, Some((measured_portrait, height))) if measured_portrait == portrait => height,
        _ => usual_height(),
    };
    let height = keyboard + state.bar;
    Rect::new(0.0, if up { high - height } else { high }, wide, height)
}

pub(crate) fn shown_frame() -> Option<Rect> {
    let state = STATE.lock().unwrap();
    state.shown.then(|| frame(true, &state))
}

/// How high the keyboard on the screen is, with what lies on it; 0 while there is none.
pub(crate) fn keyboard_height() -> f64 {
    shown_frame().map_or(0.0, |frame| frame.size.height)
}

/// Reports Android IME insets, including system-initiated dismissal.
pub fn keyboard_reaches(top: Option<f64>) {
    let Some(window) = INPUT_WINDOW.with(std::cell::Cell::get) else {
        return;
    };
    let (wide, high, _) = screen_points();
    let measured = top.map(|top| (wide < high, (high - top).clamp(0.0, high)));
    if measured.is_some_and(|(_, height)| height < 1.0) || STATE.lock().unwrap().own.is_some() {
        return;
    }
    if let Some(change) = move_to(measured.is_some(), measured, None) {
        announce(window, change);
    }
    let bar = STATE.lock().unwrap().bar;
    if let Some(frame) = shown_frame() {
        input_views::move_to(frame, bar);
    }
}

pub(super) fn show(object: Id, window: Id) {
    let views = input_views::show(object, window, usual_height());
    // A responder that takes no text brings up its own views only.
    let own = views
        .keyboard
        .or_else(|| (!super::accepts_keyboard(object)).then_some(0.0));
    let was_own = STATE.lock().unwrap().own.is_some();
    let change = move_to(true, None, Some((own, views.bar)));
    if change.is_some() || was_own != own.is_some() {
        request_host(own.is_none());
    }
    if let Some(change) = change {
        announce(window, change);
    } else if let Some(frame) = shown_frame() {
        controls::box_above_keyboard(object, frame.size.height);
    }
    if let Some(frame) = shown_frame() {
        input_views::move_to(frame, views.bar);
    }
}

pub(super) fn hide(window: Id) {
    if let Some(change) = move_to(false, None, None) {
        request_host(false);
        announce(window, change);
    }
    input_views::clear();
    let mut state = STATE.lock().unwrap();
    (state.own, state.bar) = (None, 0.0);
}

fn request_host(up: bool) {
    if let Some(&show) = HOST.get() {
        controls::later(move || {
            let current = {
                let state = STATE.lock().unwrap();
                state.shown && state.own.is_none()
            };
            if current == up {
                show(up);
            }
        });
    }
}

/// Keeps the same frame pair for both notifications, even if the keyboard moves again.
///
/// `views` are the new heights of a program's own keyboard and bar; none leaves them as they are.
fn move_to(up: bool, measured: Option<(bool, f64)>, views: Option<(Option<f64>, f64)>) -> Option<Slide> {
    let mut state = STATE.lock().unwrap();
    let begin = frame(state.shown, &state);
    let visibility = (state.shown != up).then_some(up);
    state.height = measured.or(state.height);
    if let Some((own, bar)) = views {
        (state.own, state.bar) = (own, bar);
    }
    let end = frame(up, &state);
    if visibility.is_none() && begin.origin.y == end.origin.y {
        return None;
    }
    state.shown = up;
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
            notifier(),
            info,
        );
    }
    foundation::post("UIKeyboardWillChangeFrameNotification", notifier(), info);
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
    foundation::post("UIKeyboardDidChangeFrameNotification", notifier(), info);
    if let Some(up) = change.visibility {
        foundation::post(
            if up {
                "UIKeyboardDidShowNotification"
            } else {
                "UIKeyboardDidHideNotification"
            },
            notifier(),
            info,
        );
    }
}

#[cfg(feature = "own_tests")]
pub(crate) fn keyboard_settled() {
    let sequence = STATE.lock().unwrap().sequence;
    settle(sequence);
}

/// The screen the keyboard is on, which programs built with iOS 16.1 or later get as the notification's object.
fn notifier() -> Id {
    let (_, sdk) = crate::loader::linked_sdk::program_versions();
    // Versions pack the major number over the minor one; no version means a program of today.
    if sdk != 0 && sdk < (16 << 16 | 1 << 8) {
        return 0;
    }
    runtime::send(runtime::class_named("UIScreen"), "mainScreen", &[])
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
        .map(|&(key, value)| (string::hand_out(key), value))
        .collect();
    collections::dictionary_from(&pairs)
}
