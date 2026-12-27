//! `AVMetadataItemValueRequest` and on-demand `valueLoadingHandler` support for `AVMetadataItem`.
//!
//! Used by `super::asset_metadata` so items created via
//! `+metadataItemWithPropertiesOfMetadataItem:valueLoadingHandler:` defer loading until requested,
//! pass a real `AVMetadataItemValueRequest` to the caller's block, and report loaded values or
//! errors through `-value`, `-statusOfValueForKey:error:`, and `-loadValuesAsynchronouslyForKeys:completionHandler:`.
//!
//! Uses `crate::apple::core_data::{collections, string}`, `crate::apple::shared`,
//! `crate::apple_objects::runtime`, and `crate::apple_system::mach`.
//!
//! Main parts, in order: status constants and lazy state table, `register`,
//! `AVMetadataItemValueRequest` handlers, and `AVMetadataItem` lazy-loading hooks.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

use crate::apple::core_data::{collections, string};
use crate::apple::shared::held::Kind;
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::{property_get, property_set_object};
use crate::apple::shared::{counted, done_blocks};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::apple_system::mach::{block_copy, block_release, BlockHeader};

/// `AVKeyValueStatusUnknown`.
const STATUS_UNKNOWN: isize = 0;
/// `AVKeyValueStatusLoading`.
const STATUS_LOADING: isize = 1;
/// `AVKeyValueStatusLoaded`.
pub(super) const STATUS_LOADED: isize = 2;
/// `AVKeyValueStatusFailed`.
const STATUS_FAILED: isize = 3;

struct ValueRequestState {
    item: Id,
    responded: AtomicBool,
}

impl Drop for ValueRequestState {
    fn drop(&mut self) {
        counted::release(self.item);
    }
}

struct LazyItemState {
    status: isize,
    handler_block: usize,
    error: Id,
    waiting_blocks: Vec<usize>,
}

impl Drop for LazyItemState {
    fn drop(&mut self) {
        if self.handler_block != 0 {
            block_release(self.handler_block as *mut BlockHeader);
        }
        counted::release(self.error);
        for block in self.waiting_blocks.drain(..) {
            if block != 0 {
                block_release(block as *mut BlockHeader);
            }
        }
    }
}

static VALUE_REQUESTS: Kind<ValueRequestState> = Kind::new("AVMetadataItemValueRequest");
static LAZY_ITEMS: Mutex<Option<HashMap<Id, LazyItemState>>> = Mutex::new(None);

/// Registers `AVMetadataItemValueRequest` and lazy value getters on `AVMetadataItem`.
pub(super) fn register(metadata_item: Class) {
    VALUE_REQUESTS.define();
    methods(
        VALUE_REQUESTS.class(),
        &[
            ("metadataItem", request_metadata_item as usize),
            ("respondWithValue:", request_respond_value as usize),
            ("respondWithError:", request_respond_error as usize),
        ],
    );
    methods(metadata_item, &[("value", item_value as usize)]);
}

/// Implements `+[AVMetadataItem metadataItemWithPropertiesOfMetadataItem:valueLoadingHandler:]`.
pub(super) extern "C" fn item_with_loading_handler(_: Class, _: Sel, template: Id, handler: usize) -> Id {
    if template == 0 {
        return 0;
    }
    let target = runtime::send(
        runtime::alloc_instance(runtime::class_named("AVMetadataItem")),
        "init",
        &[],
    );
    for (getter, setter) in [
        ("identifier", "setIdentifier:"),
        ("extendedLanguageTag", "setExtendedLanguageTag:"),
        ("locale", "setLocale:"),
        ("dataType", "setDataType:"),
        ("extraAttributes", "setExtraAttributes:"),
        ("startDate", "setStartDate:"),
        ("key", "setKey:"),
        ("commonKey", "setCommonKey:"),
        ("keySpace", "setKeySpace:"),
    ] {
        let value = runtime::send(template, getter, &[]);
        if value != 0 {
            runtime::send(target, setter, &[value]);
        }
    }
    if handler == 0 {
        let value = runtime::send(template, "value", &[]);
        if value != 0 {
            runtime::send(target, "setValue:", &[value]);
        }
        return counted::autorelease(target);
    }
    let copied = block_copy(handler as *mut BlockHeader) as usize;
    LAZY_ITEMS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_or_insert_with(HashMap::new)
        .insert(
            target,
            LazyItemState {
                status: STATUS_UNKNOWN,
                handler_block: copied,
                error: 0,
                waiting_blocks: Vec::new(),
            },
        );
    counted::autorelease(target)
}

/// Implements `-[AVMetadataItem statusOfValueForKey:error:]` with real lazy-load state.
pub(super) extern "C" fn item_status_of_value(this: Id, _: Sel, key: Id, error_out: *mut Id) -> isize {
    let key_name = if key != 0 { string::get(key) } else { String::new() };
    if !is_value_key(&key_name) {
        return STATUS_LOADED;
    }
    let guard = LAZY_ITEMS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let Some(state) = guard.as_ref().and_then(|table| table.get(&this)) else {
        return STATUS_LOADED;
    };
    if state.status == STATUS_FAILED && !error_out.is_null() && state.error != 0 {
        let retained = counted::retain(state.error);
        unsafe { *error_out = counted::autorelease(retained) };
    }
    state.status
}

/// Implements `-[AVMetadataItem loadValuesAsynchronouslyForKeys:completionHandler:]`.
pub(super) extern "C" fn item_load_values(this: Id, _: Sel, keys: Id, handler: usize) {
    let wants_value = collections::array_items(keys)
        .into_iter()
        .any(|key| is_value_key(&string::get(key)));
    if !wants_value {
        done_blocks::tell(handler, &[]);
        return;
    }
    trigger_load(this, handler);
}

fn is_value_key(name: &str) -> bool {
    matches!(
        name,
        "value" | "stringValue" | "numberValue" | "dateValue" | "dataValue"
    )
}

fn trigger_load(item: Id, completion: usize) {
    let handler_to_call = {
        let mut guard = LAZY_ITEMS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let Some(state) = guard.as_mut().and_then(|table| table.get_mut(&item)) else {
            drop(guard);
            done_blocks::tell(completion, &[]);
            return;
        };
        if state.status == STATUS_LOADED || state.status == STATUS_FAILED {
            drop(guard);
            done_blocks::tell(completion, &[]);
            return;
        }
        if completion != 0 {
            state
                .waiting_blocks
                .push(block_copy(completion as *mut BlockHeader) as usize);
        }
        if state.status == STATUS_LOADING {
            return;
        }
        state.status = STATUS_LOADING;
        if state.handler_block != 0 {
            block_copy(state.handler_block as *mut BlockHeader) as usize
        } else {
            0
        }
    };
    if handler_to_call == 0 {
        finish_lazy_load(item, STATUS_LOADED, 0, 0);
        return;
    }
    let request = VALUE_REQUESTS.make(ValueRequestState {
        item: counted::retain(item),
        responded: AtomicBool::new(false),
    });
    let invoke_address = unsafe { (*(handler_to_call as *const BlockHeader)).invoke };
    let invoke: extern "C" fn(usize, Id) = unsafe { std::mem::transmute(invoke_address) };
    invoke(handler_to_call, request);
    counted::release(request);
    block_release(handler_to_call as *mut BlockHeader);
}

fn finish_lazy_load(item: Id, new_status: isize, value: Id, error: Id) {
    if new_status == STATUS_LOADED {
        let copied = if value != 0 && runtime::responds(value, "copy") {
            runtime::send(value, "copy", &[])
        } else {
            counted::retain(value)
        };
        property_set_object(item, "value", copied);
        counted::release(copied);
    }
    let waiting = {
        let mut guard = LAZY_ITEMS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let Some(state) = guard.as_mut().and_then(|table| table.get_mut(&item)) else {
            return;
        };
        state.status = new_status;
        counted::release(state.error);
        state.error = if new_status == STATUS_FAILED {
            counted::retain(error)
        } else {
            0
        };
        std::mem::take(&mut state.waiting_blocks)
    };
    for block in waiting {
        done_blocks::tell(block, &[]);
        block_release(block as *mut BlockHeader);
    }
}

extern "C" fn item_value(this: Id, _: Sel) -> Id {
    trigger_load(this, 0);
    property_get(this, "value").unwrap_or(0) as Id
}

extern "C" fn request_metadata_item(this: Id, _: Sel) -> Id {
    VALUE_REQUESTS.value(this).map_or(0, |state| state.item)
}

extern "C" fn request_respond_value(this: Id, _: Sel, value: Id) {
    let Some(state) = VALUE_REQUESTS.value(this) else {
        return;
    };
    if state.responded.swap(true, Ordering::AcqRel) {
        return;
    }
    finish_lazy_load(state.item, STATUS_LOADED, value, 0);
}

extern "C" fn request_respond_error(this: Id, _: Sel, error: Id) {
    let Some(state) = VALUE_REQUESTS.value(this) else {
        return;
    };
    if state.responded.swap(true, Ordering::AcqRel) {
        return;
    }
    finish_lazy_load(state.item, STATUS_FAILED, 0, error);
}
