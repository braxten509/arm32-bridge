//! `UITextInteraction`: the taps and presses that place the caret and select in a program's own text view.
//!
//! Used by `super::register`. Uses `super::display` for what is drawn, `super::loupe`, `shared` and
//! `apple_objects::runtime`.
//!
//! Main parts, in order: `register`, properties, joining a view, and the gestures.

use super::{closest_position, loupe};
use crate::apple::core_data::collections;
use crate::apple::graphics::geometry::Point;
use crate::apple::screens::controls::helpers::{get_id, new_object};
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

/// `UITextInteractionModeNonEditable`
const NON_EDITABLE: isize = 1;
/// `UITextGranularity`
const WORD: usize = 1;
const PARAGRAPH: usize = 3;
/// `UIGestureRecognizerState`
const BEGAN: usize = 1;
const CHANGED: usize = 2;
const ENDED: usize = 3;

pub(super) fn register() {
    let class = define_class("UITextInteraction", "NSObject", 8);
    class_methods(class, &[("textInteractionForMode:", for_mode as usize)]);
    methods(
        class,
        &[
            ("delegate", delegate as usize),
            ("setDelegate:", set_delegate as usize),
            ("textInput", text_input as usize),
            ("setTextInput:", set_text_input as usize),
            ("textInteractionMode", mode as usize),
            ("gesturesForFailureRequirements", gestures as usize),
            ("view", view as usize),
            ("willMoveToView:", will_move as usize),
            ("didMoveToView:", did_move as usize),
            ("_textTapped:", tapped as usize),
            ("_textDoubleTapped:", double_tapped as usize),
            ("_textTripleTapped:", triple_tapped as usize),
            ("_textPressed:", pressed as usize),
            ("dealloc", dealloc as usize),
        ],
    );
}

extern "C" fn for_mode(class: Class, _: Sel, mode: isize) -> Id {
    let made = runtime::send(runtime::send(class, "alloc", &[]), "init", &[]);
    property_set(made, "textInteractionMode", mode as u64);
    counted::autorelease(made)
}

extern "C" fn delegate(this: Id, _: Sel) -> Id {
    get_id(this, "delegate")
}

extern "C" fn set_delegate(this: Id, _: Sel, delegate: Id) {
    property_set(this, "delegate", delegate as u64);
}

extern "C" fn text_input(this: Id, _: Sel) -> Id {
    get_id(this, "textInput")
}

extern "C" fn set_text_input(this: Id, _: Sel, input: Id) {
    property_set(this, "textInput", input as u64);
    let display = get_id(this, "display");
    if display != 0 {
        property_set(display, "textInput", input as u64);
        runtime::send(display, "setNeedsSelectionUpdate", &[]);
    }
}

extern "C" fn mode(this: Id, _: Sel) -> isize {
    property_get(this, "textInteractionMode").unwrap_or(0) as isize
}

extern "C" fn gestures(this: Id, _: Sel) -> Id {
    property_get(this, "gestures").map_or_else(|| collections::array_autoreleased(&[]), |list| list as Id)
}

extern "C" fn view(this: Id, _: Sel) -> Id {
    get_id(this, "view")
}

// ----- Joining a view -----

extern "C" fn will_move(this: Id, selector: Sel, _to: Id) {
    let old = view(this, selector);
    if old == 0 {
        return;
    }
    for recognizer in collections::array_items(gestures(this, selector)) {
        runtime::send(old, "removeGestureRecognizer:", &[recognizer]);
    }
    property_set_object(this, "gestures", 0);
    let display = get_id(this, "display");
    if display != 0 {
        runtime::send(display, "willMoveToView:", &[0]);
        runtime::send(display, "didMoveToView:", &[0]);
    }
}

fn recognizer(this: Id, class: &str, action: &str, taps: usize) -> Id {
    let made = runtime::send(runtime::class_named(class), "alloc", &[]);
    let made = runtime::send(made, "initWithTarget:action:", &[this, runtime::sel(action)]);
    if taps > 1 {
        runtime::send(made, "setNumberOfTapsRequired:", &[taps]);
    }
    runtime::send(made, "setCancelsTouchesInView:", &[0]);
    counted::autorelease(made)
}

extern "C" fn did_move(this: Id, _: Sel, view: Id) {
    property_set(this, "view", view as u64);
    if view == 0 {
        return;
    }
    let tap = "UITapGestureRecognizer";
    let made = [
        recognizer(this, tap, "_textTapped:", 1),
        recognizer(this, tap, "_textDoubleTapped:", 2),
        recognizer(this, tap, "_textTripleTapped:", 3),
        recognizer(this, "UILongPressGestureRecognizer", "_textPressed:", 1),
    ];
    for one in made {
        runtime::send(view, "addGestureRecognizer:", &[one]);
    }
    let list = collections::array_from(&made);
    property_set_object(this, "gestures", list);
    counted::release(list);
    let mut display = get_id(this, "display");
    if display == 0 {
        display = runtime::send(runtime::class_named("UITextSelectionDisplayInteraction"), "alloc", &[]);
        let parts = [get_id(this, "textInput"), 0];
        display = runtime::send(display, "initWithTextInput:delegate:", &parts);
        property_set_object(this, "display", display);
        counted::release(display);
    }
    runtime::send(display, "willMoveToView:", &[view]);
    runtime::send(display, "didMoveToView:", &[view]);
}

extern "C" fn dealloc(this: Id, selector: Sel) {
    will_move(this, selector, 0);
    crate::apple::screens::controls::helpers::object_dealloc(this, selector);
}

// ----- The gestures -----

/// Where a gesture is, in the text input's places.
fn point_of(recognizer: Id, view: Id) -> Point {
    let selector = runtime::sel("locationInView:");
    runtime::imp_for(recognizer, selector).map_or(Point::default(), |found| {
        // `-locationInView:` takes a view and answers a point.
        let ask: extern "C" fn(Id, Sel, Id) -> Point = unsafe { std::mem::transmute(found) };
        ask(recognizer, selector, view)
    })
}

fn should_begin(this: Id, point: Point) -> bool {
    let delegate = get_id(this, "delegate");
    let name = "interactionShouldBegin:atPoint:";
    if delegate == 0 || !runtime::responds(delegate, name) {
        return true;
    }
    let selector = runtime::sel(name);
    runtime::imp_to_tell(delegate, selector).is_none_or(|found| {
        // `-interactionShouldBegin:atPoint:` takes the interaction and a point.
        let ask: extern "C" fn(Id, Sel, Id, Point) -> bool = unsafe { std::mem::transmute(found) };
        ask(delegate, selector, this, point)
    })
}

fn told(this: Id, name: &str) {
    let delegate = get_id(this, "delegate");
    if delegate != 0 && runtime::responds(delegate, name) {
        runtime::send(delegate, name, &[this]);
    }
}

/// Changes the input's selection, telling its input delegate and redrawing.
fn select(this: Id, input: Id, range: Id) {
    let watcher = match runtime::responds(input, "inputDelegate") {
        true => runtime::send(input, "inputDelegate", &[]),
        false => 0,
    };
    if watcher != 0 {
        runtime::send(watcher, "selectionWillChange:", &[input]);
    }
    runtime::send(input, "setSelectedTextRange:", &[range]);
    if watcher != 0 {
        runtime::send(watcher, "selectionDidChange:", &[input]);
    }
    let display = get_id(this, "display");
    if display != 0 {
        runtime::send(display, "setNeedsSelectionUpdate", &[]);
    }
}

fn caret_range(input: Id, point: Point) -> Id {
    match closest_position(input, point) {
        0 => 0,
        position => runtime::send(input, "textRangeFromPosition:toPosition:", &[position, position]),
    }
}

/// Runs a gesture that begins and ends at once: asks, takes focus, does the work, and tells.
fn gesture(this: Id, recognizer: Id, work: impl FnOnce(Id, Point)) {
    let input = get_id(this, "textInput");
    if input == 0 {
        return;
    }
    let point = point_of(recognizer, input);
    if !should_begin(this, point) {
        return;
    }
    told(this, "interactionWillBegin:");
    if runtime::send(input, "isFirstResponder", &[]) & 0xFF == 0 {
        runtime::send(input, "becomeFirstResponder", &[]);
    }
    work(input, point);
    told(this, "interactionDidEnd:");
}

extern "C" fn tapped(this: Id, selector: Sel, recognizer: Id) {
    let editable = mode(this, selector) != NON_EDITABLE;
    gesture(this, recognizer, |input, point| {
        // In text that cannot be changed, a tap only lets the selection go.
        let range = match editable {
            true => caret_range(input, point),
            false => 0,
        };
        select(this, input, range);
    });
}

/// The word or paragraph around a point, found by the input's tokenizer.
fn unit_at(input: Id, point: Point, granularity: usize) -> Id {
    let position = closest_position(input, point);
    if position == 0 {
        return 0;
    }
    let mut tokenizer = match runtime::responds(input, "tokenizer") {
        true => runtime::send(input, "tokenizer", &[]),
        false => 0,
    };
    if tokenizer == 0 {
        let made = new_object("UITextInputStringTokenizer");
        runtime::send(made, "initWithTextInput:", &[input]);
        tokenizer = counted::autorelease(made);
    }
    let name = "rangeEnclosingPosition:withGranularity:inDirection:";
    // Forwards first, then backwards for a point just after a word.
    [0, 1]
        .into_iter()
        .map(|direction| runtime::send(tokenizer, name, &[position, granularity, direction]))
        .find(|&range| range != 0)
        .unwrap_or(0)
}

fn select_unit(this: Id, recognizer: Id, granularity: usize) {
    gesture(this, recognizer, |input, point| {
        let range = unit_at(input, point, granularity);
        if range != 0 {
            select(this, input, range);
        }
    });
}

extern "C" fn double_tapped(this: Id, _: Sel, recognizer: Id) {
    select_unit(this, recognizer, WORD);
}

extern "C" fn triple_tapped(this: Id, _: Sel, recognizer: Id) {
    select_unit(this, recognizer, PARAGRAPH);
}

/// A held finger drags the caret, with the loupe over it.
extern "C" fn pressed(this: Id, _: Sel, recognizer: Id) {
    let input = get_id(this, "textInput");
    if input == 0 {
        return;
    }
    let point = point_of(recognizer, input);
    let state = runtime::send(recognizer, "state", &[]);
    if state == BEGAN {
        if !should_begin(this, point) {
            return;
        }
        told(this, "interactionWillBegin:");
        runtime::send(input, "becomeFirstResponder", &[]);
    }
    if state == BEGAN || state == CHANGED {
        select(this, input, caret_range(input, point));
        let mut session = get_id(this, "loupe");
        if session == 0 && state == BEGAN {
            session = loupe::begin(point, input);
            property_set_object(this, "loupe", session);
        }
        if session != 0 {
            loupe::follow(session, point);
        }
    } else if get_id(this, "loupe") != 0 || state == ENDED {
        let session = get_id(this, "loupe");
        if session != 0 {
            runtime::send(session, "invalidate", &[]);
        }
        property_set_object(this, "loupe", 0);
        told(this, "interactionDidEnd:");
    }
}
