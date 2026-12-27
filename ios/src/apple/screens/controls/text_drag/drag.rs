//! Lifting selected text: a text view as its drag interaction's delegate, and what `UITextDragDelegate` is told.
//!
//! Used by `super::register`. Uses `super::preview_renderer`, `screens::typing`, `shared` and
//! `apple_objects::runtime`.
//!
//! Main parts, in order: `register`, properties, the request, the items, the preview and the drag's progress.

use super::{new_value, DRAG};
use crate::apple::core_data::{collections, string};
use crate::apple::graphics::geometry::{Point, Rect};
use crate::apple::screens::controls::helpers::get_id;
use crate::apple::screens::typing::{self, range_of};
use crate::apple::shared::asking::ask;
use crate::apple::shared::counted;
use crate::apple::shared::described::Kind::{Flag, Strong};
use crate::apple::shared::described::{describe, Described, BARE};
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};

/// Where the drag began: the selected units, start plus one so that 0 means none.
const LIFTED_START: &str = "draggedStart";
const LIFTED_LENGTH: &str = "draggedLength";

const CLASSES: &[Described] = &[Described {
    name: "UITextDragRequest",
    properties: &[
        ("dragRange", Strong),
        ("suggestedItems", Strong),
        ("existingItems", Strong),
        ("selected", Flag(true)),
        ("dragSession", Strong),
    ],
    ..BARE
}];

pub(super) fn register() {
    describe(CLASSES);
    for class in ["UITextField", "UITextView"] {
        methods(
            runtime::class_named(class),
            &[
                ("textDragDelegate", delegate as usize),
                ("setTextDragDelegate:", set_delegate as usize),
                ("textDragInteraction", text_drag_interaction as usize),
                ("isTextDragActive", is_active as usize),
                ("textDragOptions", options as usize),
                ("setTextDragOptions:", set_options as usize),
                ("dragInteraction:itemsForBeginningSession:", items as usize),
                ("dragInteraction:previewForLiftingItem:session:", preview as usize),
                (
                    "dragInteraction:willAnimateLiftWithAnimator:session:",
                    will_lift as usize,
                ),
                ("dragInteraction:sessionWillBegin:", will_begin as usize),
                ("dragInteraction:session:didEndWithOperation:", ended as usize),
            ],
        );
    }
}

extern "C" fn delegate(this: Id, _: Sel) -> Id {
    get_id(this, "textDragDelegate")
}

extern "C" fn set_delegate(this: Id, _: Sel, delegate: Id) {
    property_set(this, "textDragDelegate", delegate as u64);
    if delegate != 0 {
        super::join(this);
    }
}

extern "C" fn text_drag_interaction(this: Id, _: Sel) -> Id {
    super::join(this);
    get_id(this, DRAG)
}

extern "C" fn is_active(this: Id, _: Sel) -> bool {
    property_get(this, "textDragActive") == Some(1)
}

extern "C" fn options(this: Id, _: Sel) -> usize {
    property_get(this, "textDragOptions").unwrap_or(0) as usize
}

extern "C" fn set_options(this: Id, _: Sel, options: usize) {
    property_set(this, "textDragOptions", options as u64);
}

/// The delegate, if it has a method of this name.
fn hears(view: Id, name: &str) -> Option<Id> {
    let delegate = get_id(view, "textDragDelegate");
    (delegate != 0 && runtime::responds(delegate, name)).then_some(delegate)
}

/// Whether a session's finger is on selected text.
fn on_selection(view: Id, session: Id) -> bool {
    let selector = runtime::sel("locationInView:");
    let Some(found) = runtime::imp_for(session, selector) else {
        return false;
    };
    // `-locationInView:` takes a view and answers a point.
    let place: extern "C" fn(Id, Sel, Id) -> Point = unsafe { std::mem::transmute(found) };
    let point = place(session, selector, view);
    let range = runtime::send(view, "selectedTextRange", &[]);
    if range == 0 {
        return false;
    }
    let rects = runtime::send(view, "selectionRectsForRange:", &[range]);
    collections::array_items(rects).into_iter().any(|one| {
        let rect: Rect = ask(one, "rect");
        point.x >= rect.origin.x
            && point.x <= rect.origin.x + rect.size.width
            && point.y >= rect.origin.y
            && point.y <= rect.origin.y + rect.size.height
    })
}

/// The selected text as one item, unless the delegate chooses other ones.
extern "C" fn items(this: Id, _: Sel, _interaction: Id, session: Id) -> Id {
    let empty = collections::array_autoreleased(&[]);
    let units = string::units(runtime::send(this, "text", &[])).to_vec();
    let chosen = typing::selection(this, &units);
    if chosen.is_empty() || !on_selection(this, session) {
        return empty;
    }
    let text = string::hand_out(&String::from_utf16_lossy(&units[chosen.clone()]));
    let provider = runtime::send(runtime::class_named("NSItemProvider"), "alloc", &[]);
    let provider = runtime::send(provider, "initWithObject:", &[text]);
    let item = runtime::send(runtime::class_named("UIDragItem"), "alloc", &[]);
    let item = counted::autorelease(runtime::send(item, "initWithItemProvider:", &[provider]));
    counted::release(provider);
    property_set_object(item, "localObject", text);
    property_set(this, LIFTED_START, chosen.start as u64 + 1);
    property_set(this, LIFTED_LENGTH, chosen.len() as u64);
    let suggested = collections::array_autoreleased(&[item]);
    let name = "textDraggableView:itemsForDrag:";
    let Some(delegate) = hears(this, name) else {
        return suggested;
    };
    let request = new_value("UITextDragRequest");
    let range = runtime::send(this, "selectedTextRange", &[]);
    for (key, value) in [
        ("dragRange", range),
        ("suggestedItems", suggested),
        ("dragSession", session),
    ] {
        property_set_object(request, key, value);
    }
    property_set_object(request, "existingItems", empty);
    runtime::send(delegate, name, &[this, request])
}

/// The selected words, as they look, lifted from where they are.
extern "C" fn preview(this: Id, _: Sel, _interaction: Id, item: Id, session: Id) -> Id {
    let name = "textDraggableView:dragPreviewForLiftingItem:session:";
    if let Some(delegate) = hears(this, name) {
        return runtime::send(delegate, name, &[this, item, session]);
    }
    let range = runtime::send(this, "selectedTextRange", &[]);
    let Some(units) = range_of(this, range).filter(|units| !units.is_empty()) else {
        return 0;
    };
    super::preview_renderer::lifted(this, units)
}

extern "C" fn will_lift(this: Id, _: Sel, _interaction: Id, animator: Id, session: Id) {
    let name = "textDraggableView:willAnimateLiftWithAnimator:session:";
    if let Some(delegate) = hears(this, name) {
        runtime::send(delegate, name, &[this, animator, session]);
    }
}

extern "C" fn will_begin(this: Id, _: Sel, _interaction: Id, session: Id) {
    property_set(this, "textDragActive", 1);
    let name = "textDraggableView:dragSessionWillBegin:";
    if let Some(delegate) = hears(this, name) {
        runtime::send(delegate, name, &[this, session]);
    }
}

extern "C" fn ended(this: Id, _: Sel, _interaction: Id, session: Id, operation: usize) {
    property_set(this, "textDragActive", 0);
    property_set(this, LIFTED_START, 0);
    let name = "textDraggableView:dragSession:didEndWithOperation:";
    if let Some(delegate) = hears(this, name) {
        runtime::send(delegate, name, &[this, session, operation]);
    }
}

/// The units being dragged out of a view, if a drag of its own is on.
pub(super) fn dragged(view: Id) -> Option<std::ops::Range<usize>> {
    let start = property_get(view, LIFTED_START)?.checked_sub(1)? as usize;
    let length = property_get(view, LIFTED_LENGTH).unwrap_or(0) as usize;
    Some(start..start + length)
}

/// Says where the dragged units are now, after letters were put in before them.
pub(super) fn moved_on(view: Id, start: usize) {
    property_set(view, LIFTED_START, start as u64 + 1);
}
