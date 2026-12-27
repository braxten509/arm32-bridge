//! Dropping onto text: a text view as its drop interaction's delegate, `UITextDropProposal` and its request.
//!
//! Used by `super::register`. Uses `super::drag` for what was lifted here, `screens::typing`, `shared` and
//! `apple_objects::runtime`.
//!
//! Main parts, in order: `register`, the proposal, following the drag, and taking what is dropped.

use super::{drag, new_value, DROP};
use crate::apple::core_data::{collections, string};
use crate::apple::graphics::geometry::{Point, Rect};
use crate::apple::screens::controls::helpers::{get_id, later, new_view_named, set_frame};
use crate::apple::screens::typing::{self, offset_of};
use crate::apple::shared::answer_blocks::answer_block;
use crate::apple::shared::counted;
use crate::apple::shared::described::Kind::{Flag, Strong, Whole};
use crate::apple::shared::described::{describe, Described, BARE};
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};

/// `UIDropOperation`
const COPY: usize = 2;
const MOVE: usize = 3;
/// `UITextDropAction`
const REPLACE_SELECTION: isize = 1;
const REPLACE_ALL: isize = 2;
/// `UITextDropPerformer`
const DELEGATE_PERFORMS: isize = 1;
/// `UITextDropEditability`
const NOT_EDITABLE: isize = 0;
const EDITABLE_FOR_NOW: isize = 1;
const CURSOR: &str = "textDropCursor";

const CLASSES: &[Described] = &[Described {
    name: "UITextDropRequest",
    properties: &[
        ("dropPosition", Strong),
        ("suggestedProposal", Strong),
        ("dropSession", Strong),
        ("sameView", Flag(false)),
    ],
    ..BARE
}];

const PROPOSALS: &[Described] = &[Described {
    name: "UITextDropProposal",
    parent: "UIDropProposal",
    properties: &[
        ("dropAction", Whole(0)),
        ("dropProgressMode", Whole(0)),
        ("useFastSameViewOperations", Flag(false)),
        ("dropPerformer", Whole(0)),
    ],
    ..BARE
}];

pub(super) fn register() {
    describe(CLASSES);
    describe(PROPOSALS);
    for class in ["UITextField", "UITextView"] {
        methods(
            runtime::class_named(class),
            &[
                ("textDropDelegate", delegate as usize),
                ("setTextDropDelegate:", set_delegate as usize),
                ("textDropInteraction", text_drop_interaction as usize),
                ("isTextDropActive", is_active as usize),
                ("dropInteraction:canHandleSession:", can_handle as usize),
                ("dropInteraction:sessionDidEnter:", entered as usize),
                ("dropInteraction:sessionDidUpdate:", updated as usize),
                ("dropInteraction:sessionDidExit:", exited as usize),
                ("dropInteraction:sessionDidEnd:", ended as usize),
                ("dropInteraction:performDrop:", perform as usize),
                ("dropInteraction:previewForDroppingItem:withDefault:", preview as usize),
            ],
        );
    }
}

extern "C" fn delegate(this: Id, _: Sel) -> Id {
    get_id(this, "textDropDelegate")
}

extern "C" fn set_delegate(this: Id, _: Sel, delegate: Id) {
    property_set(this, "textDropDelegate", delegate as u64);
    if delegate != 0 {
        super::join(this);
    }
}

extern "C" fn text_drop_interaction(this: Id, _: Sel) -> Id {
    super::join(this);
    get_id(this, DROP)
}

extern "C" fn is_active(this: Id, _: Sel) -> bool {
    property_get(this, "textDropActive") == Some(1)
}

fn hears(view: Id, name: &str) -> Option<Id> {
    let delegate = get_id(view, "textDropDelegate");
    (delegate != 0 && runtime::responds(delegate, name)).then_some(delegate)
}

fn tell(view: Id, name: &str, session: Id) {
    if let Some(delegate) = hears(view, name) {
        runtime::send(delegate, name, &[view, session]);
    }
}

fn takes_edits(view: Id) -> bool {
    !runtime::responds(view, "isEditable") || runtime::send(view, "isEditable", &[]) & 0xFF != 0
}

/// Whether a text that cannot be edited now becomes so for this drop: `UITextDropEditability`.
fn editability(view: Id, session: Id) -> isize {
    let name = "textDroppableView:willBecomeEditableForDrop:";
    match hears(view, name) {
        Some(delegate) => {
            let request = request(view, session, 0);
            runtime::send(delegate, name, &[view, request]) as isize
        }
        None => NOT_EDITABLE,
    }
}

extern "C" fn can_handle(this: Id, _: Sel, _interaction: Id, session: Id) -> bool {
    let class = runtime::class_named("NSString");
    runtime::send(session, "canLoadObjectsOfClass:", &[class]) & 0xFF != 0
        && (takes_edits(this) || editability(this, session) != NOT_EDITABLE)
}

/// Where in the text a session's finger is.
fn position_of(view: Id, session: Id) -> Id {
    let selector = runtime::sel("locationInView:");
    let Some(found) = runtime::imp_for(session, selector) else {
        return 0;
    };
    // `-locationInView:` takes a view and answers a point.
    let place: extern "C" fn(Id, Sel, Id) -> Point = unsafe { std::mem::transmute(found) };
    let point = place(session, selector, view);
    let selector = runtime::sel("closestPositionToPoint:");
    runtime::imp_for(view, selector).map_or(0, |found| {
        // `-closestPositionToPoint:` takes a point and answers a position.
        let closest: extern "C" fn(Id, Sel, Point) -> Id = unsafe { std::mem::transmute(found) };
        closest(view, selector, point)
    })
}

fn request(view: Id, session: Id, proposal: Id) -> Id {
    let request = new_value("UITextDropRequest");
    property_set_object(request, "dropPosition", position_of(view, session));
    property_set_object(request, "suggestedProposal", proposal);
    property_set_object(request, "dropSession", session);
    property_set(request, "sameView", u64::from(drag::dragged(view).is_some()));
    request
}

/// Text moves within its own view and is copied from anywhere else, unless the delegate says otherwise.
fn proposal(view: Id, session: Id) -> Id {
    let operation = if drag::dragged(view).is_some() { MOVE } else { COPY };
    let made = runtime::send(runtime::class_named("UITextDropProposal"), "alloc", &[]);
    let made = runtime::send(made, "initWithDropOperation:", &[operation]);
    let made = counted::autorelease(made);
    let name = "textDroppableView:proposalForDrop:";
    let chosen = match hears(view, name) {
        Some(delegate) => {
            let request = request(view, session, made);
            runtime::send(delegate, name, &[view, request])
        }
        None => made,
    };
    property_set_object(view, "textDropProposal", chosen);
    chosen
}

/// The caret that shows where the text would go; 0 takes it away.
fn show_cursor(view: Id, position: Id) {
    let mut cursor = get_id(view, CURSOR);
    if position == 0 {
        if cursor != 0 {
            runtime::send(cursor, "removeFromSuperview", &[]);
            property_set_object(view, CURSOR, 0);
        }
        return;
    }
    let selector = runtime::sel("caretRectForPosition:");
    let Some(found) = runtime::imp_for(view, selector) else {
        return;
    };
    // `-caretRectForPosition:` takes a position and answers a box.
    let caret: extern "C" fn(Id, Sel, Id) -> Rect = unsafe { std::mem::transmute(found) };
    let place = caret(view, selector, position);
    if cursor == 0 {
        cursor = new_view_named("UIStandardTextCursorView", place);
        property_set_object(view, CURSOR, cursor);
        counted::release(cursor);
        runtime::send(view, "addSubview:", &[cursor]);
    }
    set_frame(cursor, place);
}

extern "C" fn entered(this: Id, _: Sel, _interaction: Id, session: Id) {
    property_set(this, "textDropActive", 1);
    tell(this, "textDroppableView:dropSessionDidEnter:", session);
}

extern "C" fn updated(this: Id, _: Sel, _interaction: Id, session: Id) -> Id {
    let chosen = proposal(this, session);
    show_cursor(this, position_of(this, session));
    tell(this, "textDroppableView:dropSessionDidUpdate:", session);
    chosen
}

extern "C" fn exited(this: Id, _: Sel, _interaction: Id, session: Id) {
    property_set(this, "textDropActive", 0);
    show_cursor(this, 0);
    tell(this, "textDroppableView:dropSessionDidExit:", session);
}

extern "C" fn ended(this: Id, _: Sel, _interaction: Id, session: Id) {
    property_set(this, "textDropActive", 0);
    show_cursor(this, 0);
    tell(this, "textDroppableView:dropSessionDidEnd:", session);
}

extern "C" fn preview(this: Id, _: Sel, _interaction: Id, _item: Id, usual: Id) -> Id {
    let name = "textDroppableView:previewForDroppingAllItemsWithDefault:";
    match hears(this, name) {
        Some(delegate) => runtime::send(delegate, name, &[this, usual]),
        None => usual,
    }
}

// ----- Taking what is dropped -----

extern "C" fn perform(this: Id, _: Sel, _interaction: Id, session: Id) {
    let chosen = get_id(this, "textDropProposal");
    let request = request(this, session, chosen);
    let name = "textDroppableView:willPerformDrop:";
    if let Some(delegate) = hears(this, name) {
        runtime::send(delegate, name, &[this, request]);
    }
    let read = |key: &str| match chosen {
        0 => 0,
        chosen => runtime::send(chosen, key, &[]) as isize,
    };
    if read("dropPerformer") == DELEGATE_PERFORMS {
        return;
    }
    let was_editable = takes_edits(this);
    let for_now = !was_editable && editability(this, session) == EDITABLE_FOR_NOW;
    if !was_editable {
        runtime::send(this, "setEditable:", &[1]);
    }
    let action = read("dropAction");
    let operation = read("operation") as usize;
    let position = offset_of(position_of(this, session)).unwrap_or(0);
    let items = collections::array_items(runtime::send(session, "items", &[]));
    for item in items {
        load(this, item, action, operation, position, for_now);
    }
}

/// Loads an item's text and puts it in the view, on the main thread.
fn load(view: Id, item: Id, action: isize, operation: usize, position: usize, for_now: bool) {
    let provider = runtime::send(item, "itemProvider", &[]);
    if provider == 0 {
        return;
    }
    counted::retain(view);
    let answer = answer_block(Box::new(move |[text, _, _]| {
        let text = counted::retain(text);
        later(move || {
            if text != 0 {
                put(view, text, action, operation, position);
                counted::release(text);
            }
            if for_now {
                runtime::send(view, "setEditable:", &[0]);
            }
            counted::release(view);
        });
    }));
    let class = runtime::class_named("NSString");
    runtime::send(provider, "loadObjectOfClass:completionHandler:", &[class, answer]);
    crate::apple_system::mach::block_release(answer as *mut _);
}

/// Puts dropped text where the drop asked, taking it from where it was if it moved within the view.
fn put(view: Id, text: Id, action: isize, operation: usize, position: usize) {
    let length = string::units(text).len();
    let count = string::units(runtime::send(view, "text", &[])).len();
    let source = drag::dragged(view).filter(|_| operation == MOVE);
    let mut at = position.min(count);
    if action == REPLACE_ALL {
        typing::store_selection(view, 0..count);
    } else if action != REPLACE_SELECTION {
        if source.as_ref().is_some_and(|from| at >= from.start && at <= from.end) {
            // Dropped on itself, so nothing moves.
            return;
        }
        typing::store_selection(view, at..at);
    }
    runtime::send(view, "insertText:", &[text]);
    let Some(from) = source.filter(|_| action != REPLACE_ALL) else {
        return;
    };
    let from = match from.start >= at {
        true => from.start + length..from.end + length,
        false => from,
    };
    if from.start < at {
        at = at.saturating_sub(from.len());
    }
    drag::moved_on(view, from.start);
    typing::store_selection(view, from);
    runtime::send(view, "deleteBackward", &[]);
    typing::store_selection(view, at..at + length);
}
