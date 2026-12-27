//! `UITextView`'s text: its store, manager and container, and the looks a program sets on it.
//!
//! Used by `super::register` and the other `view_` files. Uses `core_data::{collections, string}`, `screens::typing`
//! and `shared`.
//!
//! Main parts, in order: `register`, `Parts` and how they are made, text, looks, typed changes, and settings.

use std::ops::Range as Units;

use super::containers::USUAL_FONT;
use super::manager::VIEW;
use super::view_showing::{self, follow_width};
use super::{view_found, view_places, view_touches};
use crate::apple::core_data::collections;
use crate::apple::core_data::string::{self, Range};
use crate::apple::graphics::geometry::Rect;
use crate::apple::screens::controls::auto_layout::own_size_changed;
use crate::apple::screens::controls::helpers::{get_id, new_object, super_init_frame};
use crate::apple::screens::controls::tint;
use crate::apple::screens::typing;
use crate::apple::screens::views::built_for_ios6;
use crate::apple::shared::counted;
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};

const STORE: &str = "ownTextStorage";
const MANAGER: &str = "ownLayoutManager";
const CONTAINER: &str = "ownTextContainer";
/// What typed letters look like: a dictionary of attributes.
const TYPING: &str = "typingAttributes";
const FONT: &str = "NSFont";
const COLOR: &str = "NSColor";
const PARAGRAPH: &str = "NSParagraphStyle";
/// `NSTextAlignmentNatural`
const NATURAL: isize = 4;

pub(super) fn register() {
    let class = runtime::class_named("UITextView");
    methods(
        class,
        &[
            ("initWithFrame:", init_with_frame as usize),
            ("initWithFrame:textContainer:", init_with_container as usize),
            ("dealloc", dealloc as usize),
            ("textStorage", text_storage as usize),
            ("layoutManager", layout_manager as usize),
            ("textContainer", text_container as usize),
            ("text", text as usize),
            ("setText:", set_text as usize),
            ("attributedText", attributed_text as usize),
            ("setAttributedText:", set_attributed_text as usize),
            ("hasText", has_text as usize),
            ("font", font as usize),
            ("setFont:", set_font as usize),
            ("textColor", text_color as usize),
            ("setTextColor:", set_text_color as usize),
            ("textAlignment", text_alignment as usize),
            ("setTextAlignment:", set_text_alignment as usize),
            ("linkTextAttributes", link_look as usize),
            ("setLinkTextAttributes:", set_link_look as usize),
            ("typingAttributes", typing_attributes as usize),
            ("setTypingAttributes:", set_typing_attributes as usize),
        ],
    );
    view_showing::register(class);
    view_found::register(class);
    view_touches::register(class);
    view_places::register(class);
}

/// The objects that hold and lay out a text view's text.
#[derive(Clone, Copy)]
pub(super) struct Parts {
    pub(super) store: Id,
    pub(super) manager: Id,
    pub(super) container: Id,
}

pub(super) fn parts(view: Id) -> Parts {
    if get_id(view, STORE) == 0 {
        make_parts(view, 0);
    }
    Parts {
        store: get_id(view, STORE),
        manager: get_id(view, MANAGER),
        container: get_id(view, CONTAINER),
    }
}

/// Gives a view the parts it lacks; `container`, if not 0, may bring a manager and a store.
fn make_parts(view: Id, container: Id) {
    let keep = |key: &'static str, given: Id, class: &str| {
        let object = if given == 0 {
            new_object(class)
        } else {
            counted::retain(given)
        };
        property_set_object(view, key, object);
        counted::release(object);
        object
    };
    let given = container != 0;
    let container = keep(CONTAINER, container, "NSTextContainer");
    if !given {
        property_set(container, "widthTracksTextView", 1);
        property_set(container, "height", f64::MAX.to_bits());
    }
    let known = runtime::send(container, "layoutManager", &[]);
    let manager = keep(MANAGER, known, "NSLayoutManager");
    if known == 0 {
        runtime::send(manager, "addTextContainer:", &[container]);
    }
    let known = runtime::send(manager, "textStorage", &[]);
    let store = keep(STORE, known, "NSTextStorage");
    if known == 0 {
        runtime::send(store, "addLayoutManager:", &[manager]);
    }
    property_set(manager, VIEW, view as u64);
}

fn start(this: Id, container: Id) {
    make_parts(this, container);
    property_set(this, "numberOfLines", 0);
    property_set(this, "editable", 1);
    follow_width(this);
}

extern "C" fn init_with_frame(this: Id, _: Sel, frame: Rect) -> Id {
    super_init_frame(this, "UIScrollView", frame);
    start(this, 0);
    this
}

extern "C" fn init_with_container(this: Id, _: Sel, frame: Rect, container: Id) -> Id {
    super_init_frame(this, "UIScrollView", frame);
    start(this, container);
    this
}

extern "C" fn dealloc(this: Id, selector: Sel) {
    super::text_kit_two_fragments::forget_attachment_views(this);
    crate::apple::screens::controls::find::forget(this);
    let manager = get_id(this, MANAGER);
    if manager != 0 {
        property_set(manager, VIEW, 0);
    }
    let parent = runtime::class_named("UIScrollView");
    let found = runtime::lock().lookup(parent, selector);
    if let Some(imp) = found {
        let dealloc: extern "C" fn(Id, Sel) = unsafe { std::mem::transmute(imp) };
        dealloc(this, selector);
    }
}

extern "C" fn text_storage(this: Id, _: Sel) -> Id {
    parts(this).store
}

// An app may ask them right after it changed the view's size.
extern "C" fn layout_manager(this: Id, _: Sel) -> Id {
    property_set(this, "tk2Disabled", 1);
    property_set(this, "tk2TextViewLM", 0);
    follow_width(this);
    parts(this).manager
}

extern "C" fn text_container(this: Id, _: Sel) -> Id {
    follow_width(this);
    parts(this).container
}

// ----- Text -----

pub(super) fn length(view: Id) -> usize {
    runtime::send(parts(view).store, "length", &[])
}

extern "C" fn text(this: Id, _: Sel) -> Id {
    let held = runtime::send(parts(this).store, "string", &[]);
    counted::autorelease(runtime::send(held, "copy", &[]))
}

extern "C" fn has_text(this: Id, _: Sel) -> bool {
    length(this) != 0
}

extern "C" fn attributed_text(this: Id, _: Sel) -> Id {
    counted::autorelease(runtime::send(parts(this).store, "copy", &[]))
}

/// A new `NSAttributedString`, autoreleased.
fn attributed(text: Id, attributes: Id) -> Id {
    let made = runtime::send(runtime::class_named("NSAttributedString"), "alloc", &[]);
    counted::autorelease(runtime::send(made, "initWithString:attributes:", &[text, attributes]))
}

extern "C" fn set_text(this: Id, _: Sel, text: Id) {
    let mut look = typing_look(this);
    if find(&look, COLOR) == 0 {
        look.push((COLOR.into(), usual_color()));
    }
    keep_typing(this, &look);
    let text = if text == 0 {
        counted::autorelease(string::make(""))
    } else {
        text
    };
    runtime::send(
        parts(this).store,
        "setAttributedString:",
        &[attributed(text, dictionary(&look))],
    );
    let end = length(this);
    typing::store_selection(this, end..end);
    own_size_changed(this);
    super::text_kit_two_fragments::sync_attachment_views(this);
}

extern "C" fn set_attributed_text(this: Id, _: Sel, text: Id) {
    let text = match text {
        0 => attributed(counted::autorelease(string::make("")), 0),
        text => text,
    };
    let store = parts(this).store;
    runtime::send(store, "setAttributedString:", &[text]);
    let end = length(this);
    if end > 0 {
        keep_typing(this, &attributes_at(store, end - 1));
    }
    typing::store_selection(this, end..end);
    own_size_changed(this);
    super::text_kit_two_fragments::sync_attachment_views(this);
}

// ----- Looks -----

type Look = Vec<(String, Id)>;

fn find(look: &Look, key: &str) -> Id {
    look.iter().find(|(own, _)| own == key).map_or(0, |(_, value)| *value)
}

fn put(look: &mut Look, key: &str, value: Id) {
    look.retain(|(own, _)| own != key);
    if value != 0 {
        look.push((key.into(), value));
    }
}

fn dictionary(look: &Look) -> Id {
    let made = runtime::send(runtime::class_named("NSMutableDictionary"), "dictionary", &[]);
    for (key, value) in look {
        let key = counted::autorelease(string::make(key));
        runtime::send(made, "setObject:forKey:", &[*value, key]);
    }
    made
}

fn look_of(dictionary: Id) -> Look {
    if dictionary == 0 {
        return Look::new();
    }
    let keys = collections::array_items(runtime::send(dictionary, "allKeys", &[]));
    let value = |key: Id| runtime::send(dictionary, "objectForKey:", &[key]);
    keys.into_iter().map(|key| (string::get(key), value(key))).collect()
}

fn attributes_at(store: Id, unit: usize) -> Look {
    look_of(runtime::send(store, "attributesAtIndex:effectiveRange:", &[unit, 0]))
}

fn usual_color() -> Id {
    runtime::send(runtime::class_named("UIColor"), "blackColor", &[])
}

fn typing_look(view: Id) -> Look {
    match property_get(view, TYPING) {
        Some(kept) => look_of(kept as Id),
        None => vec![(COLOR.into(), usual_color())],
    }
}

fn keep_typing(view: Id, look: &Look) {
    property_set_object(view, TYPING, dictionary(look));
    property_set_object(parts(view).manager, USUAL_FONT, find(look, FONT));
}

/// Typed letters look like the one before the caret.
pub(super) fn typing_follows(view: Id, caret: usize) {
    let store = parts(view).store;
    let count = length(view);
    if count > 0 {
        let mut look = attributes_at(store, caret.min(count).saturating_sub(1));
        look.retain(|(key, _)| key != "NSAttachment" && key != "NSLink");
        keep_typing(view, &look);
    }
}

extern "C" fn typing_attributes(this: Id, _: Sel) -> Id {
    dictionary(&typing_look(this))
}

extern "C" fn set_typing_attributes(this: Id, _: Sel, look: Id) {
    keep_typing(this, &look_of(look));
}

/// Gives all of the text, and what is typed next, one look in one respect.
fn change_all(this: Id, key: &str, value: Id) {
    let mut look = typing_look(this);
    put(&mut look, key, value);
    keep_typing(this, &look);
    let (store, count) = (parts(this).store, length(this));
    if count > 0 {
        let name = counted::autorelease(string::make(key));
        match value {
            0 => runtime::send(store, "removeAttribute:range:", &[name, 0, count]),
            value => runtime::send(store, "addAttribute:value:range:", &[name, value, 0, count]),
        };
    }
    own_size_changed(this);
}

extern "C" fn font(this: Id, _: Sel) -> Id {
    find(&typing_look(this), FONT)
}

extern "C" fn set_font(this: Id, _: Sel, font: Id) {
    change_all(this, FONT, font);
    view_showing::again(this);
}

extern "C" fn text_color(this: Id, _: Sel) -> Id {
    find(&typing_look(this), COLOR)
}

extern "C" fn set_text_color(this: Id, _: Sel, color: Id) {
    change_all(this, COLOR, if color == 0 { usual_color() } else { color });
}

extern "C" fn text_alignment(this: Id, _: Sel) -> isize {
    match find(&typing_look(this), PARAGRAPH) {
        0 if built_for_ios6() => 0,
        0 => NATURAL,
        paragraph => runtime::send(paragraph, "alignment", &[]) as isize,
    }
}

/// A paragraph look like `paragraph` (0: the usual one), but aligned another way; autoreleased.
fn aligned(paragraph: Id, alignment: isize) -> Id {
    let made = match paragraph {
        0 => new_object("NSMutableParagraphStyle"),
        paragraph => runtime::send(paragraph, "mutableCopy", &[]),
    };
    runtime::send(made, "setAlignment:", &[alignment as usize]);
    counted::autorelease(made)
}

extern "C" fn set_text_alignment(this: Id, _: Sel, alignment: isize) {
    let mut look = typing_look(this);
    let paragraph = aligned(find(&look, PARAGRAPH), alignment);
    put(&mut look, PARAGRAPH, paragraph);
    keep_typing(this, &look);
    let (store, count) = (parts(this).store, length(this));
    let name = counted::autorelease(string::make(PARAGRAPH));
    runtime::send(store, "beginEditing", &[]);
    let mut at = 0;
    while at < count {
        let mut run = Range { location: 0, length: 0 };
        let place = &mut run as *mut Range as usize;
        let paragraph = runtime::send(store, "attribute:atIndex:effectiveRange:", &[name, at, place]);
        let end = (run.location + run.length).clamp(at + 1, count);
        let paragraph = aligned(paragraph, alignment);
        runtime::send(store, "addAttribute:value:range:", &[name, paragraph, at, end - at]);
        at = end;
    }
    runtime::send(store, "endEditing", &[]);
}

/// How links look: in the view's tint unless the program says otherwise.
extern "C" fn link_look(this: Id, _: Sel) -> Id {
    match get_id(this, "linkTextAttributes") {
        0 => dictionary(&vec![(COLOR.into(), tint::tint_of(this))]),
        look => look,
    }
}

extern "C" fn set_link_look(this: Id, _: Sel, look: Id) {
    property_set_object(this, "linkTextAttributes", dictionary(&look_of(look)));
    changed_look(this);
}

/// Shows the same text again with links that look different.
pub(super) fn changed_look(view: Id) {
    super::settled::forget(parts(view).manager);
    view_showing::again(view);
}

// ----- Typed changes -----

/// Puts typed text in place of `units`, looking as the view's typing attributes say.
pub(crate) fn replace_typed(view: Id, units: Units<usize>, inserted: &str) {
    let store = parts(view).store;
    let look = typing_attributes(view, 0);
    let made = string::make(inserted);
    runtime::send(
        store,
        "replaceCharactersInRange:withAttributedString:",
        &[units.start, units.len(), attributed(made, look)],
    );
    counted::release(made);
    own_size_changed(view);
}

/// Hears that another part of the text is selected.
pub(crate) fn selection_changed(view: Id, selected: Units<usize>) {
    if selected.end <= length(view) {
        typing_follows(view, selected.start);
    }
    runtime::send(view, "setNeedsLayout", &[]);
    let delegate = runtime::send(view, "delegate", &[]);
    let name = "textViewDidChangeSelection:";
    if delegate != 0 && runtime::responds(delegate, name) {
        runtime::send(delegate, name, &[view]);
    }
}
