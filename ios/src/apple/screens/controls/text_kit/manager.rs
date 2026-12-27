//! `NSLayoutManager`: its text, containers and settings, and when its lines are laid out again.
//!
//! Used by `super::register`. Uses `super::settled`, `core_data::collections` and `shared`.
//!
//! Main parts, in order: `register`, the text store, the containers, and what makes it lay out again.

use super::settled::{forget, settled};
use crate::apple::core_data::collections;
use crate::apple::core_data::string::Range;
use crate::apple::shared::counted;
use crate::apple::shared::described::Kind::{Flag, Real, Weak};
use crate::apple::shared::described::{describe, Described, BARE};
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};

const CONTAINERS: &str = "textContainers";
/// The text view that shows a manager's text, if one does; not held.
pub(super) const VIEW: &str = "shownBy";

const CLASSES: &[Described] = &[Described {
    name: "NSLayoutManager",
    properties: &[
        ("delegate", Weak),
        ("showsInvisibleCharacters", Flag(false)),
        ("showsControlCharacters", Flag(false)),
        ("usesFontLeading", Flag(true)),
        ("allowsNonContiguousLayout", Flag(false)),
        ("hasNonContiguousLayout", Flag(false)),
        ("limitsLayoutForSuspiciousContents", Flag(false)),
        ("usesDefaultHyphenation", Flag(false)),
        ("hyphenationFactor", Real(0.0)),
    ],
    ..BARE
}];

pub(super) fn register() {
    describe(CLASSES);
    let ranged = invalidate_range as usize;
    methods(
        runtime::class_named("NSLayoutManager"),
        &[
            ("dealloc", dealloc as usize),
            ("textStorage", text_storage as usize),
            ("setTextStorage:", set_text_storage as usize),
            ("replaceTextStorage:", replace_text_storage as usize),
            ("textContainers", text_containers as usize),
            ("addTextContainer:", add_container as usize),
            ("insertTextContainer:atIndex:", insert_container as usize),
            ("removeTextContainerAtIndex:", remove_container as usize),
            ("textContainerChangedGeometry:", container_changed as usize),
            ("textContainerChangedTextView:", container_changed as usize),
            ("setUsesFontLeading:", set_uses_leading as usize),
            (
                "processEditingForTextStorage:edited:range:changeInLength:invalidatedRange:",
                process_editing as usize,
            ),
            ("invalidateLayoutForCharacterRange:actualCharacterRange:", ranged),
            (
                "invalidateLayoutForCharacterRange:isSoft:actualCharacterRange:",
                invalidate_soft as usize,
            ),
            (
                "invalidateGlyphsForCharacterRange:changeInLength:actualCharacterRange:",
                invalidate_glyphs as usize,
            ),
            ("invalidateDisplayForCharacterRange:", invalidate_display as usize),
            ("invalidateDisplayForGlyphRange:", invalidate_display as usize),
            ("ensureGlyphsForCharacterRange:", ensure_range as usize),
            ("ensureGlyphsForGlyphRange:", ensure_range as usize),
            ("ensureLayoutForCharacterRange:", ensure_range as usize),
            ("ensureLayoutForGlyphRange:", ensure_range as usize),
            ("ensureLayoutForTextContainer:", ensure_container as usize),
            ("ensureLayoutForBoundingRect:inTextContainer:", ensure_all as usize),
        ],
    );
}

extern "C" fn dealloc(this: Id, selector: Sel) {
    forget(this);
    for container in containers(this) {
        runtime::send(container, "setLayoutManager:", &[0]);
    }
    let parent = runtime::class_named("NSObject");
    let found = runtime::lock().lookup(parent, selector);
    if let Some(imp) = found {
        let dealloc: extern "C" fn(Id, Sel) = unsafe { std::mem::transmute(imp) };
        dealloc(this, selector);
    }
}

// ----- The text store -----

extern "C" fn text_storage(this: Id, _: Sel) -> Id {
    property_get(this, "textStorage").unwrap_or(0) as Id
}

/// The store holds its managers, so the manager does not hold the store.
extern "C" fn set_text_storage(this: Id, _: Sel, store: Id) {
    property_set(this, "textStorage", store as u64);
    layout_again(this);
}

extern "C" fn replace_text_storage(this: Id, selector: Sel, store: Id) {
    let old = text_storage(this, selector);
    if old == store {
        return;
    }
    let others: Vec<Id> = match old {
        0 => vec![this],
        old => collections::array_items(runtime::send(old, "layoutManagers", &[])),
    };
    for manager in others {
        counted::retain(manager);
        if old != 0 {
            runtime::send(old, "removeLayoutManager:", &[manager]);
        }
        match store {
            0 => set_text_storage(manager, selector, 0),
            store => drop(runtime::send(store, "addLayoutManager:", &[manager])),
        }
        counted::release(manager);
    }
}

// ----- Containers -----

fn containers(this: Id) -> Vec<Id> {
    collections::array_items(property_get(this, CONTAINERS).unwrap_or(0) as Id)
}

fn keep_containers(this: Id, list: &[Id]) {
    property_set_object(this, CONTAINERS, collections::array_from(list));
    layout_again(this);
}

extern "C" fn text_containers(this: Id, _: Sel) -> Id {
    collections::array_from(&containers(this))
}

extern "C" fn add_container(this: Id, selector: Sel, container: Id) {
    insert_container(this, selector, container, usize::MAX);
}

extern "C" fn insert_container(this: Id, _: Sel, container: Id, index: usize) {
    if container == 0 {
        return;
    }
    let mut list = containers(this);
    list.insert(index.min(list.len()), container);
    runtime::send(container, "setLayoutManager:", &[this]);
    keep_containers(this, &list);
}

extern "C-unwind" fn remove_container(this: Id, _: Sel, index: usize) {
    let mut list = containers(this);
    if index >= list.len() {
        let reason = format!(
            "removeTextContainerAtIndex: {index} is beyond the {} containers",
            list.len()
        );
        collections::raise_named("NSRangeException", reason);
        return;
    }
    let container = list.remove(index);
    runtime::send(container, "setLayoutManager:", &[0]);
    keep_containers(this, &list);
}

// ----- Laying out again -----

/// Forgets the lines, and tells the delegate and the view that shows them.
pub(super) fn layout_again(this: Id) {
    if forget(this) {
        let delegate = runtime::send(this, "delegate", &[]);
        let name = "layoutManagerDidInvalidateLayout:";
        if delegate != 0 && runtime::responds(delegate, name) {
            runtime::send(delegate, name, &[this]);
        }
    }
    show_again(this);
}

fn show_again(this: Id) {
    if let Some(view) = property_get(this, VIEW).filter(|&view| view != 0) {
        runtime::send(view as Id, "_textLayoutChanged", &[]);
    }
}

extern "C" fn container_changed(this: Id, _: Sel, _container: Id) {
    layout_again(this);
}

extern "C" fn set_uses_leading(this: Id, _: Sel, uses: bool) {
    property_set(this, "usesFontLeading", u64::from(uses));
    layout_again(this);
}

extern "C" fn process_editing(
    this: Id,
    _: Sel,
    _store: Id,
    _edited: usize,
    _range: Range,
    _change: isize,
    _invalidated: Range,
) {
    layout_again(this);
}

fn tell_range(range: Range, actual: *mut Range) {
    if !actual.is_null() {
        unsafe { *actual = range };
    }
}

extern "C" fn invalidate_range(this: Id, _: Sel, range: Range, actual: *mut Range) {
    tell_range(range, actual);
    layout_again(this);
}

extern "C" fn invalidate_soft(this: Id, _: Sel, range: Range, _soft: bool, actual: *mut Range) {
    tell_range(range, actual);
    layout_again(this);
}

extern "C" fn invalidate_glyphs(this: Id, _: Sel, range: Range, _change: isize, actual: *mut Range) {
    tell_range(range, actual);
    layout_again(this);
}

extern "C" fn invalidate_display(this: Id, _: Sel, _range: Range) {
    show_again(this);
}

extern "C" fn ensure_range(this: Id, _: Sel, _range: Range) {
    settled(this);
}

extern "C" fn ensure_container(this: Id, _: Sel, _container: Id) {
    settled(this);
}

extern "C" fn ensure_all(this: Id, _: Sel, _bounds: crate::apple::graphics::geometry::Rect, _container: Id) {
    settled(this);
}
