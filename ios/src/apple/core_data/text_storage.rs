//! `NSTextStorage`: a mutable attributed string that reports each edit.
//!
//! Used by `super::attributed::register`. Uses `super::{attributed, attributed_runs, collections,
//! foundation, string}`, `shared`, `loader`, and `apple_objects::runtime`.
//!
//! Main parts, in order: constants, `register`, calling the object's own primitives, the editing
//! cycle, the other edits made out of the primitives, reading, and the properties.
//!
//! As on iOS, every edit goes through `replaceCharactersInRange:withString:` and
//! `setAttributes:range:`, so a game's subclass that keeps its own text only overrides those and
//! the two reading primitives. Its layout managers are told of edits.

use crate::apple::core_data::attributed_runs::{
    dictionary_from_pairs, pairs_from_dictionary, raise_range_exception, save_units_and_runs, set_pair, AttributeSet,
};
use crate::apple::core_data::string::{self, Range};
use crate::apple::core_data::{collections, foundation};
use crate::apple::shared::counted;
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::{define_property, property_get, property_set, property_set_new};
use crate::apple_objects::runtime::{self, lock, Id, Sel};
use crate::loader::symbols::{leak, Registry};

/// `NSTextStorageEditActions`.
const EDITED_ATTRIBUTES: usize = 1 << 0;
const EDITED_CHARACTERS: usize = 1 << 1;
/// `NSNotFound`.
const NOT_FOUND: usize = isize::MAX as usize;
const WILL_PROCESS: &str = "NSTextStorageWillProcessEditingNotification";
const DID_PROCESS: &str = "NSTextStorageDidProcessEditingNotification";

/// Registers `NSTextStorage` and its notification names.
pub(super) fn register(registry: &mut Registry) {
    for name in [WILL_PROCESS, DID_PROCESS] {
        registry.data(name, leak(string::make(name)) as *const Id as usize);
    }
    let class = define_class("NSTextStorage", "NSMutableAttributedString", 8);
    methods(
        class,
        &[
            ("replaceCharactersInRange:withString:", replace_characters as usize),
            ("setAttributes:range:", set_attributes as usize),
            ("addAttribute:value:range:", add_attribute as usize),
            ("addAttributes:range:", add_attributes as usize),
            ("removeAttribute:range:", remove_attribute as usize),
            ("appendAttributedString:", append as usize),
            ("insertAttributedString:atIndex:", insert as usize),
            ("deleteCharactersInRange:", delete as usize),
            (
                "replaceCharactersInRange:withAttributedString:",
                replace_attributed as usize,
            ),
            ("setAttributedString:", set_attributed as usize),
            ("beginEditing", begin_editing as usize),
            ("endEditing", end_editing as usize),
            ("edited:range:changeInLength:", edited as usize),
            ("processEditing", process_editing as usize),
            ("editedMask", edited_mask as usize),
            ("editedRange", edited_range as usize),
            ("changeInLength", change_in_length as usize),
            ("delegate", delegate as usize),
            ("setDelegate:", set_delegate as usize),
            ("layoutManagers", layout_managers as usize),
            ("addLayoutManager:", add_layout_manager as usize),
            ("removeLayoutManager:", remove_layout_manager as usize),
            ("length", length as usize),
            ("dealloc", dealloc as usize),
        ],
    );
    register_reading(class);
}

/// Managers that outlive the store no longer look for its text.
extern "C" fn dealloc(this: Id, _: Sel) {
    for manager in collections::array_items(property_get(this, "layoutManagers").unwrap_or(0) as Id) {
        if runtime::responds(manager, "setTextStorage:") {
            runtime::send(manager, "setTextStorage:", &[0]);
        }
    }
    if let Some((implementation, selector)) = base_method("dealloc") {
        let function: extern "C" fn(Id, Sel) = unsafe { std::mem::transmute(implementation) };
        function(this, selector);
    }
}

// ----- The object's own primitives (which a subclass may replace) -----

fn text_of(this: Id) -> Id {
    runtime::send(this, "string", &[])
}

fn units_of(this: Id) -> usize {
    match text_of(this) {
        0 => 0,
        text => string::units_len(text),
    }
}

/// `[this attributesAtIndex:index effectiveRange:]`.
fn attributes_at(this: Id, index: usize) -> (Id, Range) {
    let mut range = Range { location: 0, length: 0 };
    let dictionary = runtime::send(
        this,
        "attributesAtIndex:effectiveRange:",
        &[index, &mut range as *mut Range as usize],
    );
    (dictionary, range)
}

fn replace(this: Id, range: Range, with: Id) {
    runtime::send(
        this,
        "replaceCharactersInRange:withString:",
        &[range.location, range.length, with],
    );
}

fn set_on(this: Id, attributes: Id, range: Range) {
    runtime::send(
        this,
        "setAttributes:range:",
        &[attributes, range.location, range.length],
    );
}

/// The method `NSMutableAttributedString` itself has for `name`.
fn base_method(name: &str) -> Option<(usize, Sel)> {
    let selector = runtime::sel(name);
    let class = runtime::class_named("NSMutableAttributedString");
    let found = lock().lookup(class, selector);
    found.map(|implementation| (implementation, selector))
}

fn validated_range(this: Id, method: &str, range: Range) -> Option<Range> {
    let total = units_of(this);
    if range.location.checked_add(range.length).is_none_or(|end| end > total) {
        raise_range_exception(method, range, total);
        return None;
    }
    Some(range)
}

extern "C" fn replace_characters(this: Id, _: Sel, range: Range, with: Id) {
    let name = "replaceCharactersInRange:withString:";
    let Some((implementation, selector)) = base_method(name) else {
        return;
    };
    let Some(checked) = validated_range(this, "NSTextStorage replaceCharactersInRange:withString:", range) else {
        return;
    };
    let added = string::units_len(with);
    let function: extern "C" fn(Id, Sel, Range, Id) = unsafe { std::mem::transmute(implementation) };
    function(this, selector, checked, with);
    record(
        this,
        EDITED_CHARACTERS,
        checked,
        added as isize - checked.length as isize,
    );
}

extern "C" fn set_attributes(this: Id, _: Sel, attributes: Id, range: Range) {
    let Some((implementation, selector)) = base_method("setAttributes:range:") else {
        return;
    };
    let Some(checked) = validated_range(this, "NSTextStorage setAttributes:range:", range) else {
        return;
    };
    let function: extern "C" fn(Id, Sel, Id, Range) = unsafe { std::mem::transmute(implementation) };
    function(this, selector, attributes, checked);
    record(this, EDITED_ATTRIBUTES, checked, 0);
}

fn record(this: Id, mask: usize, range: Range, delta: isize) {
    runtime::send(
        this,
        "edited:range:changeInLength:",
        &[mask, range.location, range.length, delta as usize],
    );
}

// ----- The editing cycle -----

fn number(this: Id, key: &'static str) -> usize {
    property_get(this, key).unwrap_or(0) as usize
}

extern "C" fn begin_editing(this: Id, _: Sel) {
    property_set(this, "editDepth", number(this, "editDepth") as u64 + 1);
}

extern "C" fn end_editing(this: Id, _: Sel) {
    let depth = number(this, "editDepth").saturating_sub(1);
    property_set(this, "editDepth", depth as u64);
    if depth == 0 {
        finish(this);
    }
}

/// Processes what has been edited, unless that is already happening.
fn finish(this: Id) {
    if number(this, "editMask") == 0 || number(this, "processing") != 0 {
        return;
    }
    property_set(this, "processing", 1);
    runtime::send(this, "processEditing", &[]);
    for key in ["processing", "editMask", "editLocation", "editLength", "editDelta"] {
        property_set(this, key, 0);
    }
}

/// Adds one edit (`range` as it was before the edit) to the changes not yet processed.
extern "C" fn edited(this: Id, _: Sel, mask: usize, range: Range, delta: isize) {
    let after = range.length.saturating_add_signed(delta);
    let (mut start, mut end) = (range.location, range.location.saturating_add(after));
    if number(this, "editMask") != 0 {
        let previous_start = number(this, "editLocation");
        let mut previous_end = previous_start + number(this, "editLength");
        // What lay after the replaced text moves with it.
        if previous_end >= range.location + range.length {
            previous_end = previous_end.saturating_add_signed(delta);
        }
        start = start.min(previous_start);
        end = end.max(previous_end);
    }
    let total = number(this, "editDelta") as isize + delta;
    property_set(this, "editMask", (number(this, "editMask") | mask) as u64);
    property_set(this, "editLocation", start as u64);
    property_set(this, "editLength", (end - start) as u64);
    property_set(this, "editDelta", total as u64);
    if number(this, "editDepth") == 0 {
        finish(this);
    }
}

extern "C" fn process_editing(this: Id, _: Sel) {
    foundation::post(WILL_PROCESS, this, 0);
    tell_delegate(this, "textStorage:willProcessEditing:range:changeInLength:");
    foundation::post(DID_PROCESS, this, 0);
    tell_delegate(this, "textStorage:didProcessEditing:range:changeInLength:");
    for manager in collections::array_items(property_get(this, "layoutManagers").unwrap_or(0) as Id) {
        let name = "processEditingForTextStorage:edited:range:changeInLength:invalidatedRange:";
        let selector = runtime::sel(name);
        if let Some(implementation) = runtime::imp_for(manager, selector) {
            let function: extern "C" fn(Id, Sel, Id, usize, Range, isize, Range) =
                unsafe { std::mem::transmute(implementation) };
            let range = edited_range(this, selector);
            let mask = edited_mask(this, selector);
            function(
                manager,
                selector,
                this,
                mask,
                range,
                change_in_length(this, selector),
                range,
            );
        }
    }
}

fn tell_delegate(this: Id, name: &str) {
    let receiver = delegate(this, runtime::sel("delegate"));
    if receiver == 0 || !runtime::responds(receiver, name) {
        return;
    }
    let selector = runtime::sel(name);
    if let Some(implementation) = runtime::imp_to_tell(receiver, selector) {
        let function: extern "C" fn(Id, Sel, Id, usize, Range, isize) = unsafe { std::mem::transmute(implementation) };
        let range = edited_range(this, selector);
        let mask = edited_mask(this, selector);
        function(receiver, selector, this, mask, range, change_in_length(this, selector));
    }
}

extern "C" fn edited_mask(this: Id, _: Sel) -> usize {
    number(this, "editMask")
}

extern "C" fn edited_range(this: Id, _: Sel) -> Range {
    if number(this, "editMask") == 0 {
        return Range {
            location: NOT_FOUND,
            length: 0,
        };
    }
    Range {
        location: number(this, "editLocation"),
        length: number(this, "editLength"),
    }
}

extern "C" fn change_in_length(this: Id, _: Sel) -> isize {
    number(this, "editDelta") as isize
}

// ----- The other edits, made out of the primitives -----

/// Runs `edit` between `beginEditing` and `endEditing`.
fn grouped(this: Id, edit: impl FnOnce()) {
    runtime::send(this, "beginEditing", &[]);
    edit();
    runtime::send(this, "endEditing", &[]);
}

/// Changes the attributes of each run inside `range`.
fn change_attributes(this: Id, method: &str, range: Range, mut change: impl FnMut(&mut Vec<(String, Id)>)) {
    let Some(checked) = validated_range(this, method, range) else {
        return;
    };
    let end = checked.location + checked.length;
    grouped(this, || {
        let mut at = checked.location;
        while at < end {
            let (dictionary, run) = attributes_at(this, at);
            let next = (run.location + run.length).clamp(at + 1, end);
            let mut pairs = pairs_from_dictionary(dictionary);
            change(&mut pairs);
            let updated = dictionary_from_pairs(&pairs);
            set_on(
                this,
                updated,
                Range {
                    location: at,
                    length: next - at,
                },
            );
            counted::release(updated);
            at = next;
        }
    });
}

fn is_plain_text_storage(this: Id) -> bool {
    unsafe { *(this as *const usize) == runtime::class_named("NSTextStorage") }
}

extern "C" fn add_attribute(this: Id, _: Sel, name: Id, value: Id, range: Range) {
    if name == 0 || value == 0 {
        return;
    }
    if is_plain_text_storage(this) {
        let Some(checked) = validated_range(this, "NSTextStorage addAttribute:value:range:", range) else {
            return;
        };
        if let Some((implementation, selector)) = base_method("addAttribute:value:range:") {
            grouped(this, || {
                let function: extern "C" fn(Id, Sel, Id, Id, Range) = unsafe { std::mem::transmute(implementation) };
                function(this, selector, name, value, checked);
                record(this, EDITED_ATTRIBUTES, checked, 0);
            });
            return;
        }
    }
    let key = string::get(name);
    change_attributes(this, "NSTextStorage addAttribute:value:range:", range, |pairs| {
        set_pair(pairs, key.clone(), value)
    });
}

extern "C" fn add_attributes(this: Id, _: Sel, attributes: Id, range: Range) {
    let added = pairs_from_dictionary(attributes);
    if added.is_empty() {
        return;
    }
    if is_plain_text_storage(this) {
        let Some(checked) = validated_range(this, "NSTextStorage addAttributes:range:", range) else {
            return;
        };
        if let Some((implementation, selector)) = base_method("addAttributes:range:") {
            grouped(this, || {
                let function: extern "C" fn(Id, Sel, Id, Range) = unsafe { std::mem::transmute(implementation) };
                function(this, selector, attributes, checked);
                record(this, EDITED_ATTRIBUTES, checked, 0);
            });
            return;
        }
    }
    change_attributes(this, "NSTextStorage addAttributes:range:", range, |pairs| {
        for (key, value) in &added {
            set_pair(pairs, key.clone(), *value);
        }
    });
}

extern "C" fn remove_attribute(this: Id, _: Sel, name: Id, range: Range) {
    if name == 0 {
        return;
    }
    if is_plain_text_storage(this) {
        let Some(checked) = validated_range(this, "NSTextStorage removeAttribute:range:", range) else {
            return;
        };
        if let Some((implementation, selector)) = base_method("removeAttribute:range:") {
            grouped(this, || {
                let function: extern "C" fn(Id, Sel, Id, Range) = unsafe { std::mem::transmute(implementation) };
                function(this, selector, name, checked);
                record(this, EDITED_ATTRIBUTES, checked, 0);
            });
            return;
        }
    }
    let key = string::get(name);
    change_attributes(this, "NSTextStorage removeAttribute:range:", range, |pairs| {
        pairs.retain(|(existing, _)| existing != &key)
    });
}

/// Puts the attributed string `other` where `range` was.
extern "C" fn replace_attributed(this: Id, _: Sel, range: Range, other: Id) {
    let Some(checked) = validated_range(
        this,
        "NSTextStorage replaceCharactersInRange:withAttributedString:",
        range,
    ) else {
        return;
    };
    let plain = match other {
        0 => string::hand_out(""),
        other => text_of(other),
    };
    let added = units_of(other);
    grouped(this, || {
        let start = checked.location;
        replace(this, checked, plain);
        let mut at = 0;
        while at < added {
            let (dictionary, run) = attributes_at(other, at);
            let next = (run.location + run.length).clamp(at + 1, added);
            set_on(
                this,
                dictionary,
                Range {
                    location: start + at,
                    length: next - at,
                },
            );
            at = next;
        }
    });
}

extern "C" fn append(this: Id, selector: Sel, other: Id) {
    if other != 0 {
        let end = units_of(this);
        replace_attributed(
            this,
            selector,
            Range {
                location: end,
                length: 0,
            },
            other,
        );
    }
}

extern "C" fn insert(this: Id, selector: Sel, other: Id, index: usize) {
    if other != 0 {
        let at = Range {
            location: index,
            length: 0,
        };
        replace_attributed(this, selector, at, other);
    }
}

extern "C" fn delete(this: Id, _: Sel, range: Range) {
    replace(this, range, string::hand_out(""));
}

extern "C" fn set_attributed(this: Id, selector: Sel, other: Id) {
    let all = Range {
        location: 0,
        length: units_of(this),
    };
    replace_attributed(this, selector, all, other);
}

// ----- Reading -----

extern "C" fn length(this: Id, _: Sel) -> usize {
    units_of(this)
}

/// Copies a subclass's text into our own store, so the inherited reading methods see it.
fn mirror(this: Id) {
    let class = lock().class_of(this);
    if class == runtime::class_named("NSTextStorage") {
        return;
    }
    let total = units_of(this);
    let mut runs = Vec::new();
    let mut at = 0;
    while at < total {
        let (dictionary, run) = attributes_at(this, at);
        let next = (run.location + run.length).clamp(at + 1, total);
        runs.push((next - at, AttributeSet::from_dictionary(dictionary)));
        at = next;
    }
    let units = match text_of(this) {
        0 => Vec::new(),
        text => string::units(text),
    };
    save_units_and_runs(this, units, runs);
}

macro_rules! mirrored {
    ($name:ident, $selector:literal, ($($argument:ident: $kind:ty),*), $answer:ty) => {
        extern "C" fn $name(this: Id, _: Sel, $($argument: $kind),*) -> $answer {
            mirror(this);
            match base_method($selector) {
                Some((implementation, selector)) => {
                    let function: extern "C" fn(Id, Sel, $($kind),*) -> $answer =
                        unsafe { std::mem::transmute(implementation) };
                    function(this, selector, $($argument),*)
                }
                None => Default::default(),
            }
        }
    };
}
mirrored!(substring, "attributedSubstringFromRange:", (range: Range), usize);
mirrored!(attribute_at, "attribute:atIndex:effectiveRange:", (name: Id, index: usize, range: *mut Range), usize);
mirrored!(
    enumerate_attributes,
    "enumerateAttributesInRange:options:usingBlock:",
    (range: Range, options: usize, block: usize),
    ()
);
mirrored!(
    enumerate_attribute,
    "enumerateAttribute:inRange:options:usingBlock:",
    (name: Id, range: Range, options: usize, block: usize),
    ()
);

fn register_reading(class: runtime::Class) {
    methods(
        class,
        &[
            ("attributedSubstringFromRange:", substring as usize),
            ("attribute:atIndex:effectiveRange:", attribute_at as usize),
            (
                "enumerateAttributesInRange:options:usingBlock:",
                enumerate_attributes as usize,
            ),
            (
                "enumerateAttribute:inRange:options:usingBlock:",
                enumerate_attribute as usize,
            ),
        ],
    );
}

// ----- Properties -----

define_property!(delegate, set_delegate, "delegate", assign, 0);

extern "C" fn layout_managers(this: Id, _: Sel) -> Id {
    let kept = property_get(this, "layoutManagers").unwrap_or(0) as Id;
    collections::array_from(&collections::array_items(kept))
}

fn keep_managers(this: Id, managers: &[Id]) {
    property_set_new(this, "layoutManagers", collections::array_from(managers));
}

extern "C" fn add_layout_manager(this: Id, _: Sel, manager: Id) {
    if manager == 0 {
        return;
    }
    let mut managers = collections::array_items(property_get(this, "layoutManagers").unwrap_or(0) as Id);
    managers.push(manager);
    keep_managers(this, &managers);
    if runtime::responds(manager, "setTextStorage:") {
        runtime::send(manager, "setTextStorage:", &[this]);
    }
}

extern "C" fn remove_layout_manager(this: Id, _: Sel, manager: Id) {
    let mut managers = collections::array_items(property_get(this, "layoutManagers").unwrap_or(0) as Id);
    managers.retain(|&other| other != manager);
    if manager != 0 && runtime::responds(manager, "setTextStorage:") {
        runtime::send(manager, "setTextStorage:", &[0]);
    }
    keep_managers(this, &managers);
}
