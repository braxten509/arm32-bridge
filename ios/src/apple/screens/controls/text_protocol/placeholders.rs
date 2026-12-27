//! `UITextPlaceholder`: room a program holds open in a text while it gets what will go there.
//!
//! Used by `super::register`. Uses `screens::typing`, `core_data`, `shared` and `apple_objects::runtime`.
//!
//! Main parts, in order: `register`, holding room open, and giving it back.

use crate::apple::core_data::{collections, string};
use crate::apple::graphics::geometry::{Rect, Size};
use crate::apple::screens::controls::text_kit;
use crate::apple::screens::typing;
use crate::apple::shared::asking::ask;
use crate::apple::shared::counted;
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::{property_get, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

pub(super) fn register(class: Class) {
    methods(
        class,
        &[
            ("insertTextPlaceholderWithSize:", insert as usize),
            ("removeTextPlaceholder:", remove as usize),
        ],
    );
    let placeholder = define_class("UITextPlaceholder", "NSObject", 8);
    methods(placeholder, &[("rects", rects as usize)]);
}

extern "C" fn rects(this: Id, _: Sel) -> Id {
    property_get(this, "rects").map_or_else(|| collections::array_autoreleased(&[]), |known| known as Id)
}

fn is_view(object: Id) -> bool {
    runtime::is_kind_of(object, runtime::class_named("UITextView"))
}

/// A picture-less attachment that takes this much room.
fn blank(size: Size) -> Id {
    let attachment = runtime::send(runtime::class_named("NSTextAttachment"), "new", &[]);
    let room = Rect::new(0.0, 0.0, size.width, size.height);
    crate::apple::graphics::layers::send_struct(attachment, "setBounds:", room);
    attachment
}

extern "C" fn insert(this: Id, _: Sel, size: Size) -> Id {
    let units = string::units(runtime::send(this, "text", &[])).to_vec();
    let at = typing::selection(this, &units).start;
    let made = runtime::alloc_instance(runtime::class_named("UITextPlaceholder"));
    let boxes = if is_view(this) {
        let attachment = blank(size);
        let class = runtime::class_named("NSAttributedString");
        let held = runtime::send(class, "attributedStringWithAttachment:", &[attachment]);
        let store = runtime::send(this, "textStorage", &[]);
        runtime::send(store, "insertAttributedString:atIndex:", &[held, at]);
        property_set_object(made, "attachment", attachment);
        counted::release(attachment);
        typing::store_selection(this, at + 1..at + 1);
        runtime::send(this, "setNeedsLayout", &[]);
        let (start, end) = (typing::position_at(at), typing::position_at(at + 1));
        let range = runtime::send(this, "textRangeFromPosition:toPosition:", &[start, end]);
        runtime::send(this, "selectionRectsForRange:", &[range])
    } else {
        let selector = runtime::sel("caretRectForPosition:");
        let caret = runtime::imp_for(this, selector).map_or(Rect::default(), |found| {
            // `-caretRectForPosition:` takes a position and answers a box.
            let ask: extern "C" fn(Id, Sel, Id) -> Rect = unsafe { std::mem::transmute(found) };
            ask(this, selector, typing::position_at(at))
        });
        let (left, top) = (caret.origin.x, caret.origin.y);
        text_kit::selection_rect_objects(&[Rect::new(left, top, size.width, size.height)])
    };
    property_set_object(made, "rects", boxes);
    counted::autorelease(made)
}

extern "C" fn remove(this: Id, _: Sel, placeholder: Id) {
    if placeholder == 0 || !is_view(this) {
        return;
    }
    let Some(attachment) = property_get(placeholder, "attachment") else {
        return;
    };
    let store = runtime::send(this, "textStorage", &[]);
    let count: usize = ask(store, "length");
    let key = string::hand_out("NSAttachment");
    let found = (0..count).find(|&at| {
        let parts = [key, at, 0];
        runtime::send(store, "attribute:atIndex:effectiveRange:", &parts) == attachment as Id
    });
    if let Some(at) = found {
        runtime::send(store, "deleteCharactersInRange:", &[at, 1]);
        typing::store_selection(this, at..at);
        runtime::send(this, "setNeedsLayout", &[]);
    }
}
