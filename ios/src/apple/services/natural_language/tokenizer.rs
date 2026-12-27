//! `NLTokenizer` Objective-C class implementation for UTF-16 word, sentence, paragraph, and document spans.
//!
//! Used by `super::register` and Swift's `NaturalLanguage` range overlay. Uses `super::engine`,
//! `crate::apple::core_data::{collections, string}`, `crate::apple::shared::{counted, object,
//! properties, type_ids}`, and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: `register`, initialization and properties, and range/enumeration methods.

use super::engine::{tokenize_visible, visible_token_range_at, visible_token_range_for, UNIT_WORD};
use super::{block_invoke_pointer, TextRange};
use crate::apple::core_data::{collections, string};
use crate::apple::shared::counted;
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple::shared::type_ids;
use crate::apple_objects::runtime::{self, Id, Sel};

/// Registers `NLTokenizer` and its Objective-C selectors.
pub(super) fn register() {
    let class = define_class("NLTokenizer", "NSObject", 8);
    methods(
        class,
        &[
            ("initWithUnit:", init_with_unit as usize),
            ("unit", unit as usize),
            ("string", get_string as usize),
            ("setString:", set_string as usize),
            ("setLanguage:", set_language as usize),
            ("tokenRangeAtIndex:", token_range_at_index as usize),
            ("tokenRangeForRange:", token_range_for_range as usize),
            ("tokensForRange:", tokens_for_range as usize),
            ("enumerateTokensInRange:usingBlock:", enumerate_tokens as usize),
        ],
    );
    type_ids::bind_counted_class(class);
}

fn current_text(this: Id) -> Option<String> {
    let text_object = property_get(this, "nlString").unwrap_or(0) as Id;
    if text_object == 0 {
        None
    } else {
        Some(string::get(text_object))
    }
}

fn current_unit(this: Id) -> isize {
    property_get(this, "nlUnit").unwrap_or(UNIT_WORD as u64) as isize
}

extern "C" fn init_with_unit(this: Id, _: Sel, token_unit: isize) -> Id {
    property_set(this, "nlUnit", token_unit as u64);
    this
}

extern "C" fn unit(this: Id, _: Sel) -> isize {
    current_unit(this)
}

extern "C" fn get_string(this: Id, _: Sel) -> Id {
    property_get(this, "nlString").unwrap_or(0) as Id
}

extern "C" fn set_string(this: Id, _: Sel, value: Id) {
    property_set_object(this, "nlString", value);
}

extern "C" fn set_language(this: Id, _: Sel, language: Id) {
    property_set_object(this, "nlLanguage", language);
}

extern "C" fn token_range_at_index(this: Id, _: Sel, index: usize) -> TextRange {
    let Some(text) = current_text(this) else {
        return TextRange::not_found();
    };
    visible_token_range_at(&text, current_unit(this), index)
}

extern "C" fn token_range_for_range(this: Id, _: Sel, query: TextRange) -> TextRange {
    let Some(text) = current_text(this) else {
        return TextRange::not_found();
    };
    visible_token_range_for(&text, current_unit(this), query)
}

extern "C" fn tokens_for_range(this: Id, _: Sel, query: TextRange) -> Id {
    let Some(text) = current_text(this) else {
        return counted::autorelease(collections::array_from(&[]));
    };
    let value_class = runtime::class_named("NSValue");
    let query_end = query.end();
    let unit = current_unit(this);
    let mut items = Vec::new();
    for token in tokenize_visible(&text, unit) {
        if token.range.location >= query.location && token.range.end() <= query_end {
            let boxed = runtime::send(
                value_class,
                "valueWithRange:",
                &[token.range.location, token.range.length],
            );
            if boxed != 0 {
                items.push(boxed);
            }
        }
    }
    counted::autorelease(collections::array_from(&items))
}

extern "C" fn enumerate_tokens(this: Id, _: Sel, query: TextRange, block: usize) {
    let invoke = unsafe { block_invoke_pointer(block) };
    if invoke == 0 {
        return;
    }
    let Some(text) = current_text(this) else {
        return;
    };
    let callback: extern "C" fn(usize, TextRange, usize, *mut u8) = unsafe { std::mem::transmute(invoke) };
    let query_end = query.end();
    let unit = current_unit(this);
    let mut stop = 0u8;
    for token in tokenize_visible(&text, unit) {
        if token.range.end() <= query.location || token.range.location >= query_end {
            continue;
        }
        callback(block, token.range, token.attributes, &mut stop);
        if stop != 0 {
            break;
        }
    }
}
