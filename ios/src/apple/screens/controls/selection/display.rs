//! `UITextSelectionDisplayInteraction` with its caret, handle and highlight views.
//!
//! Used by `super::{register, interaction}`. Uses `super`'s geometry, `super::super::helpers`, `core_data`, `shared`
//! and `apple_objects::runtime`.
//!
//! Main parts, in order: `register`, the interaction, showing a selection, the caret, the handles and the highlight.

use super::{block, caret_rect, convert_box, tint_of};
use crate::apple::core_data::{collections, string};
use crate::apple::graphics::geometry::Rect;
use crate::apple::screens::controls::helpers::{get_flag, get_id, new_object, new_view_named, set_frame, view_class};
use crate::apple::shared::asking::ask;
use crate::apple::shared::counted;
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};

/// `NSDirectionalRectEdge`
const LEADING: usize = 1 << 1;
const TRAILING: usize = 1 << 3;
const KNOB: f64 = 10.0;
const STEM: f64 = 2.0;
/// How long the caret shows and hides while it blinks.
const BLINK_SECONDS: f64 = 0.5;

pub(super) fn register() {
    let class = define_class("UITextSelectionDisplayInteraction", "NSObject", 8);
    methods(
        class,
        &[
            ("initWithTextInput:delegate:", init as usize),
            ("textInput", text_input as usize),
            ("delegate", delegate as usize),
            ("setDelegate:", set_delegate as usize),
            ("isActivated", is_activated as usize),
            ("setActivated:", set_activated as usize),
            ("cursorView", cursor_view as usize),
            ("setCursorView:", set_cursor_view as usize),
            ("highlightView", highlight_view as usize),
            ("setHighlightView:", set_highlight_view as usize),
            ("handleViews", handle_views as usize),
            ("setHandleViews:", set_handle_views as usize),
            ("setNeedsSelectionUpdate", update as usize),
            ("layoutManagedSubviews", update as usize),
            ("view", view as usize),
            ("willMoveToView:", will_move as usize),
            ("didMoveToView:", did_move as usize),
            ("dealloc", dealloc as usize),
        ],
    );
    register_cursor();
    register_handle();
    register_highlight();
}

extern "C" fn init(this: Id, _: Sel, input: Id, delegate: Id) -> Id {
    property_set(this, "textInput", input as u64);
    property_set(this, "delegate", delegate as u64);
    this
}

extern "C" fn text_input(this: Id, _: Sel) -> Id {
    get_id(this, "textInput")
}

extern "C" fn delegate(this: Id, _: Sel) -> Id {
    get_id(this, "delegate")
}

extern "C" fn set_delegate(this: Id, _: Sel, delegate: Id) {
    property_set(this, "delegate", delegate as u64);
}

extern "C" fn is_activated(this: Id, _: Sel) -> bool {
    get_flag(this, "activated", true)
}

extern "C" fn set_activated(this: Id, selector: Sel, on: bool) {
    property_set(this, "activated", u64::from(on));
    update(this, selector);
}

/// The view under this key, made from `class` the first time it is asked for.
fn made(this: Id, key: &'static str, class: &str) -> Id {
    if let Some(known) = property_get(this, key) {
        return known as Id;
    }
    let view = new_view_named(class, Rect::default());
    runtime::send(view, "setUserInteractionEnabled:", &[0]);
    runtime::send(view, "setHidden:", &[1]);
    property_set_object(this, key, view);
    counted::release(view);
    view
}

/// Puts a program's own view where one of ours was.
fn replace(this: Id, key: &'static str, view: Id) {
    let old = get_id(this, key);
    if old != 0 && old != view {
        runtime::send(old, "removeFromSuperview", &[]);
    }
    property_set_object(this, key, view);
}

extern "C" fn cursor_view(this: Id, _: Sel) -> Id {
    made(this, "cursorView", "UIStandardTextCursorView")
}

extern "C" fn set_cursor_view(this: Id, selector: Sel, view: Id) {
    replace(this, "cursorView", view);
    update(this, selector);
}

extern "C" fn highlight_view(this: Id, _: Sel) -> Id {
    made(this, "highlightView", "UITextSelectionHighlightView")
}

extern "C" fn set_highlight_view(this: Id, selector: Sel, view: Id) {
    replace(this, "highlightView", view);
    update(this, selector);
}

extern "C" fn handle_views(this: Id, _: Sel) -> Id {
    if let Some(known) = property_get(this, "handleViews") {
        return known as Id;
    }
    let handles: Vec<Id> = [LEADING, TRAILING]
        .into_iter()
        .map(|direction| {
            let view = new_view_named("UITextSelectionHandleView", Rect::default());
            property_set(view, "direction", direction as u64);
            runtime::send(view, "setHidden:", &[1]);
            counted::autorelease(view)
        })
        .collect();
    let list = collections::array_from(&handles);
    property_set_object(this, "handleViews", list);
    counted::release(list);
    list
}

extern "C" fn set_handle_views(this: Id, selector: Sel, views: Id) {
    let old = get_id(this, "handleViews");
    if old != 0 {
        for view in collections::array_items(old) {
            runtime::send(view, "removeFromSuperview", &[]);
        }
    }
    property_set_object(this, "handleViews", views);
    update(this, selector);
}

extern "C" fn view(this: Id, _: Sel) -> Id {
    get_id(this, "view")
}

extern "C" fn will_move(this: Id, _: Sel, view: Id) {
    if view != 0 {
        return;
    }
    let handles = get_id(this, "handleViews");
    let handles = match handles {
        0 => Vec::new(),
        list => collections::array_items(list),
    };
    let others = [get_id(this, "cursorView"), get_id(this, "highlightView")];
    for part in others.into_iter().chain(handles).filter(|&part| part != 0) {
        runtime::send(part, "removeFromSuperview", &[]);
    }
}

extern "C" fn did_move(this: Id, selector: Sel, view: Id) {
    property_set(this, "view", view as u64);
    update(this, selector);
}

extern "C" fn dealloc(this: Id, selector: Sel) {
    will_move(this, selector, 0);
    crate::apple::screens::controls::helpers::object_dealloc(this, selector);
}

// ----- Showing a selection -----

fn show(view: Id, holder: Id, place: Rect) {
    if runtime::send(view, "superview", &[]) != holder {
        runtime::send(holder, "addSubview:", &[view]);
    }
    set_frame(view, place);
    runtime::send(view, "setHidden:", &[0]);
    runtime::send(view, "setNeedsLayout", &[]);
}

fn hide(view: Id) {
    if view != 0 {
        runtime::send(view, "setHidden:", &[1]);
    }
}

extern "C" fn update(this: Id, selector: Sel) {
    let (input, holder) = (get_id(this, "textInput"), view(this, selector));
    if holder == 0 || input == 0 {
        return;
    }
    let range = match is_activated(this, selector) {
        true => runtime::send(input, "selectedTextRange", &[]),
        false => 0,
    };
    let cursor = cursor_view(this, selector);
    let highlight = highlight_view(this, selector);
    let handles = collections::array_items(handle_views(this, selector));
    let empty = range == 0 || runtime::send(range, "isEmpty", &[]) & 0xFF != 0;
    if empty {
        hide(highlight);
        handles.iter().for_each(|&handle| hide(handle));
        if range == 0 {
            hide(cursor);
            return;
        }
        let caret = caret_rect(input, runtime::send(range, "start", &[]));
        show(cursor, holder, convert_box(caret, input, holder));
        runtime::send(cursor, "resetBlinkAnimation", &[]);
        return;
    }
    hide(cursor);
    let rects = runtime::send(input, "selectionRectsForRange:", &[range]);
    let delegate = delegate(this, selector);
    let name = "selectionContainerViewBelowTextForSelectionDisplayInteraction:";
    let below = match delegate != 0 && runtime::responds(delegate, name) {
        true => runtime::send(delegate, name, &[this]),
        false => 0,
    };
    let below = if below == 0 { holder } else { below };
    let bounds: Rect = ask(below, "bounds");
    runtime::send(highlight, "_setSelectionSource:", &[input]);
    show(highlight, below, bounds);
    runtime::send(highlight, "setSelectionRects:", &[rects]);
    let ends = [
        caret_rect(input, runtime::send(range, "start", &[])),
        caret_rect(input, runtime::send(range, "end", &[])),
    ];
    for (handle, end) in handles.into_iter().zip(ends) {
        let caret = convert_box(end, input, holder);
        let selector = runtime::sel("preferredFrameForRect:");
        let place = runtime::imp_for(handle, selector).map_or(caret, |found| {
            // `-preferredFrameForRect:` takes a box and answers a box.
            let ask: extern "C" fn(Id, Sel, Rect) -> Rect = unsafe { std::mem::transmute(found) };
            ask(handle, selector, caret)
        });
        show(handle, holder, place);
    }
}

// ----- The caret -----

fn register_cursor() {
    let class = view_class("UIStandardTextCursorView", "UIView");
    methods(
        class,
        &[
            ("isBlinking", is_blinking as usize),
            ("setBlinking:", set_blinking as usize),
            ("resetBlinkAnimation", reset_blink as usize),
            ("layoutSubviews", lay_cursor as usize),
        ],
    );
}

extern "C" fn is_blinking(this: Id, _: Sel) -> bool {
    get_flag(this, "blinking", true)
}

extern "C" fn set_blinking(this: Id, selector: Sel, on: bool) {
    property_set(this, "blinking", u64::from(on));
    reset_blink(this, selector);
}

/// Starts the blinking over, so that a caret just moved is seen.
extern "C" fn reset_blink(this: Id, selector: Sel) {
    let layer = runtime::send(this, "layer", &[]);
    let key = string::hand_out("_blink");
    runtime::send(layer, "removeAnimationForKey:", &[key]);
    if !is_blinking(this, selector) {
        return;
    }
    let class = runtime::class_named("CABasicAnimation");
    let animation = runtime::send(class, "animationWithKeyPath:", &[string::hand_out("opacity")]);
    let number = runtime::class_named("NSNumber");
    for (setter, value) in [("setFromValue:", 1), ("setToValue:", 0)] {
        let value = runtime::send(number, "numberWithInteger:", &[value]);
        runtime::send(animation, setter, &[value]);
    }
    let send = crate::apple::graphics::layers::send_struct::<f64>;
    send(animation, "setDuration:", BLINK_SECONDS);
    crate::apple::graphics::layers::send_struct(animation, "setRepeatCount:", f32::MAX);
    runtime::send(animation, "setAutoreverses:", &[1]);
    runtime::send(layer, "addAnimation:forKey:", &[animation, key]);
}

extern "C" fn lay_cursor(this: Id, _: Sel) {
    runtime::send(this, "setBackgroundColor:", &[tint_of(this)]);
}

// ----- The handles -----

fn register_handle() {
    let class = view_class("UITextSelectionHandleView", "UIView");
    methods(
        class,
        &[
            ("direction", direction as usize),
            ("isVertical", is_vertical as usize),
            ("customShape", custom_shape as usize),
            ("setCustomShape:", set_custom_shape as usize),
            ("preferredFrameForRect:", handle_frame as usize),
            ("layoutSubviews", lay_handle as usize),
        ],
    );
}

extern "C" fn direction(this: Id, _: Sel) -> usize {
    property_get(this, "direction").unwrap_or(LEADING as u64) as usize
}

extern "C" fn is_vertical(_: Id, _: Sel) -> bool {
    false
}

extern "C" fn custom_shape(this: Id, _: Sel) -> Id {
    get_id(this, "customShape")
}

extern "C" fn set_custom_shape(this: Id, _: Sel, path: Id) {
    property_set_object(this, "customShape", path);
    runtime::send(this, "setNeedsLayout", &[]);
}

/// The knob sits above the start of a selection and below its end.
extern "C" fn handle_frame(this: Id, selector: Sel, caret: Rect) -> Rect {
    let left = caret.origin.x + caret.size.width / 2.0 - KNOB / 2.0;
    let top = match direction(this, selector) {
        TRAILING => caret.origin.y,
        _ => caret.origin.y - KNOB,
    };
    Rect::new(left, top, KNOB, caret.size.height + KNOB)
}

extern "C" fn lay_handle(this: Id, selector: Sel) {
    let subviews = runtime::send(this, "subviews", &[]);
    for old in collections::array_items(subviews) {
        runtime::send(old, "removeFromSuperview", &[]);
    }
    let bounds: Rect = ask(this, "bounds");
    let tint = tint_of(this);
    let clear = runtime::send(runtime::class_named("UIColor"), "clearColor", &[]);
    runtime::send(this, "setBackgroundColor:", &[clear]);
    let shape = custom_shape(this, selector);
    if shape != 0 {
        let layer = new_object("CAShapeLayer");
        runtime::send(layer, "setPath:", &[runtime::send(shape, "CGPath", &[])]);
        runtime::send(layer, "setFillColor:", &[runtime::send(tint, "CGColor", &[])]);
        let view = block(this, bounds, clear, 0.0);
        runtime::send(runtime::send(view, "layer", &[]), "addSublayer:", &[layer]);
        counted::release(layer);
        return;
    }
    let (width, height) = (bounds.size.width, bounds.size.height);
    let below = direction(this, selector) == TRAILING;
    let stem_top = if below { 0.0 } else { KNOB };
    let stem = Rect::new((width - STEM) / 2.0, stem_top, STEM, (height - KNOB).max(0.0));
    block(this, stem, tint, 0.0);
    let knob_top = if below { height - KNOB } else { 0.0 };
    block(
        this,
        Rect::new((width - KNOB) / 2.0, knob_top, KNOB, KNOB),
        tint,
        KNOB / 2.0,
    );
}

// ----- The highlight -----

fn register_highlight() {
    let class = view_class("UITextSelectionHighlightView", "UIView");
    methods(
        class,
        &[
            ("selectionRects", selection_rects as usize),
            ("setSelectionRects:", set_selection_rects as usize),
            ("_setSelectionSource:", set_source as usize),
        ],
    );
}

extern "C" fn selection_rects(this: Id, _: Sel) -> Id {
    property_get(this, "selectionRects").map_or_else(|| collections::array_autoreleased(&[]), |list| list as Id)
}

/// The input whose places the rectangles are in.
extern "C" fn set_source(this: Id, _: Sel, input: Id) {
    property_set(this, "selectionSource", input as u64);
}

extern "C" fn set_selection_rects(this: Id, _: Sel, rects: Id) {
    property_set_object(this, "selectionRects", rects);
    for old in collections::array_items(runtime::send(this, "subviews", &[])) {
        runtime::send(old, "removeFromSuperview", &[]);
    }
    if rects == 0 {
        return;
    }
    let input = get_id(this, "selectionSource");
    let input = if input == 0 { this } else { input };
    let tint = tint_of(this);
    let color = runtime::imp_for(tint, runtime::sel("colorWithAlphaComponent:")).map_or(tint, |found| {
        // `-colorWithAlphaComponent:` takes a number and answers a color.
        let see_through: extern "C" fn(Id, Sel, f64) -> Id = unsafe { std::mem::transmute(found) };
        see_through(tint, runtime::sel("colorWithAlphaComponent:"), 0.25)
    });
    for one in collections::array_items(rects) {
        let rect: Rect = ask(one, "rect");
        block(this, convert_box(rect, input, this), color, 0.0);
    }
}
