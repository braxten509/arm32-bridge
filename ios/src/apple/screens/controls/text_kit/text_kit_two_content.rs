//! TextKit 2 `NSTextContentManager` and `NSTextContentStorage`.
//!
//! Used by `super::register` and `super::text_kit_two_layout`. Manages text layout manager
//! registration, editing transactions, paragraph decomposition, and attributed-string backing
//! storage for TextKit 2 documents.
//!
//! Uses `super::text_kit_two_ranges`, `crate::apple::core_data::{collections, string}`,
//! `crate::apple::shared::{counted, object, properties}`, `crate::apple_objects::runtime`, and
//! `crate::apple_system::mach`.
//!
//! Main parts, in order: `register`, `NSTextContentManager` methods, paragraph builder, and
//! `NSTextContentStorage` methods.

use super::text_kit_two_ranges::{
    element_range, element_set_manager, element_set_range, range_end_location, range_location,
};
pub(super) use super::text_kit_two_ranges::{location_offset, make_location, make_text_range, text_range_offsets};
use crate::apple::core_data::collections;
use crate::apple::core_data::string::{self, Range};
use crate::apple::shared::counted;
use crate::apple::shared::object::{define_class, methods, register_empty_protocol};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};
use crate::apple_system::mach::{call_block, BlockHeader};

const INSTANCE_SIZE: usize = 8;

/// Registers `NSTextContentManager` and `NSTextContentStorage`.
pub(super) fn register() {
    let manager = define_class("NSTextContentManager", "NSObject", INSTANCE_SIZE);
    let provider_protocol = register_empty_protocol("NSTextElementProvider");
    runtime::add_protocols(manager, &[provider_protocol]);
    methods(
        manager,
        &[
            ("init", content_manager_init as usize),
            ("delegate", content_manager_delegate as usize),
            ("setDelegate:", content_manager_set_delegate as usize),
            ("textLayoutManagers", content_manager_layout_managers as usize),
            ("addTextLayoutManager:", content_manager_add_layout as usize),
            ("removeTextLayoutManager:", content_manager_remove_layout as usize),
            ("primaryTextLayoutManager", content_manager_primary_layout as usize),
            (
                "setPrimaryTextLayoutManager:",
                content_manager_set_primary_layout as usize,
            ),
            ("synchronizeTextLayoutManagers:", content_manager_synchronize as usize),
            ("textElementsForRange:", content_manager_elements_for_range as usize),
            ("hasEditingTransaction", content_manager_has_transaction as usize),
            (
                "performEditingTransactionUsingBlock:",
                content_manager_perform_transaction as usize,
            ),
            (
                "recordEditActionInRange:newTextRange:",
                content_manager_record_edit as usize,
            ),
            (
                "automaticallySynchronizesTextLayoutManagers",
                content_manager_auto_sync_managers as usize,
            ),
            (
                "setAutomaticallySynchronizesTextLayoutManagers:",
                content_manager_set_auto_sync_managers as usize,
            ),
            (
                "automaticallySynchronizesToBackingStore",
                content_manager_auto_sync_store as usize,
            ),
            (
                "setAutomaticallySynchronizesToBackingStore:",
                content_manager_set_auto_sync_store as usize,
            ),
            ("documentRange", content_storage_document_range as usize),
            (
                "enumerateTextElementsFromLocation:options:usingBlock:",
                content_storage_enumerate as usize,
            ),
            ("locationFromLocation:withOffset:", storage_location_offset as usize),
            ("offsetFromLocation:toLocation:", storage_offset_between as usize),
        ],
    );

    let storage = define_class("NSTextContentStorage", "NSTextContentManager", INSTANCE_SIZE);
    methods(
        storage,
        &[
            ("attributedString", storage_attributed_string as usize),
            ("setAttributedString:", storage_set_attributed_string as usize),
            ("textStorage", storage_text_storage as usize),
            ("setTextStorage:", storage_set_text_storage as usize),
            (
                "attributedStringForTextElement:",
                storage_attributed_for_element as usize,
            ),
            (
                "textElementForAttributedString:",
                storage_element_for_attributed as usize,
            ),
            ("locationFromLocation:withOffset:", storage_location_offset as usize),
            ("offsetFromLocation:toLocation:", storage_offset_between as usize),
            (
                "adjustedRangeFromRange:forEditingTextSelection:",
                storage_adjusted_range as usize,
            ),
        ],
    );
}

extern "C" fn content_manager_init(this: Id, _: Sel) -> Id {
    property_set(this, "tk2AutoSyncLM", 1);
    property_set(this, "tk2AutoSyncStore", 1);
    let array = collections::array_from(&[]);
    let mutable = runtime::send(array, "mutableCopy", &[]);
    property_set_object(this, "tk2LayoutManagers", mutable);
    counted::release(mutable);
    this
}

extern "C" fn content_manager_delegate(this: Id, _: Sel) -> Id {
    property_get(this, "tk2CMDelegate").unwrap_or(0) as Id
}

extern "C" fn content_manager_set_delegate(this: Id, _: Sel, delegate: Id) {
    property_set(this, "tk2CMDelegate", delegate as u64);
}

fn ensure_layout_managers_array(this: Id) -> Id {
    let stored = property_get(this, "tk2LayoutManagers").unwrap_or(0) as Id;
    if stored != 0 {
        return stored;
    }
    let mutable = runtime::send(collections::array_from(&[]), "mutableCopy", &[]);
    property_set_object(this, "tk2LayoutManagers", mutable);
    counted::release(mutable);
    property_get(this, "tk2LayoutManagers").unwrap_or(0) as Id
}

extern "C" fn content_manager_layout_managers(this: Id, _: Sel) -> Id {
    runtime::send(ensure_layout_managers_array(this), "copy", &[])
}

extern "C" fn content_manager_add_layout(this: Id, _: Sel, manager: Id) {
    if manager == 0 {
        return;
    }
    let list = ensure_layout_managers_array(this);
    if runtime::send(list, "containsObject:", &[manager]) & 0xFF == 0 {
        runtime::send(list, "addObject:", &[manager]);
    }
    property_set(manager, "tk2ContentManager", this as u64);
}

extern "C" fn content_manager_remove_layout(this: Id, _: Sel, manager: Id) {
    let list = ensure_layout_managers_array(this);
    runtime::send(list, "removeObject:", &[manager]);
    if content_manager_primary_layout(this, 0) == manager {
        property_set(this, "tk2PrimaryLM", 0);
    }
}

extern "C" fn content_manager_primary_layout(this: Id, _: Sel) -> Id {
    property_get(this, "tk2PrimaryLM").unwrap_or(0) as Id
}

extern "C" fn content_manager_set_primary_layout(this: Id, _: Sel, manager: Id) {
    property_set(this, "tk2PrimaryLM", manager as u64);
}

extern "C" fn content_manager_synchronize(_this: Id, _: Sel, completion: usize) {
    if completion != 0 {
        let invoke: extern "C" fn(usize, Id) =
            unsafe { std::mem::transmute((*(completion as *const BlockHeader)).invoke) };
        invoke(completion, 0);
    }
}

extern "C" fn content_manager_has_transaction(this: Id, _: Sel) -> bool {
    property_get(this, "tk2EditingTx").unwrap_or(0) > 0
}

extern "C" fn content_manager_perform_transaction(this: Id, _: Sel, block: usize) {
    let depth = property_get(this, "tk2EditingTx").unwrap_or(0);
    property_set(this, "tk2EditingTx", depth + 1);
    if block != 0 {
        unsafe { call_block(block) };
    }
    property_set(this, "tk2EditingTx", depth);
}

extern "C" fn content_manager_record_edit(_this: Id, _: Sel, _original: Id, _replacement: Id) {}

extern "C" fn content_manager_auto_sync_managers(this: Id, _: Sel) -> bool {
    property_get(this, "tk2AutoSyncLM").unwrap_or(1) != 0
}

extern "C" fn content_manager_set_auto_sync_managers(this: Id, _: Sel, enabled: bool) {
    property_set(this, "tk2AutoSyncLM", u64::from(enabled));
}

extern "C" fn content_manager_auto_sync_store(this: Id, _: Sel) -> bool {
    property_get(this, "tk2AutoSyncStore").unwrap_or(1) != 0
}

extern "C" fn content_manager_set_auto_sync_store(this: Id, _: Sel, enabled: bool) {
    property_set(this, "tk2AutoSyncStore", u64::from(enabled));
}

pub(super) fn storage_backing_attributed(storage: Id) -> Id {
    let store = property_get(storage, "tk2TextStorage").unwrap_or(0) as Id;
    if store != 0 {
        return store;
    }
    property_get(storage, "tk2AttributedString").unwrap_or(0) as Id
}

fn build_paragraphs(storage: Id) -> Vec<Id> {
    let attributed = storage_backing_attributed(storage);
    if attributed == 0 {
        return Vec::new();
    }
    let text_id = runtime::send(attributed, "string", &[]);
    let units: Vec<u16> = string::get(text_id).encode_utf16().collect();
    if units.is_empty() {
        return Vec::new();
    }
    let mut elements = Vec::new();
    let mut start = 0usize;
    while start < units.len() {
        let mut end = start;
        while end < units.len() && units[end] != b'\n' as u16 {
            end += 1;
        }
        if end < units.len() && units[end] == b'\n' as u16 {
            end += 1;
        }
        let slice_range = Range {
            location: start,
            length: end - start,
        };
        let sub_selector = runtime::sel("attributedSubstringFromRange:");
        let slice_attributed = match runtime::imp_for(attributed, sub_selector) {
            Some(implementation) => {
                let method: extern "C" fn(Id, Sel, Range) -> Id = unsafe { std::mem::transmute(implementation) };
                method(attributed, sub_selector, slice_range)
            }
            None => attributed,
        };
        let paragraph = runtime::send(
            runtime::alloc_instance(runtime::class_named("NSTextParagraph")),
            "initWithAttributedString:",
            &[slice_attributed],
        );
        element_set_manager(paragraph, 0, storage);
        element_set_range(paragraph, 0, make_text_range(start, end));
        elements.push(counted::autorelease(paragraph));
        start = end;
    }
    elements
}

extern "C" fn content_storage_document_range(this: Id, _: Sel) -> Id {
    let attributed = storage_backing_attributed(this);
    let length = if attributed == 0 {
        0
    } else {
        runtime::send(attributed, "length", &[])
    };
    make_text_range(0, length)
}

extern "C" fn content_manager_elements_for_range(this: Id, _: Sel, range: Id) -> Id {
    let (wanted_start, wanted_end) = text_range_offsets(range);
    let matching: Vec<Id> = build_paragraphs(this)
        .into_iter()
        .filter(|&element| {
            let (start, end) = text_range_offsets(element_range(element, 0));
            end >= wanted_start && start <= wanted_end
        })
        .collect();
    collections::array_from(&matching)
}

extern "C" fn content_storage_enumerate(this: Id, _: Sel, location: Id, options: usize, block: usize) -> Id {
    if block == 0 {
        return 0;
    }
    let reverse = options & 1 != 0;
    let start_offset = location_offset(location);
    let elements = build_paragraphs(this);
    let invoke: extern "C" fn(usize, Id) -> bool =
        unsafe { std::mem::transmute((*(block as *const BlockHeader)).invoke) };
    let mut last_location = location;
    if reverse {
        for element in elements.into_iter().rev() {
            let (start, _) = text_range_offsets(element_range(element, 0));
            if location != 0 && start > start_offset {
                continue;
            }
            last_location = range_location(element_range(element, 0), 0);
            if !invoke(block, element) {
                break;
            }
        }
    } else {
        for element in elements {
            let (_, end) = text_range_offsets(element_range(element, 0));
            if location != 0 && end < start_offset {
                continue;
            }
            last_location = range_end_location(element_range(element, 0), 0);
            if !invoke(block, element) {
                break;
            }
        }
    }
    last_location
}

extern "C" fn storage_attributed_string(this: Id, _: Sel) -> Id {
    storage_backing_attributed(this)
}

extern "C" fn storage_set_attributed_string(this: Id, _: Sel, attributed: Id) {
    let copied = if attributed == 0 {
        0
    } else {
        runtime::send(attributed, "copy", &[])
    };
    property_set_object(this, "tk2AttributedString", copied);
    if copied != 0 {
        counted::release(copied);
    }
}

extern "C" fn storage_text_storage(this: Id, _: Sel) -> Id {
    property_get(this, "tk2TextStorage").unwrap_or(0) as Id
}

extern "C" fn storage_set_text_storage(this: Id, _: Sel, store: Id) {
    property_set_object(this, "tk2TextStorage", store);
}

extern "C" fn storage_attributed_for_element(_this: Id, _: Sel, element: Id) -> Id {
    if element != 0 && runtime::responds(element, "attributedString") {
        runtime::send(element, "attributedString", &[])
    } else {
        0
    }
}

extern "C" fn storage_element_for_attributed(this: Id, _: Sel, attributed: Id) -> Id {
    let paragraph = runtime::send(
        runtime::alloc_instance(runtime::class_named("NSTextParagraph")),
        "initWithAttributedString:",
        &[attributed],
    );
    element_set_manager(paragraph, 0, this);
    counted::autorelease(paragraph)
}

extern "C" fn storage_location_offset(this: Id, _: Sel, location: Id, delta: isize) -> Id {
    let base = location_offset(location) as isize;
    let total = runtime::send(storage_backing_attributed(this), "length", &[]) as isize;
    let next = base + delta;
    if next < 0 || next > total {
        return 0;
    }
    make_location(next as usize)
}

extern "C" fn storage_offset_between(_this: Id, _: Sel, from: Id, to: Id) -> isize {
    location_offset(to) as isize - location_offset(from) as isize
}

extern "C" fn storage_adjusted_range(_this: Id, _: Sel, range: Id, _for_editing: bool) -> Id {
    range
}
